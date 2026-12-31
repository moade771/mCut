//! Effect Controls (right panel) and the Effects library (left panel, third tab).
//!
//! Effect Controls shows the selected clip: Motion (position, scale,
//! rotation), Opacity (with blend mode), the basic clip settings, then every applied
//! effect with its parameters. Numeric parameters have a stopwatch (animate), keyframe
//! buttons (previous, add / remove, next; right-click the diamond for interpolation)
//! and a slider; while animated, moving the slider sets a keyframe at the playhead.
//! A section's title has the same buttons for all its parameters at once.
//! When a transition is selected on the timeline it shows the transition instead.
//!
//! The library lists the effects and transitions (built-in and from the effects folder).
//! Double-click applies to the selection, or drag one onto a clip (effect) or near a cut
//! (transition).

use std::sync::Arc;
use tiny_skia::PathBuilder;

use super::*;
use crate::effects::{self, ALIGN_KEYS, BLEND_KEYS, FxDef, FxKind, PKind, Param};
use crate::ui::{Align, Canvas, Font, rgb, rgba, solid};

pub(super) const HEAD_H: f32 = 26.0;
pub(super) const ROW_H: f32 = 30.0;
/// The (multi-line) text box row.
pub(super) const TEXT_BOX_H: f32 = 92.0;
pub(super) const LIB_ROW_H: f32 = 22.0;
/// The link to more effects, under the library.
const ONLINE_H: f32 = 32.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum PRef {
    /// 0 = position x, 1 = position y, 2 = scale, 3 = rotation, 4 = opacity.
    Motion(usize),
    /// (effect index, parameter index).
    Fx(usize, usize),
    Trans(usize),
    TransDur,
    /// Time Remapping speed (keyframes in clip time).
    Remap,
    /// 0 = brightness, 1 = contrast, 2 = saturation.
    Look(usize),
    /// Volume (of the clip's sound: the linked audio clip when a video is shown).
    Vol,
    /// Solids and shapes: 0 = shape, 1 = colour, 2 = width, 3 = height, 4 = softness,
    /// 5 = roundness, 6 = fill (colour / blur underneath), 7 = blur strength.
    Gen(usize),
    /// Text style: 0 font, 1 size, 2 bold, 3 italic, 4 underline, 5 align, 6 colour,
    /// 7 tracking, 8 leading, 9 outline on, 10 outline width, 11 outline colour,
    /// 12 shadow on, 13 shadow colour, 14 opacity, 15 distance, 16 angle, 17 blur,
    /// 18 box on, 19 box colour, 20 box opacity, 21 padding, 22 roundness, 23 position.
    Text(usize),
}

/// Text style rows that are colours.
fn is_color(r: PRef) -> bool {
    matches!(r, PRef::Gen(1) | PRef::Text(6) | PRef::Text(11) | PRef::Text(13) | PRef::Text(19))
}

/// The installed font families (sorted, vertical fonts left out).
pub(super) fn font_names() -> &'static [String] {
    static FONTS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    FONTS.get_or_init(|| {
        #[cfg(target_os = "macos")]
        {
            host::font_families()
        }
        #[cfg(windows)]
        {
            unsafe extern "system" fn cb(lf: *const LOGFONTW, _tm: *const TEXTMETRICW, _ty: u32, lp: LPARAM) -> i32 {
                unsafe {
                    let v = &mut *(lp.0 as *mut Vec<String>);
                    let face = &(*lf).lfFaceName;
                    let n = face.iter().position(|c| *c == 0).unwrap_or(face.len());
                    let s = String::from_utf16_lossy(&face[..n]);
                    if !s.is_empty() && !s.starts_with('@') {
                        v.push(s);
                    }
                }
                1
            }
            let mut v: Vec<String> = Vec::new();
            unsafe {
                let dc = GetDC(None);
                let lf = LOGFONTW { lfCharSet: DEFAULT_CHARSET, ..Default::default() };
                EnumFontFamiliesExW(dc, &lf, Some(cb), LPARAM(&mut v as *mut Vec<String> as isize), 0);
                ReleaseDC(None, dc);
            }
            v.sort_by_key(|s| s.to_lowercase());
            v.dedup();
            if v.is_empty() {
                v.push("Segoe UI".into());
            }
            v
        }
    })
}

pub(super) enum ERow {
    Head { label: String, fx: Option<usize> },
    Num { r: PRef, label: String, key: bool },
    Check { r: PRef, label: String },
    /// A colour swatch (click: colour picker).
    Color { r: PRef, label: String },
    /// Bold / italic / underline in one row.
    Toggles,
    Choice { r: PRef, label: String, opts: Vec<String> },
    Blend,
    Align,
    Widget(W, &'static str),
    FillMute,
    Reset,
    TransRemove,
    Error(String),
    /// A line of information (dim).
    Info(String),
}

impl ERow {
    fn h(&self) -> f32 {
        match self {
            ERow::Head { .. } => HEAD_H,
            ERow::Widget(W::TextField, _) => TEXT_BOX_H,
            _ => ROW_H,
        }
    }
}

/// What Effect Controls shows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    None,
    /// Index into `a.clips`.
    Clip(usize),
    /// The transition at the start of this clip (index into `a.clips`).
    Trans(usize),
}

fn visual(a: &App, c: &Clip) -> bool {
    a.tracks.get(c.track).is_some_and(|t| t.kind == TrackKind::Video)
}

pub(super) fn target(a: &App) -> Target {
    if let Some(i) = a.sel_trans.and_then(|id| find(&a.clips, id)).filter(|i| a.clips[*i].tin.is_some()) {
        return Target::Trans(i);
    }
    let sel: Vec<usize> = a.sel.iter().filter_map(|id| find(&a.clips, *id)).collect();
    if let Some(i) = sel.iter().copied().find(|i| visual(a, &a.clips[*i])) {
        return Target::Clip(i);
    }
    sel.first().map_or(Target::None, |i| Target::Clip(*i))
}

/// The clip whose Motion / effects are shown (not for transitions).
pub(super) fn target_clip(a: &App) -> Option<&Clip> {
    match target(a) {
        Target::Clip(i) => Some(&a.clips[i]),
        _ => None,
    }
}

pub(super) fn rows(a: &App) -> Vec<ERow> {
    let mut v = Vec::new();
    match target(a) {
        Target::None => {}
        Target::Clip(i) => {
            let c = &a.clips[i];
            let vis = visual(a, c);
            if c.is_adjust() {
                v.push(ERow::Head { label: t("sec_opacity").into(), fx: None });
                v.push(ERow::Num { r: PRef::Motion(4), label: t("l_opacity").into(), key: true });
                v.push(ERow::Blend);
            } else if vis {
                v.push(ERow::Head { label: t("sec_motion").into(), fx: None });
                for (k, key) in [(0, "l_posx"), (1, "l_posy"), (2, "l_scale"), (5, "l_scale_w"), (6, "l_scale_h"), (3, "l_rot")] {
                    v.push(ERow::Num { r: PRef::Motion(k), label: t(key).into(), key: true });
                }
                v.push(ERow::Head { label: t("sec_opacity").into(), fx: None });
                v.push(ERow::Num { r: PRef::Motion(4), label: t("l_opacity").into(), key: true });
                v.push(ERow::Blend);
            }
            let is_video = a.media.get(c.media).and_then(|m| m.info.get()).is_some_and(|i| i.kind == crate::media::MediaKind::Video);
            if vis && !c.is_generated() {
                v.push(ERow::Head { label: t("sec_color").into(), fx: None });
                for (k, key) in ["l_bright", "l_contrast", "l_sat"].iter().enumerate() {
                    v.push(ERow::Num { r: PRef::Look(k), label: t(key).into(), key: true });
                }
            }
            if vis && is_video {
                v.push(ERow::Head { label: t("sec_remap").into(), fx: None });
                v.push(ERow::Num { r: PRef::Remap, label: t("l_speed_pct").into(), key: true });
            }
            if audio_of(a, i).is_some() {
                v.push(ERow::Head { label: t("sec_volume").into(), fx: None });
                v.push(ERow::Num { r: PRef::Vol, label: t("l_volume").into(), key: true });
            }
            if let Some(g) = &c.drawn {
                v.push(ERow::Head { label: t("sec_shape").into(), fx: None });
                v.push(ERow::Choice { r: PRef::Gen(0), label: t("l_shape").into(), opts: ["shape_solid", "shape_rect", "shape_ellipse"].iter().map(|k| t(k).to_string()).collect() });
                v.push(ERow::Choice { r: PRef::Gen(6), label: t("l_fill").into(), opts: ["fill_color", "fill_blur"].iter().map(|k| t(k).to_string()).collect() });
                if g.mode == 1 {
                    v.push(ERow::Num { r: PRef::Gen(7), label: t("l_blur_amount").into(), key: true });
                } else {
                    v.push(ERow::Color { r: PRef::Gen(1), label: t("l_color").into() });
                }
                if g.shape > 0 {
                    for (k, key) in [(2, "l_shape_w"), (3, "l_shape_h"), (4, "l_softness")] {
                        v.push(ERow::Num { r: PRef::Gen(k), label: t(key).into(), key: true });
                    }
                    if g.shape == 1 {
                        v.push(ERow::Num { r: PRef::Gen(5), label: t("l_roundness").into(), key: true });
                    }
                }
            }
            if c.is_adjust() || c.is_shape() {
            } else if c.is_title() {
                text_rows(&mut v, c);
            } else {
                v.push(ERow::Head { label: t("sec_basic").into(), fx: None });
                v.push(ERow::Widget(W::Speed, "l_speed"));
                for (w, key) in [(W::FadeIn, "l_fade_in"), (W::FadeOut, "l_fade_out")] {
                    v.push(ERow::Widget(w, key));
                }
                v.push(ERow::FillMute);
                v.push(ERow::Reset);
            }
            {
                for (fi, f) in c.fx.iter().enumerate() {
                    v.push(ERow::Head { label: f.name.clone(), fx: Some(fi) });
                    let Some(def) = effects::get(&f.name) else {
                        v.push(ERow::Error(t("fx_missing").into()));
                        continue;
                    };
                    if let Some(e) = effects::error_of(&f.name) {
                        v.push(ERow::Error(e.lines().next().unwrap_or("").to_string()));
                    }
                    param_rows(&mut v, &def, |pi| PRef::Fx(fi, pi), true);
                }
            }
        }
        Target::Trans(i) => {
            let tr = a.clips[i].tin.as_ref().unwrap();
            v.push(ERow::Head { label: tr.name.clone(), fx: None });
            v.push(ERow::Num { r: PRef::TransDur, label: t("l_duration").into(), key: false });
            v.push(ERow::Align);
            match effects::get(&tr.name) {
                Some(def) => {
                    if let Some(e) = effects::error_of(&tr.name) {
                        v.push(ERow::Error(e.lines().next().unwrap_or("").to_string()));
                    }
                    param_rows(&mut v, &def, PRef::Trans, false);
                    if tr.name == "Tempo Match" {
                        let prev = crate::model::prev_adjacent(&a.clips, &a.clips[i]);
                        v.push(ERow::Info(match prev.and_then(|p| crate::render::tempo_match(&a.media, p, &a.clips[i])) {
                            Some((o, n, r)) => t("tempo_info").replace("{a}", &format!("{o:.1}")).replace("{b}", &format!("{n:.1}")).replace("{r}", &format!("{:.0}", r * 100.0)),
                            None => t("tempo_none").to_string(),
                        }));
                    }
                }
                None => v.push(ERow::Error(t("fx_missing").into())),
            }
            v.push(ERow::TransRemove);
        }
    }
    v
}

fn text_rows(v: &mut Vec<ERow>, c: &Clip) {
    let st = &c.style;
    let num = |v: &mut Vec<ERow>, k: usize, key: &str| v.push(ERow::Num { r: PRef::Text(k), label: t(key).into(), key: true });
    let opts = |keys: &[&str]| keys.iter().map(|k| t(k).to_string()).collect::<Vec<_>>();
    v.push(ERow::Head { label: t("sec_text").into(), fx: None });
    v.push(ERow::Widget(W::TextField, "l_content"));
    v.push(ERow::Choice { r: PRef::Text(0), label: t("l_font").into(), opts: font_names().to_vec() });
    num(v, 1, "l_size");
    v.push(ERow::Toggles);
    v.push(ERow::Choice { r: PRef::Text(5), label: t("l_text_align").into(), opts: opts(&["al_left", "al_mid", "al_right"]) });
    v.push(ERow::Color { r: PRef::Text(6), label: t("l_color").into() });
    num(v, 7, "l_tracking");
    num(v, 8, "l_leading");
    v.push(ERow::Choice { r: PRef::Text(23), label: t("l_pos").into(), opts: opts(&["pos_top", "pos_mid", "pos_bottom"]) });
    v.push(ERow::Head { label: t("sec_outline").into(), fx: None });
    v.push(ERow::Check { r: PRef::Text(9), label: t("c_outline").into() });
    if st.outline {
        num(v, 10, "l_width");
        v.push(ERow::Color { r: PRef::Text(11), label: t("l_color").into() });
    }
    v.push(ERow::Head { label: t("sec_shadow").into(), fx: None });
    v.push(ERow::Check { r: PRef::Text(12), label: t("c_shadow").into() });
    if st.shadow {
        v.push(ERow::Color { r: PRef::Text(13), label: t("l_color").into() });
        num(v, 14, "l_opacity");
        num(v, 15, "l_distance");
        num(v, 16, "l_angle");
        num(v, 17, "l_softness");
    }
    v.push(ERow::Head { label: t("sec_box").into(), fx: None });
    v.push(ERow::Check { r: PRef::Text(18), label: t("c_box").into() });
    if st.bg {
        v.push(ERow::Color { r: PRef::Text(19), label: t("l_color").into() });
        num(v, 20, "l_opacity");
        num(v, 21, "l_padding");
        num(v, 22, "l_roundness");
    }
}

fn param_rows(v: &mut Vec<ERow>, def: &FxDef, r: impl Fn(usize) -> PRef, key: bool) {
    for (pi, p) in def.params.iter().enumerate() {
        let label = p.label.clone();
        v.push(match &p.kind {
            PKind::Float { .. } => ERow::Num { r: r(pi), label, key },
            PKind::Bool => ERow::Check { r: r(pi), label },
            PKind::Choice(o) => ERow::Choice { r: r(pi), label, opts: o.clone() },
            PKind::Color => ERow::Color { r: r(pi), label },
        });
    }
}

fn content_h(rows: &[ERow]) -> f32 {
    rows.iter().map(|r| r.h()).sum::<f32>() + 8.0
}

/// The scrolling area of the panel.
fn controls(a: &App) -> R {
    a.lay.pane[super::layout::Pane::Controls as usize]
}

fn effects_rect(a: &App) -> R {
    a.lay.pane[super::layout::Pane::Effects as usize]
}

fn area(a: &App) -> R {
    let r = controls(a);
    R::new(r.x, r.y + 30.0, r.w, (r.h - 34.0).max(10.0))
}

pub(super) fn clamp_scroll(a: &mut App) {
    let max = (content_h(&rows(a)) - area(a).h).max(0.0);
    a.fx_scroll = a.fx_scroll.clamp(0.0, max);
}

pub(super) struct Geo {
    pub lx: f32,
    pub label_x: f32,
    pub lw: f32,
    pub cx: f32,
    pub right: f32,
}

pub(super) fn geo(a: &App) -> Geo {
    let r = controls(a);
    let lx = r.x + 10.0;
    let label_x = lx + 20.0;
    let lw = ((r.w - 30.0) * 0.29).clamp(64.0, 110.0);
    Geo { lx, label_x, lw, cx: label_x + lw + 4.0, right: r.x + r.w - 10.0 }
}

/// Every row with its top y, for the rows fully inside the visible area.
fn placed(a: &App) -> Vec<(usize, f32, ERow)> {
    let ar = area(a);
    let mut y = ar.y + 4.0 - a.fx_scroll;
    let mut out = Vec::new();
    for (i, row) in rows(a).into_iter().enumerate() {
        let h = row.h();
        if y >= ar.y - 0.5 && y + h <= ar.y + ar.h + 0.5 {
            out.push((i, y, row));
        }
        y += h;
    }
    out
}

/// The widgets of the panel (added to the main window's list).
pub(super) fn items(a: &App, v: &mut Vec<Item>) {
    let g = geo(a);
    let all = rows(a);
    for (i, y, row) in placed(a) {
        let sec = matches!(row, ERow::Head { .. }) && section(&all, i).len() > 1;
        let i = i as u16;
        if let ERow::Head { fx, .. } = &row {
            // (an effect has its own buttons there: just the diamond, left of them)
            if sec && fx.is_some() {
                v.push(it(W::SecKey(i), R::new(g.right - 80.0, y + 4.0, 16.0, 18.0), Kind::Mini, ""));
            } else if sec {
                v.push(it(W::SecPrev(i), R::new(g.right - 48.0, y + 4.0, 15.0, 18.0), Kind::Mini, ""));
                v.push(it(W::SecKey(i), R::new(g.right - 32.0, y + 4.0, 16.0, 18.0), Kind::Mini, ""));
                v.push(it(W::SecNext(i), R::new(g.right - 15.0, y + 4.0, 15.0, 18.0), Kind::Mini, ""));
            }
        }
        match row {
            ERow::Head { fx: Some(fi), .. } => {
                let fi = fi as u16;
                v.push(it(W::FxOn(fi), R::new(g.lx, y + 4.0, 18.0, 18.0), Kind::Mini, ""));
                v.push(it(W::FxDel(fi), R::new(g.right - 18.0, y + 4.0, 18.0, 18.0), Kind::Mini, ""));
                v.push(it(W::FxDown(fi), R::new(g.right - 38.0, y + 4.0, 18.0, 18.0), Kind::Mini, ""));
                v.push(it(W::FxUp(fi), R::new(g.right - 58.0, y + 4.0, 18.0, 18.0), Kind::Mini, ""));
            }
            ERow::Head { .. } | ERow::Error(_) | ERow::Info(_) => {}
            ERow::Num { key, .. } => {
                // A number: drag it left / right (no end), or click to type.
                let nav = if key { 50.0 } else { 0.0 };
                v.push(it(W::PNum(i), R::new(g.cx, y + 2.0, (g.right - nav - 4.0 - g.cx).max(30.0), 26.0), Kind::Scrub, ""));
                if key {
                    v.push(it(W::PWatch(i), R::new(g.lx, y + 6.0, 18.0, 18.0), Kind::Mini, ""));
                    v.push(it(W::PPrev(i), R::new(g.right - 48.0, y + 6.0, 15.0, 18.0), Kind::Mini, ""));
                    v.push(it(W::PKey(i), R::new(g.right - 32.0, y + 6.0, 16.0, 18.0), Kind::Mini, ""));
                    v.push(it(W::PNext(i), R::new(g.right - 15.0, y + 6.0, 15.0, 18.0), Kind::Mini, ""));
                }
            }
            ERow::Check { label, .. } => v.push(it(W::PCheck(i), R::new(g.label_x, y + 2.0, g.right - g.label_x, 26.0), Kind::Check, label)),
            ERow::Color { .. } => v.push(it(W::PColor(i), R::new(g.cx, y + 4.0, (g.right - g.cx).min(90.0), 22.0), Kind::Mini, "")),
            ERow::Toggles => {
                for k in 0..3u8 {
                    v.push(it(W::PToggle(i, k), R::new(g.cx + 32.0 * k as f32, y + 3.0, 28.0, 24.0), Kind::Mini, ""));
                }
            }
            ERow::Choice { .. } => v.push(it(W::PChoice(i), R::new(g.cx, y + 2.0, g.right - g.cx, 26.0), Kind::Select, "")),
            ERow::Blend => v.push(it(W::Blend, R::new(g.cx, y + 2.0, g.right - g.cx, 26.0), Kind::Select, "")),
            ERow::Align => v.push(it(W::Align, R::new(g.cx, y + 2.0, g.right - g.cx, 26.0), Kind::Select, "")),
            ERow::Widget(w, _) => {
                let r = match w {
                    W::FadeIn | W::FadeOut => R::new(g.cx, y + 2.0, (g.right - 50.0 - g.cx).max(30.0), 26.0),
                    W::TextField => R::new(g.label_x, y + 22.0, g.right - g.label_x, TEXT_BOX_H - 26.0),
                    _ => R::new(g.cx, y + 2.0, g.right - g.cx, 26.0),
                };
                let kind = match w {
                    W::TextField => Kind::Field,
                    W::Speed => Kind::Select,
                    _ => Kind::Slider,
                };
                v.push(it(w, r, kind, ""));
            }
            ERow::FillMute => {
                let half = (g.right - g.label_x) / 2.0;
                if target_clip(a).is_some_and(|c| visual(a, c)) {
                    v.push(it(W::Fill, R::new(g.label_x, y + 2.0, half, 26.0), Kind::Check, t("c_fill")));
                }
                v.push(it(W::Mute, R::new(g.label_x + half, y + 2.0, half, 26.0), Kind::Check, t("c_mute")));
            }
            ERow::Reset => v.push(it(W::Reset, R::new(g.cx, y + 2.0, 120.0, 26.0), Kind::Button, t("b_reset"))),
            ERow::TransRemove => v.push(it(W::TransDel, R::new(g.cx, y + 2.0, 120.0, 26.0), Kind::Button, t("b_remove"))),
        }
    }
}

/// Labels, section bars and messages (the widgets are drawn with the others).
pub(super) fn draw(a: &mut App, cv: &mut Canvas) {
    let th = th();
    let r = controls(a);
    let name = match target(a) {
        Target::Clip(i) => {
            let c = &a.clips[i];
            if c.is_adjust() {
                t("adjust_name").to_string()
            } else if c.is_title() {
                c.text.lines().next().unwrap_or("").to_string()
            } else {
                a.media.get(c.media).map(|m| m.name.clone()).unwrap_or_default()
            }
        }
        Target::Trans(_) => t("l_transition").to_string(),
        Target::None => {
            cv.text_wrap(R::new(r.x + 18.0, r.y + 50.0, r.w - 36.0, 100.0), t("no_clip"), th.dim, Font::Normal);
            return;
        }
    };
    cv.text(R::new(r.x + 140.0, r.y + 4.0, r.w - 150.0, 20.0), name, th.dim, Font::Small, Align::Right, false);
    let g = geo(a);
    let fx_on = |fi: usize| target_clip(a).and_then(|c| c.fx.get(fi)).is_none_or(|f| f.on);
    for (_, y, row) in placed(a) {
        match row {
            ERow::Head { label, fx } => {
                let bar = R::new(r.x + 4.0, y + 2.0, r.w - 8.0, HEAD_H - 4.0);
                cv.fill(&ui::rrect(bar.x, bar.y, bar.w, bar.h, 3.0), &solid(rgba(128, 140, 160, if th.dark { 34 } else { 46 })));
                let (x, w) = match fx {
                    Some(_) => (g.lx + 24.0, g.right - 84.0 - g.lx - 24.0),
                    None => (g.lx + 4.0, g.right - 52.0 - g.lx - 4.0),
                };
                let col = if fx.is_some_and(|fi| !fx_on(fi)) { th.dim } else { th.head };
                cv.text(R::new(x, y, w, HEAD_H), label, col, Font::Bold, Align::Left, false);
            }
            ERow::Num { label, .. } | ERow::Choice { label, .. } | ERow::Color { label, .. } => {
                cv.text(R::new(g.label_x, y + 2.0, g.lw, 26.0), label, th.dim, Font::Normal, Align::Left, false);
            }
            ERow::Blend => cv.text(R::new(g.label_x, y + 2.0, g.lw, 26.0), t("l_blend"), th.dim, Font::Normal, Align::Left, false),
            ERow::Align => cv.text(R::new(g.label_x, y + 2.0, g.lw, 26.0), t("l_align"), th.dim, Font::Normal, Align::Left, false),
            ERow::Widget(W::TextField, key) => cv.text(R::new(g.label_x, y, g.right - g.label_x, 22.0), t(key), th.dim, Font::Normal, Align::Left, false),
            ERow::Widget(_, key) => cv.text(R::new(g.label_x, y + 2.0, g.lw, 26.0), t(key), th.dim, Font::Normal, Align::Left, false),
            ERow::Toggles => cv.text(R::new(g.label_x, y + 2.0, g.lw, 26.0), t("l_style"), th.dim, Font::Normal, Align::Left, false),
            ERow::Error(msg) => cv.text(R::new(g.label_x, y + 2.0, g.right - g.label_x, 26.0), msg, th.rec, Font::Small, Align::Left, false),
            ERow::Info(msg) => cv.text(R::new(g.label_x, y + 2.0, g.right - g.label_x, 26.0), msg, th.dim, Font::Small, Align::Left, false),
            _ => {}
        }
    }
    // Scroll position.
    let all = content_h(&rows(a));
    let ar = area(a);
    if all > ar.h + 1.0 {
        let hh = (ar.h * ar.h / all).max(20.0);
        let y = ar.y + (ar.h - hh) * (a.fx_scroll / (all - ar.h));
        cv.fill(&ui::rrect(r.x + r.w - 6.0, y, 3.0, hh, 1.5), &solid(rgba(128, 160, 200, 160)));
    }
}

// ------------------------------------------------------------------ values

fn row_at(a: &App, i: u16) -> Option<ERow> {
    rows(a).into_iter().nth(i as usize)
}

/// The parameters that can have keyframes in the section whose title is row `i`.
fn section(rows: &[ERow], i: usize) -> Vec<PRef> {
    rows.iter()
        .skip(i + 1)
        .take_while(|r| !matches!(r, ERow::Head { .. }))
        .filter_map(|r| match r {
            ERow::Num { r, key: true, .. } => Some(*r),
            _ => None,
        })
        .collect()
}

/// Is there a keyframe of `r` at the playhead?
fn key_here(a: &App, r: PRef) -> bool {
    let Some(c) = clip_for(a, r).map(|k| &a.clips[k]) else { return false };
    let (s, tol) = key_now(a, c, r);
    param(c, r).is_some_and(|p| p.key_near(s, tol).is_some())
}

/// A keyframe at the playhead for each of `list` that has none there; when they all
/// have one, remove them.
fn toggle_keys(a: &mut App, list: &[PRef]) {
    let list: Vec<(PRef, usize)> = list.iter().filter_map(|r| Some((*r, clip_for(a, *r)?))).collect();
    if list.iter().any(|(_, ci)| !playhead_in(a, &a.clips[*ci])) {
        say(a, "msg_playhead_clip");
        return;
    }
    if list.is_empty() {
        return;
    }
    let remove = list.iter().all(|(r, _)| key_here(a, *r));
    checkpoint(a);
    for (r, ci) in list {
        if key_here(a, r) == remove {
            let (s, tol) = key_now(a, &a.clips[ci], r);
            if let Some(p) = param_mut(&mut a.clips[ci], r) {
                p.toggle_key(s, tol);
            }
        }
    }
    changed(a);
}

fn pref_of(a: &App, i: u16) -> Option<PRef> {
    match row_at(a, i)? {
        ERow::Num { r, .. } | ERow::Check { r, .. } | ERow::Choice { r, .. } | ERow::Color { r, .. } => Some(r),
        _ => None,
    }
}

/// Source time under the playhead in clip `c`, and half a frame in source units.
fn src_now(a: &App, c: &Clip) -> (i64, i64) {
    let tol = ((HNS / a.fps().max(1) as i64 / 2) as f64 * c.speed as f64) as i64;
    (c.src_at(a.playhead), tol.max(1))
}

/// The keyframe time for `r` under the playhead (source time; clip time for Time
/// Remapping), and half a frame in those units.
pub(super) fn key_now(a: &App, c: &Clip, r: PRef) -> (i64, i64) {
    if r == PRef::Remap {
        return (a.playhead - c.start, (HNS / a.fps().max(1) as i64 / 2).max(1));
    }
    src_now(a, c)
}

/// Timeline time of keyframe time `k` of `r`.
pub(super) fn key_time_on_timeline(c: &Clip, r: PRef, k: i64) -> i64 {
    if r == PRef::Remap { c.start + k } else { c.time_of_src(k) }
}

/// The audio clip whose volume clip `i` shows: itself on an audio track, else the
/// sound linked to it.
fn audio_of(a: &App, i: usize) -> Option<usize> {
    let c = &a.clips[i];
    if !visual(a, c) {
        return (!c.is_generated()).then_some(i);
    }
    if c.link == 0 {
        return None;
    }
    a.clips.iter().position(|o| o.link == c.link && o.id != c.id && !visual(a, o))
}

/// The clip a parameter row belongs to.
pub(super) fn clip_for(a: &App, r: PRef) -> Option<usize> {
    let i = target_index(a)?;
    if r == PRef::Vol { audio_of(a, i) } else { Some(i) }
}

pub(super) fn param<'a>(c: &'a Clip, r: PRef) -> Option<&'a Param> {
    match r {
        PRef::Gen(k) => {
            let g = c.drawn.as_ref()?;
            match k {
                2 => Some(&g.w),
                3 => Some(&g.h),
                4 => Some(&g.soft),
                5 => Some(&g.round),
                7 => Some(&g.blur),
                _ => None,
            }
        }
        PRef::Text(k) => {
            let st = &c.style;
            Some(match k {
                1 => &st.size,
                7 => &st.tracking,
                8 => &st.leading,
                10 => &st.outline_w,
                14 => &st.shadow_opacity,
                15 => &st.shadow_dist,
                16 => &st.shadow_angle,
                17 => &st.shadow_blur,
                20 => &st.bg_opacity,
                21 => &st.bg_pad,
                22 => &st.bg_round,
                _ => return None,
            })
        }
        PRef::Remap => Some(&c.remap),
        PRef::Look(0) => Some(&c.bright),
        PRef::Look(1) => Some(&c.contrast),
        PRef::Look(_) => Some(&c.sat),
        PRef::Vol => Some(&c.volume),
        PRef::Motion(k) => Some(c.motion.params()[k.min(6)]),
        PRef::Fx(fi, pi) => c.fx.get(fi)?.params.get(pi),
        _ => None,
    }
}

pub(super) fn param_mut(c: &mut Clip, r: PRef) -> Option<&mut Param> {
    match r {
        PRef::Gen(k) => {
            let g = c.drawn.as_mut()?;
            match k {
                2 => Some(&mut g.w),
                3 => Some(&mut g.h),
                4 => Some(&mut g.soft),
                5 => Some(&mut g.round),
                7 => Some(&mut g.blur),
                _ => None,
            }
        }
        PRef::Text(k) => {
            let st = &mut c.style;
            Some(match k {
                1 => &mut st.size,
                7 => &mut st.tracking,
                8 => &mut st.leading,
                10 => &mut st.outline_w,
                14 => &mut st.shadow_opacity,
                15 => &mut st.shadow_dist,
                16 => &mut st.shadow_angle,
                17 => &mut st.shadow_blur,
                20 => &mut st.bg_opacity,
                21 => &mut st.bg_pad,
                22 => &mut st.bg_round,
                _ => return None,
            })
        }
        PRef::Remap => Some(&mut c.remap),
        PRef::Look(0) => Some(&mut c.bright),
        PRef::Look(1) => Some(&mut c.contrast),
        PRef::Look(_) => Some(&mut c.sat),
        PRef::Vol => Some(&mut c.volume),
        PRef::Motion(k) => Some(c.motion.param_mut(k)),
        PRef::Fx(fi, pi) => c.fx.get_mut(fi)?.params.get_mut(pi),
        _ => None,
    }
}

fn def_param(c: &Clip, r: PRef) -> Option<effects::ParamDef> {
    match r {
        PRef::Fx(fi, pi) => effects::get(&c.fx.get(fi)?.name)?.params.get(pi).cloned(),
        PRef::Trans(pi) => effects::get(&c.tin.as_ref()?.name)?.params.get(pi).cloned(),
        _ => None,
    }
}

pub(super) fn range(c: &Clip, r: PRef) -> (f32, f32) {
    match r {
        PRef::Motion(0) | PRef::Motion(1) => (-1.0, 1.0),
        PRef::Motion(2) | PRef::Motion(5) | PRef::Motion(6) => (0.0, 400.0),
        PRef::Motion(3) => (-360.0, 360.0),
        PRef::Motion(_) => (0.0, 100.0),
        PRef::TransDur => (0.1, 5.0),
        PRef::Remap => (0.0, 400.0),
        PRef::Gen(0) => (0.0, 2.0),
        PRef::Text(1) => (4.0, 400.0),
        PRef::Text(7) => (-20.0, 100.0),
        PRef::Text(8) => (50.0, 300.0),
        PRef::Text(10) => (0.0, 40.0),
        PRef::Text(16) => (0.0, 360.0),
        PRef::Text(17) => (0.0, 60.0),
        PRef::Text(21) | PRef::Text(22) => (0.0, 120.0),
        PRef::Text(_) => (0.0, 100.0),
        PRef::Gen(6) => (0.0, 1.0),
        PRef::Gen(2) | PRef::Gen(3) => (0.0, 200.0),
        PRef::Gen(_) => (0.0, 100.0),
        PRef::Look(0) => (-1.0, 1.0),
        PRef::Look(_) | PRef::Vol => (0.0, 2.0),
        _ => def_param(c, r).map_or((0.0, 1.0), |d| d.range()),
    }
}

/// The value shown for `r` (at the playhead).
fn value(a: &App, c: &Clip, r: PRef) -> f32 {
    match r {
        PRef::TransDur => c.tin.as_ref().map_or(1.0, |t| t.dur as f32 / HNS as f32),
        PRef::Gen(0) => c.drawn.as_ref().map_or(0.0, |g| g.shape as f32),
        PRef::Text(0) => font_names().iter().position(|f| f.eq_ignore_ascii_case(&c.style.font)).unwrap_or(0) as f32,
        PRef::Text(2) => c.style.bold as u8 as f32,
        PRef::Text(3) => c.style.italic as u8 as f32,
        PRef::Text(4) => c.style.underline as u8 as f32,
        PRef::Text(5) => c.style.align as f32,
        PRef::Text(9) => c.style.outline as u8 as f32,
        PRef::Text(12) => c.style.shadow as u8 as f32,
        PRef::Text(18) => c.style.bg as u8 as f32,
        PRef::Text(23) => c.text_pos as f32,
        PRef::Gen(6) => c.drawn.as_ref().map_or(0.0, |g| g.mode as f32),
        PRef::Trans(pi) => c.tin.as_ref().and_then(|t| t.params.get(pi).copied()).unwrap_or(0.0),
        _ => param(c, r).map_or(0.0, |p| p.at(key_now(a, c, r).0)),
    }
}

pub(super) fn text_of_value(a: &App, c: &Clip, r: PRef, v: f32) -> String {
    let (w, h) = a.export_size();
    match r {
        PRef::Motion(0) => format!("{:.0}", w as f32 / 2.0 + v * w as f32),
        PRef::Motion(1) => format!("{:.0}", h as f32 / 2.0 + v * h as f32),
        PRef::Motion(2) | PRef::Motion(4) | PRef::Motion(5) | PRef::Motion(6) | PRef::Remap => format!("{v:.0}%"),
        PRef::Gen(7) => format!("{v:.0}"),
        PRef::Text(8) | PRef::Text(14) | PRef::Text(20) => format!("{v:.0}%"),
        PRef::Text(16) => format!("{v:.0}\u{00B0}"),
        PRef::Text(_) => format!("{v:.0} px"),
        PRef::Gen(_) => format!("{v:.0}%"),
        PRef::Look(0) => format!("{:+.0}", v * 100.0),
        PRef::Look(_) => format!("{:.0}%", v * 100.0),
        PRef::Vol => {
            if v <= 0.0001 { "-inf dB".into() } else { format!("{:+.1} dB", 20.0 * v.log10()) }
        }
        PRef::Motion(_) => format!("{v:.0}\u{00B0}"),
        PRef::TransDur => format!("{v:.2} s"),
        _ => {
            let (lo, hi) = range(c, r);
            if hi - lo >= 20.0 { format!("{v:.0}") } else { format!("{v:.2}") }
        }
    }
}

pub(super) fn target_index(a: &App) -> Option<usize> {
    match target(a) {
        Target::Clip(i) | Target::Trans(i) => Some(i),
        Target::None => None,
    }
}

pub(super) fn slider_value(a: &App, w: W) -> Option<(f32, String)> {
    let W::PNum(i) = w else { return None };
    let Some(r) = pref_of(a, i) else { return Some((0.0, String::new())) };
    let Some(ci) = clip_for(a, r) else { return Some((0.0, String::new())) };
    let c = &a.clips[ci];
    let v = value(a, c, r);
    let (lo, hi) = range(c, r);
    Some(((v - lo) / (hi - lo), text_of_value(a, c, r, v)))
}

/// Set a number from typed text (in the units it's shown in: pixels, %, dB, degrees,
/// seconds...). False when the text isn't a number.
pub(super) fn set_from_text(a: &mut App, w: W, text: &str) -> bool {
    let W::PNum(i) = w else { return false };
    let Some(r) = pref_of(a, i) else { return false };
    let Some(ci) = clip_for(a, r) else { return false };
    let t = text.trim().to_lowercase();
    // The first number in the text ("1920", "-12.5 dB", "45°").
    let num: String = {
        let mut out = String::new();
        let mut started = false;
        for ch in t.chars() {
            if ch.is_ascii_digit() || ch == '.' || ch == ',' || (!started && (ch == '-' || ch == '+')) {
                out.push(if ch == ',' { '.' } else { ch });
                started = true;
            } else if started {
                break;
            }
        }
        out
    };
    let (fw, fh) = a.export_size();
    let v = if r == PRef::Vol && t.contains("inf") {
        0.0
    } else {
        let Ok(n) = num.parse::<f32>() else { return false };
        match r {
            PRef::Motion(0) => (n - fw as f32 / 2.0) / fw as f32,
            PRef::Motion(1) => (n - fh as f32 / 2.0) / fh as f32,
            PRef::Look(_) => n / 100.0,
            PRef::Vol => 10f32.powf(n / 20.0),
            _ => n,
        }
    };
    let (lo, hi) = range(&a.clips[ci], r);
    if (hi - lo).abs() < 1e-9 {
        return false;
    }
    // Exactly what was typed (no snapping to the neutral value), within the range.
    let v = v.clamp(lo.min(hi), hi.max(lo));
    checkpoint(a);
    if r == PRef::TransDur {
        if let Some(tr) = a.clips[ci].tin.as_mut() {
            tr.dur = (v * HNS as f32) as i64;
        }
    } else {
        set_value(a, ci, r, v);
    }
    changed(a);
    true
}

/// Returns false if `w` isn't one of the panel's sliders.
pub(super) fn set_slider(a: &mut App, w: W, f: f32) -> bool {
    let W::PNum(i) = w else { return false };
    let Some(r) = pref_of(a, i) else { return true };
    let Some(ci) = clip_for(a, r) else { return true };
    let (lo, hi) = range(&a.clips[ci], r);
    let mut v = lo + f.clamp(0.0, 1.0) * (hi - lo);
    // Stick to the neutral value when close to it.
    let neutral = match r {
        PRef::Motion(2) | PRef::Motion(5) | PRef::Motion(6) | PRef::Remap => Some(100.0),
        PRef::Look(0) => Some(0.0),
        PRef::Look(_) | PRef::Vol => Some(1.0),
        PRef::Motion(0) | PRef::Motion(1) | PRef::Motion(3) => Some(0.0),
        _ => None,
    };
    if let Some(n) = neutral {
        if (v - n).abs() < (hi - lo) * 0.012 {
            v = n;
        }
    }
    let (s, tol) = key_now(a, &a.clips[ci], r);
    let keys0 = key_times(&a.clips[ci]).len();
    let c = &mut a.clips[ci];
    match r {
        PRef::TransDur => {
            if let Some(tr) = c.tin.as_mut() {
                tr.dur = ((v * 10.0).round() / 10.0 * HNS as f32) as i64;
            }
        }
        PRef::Trans(pi) => {
            if let Some(p) = c.tin.as_mut().and_then(|t| t.params.get_mut(pi)) {
                *p = v;
            }
        }
        _ => {
            if let Some(p) = param_mut(c, r) {
                p.set_at(s, v, tol);
            }
        }
    }
    a.send_tl();
    // The timeline only changes when a keyframe was added or the clip's length / sound did.
    if matches!(r, PRef::TransDur | PRef::Remap | PRef::Vol) || key_times(&a.clips[ci]).len() != keys0 {
        invalidate(a);
    } else {
        invalidate_live(a);
    }
    true
}

pub(super) fn select_options(a: &App, w: W) -> Option<(Vec<String>, usize)> {
    let c = target_index(a).map(|i| &a.clips[i]);
    match w {
        W::Blend => Some((strs(&BLEND_KEYS), c.map_or(0, |c| c.motion.blend as usize))),
        W::Align => Some((strs(&ALIGN_KEYS), c.and_then(|c| c.tin.as_ref()).map_or(0, |t| t.align as usize))),
        W::PChoice(i) => {
            let Some(ERow::Choice { r, opts, .. }) = row_at(a, i) else { return Some((Vec::new(), 0)) };
            let cur = clip_for(a, r).map_or(0.0, |k| value(a, &a.clips[k], r)).round().max(0.0) as usize;
            Some((opts, cur))
        }
        _ => None,
    }
}

pub(super) fn apply_select(a: &mut App, w: W, k: usize) -> bool {
    let Some(ci) = target_index(a) else { return matches!(w, W::Blend | W::Align | W::PChoice(_)) };
    match w {
        W::Blend => {
            checkpoint(a);
            a.clips[ci].motion.blend = k.min(BLEND_KEYS.len() - 1) as u8;
        }
        W::Align => {
            checkpoint(a);
            if let Some(tr) = a.clips[ci].tin.as_mut() {
                tr.align = k.min(2) as u8;
            }
        }
        W::PChoice(i) => {
            let Some(r) = pref_of(a, i) else { return true };
            checkpoint(a);
            set_value(a, ci, r, k as f32);
        }
        _ => return false,
    }
    changed(a);
    true
}

/// Set a parameter (at the playhead when animated).
fn set_value(a: &mut App, ci: usize, r: PRef, v: f32) {
    let (s, tol) = key_now(a, &a.clips[ci], r);
    let c = &mut a.clips[ci];
    match r {
        PRef::Gen(0) | PRef::Gen(6) => {
            if let Some(g) = c.drawn.as_mut() {
                match r {
                    PRef::Gen(0) => g.shape = (v.round() as u8).min(2),
                    _ => g.mode = (v.round() as u8).min(1),
                }
            }
        }
        PRef::Text(k @ (0 | 2 | 3 | 4 | 5 | 9 | 12 | 18 | 23)) => {
            let on = v > 0.5;
            let st = &mut c.style;
            match k {
                0 => {
                    if let Some(f) = font_names().get(v.round().max(0.0) as usize) {
                        st.font = f.clone();
                    }
                }
                2 => st.bold = on,
                3 => st.italic = on,
                4 => st.underline = on,
                5 => st.align = (v.round() as u8).min(2),
                9 => st.outline = on,
                12 => st.shadow = on,
                18 => st.bg = on,
                _ => c.text_pos = (v.round() as u8).min(2),
            }
        }
        PRef::Trans(pi) => {
            if let Some(p) = c.tin.as_mut().and_then(|t| t.params.get_mut(pi)) {
                *p = v;
            }
        }
        PRef::TransDur => {}
        _ => {
            if let Some(p) = param_mut(c, r) {
                p.set_at(s, v, tol);
            }
        }
    }
}

pub(super) fn check_value(a: &App, w: W) -> Option<bool> {
    if let W::PToggle(_, k) = w {
        return Some(target_clip(a).is_some_and(|c| value(a, c, PRef::Text(2 + k as usize)) > 0.5));
    }
    let W::PCheck(i) = w else { return None };
    let Some(r) = pref_of(a, i) else { return Some(false) };
    let Some(ci) = clip_for(a, r) else { return Some(false) };
    Some(value(a, &a.clips[ci], r) > 0.5)
}

pub(super) fn toggle_check(a: &mut App, w: W) -> bool {
    if let W::PToggle(_, k) = w {
        let Some(ci) = target_index(a) else { return true };
        let r = PRef::Text(2 + k as usize);
        let v = if value(a, &a.clips[ci], r) > 0.5 { 0.0 } else { 1.0 };
        checkpoint(a);
        set_value(a, ci, r, v);
        changed(a);
        return true;
    }
    let W::PCheck(i) = w else { return false };
    let Some(r) = pref_of(a, i) else { return true };
    let Some(ci) = clip_for(a, r) else { return true };
    let v = if value(a, &a.clips[ci], r) > 0.5 { 0.0 } else { 1.0 };
    checkpoint(a);
    set_value(a, ci, r, v);
    changed(a);
    true
}

/// The colour a swatch row shows (0xRRGGBB).
pub(super) fn color_value(a: &App, i: u16) -> Option<u32> {
    let r = pref_of(a, i).filter(|r| is_color(*r) || matches!(r, PRef::Fx(..) | PRef::Trans(_)))?;
    let c = &a.clips[clip_for(a, r)?];
    let st = &c.style;
    Some(match r {
        PRef::Fx(fi, pi) => c.fx.get(fi)?.params.get(pi)?.v as u32,
        PRef::Trans(pi) => *c.tin.as_ref()?.params.get(pi)? as u32,
        PRef::Gen(_) => c.drawn.as_ref()?.color,
        PRef::Text(11) => st.outline_color,
        PRef::Text(13) => st.shadow_color,
        PRef::Text(19) => st.bg_color,
        _ => st.color,
    })
}

pub(super) fn set_color(a: &mut App, i: u16, col: u32) {
    let Some(r) = pref_of(a, i).filter(|r| is_color(*r) || matches!(r, PRef::Fx(..) | PRef::Trans(_))) else { return };
    let Some(ci) = clip_for(a, r) else { return };
    checkpoint(a);
    let c = &mut a.clips[ci];
    if let PRef::Fx(fi, pi) = r {
        if let Some(p) = c.fx.get_mut(fi).and_then(|f| f.params.get_mut(pi)) {
            *p = crate::effects::Param::new((col & 0xFFFFFF) as f32);
        }
        changed(a);
        return;
    }
    if let PRef::Trans(pi) = r {
        if let Some(p) = c.tin.as_mut().and_then(|t| t.params.get_mut(pi)) {
            *p = (col & 0xFFFFFF) as f32;
        }
        changed(a);
        return;
    }
    let st = &mut c.style;
    match r {
        PRef::Gen(_) => {
            if let Some(g) = c.drawn.as_mut() {
                g.color = col;
            }
        }
        PRef::Text(11) => st.outline_color = col,
        PRef::Text(13) => st.shadow_color = col,
        PRef::Text(19) => st.bg_color = col,
        _ => st.color = col,
    }
    changed(a);
}

/// Is the playhead over the clip (keyframes can only be set there)?
fn playhead_in(a: &App, c: &Clip) -> bool {
    a.playhead >= c.start && a.playhead < c.end()
}

/// Clicks on the small buttons. Returns false if `w` isn't one of them.
pub(super) fn click(a: &mut App, w: W) -> bool {
    let Some(ci) = target_index(a) else { return matches!(w, W::FxFolder) && { open_folder(); true } };
    match w {
        W::PWatch(i) | W::PKey(i) => {
            let Some(r) = pref_of(a, i) else { return true };
            let Some(ci) = clip_for(a, r) else { return true };
            if !playhead_in(a, &a.clips[ci]) {
                say(a, "msg_playhead_clip");
                return true;
            }
            let (s, tol) = key_now(a, &a.clips[ci], r);
            checkpoint(a);
            if let Some(p) = param_mut(&mut a.clips[ci], r) {
                if matches!(w, W::PWatch(_)) {
                    p.toggle_anim(s);
                } else {
                    p.toggle_key(s, tol);
                }
            }
            changed(a);
        }
        W::PPrev(i) | W::PNext(i) => {
            let Some(r) = pref_of(a, i) else { return true };
            let Some(ci) = clip_for(a, r) else { return true };
            let c = &a.clips[ci];
            let (s, tol) = key_now(a, c, r);
            let k = param(c, r).and_then(|p| if matches!(w, W::PPrev(_)) { p.prev_key(s, tol) } else { p.next_key(s, tol) });
            if let Some(k) = k {
                let tm = key_time_on_timeline(c, r, k).clamp(c.start, c.end() - 1);
                stop(a);
                seek(a, tm);
            }
        }
        W::SecKey(i) => {
            let all = rows(a);
            let list = if super::keys().1 {
                // Shift: the whole clip (not its speed: that would start a time remap).
                (0..all.len()).filter(|k| matches!(all[*k], ERow::Head { .. })).flat_map(|k| section(&all, k)).filter(|r| *r != PRef::Remap).collect()
            } else {
                section(&all, i as usize)
            };
            toggle_keys(a, &list);
        }
        W::SecPrev(i) | W::SecNext(i) => {
            // The nearest keyframe of any of them.
            let back = matches!(w, W::SecPrev(_));
            let times = section(&rows(a), i as usize).into_iter().filter_map(|r| {
                let c = &a.clips[clip_for(a, r)?];
                let (s, tol) = key_now(a, c, r);
                let k = param(c, r).and_then(|p| if back { p.prev_key(s, tol) } else { p.next_key(s, tol) })?;
                Some(key_time_on_timeline(c, r, k).clamp(c.start, c.end() - 1))
            });
            let to = if back { times.max() } else { times.min() };
            if let Some(tm) = to {
                stop(a);
                seek(a, tm);
            }
        }
        W::FxOn(fi) | W::FxUp(fi) | W::FxDown(fi) | W::FxDel(fi) => {
            let fi = fi as usize;
            let n = a.clips[ci].fx.len();
            if fi >= n {
                return true;
            }
            checkpoint(a);
            let fx = &mut a.clips[ci].fx;
            match w {
                W::FxOn(_) => fx[fi].on = !fx[fi].on,
                W::FxUp(_) if fi > 0 => fx.swap(fi, fi - 1),
                W::FxDown(_) if fi + 1 < n => fx.swap(fi, fi + 1),
                W::FxDel(_) => {
                    fx.remove(fi);
                }
                _ => {}
            }
            changed(a);
        }
        W::TransDel => {
            checkpoint(a);
            a.clips[ci].tin = None;
            a.sel_trans = None;
            changed(a);
        }
        W::FxFolder => open_folder(),
        W::PToggle(..) => {
            toggle_check(a, w);
        }
        _ => return false,
    }
    true
}

/// Right-click on a keyframe diamond: its interpolation.
pub(super) fn key_context(a: &mut App, w: W) -> Option<Vec<(&'static str, &'static str, Command)>> {
    let W::PKey(i) = w else { return None };
    pref_of(a, i)?;
    a.ctx_key = Some(i);
    Some(vec![("mi_key_linear", "", Command::KeyLinear), ("mi_key_hold", "", Command::KeyHold), ("mi_key_ease", "", Command::KeyEase), ("mi_key_bezier", "", Command::KeyBezier)])
}

/// Set the interpolation of the keyframe at the playhead (or the one before it).
pub(super) fn set_ease(a: &mut App, ease: effects::Ease) {
    let Some(i) = a.ctx_key.take() else { return };
    let Some(r) = pref_of(a, i) else { return };
    let Some(ci) = clip_for(a, r) else { return };
    let (s, tol) = key_now(a, &a.clips[ci], r);
    checkpoint(a);
    if let Some(p) = param_mut(&mut a.clips[ci], r) {
        let k = p.key_near(s, tol).or_else(|| p.keys.iter().rposition(|k| k.t < s));
        if let Some(k) = k {
            p.set_ease(k, ease);
        }
    }
    changed(a);
}

pub(super) fn hint(w: W) -> Option<&'static str> {
    Some(match w {
        W::PNum(_) => "h_scrub",
        W::PWatch(_) => "h_watch",
        W::PKey(_) => "h_key",
        W::SecKey(_) => "h_sec_key",
        W::PPrev(_) | W::SecPrev(_) => "h_prev_key",
        W::PNext(_) | W::SecNext(_) => "h_next_key",
        W::FxOn(_) => "h_fx_on",
        W::FxUp(_) => "h_fx_up",
        W::FxDown(_) => "h_fx_down",
        W::FxDel(_) => "h_fx_del",
        W::LibRow(_) => "h_lib_row",
        W::FxFolder => "h_fx_folder",
        W::Blend => "h_blend",
        W::PColor(_) => "h_color",
        W::PToggle(_, 0) => "c_bold",
        W::PToggle(_, 1) => "c_italic",
        W::PToggle(_, _) => "c_underline",
        _ => return None,
    })
}

/// Small glyph buttons.
pub(super) fn draw_mini(a: &App, cv: &mut Canvas, w: W, r: R, hover: bool) {
    let th = th();
    if hover {
        cv.fill(&ui::rrect(r.x, r.y, r.w, r.h, 3.0), &solid(rgba(128, 150, 190, 70)));
    }
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let fg = if th.dark { rgb(210, 214, 224) } else { rgb(50, 54, 62) };
    let accent = rgb(90, 160, 240);
    let c = target_index(a).map(|i| &a.clips[i]);
    let row_clip = |i: u16| pref_of(a, i).and_then(|r| clip_for(a, r)).map(|k| &a.clips[k]);
    let p = |i: u16| row_clip(i).zip(pref_of(a, i)).and_then(|(c, r)| param(c, r));
    match w {
        W::FxFolder => {
            let (iw, ih) = (a.ic.folder.width() as f32 / a.scale, a.ic.folder.height() as f32 / a.scale);
            cv.icon(&a.ic.folder, r.x + (r.w - iw) / 2.0, r.y + (r.h - ih) / 2.0);
        }
        W::PToggle(_, k) => {
            let on = check_value(a, w).unwrap_or(false);
            let bx = ui::rrect(r.x, r.y, r.w, r.h, 3.0);
            if on {
                cv.fill(&bx, &solid(accent));
            }
            cv.stroke(&bx, &solid(if on { accent } else { rgba(128, 128, 140, 160) }), 1.0);
            let col = if on { 0xFFFFFF } else if th.dark { 0xD2D6E0 } else { 0x32363E };
            cv.text(r, ["B", "I", "U"][k.min(2) as usize], col, Font::Bold, Align::Center, false);
            if k == 2 {
                cv.rect(R::new(cx - 4.0, cy + 6.0, 8.0, 1.2), &solid(if on { rgb(255, 255, 255) } else { fg }));
            }
        }
        W::PColor(i) => {
            let col = color_value(a, i).unwrap_or(0);
            let sw = ui::rrect(r.x, r.y, r.w, r.h, 3.0);
            cv.fill(&sw, &solid(rgb((col >> 16) as u8, (col >> 8) as u8, col as u8)));
            cv.stroke(&sw, &solid(if hover { accent } else { rgba(128, 128, 140, 200) }), 1.0);
        }
        W::PWatch(i) => {
            let on = p(i).is_some_and(|p| p.animated());
            let col = if on { accent } else { fg };
            cv.stroke(&PathBuilder::from_circle(cx, cy + 1.0, 5.5), &solid(col), 1.4);
            let mut pb = PathBuilder::new();
            pb.move_to(cx, cy + 1.0);
            pb.line_to(cx + 2.5, cy - 1.5);
            pb.move_to(cx - 1.5, cy - 6.5);
            pb.line_to(cx + 1.5, cy - 6.5);
            cv.stroke(&pb.finish(), &solid(col), 1.4);
            if on {
                cv.fill(&PathBuilder::from_circle(cx, cy + 1.0, 2.0), &solid(col));
            }
        }
        W::PKey(_) | W::SecKey(_) => {
            let (at, anim) = if let W::SecKey(i) = w {
                let list = section(&rows(a), i as usize);
                let has = |r: &PRef| clip_for(a, *r).and_then(|k| param(&a.clips[k], *r)).is_some_and(|p| p.animated());
                (!list.is_empty() && list.iter().all(|r| key_here(a, *r)), list.iter().any(has))
            } else {
                let W::PKey(i) = w else { return };
                (pref_of(a, i).is_some_and(|r| key_here(a, r)), p(i).is_some_and(|p| p.animated()))
            };
            let mut pb = PathBuilder::new();
            pb.move_to(cx, cy - 5.0);
            pb.line_to(cx + 5.0, cy);
            pb.line_to(cx, cy + 5.0);
            pb.line_to(cx - 5.0, cy);
            pb.close();
            let path = pb.finish();
            if at {
                cv.fill(&path, &solid(accent));
            } else {
                cv.stroke(&path, &solid(if anim { fg } else { rgba(150, 150, 160, 140) }), 1.2);
            }
        }
        W::PPrev(_) | W::PNext(_) | W::SecPrev(_) | W::SecNext(_) | W::FxUp(_) | W::FxDown(_) => {
            let mut pb = PathBuilder::new();
            match w {
                W::PPrev(_) | W::SecPrev(_) => {
                    pb.move_to(cx + 2.5, cy - 4.0);
                    pb.line_to(cx - 2.5, cy);
                    pb.line_to(cx + 2.5, cy + 4.0);
                }
                W::PNext(_) | W::SecNext(_) => {
                    pb.move_to(cx - 2.5, cy - 4.0);
                    pb.line_to(cx + 2.5, cy);
                    pb.line_to(cx - 2.5, cy + 4.0);
                }
                W::FxUp(_) => {
                    pb.move_to(cx - 4.0, cy + 2.5);
                    pb.line_to(cx, cy - 2.5);
                    pb.line_to(cx + 4.0, cy + 2.5);
                }
                _ => {
                    pb.move_to(cx - 4.0, cy - 2.5);
                    pb.line_to(cx, cy + 2.5);
                    pb.line_to(cx + 4.0, cy - 2.5);
                }
            }
            pb.close();
            cv.fill(&pb.finish(), &solid(fg));
        }
        W::FxDel(_) => {
            let mut pb = PathBuilder::new();
            pb.move_to(cx - 3.5, cy - 3.5);
            pb.line_to(cx + 3.5, cy + 3.5);
            pb.move_to(cx + 3.5, cy - 3.5);
            pb.line_to(cx - 3.5, cy + 3.5);
            cv.stroke(&pb.finish(), &solid(fg), 1.5);
        }
        W::FxOn(fi) => {
            let on = c.and_then(|c| c.fx.get(fi as usize)).is_some_and(|f| f.on);
            let box_ = ui::rrect(r.x + 2.0, r.y + 2.0, r.w - 4.0, r.h - 4.0, 3.0);
            if on {
                cv.fill(&box_, &solid(accent));
            } else {
                cv.stroke(&box_, &solid(fg), 1.2);
            }
            cv.text(r, "fx", if on { 0xFFFFFF } else { th.dim }, Font::Small, Align::Center, false);
        }
        _ => {}
    }
}

fn open_folder() {
    let Some(dir) = effects::folder() else { return };
    let _ = std::fs::create_dir_all(&dir);
    open_page(&dir.to_string_lossy());
}

// ------------------------------------------------------------------ library

pub(super) enum LibRow {
    /// A folder: its title, whether it's a main group (else a category inside one), its
    /// key (for remembering it open / closed), whether it's open and how many it holds.
    Head { text: String, top: bool, key: String, open: bool, n: usize },
    Item(Arc<FxDef>),
    Preset(String),
}

/// Is the folder `key` open? Main groups start open, categories closed; clicking one
/// flips that (remembered in the settings).
fn folder_open(a: &App, key: &str, top: bool) -> bool {
    a.s.lib_fold.iter().any(|k| k == key) != top
}

/// Open / close the folder `key`.
pub(super) fn toggle_folder(a: &mut App, key: &str) {
    match a.s.lib_fold.iter().position(|k| k == key) {
        Some(i) => {
            a.s.lib_fold.remove(i);
        }
        None => a.s.lib_fold.push(key.to_string()),
    }
    a.s.save();
    let max = lib_rows(a).len().saturating_sub(lib_visible(a));
    a.lib_scroll = a.lib_scroll.min(max);
}

pub(super) fn is_fav(a: &App, name: &str) -> bool {
    a.s.fav.iter().any(|f| f == name)
}

/// Add `name` to the favourites, or take it out.
pub(super) fn toggle_fav(a: &mut App, name: &str) {
    match a.s.fav.iter().position(|f| f == name) {
        Some(i) => {
            a.s.fav.remove(i);
        }
        None => a.s.fav.push(name.to_string()),
    }
    a.s.save();
    let max = lib_rows(a).len().saturating_sub(lib_visible(a));
    a.lib_scroll = a.lib_scroll.min(max);
}

pub(super) fn lib_rows(a: &App) -> Vec<LibRow> {
    let mut v = Vec::new();
    // The search: every word must be in the name or the category.
    let q = a.fx_query.to_lowercase();
    let words: Vec<&str> = q.split_whitespace().collect();
    let hit = |name: &str, cat: &str| {
        let hay = format!("{} {}", name.to_lowercase(), cat.to_lowercase());
        words.iter().all(|w| hay.contains(w))
    };
    // While searching every folder shows what it found.
    let searching = !words.is_empty();
    let open = |key: &str, top: bool| searching || folder_open(a, key, top);
    let favs: Vec<Arc<FxDef>> = a.s.fav.iter().filter_map(|n| effects::get(n)).filter(|d| hit(&d.name, &d.category)).collect();
    if !favs.is_empty() {
        let o = open("fav", true);
        v.push(LibRow::Head { text: t("lib_favorites").to_string(), top: true, key: "fav".into(), open: o, n: favs.len() });
        if o {
            v.extend(favs.into_iter().map(LibRow::Item));
        }
    }
    let presets: Vec<_> = a.presets.iter().filter(|p| hit(&p.name, "preset")).collect();
    if !presets.is_empty() {
        let o = open("presets", true);
        v.push(LibRow::Head { text: t("lib_presets").to_string(), top: true, key: "presets".into(), open: o, n: presets.len() });
        if o {
            for p in presets {
                v.push(LibRow::Preset(p.name.clone()));
            }
        }
    }
    for (kind, key) in [(FxKind::Effect, "lib_effects"), (FxKind::Transition, "lib_transitions"), (FxKind::AudioEffect, "lib_audio_fx"), (FxKind::AudioTransition, "lib_audio_trans")] {
        let defs: Vec<_> = effects::library(kind).into_iter().filter(|d| hit(&d.name, &d.category)).collect();
        if defs.is_empty() {
            continue;
        }
        let o = open(key, true);
        v.push(LibRow::Head { text: t(key).to_string(), top: true, key: key.to_string(), open: o, n: defs.len() });
        if !o {
            continue;
        }
        let mut cats: Vec<String> = Vec::new();
        for d in &defs {
            if !cats.contains(&d.category) {
                cats.push(d.category.clone());
            }
        }
        for cat in cats {
            let ck = format!("{key}/{cat}");
            let co = open(&ck, false);
            let inside: Vec<_> = defs.iter().filter(|d| d.category == cat).collect();
            v.push(LibRow::Head { text: cat.clone(), top: false, key: ck, open: co, n: inside.len() });
            if co {
                v.extend(inside.into_iter().map(|d| LibRow::Item(d.clone())));
            }
        }
    }
    v
}

pub(super) fn lib_top(a: &App) -> f32 {
    effects_rect(a).y + 64.0
}

pub(super) fn lib_visible(a: &App) -> usize {
    let l = effects_rect(a);
    (((l.y + l.h - 6.0 - ONLINE_H) - lib_top(a)) / LIB_ROW_H).floor().max(1.0) as usize
}

pub(super) fn lib_items(a: &App, v: &mut Vec<Item>) {
    let l = effects_rect(a);
    // Search box, and the effects folder as a small button beside it.
    v.push(it(W::FxSearch, R::new(l.x + 8.0, l.y + 32.0, (l.w - 16.0 - 32.0).max(40.0), 26.0), Kind::Field, ""));
    v.push(it(W::FxOnline, R::new(l.x + 8.0, l.y + l.h - ONLINE_H, l.w - 16.0, ONLINE_H - 6.0), Kind::Button, t("b_fx_online")));
    v.push(it(W::FxFolder, R::new(l.x + l.w - 8.0 - 28.0, l.y + 32.0, 28.0, 26.0), Kind::Mini, ""));
    let rows = lib_rows(a);
    for k in 0..lib_visible(a) {
        let i = a.lib_scroll + k;
        if i >= rows.len() {
            break;
        }
        v.push(it(W::LibRow(i as u16), R::new(l.x + 4.0, lib_top(a) + k as f32 * LIB_ROW_H, l.w - 14.0, LIB_ROW_H - 1.0), Kind::LibItem, ""));
    }
}

pub(super) fn lib_draw(a: &App, cv: &mut Canvas) {
    let th = th();
    let l = effects_rect(a);
    let rows = lib_rows(a);
    if rows.is_empty() {
        cv.text_wrap(R::new(l.x + 12.0, lib_top(a) + 4.0, l.w - 24.0, 60.0), t("fx_search_none"), th.dim, Font::Normal);
    }
    if rows.len() > lib_visible(a) {
        let n = lib_visible(a);
        let total = n as f32 * LIB_ROW_H;
        let hh = total * n as f32 / rows.len() as f32;
        let y = lib_top(a) + (total - hh) * (a.lib_scroll as f32 / (rows.len() - n) as f32);
        cv.fill(&ui::rrect(l.x + l.w - 8.0, y, 3.0, hh, 1.5), &solid(rgba(128, 160, 200, 160)));
    }
}

pub(super) fn lib_row(a: &App, i: u16) -> Option<LibRow> {
    lib_rows(a).into_iter().nth(i as usize)
}

pub(super) fn lib_def(a: &App, i: u16) -> Option<Arc<FxDef>> {
    match lib_row(a, i)? {
        LibRow::Item(d) => Some(d),
        _ => None,
    }
}

pub(super) fn draw_lib_item(a: &App, cv: &mut Canvas, w: W, r: R, hover: bool) {
    let th = th();
    let W::LibRow(i) = w else { return };
    if let Some(LibRow::Head { text, top, open, n, .. }) = lib_row(a, i) {
        if hover {
            cv.selection(r, false);
        }
        // An arrow (down when open), a folder for categories, the title and the count.
        let x0 = if top { r.x + 4.0 } else { r.x + 14.0 };
        let (cx, cy) = (x0 + 5.0, r.y + r.h / 2.0);
        let mut pb = PathBuilder::new();
        if open {
            pb.move_to(cx - 4.0, cy - 2.0);
            pb.line_to(cx + 4.0, cy - 2.0);
            pb.line_to(cx, cy + 3.0);
        } else {
            pb.move_to(cx - 2.0, cy - 4.0);
            pb.line_to(cx + 3.0, cy);
            pb.line_to(cx - 2.0, cy + 4.0);
        }
        pb.close();
        cv.fill(&pb.finish(), &solid(rgba(170, 180, 195, 230)));
        let mut tx = x0 + 14.0;
        if !top {
            // Folder: a tab and a body.
            let (fx, fy) = (tx, cy - 5.5);
            let col = if open { rgba(235, 190, 90, 235) } else { rgba(205, 165, 80, 220) };
            cv.fill(&ui::rrect(fx, fy, 6.0, 3.0, 1.0), &solid(col));
            cv.fill(&ui::rrect(fx, fy + 2.0, 15.0, 10.0, 1.5), &solid(col));
            tx += 21.0;
        }
        if key_is_fav(&text) && top {
            star(cv, tx + 6.0, cy, 6.0, rgba(250, 200, 60, 240));
            tx += 16.0;
        }
        let (font, col) = if top { (Font::Bold, th.head) } else { (Font::Normal, th.text) };
        cv.text(R::new(tx, r.y, r.w - (tx - r.x) - 34.0, r.h), text, col, font, Align::Left, false);
        cv.text(R::new(r.x + r.w - 40.0, r.y, 34.0, r.h), n.to_string(), th.dim, Font::Small, Align::Right, false);
        return;
    }
    if let Some(LibRow::Preset(name)) = lib_row(a, i) {
        let sel = a.lib_sel.as_deref() == Some(format!("preset:{name}").as_str());
        if sel {
            cv.selection(r, true);
        } else if hover {
            cv.selection(r, false);
        }
        let b = R::new(r.x + 14.0, r.y + 4.0, 22.0, r.h - 8.0);
        cv.fill(&ui::rrect(b.x, b.y, b.w, b.h, 3.0), &solid(rgba(240, 180, 60, 200)));
        cv.text(b, "P", 0x101010, Font::Small, Align::Center, false);
        let col = if sel { super::draw::on_sel_color() } else { th.text };
        cv.text(R::new(r.x + 42.0, r.y, r.w - 46.0, r.h), name, col, Font::Normal, Align::Left, false);
        return;
    }
    let Some(d) = lib_def(a, i) else { return };
    let sel = a.lib_sel.as_deref() == Some(d.name.as_str());
    if sel {
        cv.selection(r, true);
    } else if hover {
        cv.selection(r, false);
    }
    let col = if sel { super::draw::on_sel_color() } else { th.text };
    // Badge: "fx" for effects, a split square for transitions.
    let b = R::new(r.x + 14.0, r.y + 4.0, 22.0, r.h - 8.0);
    match d.kind {
        FxKind::Effect => {
            cv.stroke(&ui::rrect(b.x, b.y, b.w, b.h, 3.0), &solid(rgba(150, 120, 230, 220)), 1.2);
            cv.text(b, "fx", 0xB4A0FF, Font::Small, Align::Center, false);
        }
        FxKind::AudioEffect => {
            cv.stroke(&ui::rrect(b.x, b.y, b.w, b.h, 3.0), &solid(rgba(90, 200, 120, 220)), 1.2);
            cv.text(b, "fx", 0x6BE08A, Font::Small, Align::Center, false);
        }
        FxKind::Transition | FxKind::AudioTransition => {
            let col = if d.kind == FxKind::AudioTransition { (90, 200, 120) } else { (120, 170, 240) };
            let mut pb = PathBuilder::new();
            pb.move_to(b.x, b.y + b.h);
            pb.line_to(b.x + b.w, b.y);
            pb.line_to(b.x + b.w, b.y + b.h);
            pb.close();
            cv.stroke(&ui::rrect(b.x, b.y, b.w, b.h, 3.0), &solid(rgba(col.0, col.1, col.2, 220)), 1.2);
            cv.fill(&pb.finish(), &solid(rgba(col.0, col.1, col.2, 160)));
        }
    }
    let tag = if d.path.is_some() { format!("  ({})", t("lib_custom")) } else { String::new() };
    let bad = effects::error_of(&d.name).is_some();
    let fav = is_fav(a, &d.name);
    cv.text(R::new(r.x + 42.0, r.y, r.w - 46.0 - if fav { 18.0 } else { 0.0 }, r.h), format!("{}{tag}", d.name), if bad { th.rec } else { col }, Font::Normal, Align::Left, false);
    if fav {
        star(cv, r.x + r.w - 12.0, r.y + r.h / 2.0, 5.5, rgba(250, 200, 60, 230));
    }
}

/// Is this folder title the favourites'?
fn key_is_fav(text: &str) -> bool {
    text == t("lib_favorites")
}

/// A five-pointed star centred at (cx, cy).
fn star(cv: &mut Canvas, cx: f32, cy: f32, r: f32, paint: tiny_skia::Color) {
    let mut pb = PathBuilder::new();
    for k in 0..10 {
        let ang = -std::f32::consts::FRAC_PI_2 + k as f32 * std::f32::consts::PI / 5.0;
        let rr = if k % 2 == 0 { r } else { r * 0.45 };
        let (x, y) = (cx + rr * ang.cos(), cy + rr * ang.sin());
        if k == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
    }
    pb.close();
    cv.fill(&pb.finish(), &solid(paint));
}

// ------------------------------------------------------------------ applying

/// Put effect `name` on the clips among `ids` it fits (video effects on video tracks,
/// audio effects on audio tracks).
pub(super) fn apply_effect(a: &mut App, name: &str, ids: &[u32]) {
    let Some(def) = effects::get(name).filter(|d| matches!(d.kind, FxKind::Effect | FxKind::AudioEffect)) else { return };
    let audio = def.kind.is_audio();
    let targets: Vec<usize> = ids.iter().filter_map(|id| find(&a.clips, *id)).filter(|i| visual(a, &a.clips[*i]) != audio).collect();
    if targets.is_empty() {
        say(a, if audio { "msg_audio_need_clip" } else { "msg_fx_need_clip" });
        return;
    }
    checkpoint(a);
    for i in targets {
        a.clips[i].fx.push(effects::FxInst::new(&def));
    }
    a.msg = Some(t("msg_fx_applied").replace("{name}", name));
    if !audio && !a.engine().shared.gpu.load(Ordering::Relaxed) {
        a.msg = Some(t("msg_fx_need_gpu").into());
    }
    changed(a);
}

/// Put transition `name` at the start of clip `id` (between it and the clip before it).
pub(super) fn apply_transition(a: &mut App, name: &str, id: u32) {
    let Some(def) = effects::get(name).filter(|d| d.kind.is_transition()) else { return };
    let Some(i) = find(&a.clips, id) else { return };
    if visual(a, &a.clips[i]) == def.kind.is_audio() {
        say(a, "msg_no_cut");
        return;
    }
    checkpoint(a);
    let has_prev = prev_adjacent(&a.clips, &a.clips[i]).is_some();
    let len = ((a.s.trans_secs as f64 * HNS as f64) as i64).max(MIN_DUR);
    let c = &mut a.clips[i];
    let mut tr = effects::Trans::new(&def, len.min(c.dur()));
    if !has_prev {
        tr.align = 1;
    }
    c.tin = Some(tr);
    a.sel.clear();
    a.sel_trans = Some(id);
    a.msg = Some(t("msg_trans_applied").replace("{name}", name));
    changed(a);
}

/// The clip that would receive a transition dropped at `x` on track `tr`: the cut
/// nearest the pointer (a clip's start, or the start of the clip after it).
pub(super) fn cut_at(a: &App, x: f32, tr: usize) -> Option<u32> {
    let tm = a.x_to_t(x);
    let on = || a.clips.iter().filter(move |c| c.track == tr);
    // A clip start close to the pointer...
    let near = ((40.0 / a.zoom) * HNS as f32) as i64;
    if let Some(c) = on().filter(|c| (c.start - tm).abs() <= near).min_by_key(|c| (c.start - tm).abs()) {
        return Some(c.id);
    }
    // ...else the clip under it: its start (first half) or the start of the next clip.
    let c = on().find(|c| c.contains(tm))?;
    if tm < c.start + c.dur() / 2 {
        return Some(c.id);
    }
    on().find(|o| (o.start - c.end()).abs() <= MIN_DUR / 4).map(|o| o.id).or(Some(c.id))
}

/// The first selected clip on a video (or with `audio`, an audio) track.
pub(super) fn sel_of_kind(a: &App, audio: bool) -> Option<u32> {
    a.sel.iter().copied().find(|id| find(&a.clips, *id).is_some_and(|i| visual(a, &a.clips[i]) != audio))
}

/// Ctrl+D / Ctrl+Shift+D: the default video / audio transition at the cut nearest the
/// playhead on the selected clip's track (or the targeted track).
pub(super) fn apply_default_transition(a: &mut App, audio: bool) {
    let tr = sel_of_kind(a, audio).and_then(|id| find(&a.clips, id)).map(|i| a.clips[i].track).unwrap_or(if audio { a.target_a } else { a.target_v });
    let ph = a.playhead;
    let best = a.clips.iter().filter(|c| c.track == tr).min_by_key(|c| (c.start - ph).abs()).filter(|c| (c.start - ph).abs() <= 2 * HNS).map(|c| c.id);
    // The defaults chosen in Preferences (if they still exist).
    let pick = if audio { a.s.trans_a.clone() } else { a.s.trans_v.clone() };
    let name = if effects::get(&pick).is_some() { pick } else if audio { effects::DEFAULT_AUDIO_TRANSITION.to_string() } else { effects::DEFAULT_TRANSITION.to_string() };
    match best {
        Some(id) => apply_transition(a, &name, id),
        None => say(a, "msg_no_cut"),
    }
}

/// Put a preset's Motion, effects and time remapping on the clips among `ids`.
pub(super) fn apply_preset(a: &mut App, name: &str, ids: &[u32]) {
    let Some(p) = a.presets.iter().find(|p| p.name == name).map(|p| p.clip.clone()) else { return };
    let targets: Vec<usize> = ids.iter().filter_map(|id| find(&a.clips, *id)).collect();
    if targets.is_empty() {
        say(a, "msg_fx_need_clip");
        return;
    }
    checkpoint(a);
    for i in targets {
        let vis = visual(a, &a.clips[i]);
        let c = &mut a.clips[i];
        for f in &p.fx {
            if effects::get(&f.name).is_some_and(|d| d.kind.is_audio() != vis) {
                c.fx.push(f.clone());
            }
        }
        if vis && p.motion != Motion::default() {
            c.motion = p.motion.clone();
        }
        if vis && !c.is_generated() && p.remapped() {
            c.remap = p.remap.clone();
        }
    }
    a.msg = Some(t("msg_fx_applied").replace("{name}", name));
    changed(a);
}

/// Save the Effect Controls clip's Motion, effects and time remapping as a preset.
pub(super) fn save_preset(a: &mut App) {
    let Some(c) = target_clip(a).cloned() else { return };
    if c.fx.is_empty() && c.motion == Motion::default() && !c.remapped() {
        say(a, "msg_nothing_preset");
        return;
    }
    let mut parts: Vec<String> = c.fx.iter().map(|f| f.name.clone()).collect();
    if c.motion != Motion::default() {
        parts.insert(0, t("sec_motion").to_string());
    }
    if c.remapped() {
        parts.push(t("sec_remap").to_string());
    }
    let name = parts.join(" + ");
    match crate::store::save_preset(&c, &name) {
        Ok(n) => {
            a.presets = crate::store::load_presets();
            a.msg = Some(t("msg_preset_saved").replace("{name}", &n));
            show_msg_timer(a);
        }
        Err(e) => {
            a.msg = Some(format!("{e:#}"));
            show_msg_timer(a);
        }
    }
    invalidate(a);
}

/// Every keyframe of a clip on the timeline: (timeline time, which parameter).
fn clip_keys(c: &Clip) -> Vec<(i64, PRef)> {
    let mut v = Vec::new();
    for (k, p) in c.motion.params().iter().enumerate() {
        v.extend(p.keys.iter().map(|x| (c.time_of_src(x.t), PRef::Motion(k))));
    }
    for (fi, f) in c.fx.iter().enumerate() {
        for (pi, p) in f.params.iter().enumerate() {
            v.extend(p.keys.iter().map(|x| (c.time_of_src(x.t), PRef::Fx(fi, pi))));
        }
    }
    v.extend(c.remap.keys.iter().map(|x| (c.start + x.t, PRef::Remap)));
    for (k, p) in [&c.bright, &c.contrast, &c.sat].iter().enumerate() {
        v.extend(p.keys.iter().map(|x| (c.time_of_src(x.t), PRef::Look(k))));
    }
    v.extend(c.volume.keys.iter().map(|x| (c.time_of_src(x.t), PRef::Vol)));
    // Shapes and text.
    let more = [2, 3, 4, 5, 7].map(PRef::Gen).into_iter().chain([1, 7, 8, 10, 14, 15, 16, 17, 20, 21, 22].map(PRef::Text));
    for r in more {
        if (matches!(r, PRef::Gen(_)) && c.drawn.is_none()) || (matches!(r, PRef::Text(_)) && !c.is_title()) {
            continue;
        }
        if let Some(p) = param(c, r) {
            v.extend(p.keys.iter().map(|x| (c.time_of_src(x.t), r)));
        }
    }
    v
}

/// Move every keyframe of clip `ci` that sits at timeline time `from` (within `tol`)
/// to timeline time `to`.
pub(super) fn move_keys(a: &mut App, ci: usize, from: i64, to: i64, tol: i64) {
    let c = a.clips[ci].clone();
    let to = to.clamp(c.start, c.end() - 1);
    for (tm, r) in clip_keys(&c) {
        if (tm - from).abs() > tol {
            continue;
        }
        let (old, new) = if r == PRef::Remap { (tm - c.start, to - c.start) } else { (c.src_at(tm), c.src_at(to)) };
        let otol = if r == PRef::Remap { tol } else { (tol as f64 * c.speed as f64) as i64 + 1 };
        if let Some(p) = param_mut(&mut a.clips[ci], r) {
            if let Some(k) = p.key_near(old, otol) {
                p.keys[k].t = new;
                p.keys.sort_by_key(|k| k.t);
            }
        }
    }
}

/// Remove effects and Motion changes from the selection (remove attributes).
pub(super) fn remove_effects(a: &mut App) {
    checkpoint(a);
    for c in a.clips.iter_mut().filter(|c| a.sel.contains(&c.id)) {
        c.fx.clear();
        c.motion = Motion::default();
    }
    changed(a);
}

/// Every keyframe time (timeline) of a clip, for the diamonds on the timeline.
pub(super) fn key_times(c: &Clip) -> Vec<i64> {
    let mut v: Vec<i64> = clip_keys(c).into_iter().map(|(t, _)| t).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// The transition boxes on the timeline: (clip id, rect).
pub(super) fn trans_rects(a: &App) -> Vec<(u32, R)> {
    let mut v = Vec::new();
    for c in a.clips.iter().filter(|c| c.tin.is_some()) {
        let Some(row) = timeline::row_rect(a, c.track) else { continue };
        let has_prev = prev_adjacent(&a.clips, c).is_some();
        let Some((r0, r1)) = c.trans_range(has_prev) else { continue };
        let (x0, x1) = (a.t_to_x(r0), a.t_to_x(r1).max(a.t_to_x(r0) + 8.0));
        v.push((c.id, R::new(x0, row.y + row.h * 0.25, x1 - x0, row.h * 0.5)));
    }
    v
}
