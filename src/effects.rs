//! Effects and transitions, in the style of professional editors.
//!
//! - `Param`: a value that can be animated with keyframes (stopwatch on). Keyframe times
//!   are *source* times, so keyframes stay on the same picture when a clip is trimmed,
//!   split, slipped or sped up.
//! - `Motion`: every visual clip's intrinsic Motion (position, scale, rotation) and
//!   Opacity (with blend mode).
//! - `FxInst`: an effect applied to a clip, `Trans`: a transition at a clip's start.
//! - The registry: every effect / transition is an HLSL pixel shader with a small header
//!   that declares its name, kind and parameters. The built-ins are written in exactly
//!   the same format as user effects, which are loaded from `%APPDATA%\mCut\effects`
//!   (`*.hlsl`) and reloaded whenever a file changes. Copying a built-in there under the
//!   same `@name` replaces it.
//!
//! File format:
//! ```text
//! // @name     Glow
//! // @kind     effect                (or: transition)
//! // @category Stylize
//! // @param    amount "Amount"   float 0 100 50      (min max default)
//! // @param    soft   "Soft"     bool 1
//! // @param    dir    "Direction" choice 0 Left|Right|Up|Down
//! // @passes   1                     (the shader runs this many times; PASS = 0, 1, ...)
//! // @downscale amount 6             (optional: run at 1/2 or 1/4 size once `amount`
//! //                                  frame-height-1080 pixels reach 6 or 12; for blurs)
//! float4 effect(float2 uv) { return A(uv) * amount / 100; }        // effects
//! float4 transition(float2 uv) { return lerp(A(uv), B(uv), PROGRESS); }  // transitions
//! ```
//! Inside the shader: `A(uv)` = the input picture (for transitions: the outgoing clip),
//! `B(uv)` = the incoming clip, `Ab` / `Bb` = the same but transparent outside the frame,
//! `SIZE` = frame size in pixels, `PX` = one pixel in uv units, `REF` = frame height /
//! 1080 (multiply pixel distances by it so the preview matches the export), `TIME` =
//! seconds into the clip, `PROGRESS` = 0..1 through a transition, `PASS` = pass number.
//! Colours are premultiplied by alpha. Parameters are available by their names.

use anyhow::{Result, bail};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::SystemTime;

// ------------------------------------------------------------------ keyframes

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ease {
    Linear,
    /// Keep the value until the next keyframe.
    Hold,
    /// Ease in and out (smooth start and stop).
    Ease,
    /// A curve set by handles (the graph editor): this key's out handle and the next
    /// key's in handle.
    Bezier,
}

impl Ease {
    pub fn code(self) -> u8 {
        match self {
            Ease::Linear => 0,
            Ease::Hold => 1,
            Ease::Ease => 2,
            Ease::Bezier => 3,
        }
    }
    pub fn from_code(c: u8) -> Ease {
        match c {
            1 => Ease::Hold,
            2 => Ease::Ease,
            3 => Ease::Bezier,
            _ => Ease::Linear,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key {
    /// Source time (100 ns units).
    pub t: i64,
    pub v: f32,
    /// How the value moves from this keyframe to the next.
    pub ease: Ease,
    /// Bezier handles: x = fraction of the segment's length (0..1), y = value offset
    /// from this key. `out_h` shapes the segment after the key (when `ease` is Bezier),
    /// `in_h` the one before it (when the previous key's `ease` is Bezier; x points back).
    pub out_h: [f32; 2],
    pub in_h: [f32; 2],
}

/// Default handle: a third of the way, flat (an ease).
pub const FLAT_H: [f32; 2] = [1.0 / 3.0, 0.0];

impl Key {
    pub fn new(t: i64, v: f32, ease: Ease) -> Key {
        Key { t, v, ease, out_h: FLAT_H, in_h: FLAT_H }
    }
}

/// Cubic bezier through (0, v0), (x1, y1), (x2, y2), (1, v1) at x = `f` (0..1): the curve
/// is solved for the parameter whose x is `f`, then its y returned.
pub fn bezier_at(v0: f32, x1: f32, y1: f32, x2: f32, y2: f32, v1: f32, f: f32) -> f32 {
    let (x1, x2) = (x1.clamp(0.0, 1.0), x2.clamp(0.0, 1.0));
    let bx = |u: f32| 3.0 * (1.0 - u) * (1.0 - u) * u * x1 + 3.0 * (1.0 - u) * u * u * x2 + u * u * u;
    let (mut lo, mut hi, mut u) = (0.0f32, 1.0f32, f);
    for _ in 0..30 {
        let x = bx(u);
        if (x - f).abs() < 1e-5 {
            break;
        }
        if x < f {
            lo = u;
        } else {
            hi = u;
        }
        // Newton step, falling back to bisection when it leaves the bracket.
        let d = 3.0 * (1.0 - u) * (1.0 - u) * x1 + 6.0 * (1.0 - u) * u * (x2 - x1) + 3.0 * u * u * (1.0 - x2);
        let n = if d.abs() > 1e-6 { u - (x - f) / d } else { -1.0 };
        u = if n > lo && n < hi { n } else { (lo + hi) * 0.5 };
    }
    let w = 1.0 - u;
    w * w * w * v0 + 3.0 * w * w * u * y1 + 3.0 * w * u * u * y2 + u * u * u * v1
}

/// A parameter: a fixed value, or keyframes when animated (the stopwatch).
#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub v: f32,
    pub keys: Vec<Key>,
}

impl Param {
    pub fn new(v: f32) -> Self {
        Self { v, keys: Vec::new() }
    }

    pub fn animated(&self) -> bool {
        !self.keys.is_empty()
    }

    /// The value at source time `s`.
    pub fn at(&self, s: i64) -> f32 {
        let k = &self.keys;
        if k.is_empty() {
            return self.v;
        }
        if s <= k[0].t {
            return k[0].v;
        }
        let last = k[k.len() - 1];
        if s >= last.t {
            return last.v;
        }
        let i = k.partition_point(|x| x.t <= s) - 1;
        let (a, b) = (k[i], k[i + 1]);
        let f = ((s - a.t) as f64 / (b.t - a.t).max(1) as f64) as f32;
        match a.ease {
            Ease::Hold => a.v,
            Ease::Linear => a.v + (b.v - a.v) * f,
            Ease::Ease => a.v + (b.v - a.v) * (f * f * (3.0 - 2.0 * f)),
            Ease::Bezier => bezier_at(a.v, a.out_h[0], a.v + a.out_h[1], 1.0 - b.in_h[0], b.v + b.in_h[1], b.v, f),
        }
    }

    /// Make segment `i` -> `i + 1` a Bezier curve with the same shape it has now
    /// (linear: handles along the line; ease / hold: flat handles).
    pub fn make_bezier(&mut self, i: usize) {
        if i + 1 >= self.keys.len() || self.keys[i].ease == Ease::Bezier {
            return;
        }
        let d = self.keys[i + 1].v - self.keys[i].v;
        let (o, n) = match self.keys[i].ease {
            Ease::Linear => ([1.0 / 3.0, d / 3.0], [1.0 / 3.0, -d / 3.0]),
            _ => (FLAT_H, FLAT_H),
        };
        self.keys[i].out_h = o;
        self.keys[i + 1].in_h = n;
        self.keys[i].ease = Ease::Bezier;
    }

    /// Set segment `i`'s interpolation (Bezier starts from flat handles).
    pub fn set_ease(&mut self, i: usize, ease: Ease) {
        if i >= self.keys.len() {
            return;
        }
        if ease == Ease::Bezier {
            self.keys[i].ease = Ease::Ease;
            self.make_bezier(i);
        } else {
            self.keys[i].ease = ease;
        }
    }

    /// The keyframe within `tol` of `s`.
    pub fn key_near(&self, s: i64, tol: i64) -> Option<usize> {
        self.keys.iter().position(|k| (k.t - s).abs() <= tol)
    }

    /// Set the value at `s`: the plain value, or (animated) the keyframe there, made if needed.
    pub fn set_at(&mut self, s: i64, v: f32, tol: i64) {
        if self.keys.is_empty() {
            self.v = v;
            return;
        }
        match self.key_near(s, tol) {
            Some(i) => self.keys[i].v = v,
            None => self.add_key(s, v),
        }
    }

    fn add_key(&mut self, s: i64, v: f32) {
        let i = self.keys.partition_point(|k| k.t < s);
        let ease = if i > 0 { self.keys[i - 1].ease } else { Ease::Linear };
        self.keys.insert(i, Key::new(s, v, ease));
    }

    /// The stopwatch: start animating with a keyframe at `s`, or stop (keeping the
    /// value at `s`).
    pub fn toggle_anim(&mut self, s: i64) {
        if self.keys.is_empty() {
            self.keys.push(Key::new(s, self.v, Ease::Linear));
        } else {
            self.v = self.at(s);
            self.keys.clear();
        }
    }

    /// Add a keyframe at `s` (with the current value), or remove the one there.
    pub fn toggle_key(&mut self, s: i64, tol: i64) {
        match self.key_near(s, tol) {
            Some(i) => {
                let k = self.keys.remove(i);
                if self.keys.is_empty() {
                    // Removing the last keyframe keeps its value.
                    self.v = k.v;
                }
            }
            None => {
                let v = self.at(s);
                self.add_key(s, v);
            }
        }
    }

    /// The area under the value from `a` to `b` (b >= a), in value x time units.
    /// Exact for linear, hold and ease segments (Simpson's rule per segment).
    pub fn integral(&self, a: i64, b: i64) -> f64 {
        if b <= a {
            return 0.0;
        }
        if self.keys.is_empty() {
            return self.v as f64 * (b - a) as f64;
        }
        let mut pts = vec![a];
        pts.extend(self.keys.iter().map(|k| k.t).filter(|t| *t > a && *t < b));
        pts.push(b);
        let mut sum = 0.0;
        for w in pts.windows(2) {
            let (x0, x1) = (w[0], w[1]);
            // No keyframe inside (x0, x1): a Hold segment is flat, the others are smooth.
            let seg = self.keys.iter().rev().find(|k| k.t <= x0).map(|k| k.ease);
            if seg == Some(Ease::Hold) {
                sum += self.at(x0) as f64 * (x1 - x0) as f64;
            } else if seg == Some(Ease::Bezier) {
                // Composite Simpson: a bezier isn't a low-order polynomial in time.
                const N: i64 = 32;
                let f = |x: f64| self.at(x.round() as i64) as f64;
                let h = (x1 - x0) as f64 / N as f64;
                let mut acc = f(x0 as f64) + f(x1 as f64);
                for j in 1..N {
                    acc += f(x0 as f64 + j as f64 * h) * if j % 2 == 1 { 4.0 } else { 2.0 };
                }
                sum += acc * h / 3.0;
            } else {
                let f = |x: i64| self.at(x) as f64;
                let m = x0 + (x1 - x0) / 2;
                sum += (x1 - x0) as f64 / 6.0 * (f(x0) + 4.0 * f(m) + f(x1));
            }
        }
        sum
    }

    pub fn prev_key(&self, s: i64, tol: i64) -> Option<i64> {
        self.keys.iter().rev().find(|k| k.t < s - tol).map(|k| k.t)
    }

    pub fn next_key(&self, s: i64, tol: i64) -> Option<i64> {
        self.keys.iter().find(|k| k.t > s + tol).map(|k| k.t)
    }

    // "v" or "v~t:v:e~t:v:e" (project files); keys with handles that matter add
    // ":ox:oy:ix:iy".
    pub fn encode(&self) -> String {
        let mut s = format!("{}", self.v);
        for (i, k) in self.keys.iter().enumerate() {
            s += &format!("~{}:{}:{}", k.t, k.v, k.ease.code());
            let curved_in = i > 0 && self.keys[i - 1].ease == Ease::Bezier;
            if k.ease == Ease::Bezier || curved_in {
                s += &format!(":{}:{}:{}:{}", k.out_h[0], k.out_h[1], k.in_h[0], k.in_h[1]);
            }
        }
        s
    }

    pub fn decode(s: &str) -> Param {
        let mut it = s.split('~');
        let mut p = Param::new(it.next().and_then(|v| v.trim().parse().ok()).unwrap_or(0.0));
        for k in it {
            let f: Vec<&str> = k.split(':').collect();
            if f.len() >= 3 {
                if let (Ok(t), Ok(v), Ok(e)) = (f[0].parse(), f[1].parse(), f[2].parse()) {
                    let mut key = Key::new(t, v, Ease::from_code(e));
                    if f.len() >= 7 {
                        let h: Vec<f32> = f[3..7].iter().map(|x| x.parse().unwrap_or(0.0)).collect();
                        key.out_h = [h[0], h[1]];
                        key.in_h = [h[2], h[3]];
                    }
                    p.keys.push(key);
                }
            }
        }
        p.keys.sort_by_key(|k| k.t);
        p
    }
}

// ------------------------------------------------------------------ clip effects

pub const BLEND_KEYS: [&str; 5] = ["bl_normal", "bl_lighten", "bl_add", "bl_multiply", "bl_screen"];

/// Motion and Opacity, on every visual clip. Position is an offset from the frame
/// centre as a fraction of the frame size (so it doesn't depend on the export size).
#[derive(Clone, Debug, PartialEq)]
pub struct Motion {
    pub x: Param,
    pub y: Param,
    /// Percent.
    pub scale: Param,
    /// Degrees, clockwise.
    pub rot: Param,
    /// Percent.
    pub opacity: Param,
    /// Index into `BLEND_KEYS`.
    pub blend: u8,
    /// Stretch: width and height in percent, on top of `scale`.
    pub sw: Param,
    pub sh: Param,
}

impl Default for Motion {
    fn default() -> Self {
        Self { x: Param::new(0.0), y: Param::new(0.0), scale: Param::new(100.0), rot: Param::new(0.0), opacity: Param::new(100.0), blend: 0, sw: Param::new(100.0), sh: Param::new(100.0) }
    }
}

impl Motion {
    /// Position X, Y, Scale, Rotation, Opacity, Scale Width, Scale Height (the
    /// `PRef::Motion` indices).
    pub fn params(&self) -> [&Param; 7] {
        [&self.x, &self.y, &self.scale, &self.rot, &self.opacity, &self.sw, &self.sh]
    }
    pub fn param_mut(&mut self, i: usize) -> &mut Param {
        match i {
            0 => &mut self.x,
            1 => &mut self.y,
            2 => &mut self.scale,
            3 => &mut self.rot,
            5 => &mut self.sw,
            6 => &mut self.sh,
            _ => &mut self.opacity,
        }
    }
}

/// Motion values at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionAt {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    pub rot: f32,
    pub opacity: f32,
    /// Stretch (fractions, on top of `scale`).
    pub sx: f32,
    pub sy: f32,
}

impl MotionAt {
    pub fn of(m: &Motion, s: i64) -> MotionAt {
        MotionAt {
            x: m.x.at(s),
            y: m.y.at(s),
            scale: m.scale.at(s) / 100.0,
            rot: m.rot.at(s),
            opacity: (m.opacity.at(s) / 100.0).clamp(0.0, 1.0),
            sx: m.sw.at(s) / 100.0,
            sy: m.sh.at(s) / 100.0,
        }
    }
    /// The whole scale along the layer's own x and y.
    pub fn kx(&self) -> f32 {
        self.scale * self.sx
    }
    pub fn ky(&self) -> f32 {
        self.scale * self.sy
    }
    /// No move, scale or rotation.
    pub fn still(&self) -> bool {
        self.x.abs() < 1e-5 && self.y.abs() < 1e-5 && (self.kx() - 1.0).abs() < 1e-5 && (self.ky() - 1.0).abs() < 1e-5 && self.rot.abs() < 1e-4
    }
    /// Corners (top-left, top-right, bottom-left, bottom-right) of pixel rect `r` after
    /// the motion, in a `w` x `h` frame (scaled / rotated about the frame centre).
    pub fn quad(&self, r: (i32, i32, i32, i32), w: u32, h: u32) -> [[f32; 2]; 4] {
        let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
        let (sn, cs) = self.rot.to_radians().sin_cos();
        let (ox, oy) = (self.x * w as f32, self.y * h as f32);
        let p = |x: f32, y: f32| {
            let (dx, dy) = ((x - cx) * self.kx(), (y - cy) * self.ky());
            [cx + dx * cs - dy * sn + ox, cy + dx * sn + dy * cs + oy]
        };
        let (x0, y0, x1, y1) = (r.0 as f32, r.1 as f32, (r.0 + r.2) as f32, (r.1 + r.3) as f32);
        [p(x0, y0), p(x1, y0), p(x0, y1), p(x1, y1)]
    }
}

/// An effect on a clip; `params` follow the definition's order.
#[derive(Clone, Debug, PartialEq)]
pub struct FxInst {
    pub name: String,
    pub on: bool,
    pub params: Vec<Param>,
}

impl FxInst {
    pub fn new(def: &FxDef) -> Self {
        Self { name: def.name.clone(), on: true, params: def.params.iter().map(|p| Param::new(p.def)).collect() }
    }
}

/// A transition at the start of a clip (between it and the clip before it on the track).
#[derive(Clone, Debug, PartialEq)]
pub struct Trans {
    pub name: String,
    /// Length (100 ns units).
    pub dur: i64,
    /// 0 = centred on the cut, 1 = starts at the cut, 2 = ends at the cut.
    pub align: u8,
    pub params: Vec<f32>,
}

impl Trans {
    pub fn new(def: &FxDef, dur: i64) -> Self {
        Self { name: def.name.clone(), dur, align: 0, params: def.params.iter().map(|p| p.def).collect() }
    }
}

pub const ALIGN_KEYS: [&str; 3] = ["al_center", "al_start", "al_end"];

// ------------------------------------------------------------------ definitions

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FxKind {
    Effect,
    Transition,
    /// Built into the mixer (no shader).
    AudioEffect,
    AudioTransition,
}

impl FxKind {
    pub fn is_audio(self) -> bool {
        matches!(self, FxKind::AudioEffect | FxKind::AudioTransition)
    }
    pub fn is_transition(self) -> bool {
        matches!(self, FxKind::Transition | FxKind::AudioTransition)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PKind {
    Float { min: f32, max: f32 },
    Bool,
    Choice(Vec<String>),
    /// A colour: 0xRRGGBB in one number (the shader unpacks it); not keyframed.
    Color,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParamDef {
    pub id: String,
    pub label: String,
    pub kind: PKind,
    pub def: f32,
}

impl ParamDef {
    pub fn range(&self) -> (f32, f32) {
        match &self.kind {
            PKind::Float { min, max } => (*min, *max),
            PKind::Bool => (0.0, 1.0),
            PKind::Choice(v) => (0.0, (v.len().max(1) - 1) as f32),
            PKind::Color => (0.0, 16_777_215.0),
        }
    }
}

#[derive(Debug)]
pub struct FxDef {
    pub name: String,
    pub kind: FxKind,
    pub category: String,
    pub params: Vec<ParamDef>,
    pub passes: u32,
    /// Run at reduced size: (parameter index, pixels per halving).
    pub downscale: Option<(usize, f32)>,
    /// The complete shader source (prelude + user code + entry point).
    pub hlsl: String,
    /// Loaded from the effects folder.
    pub path: Option<PathBuf>,
    /// Changes every time the definition is (re)loaded, so shaders get recompiled.
    pub stamp: u64,
}

/// Compile the shaders the edit uses, in the background: else playback stops for it when
/// it gets to them.
pub fn prepare(tl: &crate::model::Timeline) {
    static TODO: std::sync::OnceLock<std::sync::mpsc::Sender<Arc<FxDef>>> = std::sync::OnceLock::new();
    static ASKED: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());
    let names = tl.clips.iter().flat_map(|c| c.fx.iter().map(|f| &f.name).chain(c.tin.iter().map(|t| &t.name)));
    let mut asked = ASKED.lock().unwrap();
    for d in names.filter_map(|n| get(n)).filter(|d| d.kind != FxKind::AudioTransition) {
        if asked.contains(&d.stamp) {
            continue;
        }
        asked.push(d.stamp);
        let tx = TODO.get_or_init(|| {
            let (tx, rx) = std::sync::mpsc::channel::<Arc<FxDef>>();
            let _ = std::thread::Builder::new().name("shaders".into()).spawn(move || {
                for d in rx {
                    let _ = crate::gpu::compile(&d.hlsl, "ps_fx", "ps_4_0");
                }
            });
            tx
        });
        let _ = tx.send(d);
    }
}

static STAMP: AtomicU64 = AtomicU64::new(1);

const PRELUDE: &str = r#"
cbuffer P : register(b0) { float4 q01; float4 q23; float4 uvr; float4 adj; float4 ext; };
cbuffer FX : register(b1) { float4 fx_info; float4 fx_pass; float4 fx_p[4]; float4 fx_pad; };
Texture2D tex0 : register(t0);
Texture2D tex1 : register(t1);
SamplerState smp : register(s0);
struct V { float4 pos : SV_Position; float2 uv : TEXCOORD0; };
#define SIZE fx_info.xy
#define PX (1.0 / fx_info.xy)
#define REF (fx_info.y / 1080.0)
#define TIME fx_info.z
#define PROGRESS fx_info.w
#define PASS fx_pass.x
// uv is frame uv; the layer may be drawn on a canvas with a margin (fx_pad).
float2 fx_tex(float2 uv) { return uv * (1.0 + fx_pad.zw) + fx_pad.xy; }
float4 A(float2 uv) { return tex0.SampleLevel(smp, fx_tex(uv), 0); }
float4 B(float2 uv) { return tex1.SampleLevel(smp, fx_tex(uv), 0); }
bool inside(float2 uv) { return all(uv >= 0) && all(uv <= 1); }
// Transparent past the canvas (the frame, plus its margin when there is one).
bool on_canvas(float2 uv) { float2 t = fx_tex(uv); return all(t >= 0) && all(t <= 1); }
float4 Ab(float2 uv) { return on_canvas(uv) ? A(uv) : float4(0, 0, 0, 0); }
float4 Bb(float2 uv) { return on_canvas(uv) ? B(uv) : float4(0, 0, 0, 0); }
"#;

/// Read a definition from its source text.
pub fn parse(src: &str, path: Option<&Path>) -> Result<FxDef> {
    let mut name = None;
    let mut kind = FxKind::Effect;
    let mut category = String::from("Custom");
    let mut params = Vec::new();
    let mut passes = 1;
    let mut down: Option<(String, f32)> = None;
    for line in src.lines() {
        let Some(rest) = line.trim().strip_prefix("//").map(str::trim) else { continue };
        let Some(rest) = rest.strip_prefix('@') else { continue };
        let (tag, val) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let val = val.trim();
        match tag {
            "name" => name = Some(val.to_string()),
            "kind" => kind = if val.eq_ignore_ascii_case("transition") { FxKind::Transition } else { FxKind::Effect },
            "category" => category = val.to_string(),
            "passes" => passes = val.parse::<u32>().unwrap_or(1).clamp(1, 8),
            "param" => params.push(parse_param(val)?),
            "downscale" => {
                let mut it = val.split_whitespace();
                if let (Some(p), Some(px)) = (it.next(), it.next().and_then(|v| v.parse::<f32>().ok())) {
                    down = Some((p.to_string(), px.max(1.0)));
                }
            }
            _ => {}
        }
    }
    let Some(name) = name.filter(|n| !n.is_empty()) else { bail!("missing // @name") };
    if params.len() > 16 {
        bail!("{name}: at most 16 parameters");
    }
    let downscale = match down {
        Some((p, px)) => match params.iter().position(|d| d.id == p) {
            Some(i) => Some((i, px)),
            None => bail!("@downscale: no parameter named {p}"),
        },
        None => None,
    };
    let mut hlsl = String::from(PRELUDE);
    for (i, p) in params.iter().enumerate() {
        hlsl += &format!("#define {} fx_p[{}].{}\n", p.id, i / 4, ["x", "y", "z", "w"][i % 4]);
    }
    let file = path.map(|p| p.display().to_string().replace('\\', "/")).unwrap_or_else(|| name.clone());
    hlsl += &format!("#line 1 \"{file}\"\n{src}\n");
    hlsl += if kind.is_transition() { "float4 ps_fx(V i) : SV_Target { return transition(i.uv); }\n" } else { "float4 ps_fx(V i) : SV_Target { return effect(i.uv); }\n" };
    Ok(FxDef { name, kind, category, params, passes, downscale, hlsl, path: path.map(Path::to_path_buf), stamp: STAMP.fetch_add(1, Ordering::Relaxed) })
}

fn parse_param(val: &str) -> Result<ParamDef> {
    // id "Label" type args...
    let (id, rest) = val.split_once(char::is_whitespace).unwrap_or((val, ""));
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || id.starts_with(|c: char| c.is_ascii_digit()) {
        bail!("bad parameter name '{id}'");
    }
    let rest = rest.trim();
    let (label, rest) = match rest.strip_prefix('"').and_then(|r| r.split_once('"')) {
        Some((l, r)) => (l.to_string(), r.trim()),
        None => (id.to_string(), rest),
    };
    let mut it = rest.split_whitespace();
    let ty = it.next().unwrap_or("float");
    let num = |s: Option<&str>, d: f32| s.and_then(|v| v.parse::<f32>().ok()).unwrap_or(d);
    let (kind, def) = match ty {
        "bool" => (PKind::Bool, num(it.next(), 0.0).clamp(0.0, 1.0).round()),
        "color" => {
            let hex = it.next().unwrap_or("#FFFFFF").trim_start_matches('#');
            (PKind::Color, (u32::from_str_radix(hex, 16).unwrap_or(0xFFFFFF) & 0xFFFFFF) as f32)
        }
        "choice" => {
            let def = num(it.next(), 0.0);
            let opts: Vec<String> = it.collect::<Vec<_>>().join(" ").split('|').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
            if opts.is_empty() {
                bail!("parameter {id}: choice needs options like A|B|C");
            }
            let def = def.clamp(0.0, (opts.len() - 1) as f32).round();
            (PKind::Choice(opts), def)
        }
        _ => {
            let min = num(it.next(), 0.0);
            let max = num(it.next(), 100.0);
            let def = num(it.next(), min);
            if max <= min {
                bail!("parameter {id}: max must be above min");
            }
            (PKind::Float { min, max }, def.clamp(min, max))
        }
    };
    Ok(ParamDef { id: id.to_string(), label, kind, def })
}

// ------------------------------------------------------------------ registry

struct Registry {
    defs: Vec<Arc<FxDef>>,
    files: Vec<(PathBuf, Option<SystemTime>)>,
}

static REG: OnceLock<RwLock<Registry>> = OnceLock::new();
static ERRORS: OnceLock<Mutex<(u64, HashMap<String, String>)>> = OnceLock::new();

fn errors() -> &'static Mutex<(u64, HashMap<String, String>)> {
    ERRORS.get_or_init(|| Mutex::new((0, HashMap::new())))
}

/// Remember (or with `None`, clear) the problem with an effect (bad header, shader error).
pub fn set_error(name: &str, msg: Option<String>) {
    let mut e = errors().lock().unwrap();
    let changed = match msg {
        Some(m) => e.1.insert(name.to_string(), m.clone()).as_ref() != Some(&m),
        None => e.1.remove(name).is_some(),
    };
    if changed {
        e.0 += 1;
    }
}

pub fn error_of(name: &str) -> Option<String> {
    errors().lock().unwrap().1.get(name).cloned()
}

/// Changes whenever an error is added or cleared; with the newest message.
pub fn error_state() -> (u64, Option<String>) {
    let e = errors().lock().unwrap();
    (e.0, e.1.iter().next().map(|(k, v)| format!("{k}: {v}")))
}

fn reg() -> &'static RwLock<Registry> {
    REG.get_or_init(|| {
        let mut r = Registry { defs: Vec::new(), files: Vec::new() };
        for src in BUILTIN.iter().map(|s| s.to_string()).chain(library_sources()) {
            match parse(&src, None) {
                Ok(d) => r.defs.push(Arc::new(d)),
                Err(e) => set_error("built-in", Some(e.to_string())),
            }
        }
        r.defs.extend(audio_builtins().into_iter().map(Arc::new));
        load_custom(&mut r);
        RwLock::new(r)
    })
}

/// User effects folder (`%APPDATA%\mCut\effects` on Windows, `~/Library/Application Support/mCut/effects` on macOS).
pub fn folder() -> Option<PathBuf> {
    crate::platform::app_support_dir().map(|d| d.join("effects"))
}

fn scan(dir: &Path) -> Vec<(PathBuf, Option<SystemTime>)> {
    let mut v: Vec<(PathBuf, Option<SystemTime>)> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("hlsl")))
                .map(|p| {
                    let m = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
                    (p, m)
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

fn load_custom(r: &mut Registry) {
    r.defs.retain(|d| d.path.is_none());
    let Some(dir) = folder() else { return };
    if !dir.exists() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("Example Wave.hlsl"), EXAMPLE);
        let _ = std::fs::write(dir.join("README.txt"), README);
    }
    r.files = scan(&dir);
    for (p, _) in r.files.clone() {
        let key = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        match std::fs::read_to_string(&p).map_err(anyhow::Error::from).and_then(|s| parse(&s, Some(&p))) {
            Ok(d) => {
                set_error(&key, None);
                // Compile now so a mistake shows straight away, not when first drawn.
                set_error(&d.name, crate::gpu::compile(&d.hlsl, "ps_fx", "ps_4_0").err().map(|e| format!("{e:#}")));
                r.defs.push(Arc::new(d));
            }
            Err(e) => set_error(&key, Some(e.to_string())),
        }
    }
}

/// Look for added, changed or removed files in the effects folder. True if anything
/// was reloaded.
pub fn rescan() -> bool {
    let Some(dir) = folder() else { return false };
    let now = scan(&dir);
    {
        let r = reg().read().unwrap();
        if r.files == now {
            return false;
        }
    }
    let mut r = reg().write().unwrap();
    load_custom(&mut r);
    true
}

/// Every definition, built-ins first (a custom one with the same name comes later and wins).
pub fn all() -> Vec<Arc<FxDef>> {
    reg().read().unwrap().defs.clone()
}

/// The library as shown: one entry per name (custom replacing built-in), by kind.
pub fn library(kind: FxKind) -> Vec<Arc<FxDef>> {
    let defs = all();
    let mut out: Vec<Arc<FxDef>> = Vec::new();
    for d in defs.into_iter().filter(|d| d.kind == kind) {
        match out.iter().position(|o| o.name == d.name) {
            Some(i) => out[i] = d,
            None => out.push(d),
        }
    }
    out
}

pub fn get(name: &str) -> Option<Arc<FxDef>> {
    reg().read().unwrap().defs.iter().rev().find(|d| d.name == name).cloned()
}

pub const DEFAULT_TRANSITION: &str = "Cross Dissolve";
pub const DEFAULT_AUDIO_TRANSITION: &str = "Constant Power";

// ------------------------------------------------------------------ audio

fn num(id: &str, label: &str, min: f32, max: f32, def: f32) -> ParamDef {
    ParamDef { id: id.into(), label: label.into(), kind: PKind::Float { min, max }, def }
}

fn native(name: &str, kind: FxKind, category: &str, params: Vec<ParamDef>) -> FxDef {
    FxDef { name: name.into(), kind, category: category.into(), params, passes: 1, downscale: None, hlsl: String::new(), path: None, stamp: STAMP.fetch_add(1, Ordering::Relaxed) }
}

/// The audio effects and transitions (computed by the mixer, `render::mix`).
fn audio_builtins() -> Vec<FxDef> {
    use FxKind::{AudioEffect as E, AudioTransition as T};
    vec![
        native("Gain", E, "Amplitude", vec![num("gain", "Gain (dB)", -24.0, 24.0, 0.0)]),
        native("Pan", E, "Amplitude", vec![num("pan", "Pan (L / R)", -100.0, 100.0, 0.0)]),
        native("Mono", E, "Amplitude", vec![]),
        native("3-Band EQ", E, "Filter and EQ", vec![num("low", "Low (dB)", -18.0, 18.0, 0.0), num("mid", "Mid (dB)", -18.0, 18.0, 0.0), num("high", "High (dB)", -18.0, 18.0, 0.0)]),
        native("High-Pass", E, "Filter and EQ", vec![num("cutoff", "Cutoff (Hz)", 20.0, 2000.0, 120.0)]),
        native("Low-Pass", E, "Filter and EQ", vec![num("cutoff", "Cutoff (Hz)", 300.0, 20000.0, 6000.0)]),
        native("Amplify", E, "Amplitude", vec![num("left", "Left (dB)", -24.0, 24.0, 0.0), num("right", "Right (dB)", -24.0, 24.0, 0.0)]),
        native("Channel Volume", E, "Amplitude", vec![num("left", "Left (dB)", -96.0, 24.0, 0.0), num("right", "Right (dB)", -96.0, 24.0, 0.0)]),
        native("Balance", E, "Amplitude", vec![num("bal", "Balance (L / R)", -100.0, 100.0, 0.0)]),
        native("Hard Limiter", E, "Amplitude", vec![num("ceil", "Maximum Amplitude (dB)", -24.0, 0.0, -0.3), num("boost", "Input Boost (dB)", 0.0, 24.0, 0.0)]),
        native("Distortion", E, "Special", vec![num("drive", "Drive", 0.0, 100.0, 30.0), num("mix", "Mix (%)", 0.0, 100.0, 100.0)]),
        native("Swap Channels", E, "Channels", vec![]),
        native("Invert Polarity", E, "Channels", vec![]),
        native("Fill Left with Right", E, "Channels", vec![]),
        native("Fill Right with Left", E, "Channels", vec![]),
        native("Stereo Expander", E, "Channels", vec![num("width", "Width (%)", 0.0, 300.0, 150.0)]),
        native("Bass", E, "Filter and EQ", vec![num("boost", "Boost (dB)", -24.0, 24.0, 6.0)]),
        native("Treble", E, "Filter and EQ", vec![num("boost", "Boost (dB)", -24.0, 24.0, 6.0)]),
        native("Notch Filter", E, "Filter and EQ", vec![num("freq", "Center (Hz)", 20.0, 20000.0, 1000.0), num("q", "Q", 0.5, 30.0, 5.0)]),
        native("Bandpass", E, "Filter and EQ", vec![num("freq", "Center (Hz)", 20.0, 20000.0, 1000.0), num("q", "Q", 0.3, 30.0, 2.0)]),
        native(
            "Parametric EQ",
            E,
            "Filter and EQ",
            vec![
                num("f1", "Low Frequency (Hz)", 20.0, 1000.0, 120.0),
                num("g1", "Low Gain (dB)", -18.0, 18.0, 0.0),
                num("f2", "Mid Frequency (Hz)", 200.0, 8000.0, 1200.0),
                num("g2", "Mid Gain (dB)", -18.0, 18.0, 0.0),
                num("f3", "High Frequency (Hz)", 1000.0, 20000.0, 8000.0),
                num("g3", "High Gain (dB)", -18.0, 18.0, 0.0),
                num("q", "Q", 0.3, 10.0, 1.0),
            ],
        ),
        native(
            "DeHummer",
            E,
            "Noise Reduction",
            vec![ParamDef { id: "freq".into(), label: "Frequency".into(), kind: PKind::Choice(vec!["50 Hz".into(), "60 Hz".into()]), def: 0.0 }, num("harm", "Harmonics", 1.0, 8.0, 4.0)],
        ),
        native(
            "Modulator",
            E,
            "Modulation",
            vec![
                ParamDef { id: "wave".into(), label: "Wave".into(), kind: PKind::Choice(vec!["Sine".into(), "Triangle".into()]), def: 0.0 },
                num("rate", "Rate (Hz)", 0.1, 20.0, 5.0),
                num("depth", "Depth (%)", 0.0, 100.0, 50.0),
            ],
        ),
        native("Delay", E, "Delay and Echo", vec![num("time", "Delay (ms)", 1.0, 2000.0, 300.0), num("fb", "Feedback (%)", 0.0, 90.0, 30.0), num("mix", "Mix (%)", 0.0, 100.0, 35.0)]),
        native(
            "Reverb",
            E,
            "Reverb",
            vec![num("decay", "Decay (s)", 0.1, 10.0, 1.5), num("mix", "Mix (%)", 0.0, 100.0, 25.0), num("damp", "Damping (%)", 0.0, 95.0, 40.0), num("size", "Room Size (%)", 10.0, 200.0, 100.0)],
        ),
        native(
            "Chorus/Flanger",
            E,
            "Modulation",
            vec![
                ParamDef { id: "mode".into(), label: "Mode".into(), kind: PKind::Choice(vec!["Chorus".into(), "Flanger".into()]), def: 0.0 },
                num("rate", "Rate (Hz)", 0.05, 10.0, 0.8),
                num("depth", "Depth (ms)", 0.1, 20.0, 4.0),
                num("mix", "Mix (%)", 0.0, 100.0, 50.0),
                num("fb", "Feedback (%) (flanger)", 0.0, 90.0, 40.0),
            ],
        ),
        native("Constant Power", T, "Crossfade", vec![]),
        native("Constant Gain", T, "Crossfade", vec![]),
        native("Exponential Fade", T, "Crossfade", vec![]),
        native(
            "Tempo Match",
            T,
            "Tempo",
            vec![
                num("bpm_out", "Outgoing BPM (0 = detect)", 0.0, 250.0, 0.0),
                num("bpm_in", "Incoming BPM (0 = detect)", 0.0, 250.0, 0.0),
                ParamDef { id: "keep_pitch".into(), label: "Keep Pitch".into(), kind: PKind::Bool, def: 1.0 },
            ],
        ),
    ]
}

/// Fade-in gain (0..1) of an audio transition at `p`; the outgoing clip uses `1 - p`.
pub fn audio_curve(name: &str, p: f32) -> f32 {
    let p = p.clamp(0.0, 1.0);
    match name {
        "Constant Gain" => p,
        "Exponential Fade" => p * p,
        _ => (p * std::f32::consts::FRAC_PI_2).sin(),
    }
}

// ------------------------------------------------------------------ built-ins

/// Shared helpers (k_luma, k_col, k_blend...) for the effect library below.
const FX_COMMON: &str = include_str!("fx/common.hlsl");
/// The library of effects and transitions: several per file, split by `//@@@@`.
const FX_FILES: &[&str] = &[include_str!("fx/adjust_color.hlsl"), include_str!("fx/distort_generate.hlsl"), include_str!("fx/key_stylize.hlsl"), include_str!("fx/transitions.hlsl"), include_str!("fx/motion_fx.hlsl")];

/// Each library definition with the shared helpers after its header.
fn library_sources() -> Vec<String> {
    let mut v = Vec::new();
    for f in FX_FILES {
        for part in f.split("//@@@@") {
            let part = part.trim_start_matches(['\r', '\n']);
            if part.trim().is_empty() {
                continue;
            }
            // The header (comment lines) first, then the helpers, then the code.
            let lines: Vec<&str> = part.lines().collect();
            let head = lines.iter().take_while(|l| l.trim_start().starts_with("//")).count();
            v.push(format!("{}\n{}\n{}", lines[..head].join("\n"), FX_COMMON, lines[head..].join("\n")));
        }
    }
    v
}

const BUILTIN: &[&str] = &[
    // ---------------------------------------------------------------- effects
    r#"// @name Gaussian Blur
// @kind effect
// @category Blur & Sharpen
// @param radius "Blurriness" float 0 100 10
// @param dims "Blur Dimensions" choice 0 Horizontal and Vertical|Horizontal|Vertical
// @passes 2
// @downscale radius 6
float4 effect(float2 uv) {
    bool horiz = PASS < 0.5;
    if ((horiz && dims > 1.5) || (!horiz && dims > 0.5 && dims < 1.5)) return A(uv);
    float r = radius * REF;
    if (r < 0.5) return A(uv);
    float2 dir = horiz ? float2(PX.x, 0) : float2(0, PX.y);
    float k = 1.0 / (2.0 * max(r / 2.0, 0.5) * max(r / 2.0, 0.5));
    float4 acc = A(uv);
    float wsum = 1.0;
    // Two neighbouring pixels per read: the bilinear filter blends them by weight.
    [loop] for (float i = 1.0; i <= r * 1.5 && i < 96.0; i += 2.0) {
        float w1 = exp(-i * i * k);
        float w2 = exp(-(i + 1.0) * (i + 1.0) * k);
        float w = w1 + w2;
        float o = i + w2 / w;
        acc += (A(uv + dir * o) + A(uv - dir * o)) * w;
        wsum += 2.0 * w;
    }
    return acc / wsum;
}
"#,
    r#"// @name Sharpen
// @kind effect
// @category Blur & Sharpen
// @param amount "Sharpen Amount" float 0 100 25
float4 effect(float2 uv) {
    float4 c = A(uv);
    float2 p = PX * max(1.0, REF);
    float4 n = A(uv + float2(p.x, 0)) + A(uv - float2(p.x, 0)) + A(uv + float2(0, p.y)) + A(uv - float2(0, p.y));
    float4 r = c + (c * 4.0 - n) * (amount / 50.0);
    r.a = c.a;
    r.rgb = clamp(r.rgb, 0, c.a);
    return r;
}
"#,
    r#"// @name Color Correction
// @kind effect
// @category Color Correction
// @param exposure "Exposure" float -3 3 0
// @param temperature "Temperature" float -100 100 0
// @param tint "Tint" float -100 100 0
// @param gamma "Gamma" float 0.2 3 1
// @param vibrance "Vibrance" float -100 100 0
float4 effect(float2 uv) {
    float4 c = A(uv);
    if (c.a <= 0.0) return c;
    float3 rgb = c.rgb / c.a;
    rgb *= exp2(exposure);
    rgb *= float3(1.0 + temperature / 250.0, 1.0 - tint / 250.0, 1.0 - temperature / 250.0);
    float l = dot(rgb, float3(0.2126, 0.7152, 0.0722));
    float s = max(rgb.r, max(rgb.g, rgb.b)) - min(rgb.r, min(rgb.g, rgb.b));
    rgb = l + (rgb - l) * (1.0 + vibrance / 100.0 * (1.0 - saturate(s)));
    rgb = pow(saturate(rgb), 1.0 / gamma);
    return float4(rgb * c.a, c.a);
}
"#,
    r#"// @name Black & White
// @kind effect
// @category Color Correction
// @param amount "Amount" float 0 100 100
float4 effect(float2 uv) {
    float4 c = A(uv);
    float l = dot(c.rgb, float3(0.2126, 0.7152, 0.0722));
    c.rgb = lerp(c.rgb, l.xxx, amount / 100.0);
    return c;
}
"#,
    r#"// @name Invert
// @kind effect
// @category Color Correction
// @param amount "Blend With Original" float 0 100 0
float4 effect(float2 uv) {
    float4 c = A(uv);
    float3 inv = c.a - c.rgb;
    c.rgb = lerp(inv, c.rgb, amount / 100.0);
    return c;
}
"#,
    r#"// @name Vignette
// @kind effect
// @category Stylize
// @param amount "Amount" float -100 100 -50
// @param midpoint "Midpoint" float 0 100 50
// @param feather "Feather" float 0 100 50
float4 effect(float2 uv) {
    float4 c = A(uv);
    float r = length((uv - 0.5) * 2.0) / 1.4142;
    float m = midpoint / 100.0;
    float f = max(feather / 100.0, 0.01);
    float v = smoothstep(m - f * 0.5, m + f * 0.5, r);
    float k = amount / 100.0;
    c.rgb = k < 0 ? c.rgb * (1.0 + k * v) : lerp(c.rgb, c.aaa, k * v);
    return c;
}
"#,
    r#"// @name Crop
// @kind effect
// @category Transform
// @param left "Left" float 0 100 0
// @param top "Top" float 0 100 0
// @param right "Right" float 0 100 0
// @param bottom "Bottom" float 0 100 0
// @param feather "Edge Feather" float 0 100 0
float4 effect(float2 uv) {
    float2 f = max(feather * REF, 0.5) * PX;
    float m = saturate((uv.x - left / 100.0) / f.x + 0.5) * saturate((1.0 - right / 100.0 - uv.x) / f.x + 0.5)
            * saturate((uv.y - top / 100.0) / f.y + 0.5) * saturate((1.0 - bottom / 100.0 - uv.y) / f.y + 0.5);
    return A(uv) * m;
}
"#,
    r#"// @name Horizontal Flip
// @kind effect
// @category Transform
float4 effect(float2 uv) {
    return A(float2(1.0 - uv.x, uv.y));
}
"#,
    r#"// @name Vertical Flip
// @kind effect
// @category Transform
float4 effect(float2 uv) {
    return A(float2(uv.x, 1.0 - uv.y));
}
"#,
    r#"// @name Mirror
// @kind effect
// @category Distort
// @param side "Reflect" choice 0 Left onto Right|Right onto Left|Top onto Bottom|Bottom onto Top
float4 effect(float2 uv) {
    if (side < 0.5) uv.x = uv.x > 0.5 ? 1.0 - uv.x : uv.x;
    else if (side < 1.5) uv.x = uv.x < 0.5 ? 1.0 - uv.x : uv.x;
    else if (side < 2.5) uv.y = uv.y > 0.5 ? 1.0 - uv.y : uv.y;
    else uv.y = uv.y < 0.5 ? 1.0 - uv.y : uv.y;
    return A(uv);
}
"#,
    r#"// @name Mosaic
// @kind effect
// @category Stylize
// @param blocks "Horizontal Blocks" float 2 200 30
float4 effect(float2 uv) {
    float2 n = float2(blocks, max(1.0, round(blocks * SIZE.y / SIZE.x)));
    return A((floor(uv * n) + 0.5) / n);
}
"#,
    r#"// @name Chroma Key
// @kind effect
// @category Keying
// @param hue "Key Colour (hue)" float 0 360 120
// @param tolerance "Tolerance" float 0 100 30
// @param softness "Softness" float 0 100 10
// @param spill "Spill Suppression" float 0 100 50
float4 effect(float2 uv) {
    float4 c = A(uv);
    if (c.a <= 0.0) return c;
    float3 rgb = c.rgb / c.a;
    float3 key = saturate(abs(frac(hue / 360.0 + float3(1.0, 2.0 / 3.0, 1.0 / 3.0)) * 6.0 - 3.0) - 1.0);
    float3 cb = float3(-0.1146, -0.3854, 0.5);
    float3 cr = float3(0.5, -0.4542, -0.0458);
    float2 cc = float2(dot(rgb, cb), dot(rgb, cr));
    float2 kk = float2(dot(key, cb), dot(key, cr));
    float d = distance(cc, kk) / max(length(kk), 1e-3);
    float t = tolerance / 100.0;
    float s = max(softness / 100.0, 0.001);
    float a = saturate((d - t) / s);
    float l = dot(rgb, float3(0.2126, 0.7152, 0.0722));
    float near = 1.0 - saturate((d - t) / (s + 0.5));
    rgb = lerp(rgb, l.xxx, spill / 100.0 * near);
    return float4(rgb * a * c.a, a * c.a);
}
"#,
    r#"// @name Glow
// @kind effect
// @category Stylize
// @param threshold "Threshold" float 0 100 60
// @param radius "Radius" float 0 100 20
// @param intensity "Intensity" float 0 300 100
// @downscale radius 8
float4 effect(float2 uv) {
    float4 c = A(uv);
    float r = radius * REF;
    float3 acc = 0;
    [loop] for (int i = 0; i < 16; i++) {
        float ang = i * 0.3927;
        float2 d = float2(cos(ang), sin(ang)) * PX * r;
        [unroll] for (int k = 1; k <= 3; k++) {
            acc += max(A(uv + d * (k / 3.0)).rgb - threshold / 100.0, 0);
        }
    }
    c.rgb = min(c.rgb + acc / 48.0 * intensity / 50.0, max(c.a, 1.0));
    return c;
}
"#,
    r#"// @name Drop Shadow
// @kind effect
// @category Perspective
// @param opacity "Opacity" float 0 100 60
// @param direction "Direction" float 0 360 135
// @param distance "Distance" float 0 100 10
// @param softness "Softness" float 0 100 10
// @downscale softness 8
float4 effect(float2 uv) {
    float4 c = A(uv);
    float ang = radians(direction);
    float2 off = float2(sin(ang), -cos(ang)) * distance * REF * PX;
    float r = softness * REF;
    float a = A(uv - off).a;
    [loop] for (int i = 0; i < 16; i++) {
        float t = i * 0.3927;
        a += A(uv - off + float2(cos(t), sin(t)) * PX * r).a;
    }
    a /= 17.0;
    return c + float4(0, 0, 0, a * opacity / 100.0) * (1.0 - c.a);
}
"#,
    r#"// @name Noise
// @kind effect
// @category Stylize
// @param amount "Amount" float 0 100 20
// @param colour "Colour Noise" bool 0
float hash(float2 p) { return frac(sin(dot(p, float2(12.9898, 78.233))) * 43758.5453); }
float4 effect(float2 uv) {
    float4 c = A(uv);
    float2 p = floor(uv * SIZE) + frac(TIME * 7.13) * 100.0;
    float3 n = colour > 0.5 ? float3(hash(p), hash(p + 17.0), hash(p + 41.0)) : hash(p).xxx;
    c.rgb = saturate(c.rgb + (n - 0.5) * amount / 100.0 * c.a);
    return c;
}
"#,
    // ---------------------------------------------------------------- transitions
    r#"// @name Cross Dissolve
// @kind transition
// @category Dissolve
float4 transition(float2 uv) {
    return lerp(A(uv), B(uv), PROGRESS);
}
"#,
    r#"// @name Dip to Black
// @kind transition
// @category Dissolve
float4 transition(float2 uv) {
    float4 k = float4(0, 0, 0, 1);
    return PROGRESS < 0.5 ? lerp(A(uv), k, PROGRESS * 2.0) : lerp(k, B(uv), PROGRESS * 2.0 - 1.0);
}
"#,
    r#"// @name Dip to White
// @kind transition
// @category Dissolve
float4 transition(float2 uv) {
    float4 k = float4(1, 1, 1, 1);
    return PROGRESS < 0.5 ? lerp(A(uv), k, PROGRESS * 2.0) : lerp(k, B(uv), PROGRESS * 2.0 - 1.0);
}
"#,
    r#"// @name Wipe
// @kind transition
// @category Wipe
// @param dir "Direction" choice 0 Left to Right|Right to Left|Top to Bottom|Bottom to Top
// @param softness "Border Softness" float 0 100 10
float4 transition(float2 uv) {
    float a = dir < 0.5 ? uv.x : dir < 1.5 ? 1.0 - uv.x : dir < 2.5 ? uv.y : 1.0 - uv.y;
    float s = max(softness / 100.0, 0.001);
    float m = saturate((PROGRESS * (1.0 + s) - a) / s);
    return lerp(A(uv), B(uv), m);
}
"#,
    r#"// @name Push
// @kind transition
// @category Slide
// @param dir "Direction" choice 0 Left to Right|Right to Left|Top to Bottom|Bottom to Top
float4 transition(float2 uv) {
    float2 d = dir < 0.5 ? float2(1, 0) : dir < 1.5 ? float2(-1, 0) : dir < 2.5 ? float2(0, 1) : float2(0, -1);
    float p = PROGRESS;
    float a = dot(uv - 0.5, d) + 0.5;
    return a < p ? Bb(uv - d * (p - 1.0)) : Ab(uv - d * p);
}
"#,
    r#"// @name Slide
// @kind transition
// @category Slide
// @param dir "Direction" choice 0 Left to Right|Right to Left|Top to Bottom|Bottom to Top
float4 transition(float2 uv) {
    float2 d = dir < 0.5 ? float2(1, 0) : dir < 1.5 ? float2(-1, 0) : dir < 2.5 ? float2(0, 1) : float2(0, -1);
    float p = PROGRESS;
    float a = dot(uv - 0.5, d) + 0.5;
    return a < p ? Bb(uv - d * (p - 1.0)) : A(uv);
}
"#,
    r#"// @name Iris Round
// @kind transition
// @category Iris
// @param softness "Border Softness" float 0 100 5
float4 transition(float2 uv) {
    float2 k = float2(SIZE.x / SIZE.y, 1.0);
    float d = length((uv - 0.5) * k);
    float maxd = length(0.5 * k);
    float s = max(softness / 100.0, 0.001) * maxd;
    float m = saturate((PROGRESS * (maxd + s) - d) / s);
    return lerp(A(uv), B(uv), m);
}
"#,
    r#"// @name Cross Zoom
// @kind transition
// @category Zoom
// @param strength "Zoom" float 0 300 100
float4 transition(float2 uv) {
    float p = PROGRESS;
    float z = strength / 100.0;
    float4 a = A((uv - 0.5) / (1.0 + p * z) + 0.5);
    float4 b = B((uv - 0.5) / (1.0 + (1.0 - p) * z) + 0.5);
    return lerp(a, b, smoothstep(0.35, 0.65, p));
}
"#,
];

const EXAMPLE: &str = r#"// An example of a custom effect. Edit this file while mCut is running: it reloads
// as soon as you save. See README.txt in this folder for the format.
// @name Example Wave
// @kind effect
// @category Custom
// @param amount "Amount" float 0 100 20
// @param waves "Waves" float 1 40 8
// @param speed "Speed" float 0 10 2
float4 effect(float2 uv) {
    float2 p = uv;
    p.x += sin(uv.y * waves * 6.2832 + TIME * speed) * amount / 2000.0;
    return Ab(p);
}
"#;

const README: &str = "mCut custom effects and transitions
====================================

Every .hlsl file in this folder is an effect or a transition. mCut reloads a file as
soon as it changes, and the picture updates. Shader errors show in the status bar and
in Effect Controls.

Header (comment lines starting with // @):
  // @name     My Effect                   shown in the Effects panel; must be unique
  // @kind     effect   or   transition
  // @category Stylize                     group in the Effects panel
  // @param    amount \"Amount\" float 0 100 50     min, max, default (can be keyframed)
  // @param    soft   \"Soft edge\" bool 1
  // @param    dir    \"Direction\" choice 0 Left|Right|Up|Down
  // @passes   2                           run the shader twice (PASS = 0, then 1)

Write   float4 effect(float2 uv)      for an effect, or
        float4 transition(float2 uv)  for a transition.

Available inside:
  A(uv)        the input picture (for transitions: the outgoing clip)
  B(uv)        transitions: the incoming clip; effects: the original picture (before
               the first pass), for effects with several passes
  colour parameters:  // @param tint \"Tint\" color #FF8000   (one number 0xRRGGBB)
  Ab, Bb       the same, transparent outside the canvas
  uv           frame uv (0..1). When Motion shows the layer smaller or moved, effects
               get a margin past the frame and uv runs past 0..1 there, so glows and
               shadows spill out instead of being cut at the layer's edge.
  SIZE         frame size in pixels;  PX = one pixel in uv units
  REF          frame height / 1080: multiply pixel sizes by it so preview = export
  TIME         seconds into the clip;  PROGRESS = 0..1 through a transition
  PASS         which pass (with @passes)
  your parameters, by name

Colours are premultiplied by alpha (rgb <= a). Shader model 4.0 (Direct3D 11).
To change a built-in effect, write a file with the same @name: yours replaces it.
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyframes_interpolate() {
        let mut p = Param::new(5.0);
        assert_eq!(p.at(123), 5.0);
        p.toggle_anim(0);
        p.set_at(100, 10.0, 0);
        p.set_at(0, 0.0, 0);
        assert_eq!(p.keys.len(), 2);
        assert_eq!(p.at(50), 5.0);
        assert_eq!(p.at(-10), 0.0);
        assert_eq!(p.at(500), 10.0);
        p.keys[0].ease = Ease::Hold;
        assert_eq!(p.at(99), 0.0);
        p.keys[0].ease = Ease::Ease;
        assert!(p.at(25) < 2.5 && p.at(75) > 7.5);
        assert_eq!(p.next_key(0, 0), Some(100));
        assert_eq!(p.prev_key(100, 0), Some(0));
        let q = Param::decode(&p.encode());
        assert_eq!(q, p);
        p.toggle_key(100, 0);
        assert_eq!(p.keys.len(), 1);
        p.toggle_anim(0);
        assert!(!p.animated());
    }

    #[test]
    fn builtins_parse() {
        for src in BUILTIN {
            let d = parse(src, None).unwrap();
            assert!(!d.params.iter().any(|p| p.id.is_empty()));
        }
        assert!(BUILTIN.iter().any(|s| s.contains(&format!("@name {DEFAULT_TRANSITION}"))));
        let d = parse(EXAMPLE, None).unwrap();
        assert_eq!(d.params.len(), 3);
        assert!(parse("float4 effect(float2 uv) { return 0; }", None).is_err());
        let c = parse("// @name X\n// @param d \"D\" choice 1 A|B|C\nfloat4 effect(float2 uv){return 0;}", None).unwrap();
        assert_eq!(c.params[0].kind, PKind::Choice(vec!["A".into(), "B".into(), "C".into()]));
        assert_eq!(c.params[0].def, 1.0);
        let g = parse(BUILTIN[0], None).unwrap();
        assert_eq!(g.downscale, Some((0, 6.0)));
        assert!(parse("// @name X\n// @downscale nope 4\nfloat4 effect(float2 uv){return 0;}", None).is_err());
    }

    #[test]
    fn bezier_keyframes() {
        let mut p = Param::new(0.0);
        p.keys = vec![Key::new(0, 0.0, Ease::Linear), Key::new(1000, 100.0, Ease::Linear)];
        let lin: Vec<f32> = (0..=10).map(|i| p.at(i * 100)).collect();
        // Converting keeps the shape: linear stays a straight line.
        p.make_bezier(0);
        assert_eq!(p.keys[0].ease, Ease::Bezier);
        for (i, v) in lin.iter().enumerate() {
            assert!((p.at(i as i64 * 100) - v).abs() < 0.05, "{i}: {} vs {v}", p.at(i as i64 * 100));
        }
        // Flat handles: slow at both ends, half way in the middle.
        p.keys[0].out_h = FLAT_H;
        p.keys[1].in_h = FLAT_H;
        assert!(p.at(100) < 6.0 && (p.at(500) - 50.0).abs() < 0.5 && p.at(900) > 94.0);
        // An overshoot handle goes past the end value.
        p.keys[1].in_h = [0.3, 60.0];
        assert!((0..1000).map(|t| p.at(t)).fold(0.0f32, f32::max) > 100.0);
        // Saved and loaded with its handles.
        let q = Param::decode(&p.encode());
        assert_eq!(q, p);
        // Old files (three fields per key) still load.
        assert_eq!(Param::decode("1~0:5:2~10:6:0").keys.len(), 2);
    }

    #[test]
    fn integral_matches_keyframes() {
        let mut p = Param::new(100.0);
        assert_eq!(p.integral(0, 10), 1000.0);
        p.keys = vec![Key::new(0, 100.0, Ease::Linear), Key::new(100, 300.0, Ease::Hold), Key::new(200, 0.0, Ease::Linear)];
        // ramp 100 -> 300 over 100 (area 20000), then hold 300 for 100 (30000), then 0
        assert!((p.integral(0, 100) - 20000.0).abs() < 1.0);
        assert!((p.integral(100, 200) - 30000.0).abs() < 400.0);
        assert!((p.integral(0, 300) - p.integral(0, 150) - p.integral(150, 300)).abs() < 400.0);
        p.keys[0].ease = Ease::Ease;
        assert!((p.integral(0, 100) - 20000.0).abs() < 1.0);
    }

    #[test]
    fn motion_quad_rotates_about_centre() {
        let m = MotionAt { x: 0.0, y: 0.0, scale: 1.0, rot: 90.0, opacity: 1.0, sx: 1.0, sy: 1.0 };
        let q = m.quad((0, 0, 100, 100), 100, 100);
        // top-left goes to top-right
        assert!((q[0][0] - 100.0).abs() < 1e-3 && q[0][1].abs() < 1e-3);
        let m = MotionAt { x: 0.1, y: 0.0, scale: 0.5, rot: 0.0, opacity: 1.0, sx: 1.0, sy: 1.0 };
        let q = m.quad((0, 0, 100, 100), 100, 100);
        assert!((q[0][0] - 35.0).abs() < 1e-3 && (q[0][1] - 25.0).abs() < 1e-3);
    }
}
