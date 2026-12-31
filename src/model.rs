//! The edit: media files, clips on any number of video and audio tracks, linked
//! video / audio pairs, and the editing operations (split, overwrite, ripple, rolling,
//! rate stretch, slip, slide, magnetic main track, ...). Pure data, no UI.
//!
//! Times are in 100 ns units (`HNS` per second) everywhere. Tracks are identified by
//! their index in `tracks`; the n-th video track in that list is V(n), the n-th audio
//! track A(n). On screen video tracks are stacked with the highest number on top, then
//! A1, A2, ... below.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use crate::media::{Frame, MediaInfo, MediaKind, PcmCache};
pub use crate::effects::{FxInst, Motion, Param, Trans};

pub const HNS: i64 = 10_000_000;
/// Shortest clip an edit may leave behind.
pub const MIN_DUR: i64 = HNS / 10;
/// `Clip::media` value of titles (text clips have no media file).
pub const TITLE: usize = usize::MAX;
/// Media index of adjustment layers (their effects apply to the tracks below).
pub const ADJUST: usize = usize::MAX - 1;
/// Media index of generated pictures (solid colour, shapes; see `Gen`).
pub const GEN: usize = usize::MAX - 2;

/// Colours offered for solids and shapes (0xRRGGBB).
pub const GEN_COLORS: [u32; 11] = [0xFFFFFF, 0x000000, 0xE53935, 0xFB8C00, 0xFDD835, 0x43A047, 0x00ACC1, 0x1E88E5, 0x8E24AA, 0xEC407A, 0x808080];

/// A generated picture: a solid colour or a (possibly soft) rectangle / ellipse in the
/// middle of the frame (Motion moves and scales it).
#[derive(Clone, Debug, PartialEq)]
pub struct Gen {
    /// 0 = solid colour, 1 = rectangle, 2 = ellipse.
    pub shape: u8,
    /// 0xRRGGBB.
    pub color: u32,
    /// Width and height in percent of the frame.
    pub w: Param,
    pub h: Param,
    /// Edge softness in percent of the frame's short side (blurred shapes).
    pub soft: Param,
    /// Rounded corners in percent (rectangles).
    pub round: Param,
    /// 0 = filled with the colour, 1 = blurs what's underneath (a blur area).
    pub mode: u8,
    /// Blur strength for mode 1 (like Gaussian Blur's Blurriness).
    pub blur: Param,
}

impl Gen {
    pub fn new(shape: u8, soft: f32) -> Gen {
        Gen { shape, color: if shape == 0 { GEN_COLORS[7] } else { GEN_COLORS[0] }, w: Param::new(40.0), h: Param::new(40.0), soft: Param::new(soft), round: Param::new(0.0), mode: 0, blur: Param::new(30.0) }
    }

    /// A rounded rectangle that blurs the picture under it.
    pub fn blur_area() -> Gen {
        let mut g = Gen::new(1, 2.0);
        g.mode = 1;
        g.round.v = 30.0;
        g
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum TrackKind {
    Video,
    Audio,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrackInfo {
    pub kind: TrackKind,
    /// Video: output hidden (eye off). Audio: muted.
    pub off: bool,
    pub locked: bool,
    /// Audio only: when any track is soloed, only soloed tracks play.
    pub solo: bool,
    /// Height on screen (logical pixels).
    pub height: f32,
}

impl TrackInfo {
    pub fn new(kind: TrackKind) -> Self {
        Self { kind, off: false, locked: false, solo: false, height: if kind == TrackKind::Video { 58.0 } else { 46.0 } }
    }
}

/// V1, V2, A1, A2.
pub fn default_tracks() -> Vec<TrackInfo> {
    vec![TrackInfo::new(TrackKind::Video), TrackInfo::new(TrackKind::Video), TrackInfo::new(TrackKind::Audio), TrackInfo::new(TrackKind::Audio)]
}

/// Indices of the tracks of `kind`, V1 / A1 first.
pub fn tracks_of(tracks: &[TrackInfo], kind: TrackKind) -> Vec<usize> {
    (0..tracks.len()).filter(|&i| tracks[i].kind == kind).collect()
}

/// Top-to-bottom screen order: Vn .. V1, A1 .. An.
pub fn display_order(tracks: &[TrackInfo]) -> Vec<usize> {
    let mut v = tracks_of(tracks, TrackKind::Video);
    v.reverse();
    v.extend(tracks_of(tracks, TrackKind::Audio));
    v
}

/// "V1", "A2", ...
pub fn track_name(tracks: &[TrackInfo], i: usize) -> String {
    let Some(t) = tracks.get(i) else { return String::new() };
    let n = tracks[..i].iter().filter(|x| x.kind == t.kind).count() + 1;
    format!("{}{n}", if t.kind == TrackKind::Video { 'V' } else { 'A' })
}

/// V1: the magnetic main track.
pub fn main_track(tracks: &[TrackInfo]) -> Option<usize> {
    tracks.iter().position(|t| t.kind == TrackKind::Video)
}

/// A file in the media bin. Filled in by the import thread as it learns more; the
/// preview and export threads hold `Arc`s to it.
pub struct MediaShared {
    pub path: PathBuf,
    pub name: String,
    pub info: OnceLock<MediaInfo>,
    pub thumb: OnceLock<Frame>,
    pub image: OnceLock<Frame>,
    pub pcm: OnceLock<PcmCache>,
    /// Its sound is going to be read (`pcm` isn't set yet).
    pub audio_due: std::sync::atomic::AtomicBool,
    /// Its waveform, as far as the sound has been read.
    pub wave: std::sync::Mutex<Vec<u8>>,
    /// The parts of it that are needed first.
    pub focus: crate::focus::Focus,
    pub failed: OnceLock<String>,
    /// Tempos found in the sound: ((first frame, frames), BPM) (Tempo Match).
    pub bpm: std::sync::Mutex<Vec<((i64, i64), Option<f32>)>>,
    /// A small copy of a big video used by the preview instead: `crate::proxy`.
    pub proxy: OnceLock<crate::proxy::Proxy>,
    /// How far making the proxy is, in percent; `NO_PROXY` when it isn't being made.
    pub proxy_pct: std::sync::atomic::AtomicU8,
}

pub const NO_PROXY: u8 = 255;

impl MediaShared {
    pub fn new(path: PathBuf) -> Self {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        Self {
            path,
            name,
            info: OnceLock::new(),
            thumb: OnceLock::new(),
            image: OnceLock::new(),
            pcm: OnceLock::new(),
            audio_due: std::sync::atomic::AtomicBool::new(false),
            wave: std::sync::Mutex::new(Vec::new()),
            focus: Default::default(),
            failed: OnceLock::new(),
            bpm: std::sync::Mutex::new(Vec::new()),
            proxy: OnceLock::new(),
            proxy_pct: std::sync::atomic::AtomicU8::new(NO_PROXY),
        }
    }
    pub fn kind(&self) -> Option<MediaKind> {
        self.info.get().map(|i| i.kind)
    }
}

/// Text colours (0xRRGGBB) of the old title presets (projects from before text styles).
pub const TEXT_COLORS: [u32; 8] = [0xFFFFFF, 0xFFE14D, 0xFF4D4D, 0x5BE7FF, 0x6BFF7A, 0x101010, 0xFF9A3C, 0xFF7AD9];

/// How a text clip looks. Sizes are in pixels of a 1080-high frame (scaled with the
/// frame), so preview and export match. Every number can be keyframed.
#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    pub font: String,
    pub size: Param,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    /// 0 = left, 1 = centre, 2 = right.
    pub align: u8,
    pub color: u32,
    /// Extra space between letters (px) and line height (percent).
    pub tracking: Param,
    pub leading: Param,
    pub outline: bool,
    pub outline_w: Param,
    pub outline_color: u32,
    pub shadow: bool,
    pub shadow_color: u32,
    /// Percent.
    pub shadow_opacity: Param,
    pub shadow_dist: Param,
    /// Degrees (135 = down and to the right).
    pub shadow_angle: Param,
    pub shadow_blur: Param,
    /// A box behind the text.
    pub bg: bool,
    pub bg_color: u32,
    pub bg_opacity: Param,
    pub bg_pad: Param,
    pub bg_round: Param,
}

impl Default for TextStyle {
    fn default() -> Self {
        TextStyle {
            font: "Segoe UI".into(),
            size: Param::new(80.0),
            bold: true,
            italic: false,
            underline: false,
            align: 1,
            color: 0xFFFFFF,
            tracking: Param::new(0.0),
            leading: Param::new(100.0),
            outline: true,
            outline_w: Param::new(4.0),
            outline_color: 0x000000,
            shadow: false,
            shadow_color: 0x000000,
            shadow_opacity: Param::new(60.0),
            shadow_dist: Param::new(6.0),
            shadow_angle: Param::new(135.0),
            shadow_blur: Param::new(6.0),
            bg: false,
            bg_color: 0x000000,
            bg_opacity: Param::new(60.0),
            bg_pad: Param::new(20.0),
            bg_round: Param::new(12.0),
        }
    }
}

impl TextStyle {
    /// The style a title from before text styles had (size preset 0..3, colour 0..7).
    pub fn legacy(size: u8, color: u8) -> TextStyle {
        let px = [49.0f32, 70.0, 97.0, 140.0][size.min(3) as usize];
        let col = TEXT_COLORS[color as usize % TEXT_COLORS.len()];
        let lum = ((col >> 16) & 0xFF) + ((col >> 8) & 0xFF) + (col & 0xFF);
        TextStyle {
            size: Param::new(px),
            color: col,
            outline_w: Param::new((px / 16.0).max(1.0)),
            outline_color: if lum < 200 { 0xFFFFFF } else { 0x000000 },
            ..TextStyle::default()
        }
    }
}
pub const SPEEDS: [f32; 9] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0];

#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub id: u32,
    /// Index into the track list.
    pub track: usize,
    /// Index into the media list (`TITLE` for text clips).
    pub media: usize,
    /// Where the clip starts on the timeline.
    pub start: i64,
    /// The used part of the source.
    pub src_in: i64,
    pub src_out: i64,
    pub speed: f32,
    /// Keyframable: volume (1 = unchanged), brightness (-1..1), contrast and saturation
    /// (1 = unchanged), keyframes in source time like Motion.
    pub volume: Param,
    /// Seconds.
    pub fade_in: f32,
    pub fade_out: f32,
    pub bright: Param,
    pub contrast: Param,
    pub sat: Param,
    pub muted: bool,
    /// Crop to fill the frame instead of letterboxing.
    pub fill: bool,
    pub text: String,
    pub style: TextStyle,
    /// Where the text block sits: 0 = top, 1 = middle, 2 = bottom (Motion moves it from there).
    pub text_pos: u8,
    /// Clips with the same non-zero link id move, trim and split together (a video
    /// clip and its sound).
    pub link: u32,
    /// Motion and Opacity (visual clips).
    pub motion: Motion,
    /// Applied effects, top to bottom = first to last.
    pub fx: Vec<FxInst>,
    /// Transition at this clip's start (from the clip before it on the track).
    pub tin: Option<Trans>,
    /// Time Remapping: playback speed in percent, keyframes in clip time (from the clip
    /// start). 100 without keyframes = off.
    pub remap: Param,
    /// The picture of a generated clip (`media == GEN`).
    pub drawn: Option<Gen>,
}

impl Clip {
    pub fn new(id: u32, track: usize, media: usize, start: i64, src_in: i64, src_out: i64) -> Self {
        Self {
            id,
            track,
            media,
            start,
            src_in,
            src_out,
            speed: 1.0,
            volume: Param::new(1.0),
            fade_in: 0.0,
            fade_out: 0.0,
            bright: Param::new(0.0),
            contrast: Param::new(1.0),
            sat: Param::new(1.0),
            muted: false,
            fill: false,
            text: String::new(),
            style: TextStyle::default(),
            text_pos: 2,
            link: 0,
            motion: Motion::default(),
            fx: Vec::new(),
            tin: None,
            remap: Param::new(100.0),
            drawn: None,
        }
    }

    pub fn is_title(&self) -> bool {
        self.media == TITLE
    }
    pub fn is_adjust(&self) -> bool {
        self.media == ADJUST
    }
    /// A title, adjustment layer, solid or shape (no media file behind it).
    pub fn is_generated(&self) -> bool {
        self.media >= GEN
    }
    pub fn is_shape(&self) -> bool {
        self.media == GEN
    }
    pub fn remapped(&self) -> bool {
        self.remap.animated() || (self.remap.v - 100.0).abs() > 1e-3
    }
    pub fn dur(&self) -> i64 {
        ((self.src_out - self.src_in) as f64 / self.speed.max(0.01) as f64).round() as i64
    }
    pub fn end(&self) -> i64 {
        self.start + self.dur()
    }
    pub fn contains(&self, t: i64) -> bool {
        t >= self.start && t < self.end()
    }
    /// Source time shown at timeline time `t`.
    pub fn src_at(&self, t: i64) -> i64 {
        let d = t - self.start;
        if !self.remapped() {
            return self.src_in + (d as f64 * self.speed as f64).round() as i64;
        }
        // Time Remapping: the source moves at the keyframed speed.
        let moved = if d >= 0 { self.remap.integral(0, d) } else { d as f64 * self.remap.at(0) as f64 };
        self.src_in + (moved / 100.0 * self.speed as f64).round() as i64
    }
    /// Fade multiplier (0..1) at timeline time `t`.
    pub fn fade_gain(&self, t: i64) -> f32 {
        let mut g = 1.0f32;
        let into = (t - self.start) as f32 / HNS as f32;
        let left = (self.end() - t) as f32 / HNS as f32;
        if self.fade_in > 0.0 {
            g = g.min((into / self.fade_in).clamp(0.0, 1.0));
        }
        if self.fade_out > 0.0 {
            g = g.min((left / self.fade_out).clamp(0.0, 1.0));
        }
        g
    }
    /// Back to the original look (speed is reset separately with `set_speed`).
    pub fn reset_look(&mut self) {
        self.volume = Param::new(1.0);
        self.fade_in = 0.0;
        self.fade_out = 0.0;
        self.bright = Param::new(0.0);
        self.contrast = Param::new(1.0);
        self.sat = Param::new(1.0);
        self.muted = false;
        self.fill = false;
        self.motion = Motion::default();
        self.fx.clear();
        self.remap = Param::new(100.0);
    }

    /// Timeline time at which source time `s` shows.
    pub fn time_of_src(&self, s: i64) -> i64 {
        if !self.remapped() {
            return self.start + ((s - self.src_in) as f64 / self.speed.max(0.01) as f64).round() as i64;
        }
        // The remapped source only moves forward: search for it.
        let (mut lo, mut hi) = (self.start, self.end().max(self.start + 1));
        if self.src_at(lo) >= s {
            return lo;
        }
        if self.src_at(hi) < s {
            return hi;
        }
        while hi - lo > 1 {
            let mid = lo + (hi - lo) / 2;
            if self.src_at(mid) < s { lo = mid } else { hi = mid }
        }
        hi
    }

    /// Move the clip's start by `d` keeping the picture in place: Time Remapping
    /// keyframes are in clip time, so they shift the other way.
    pub fn shift_remap(&mut self, d: i64) {
        for k in &mut self.remap.keys {
            k.t -= d;
        }
    }

    /// Where this clip's transition runs on the timeline (start, end), if it has one.
    pub fn trans_range(&self, has_prev: bool) -> Option<(i64, i64)> {
        let tr = self.tin.as_ref()?;
        let d = tr.dur.clamp(MIN_DUR / 2, self.dur());
        let cut = self.start;
        // Without a clip before it, a transition can only start at the cut.
        let align = if has_prev { tr.align } else { 1 };
        Some(match align {
            1 => (cut, cut + d),
            2 => (cut - d, cut),
            _ => (cut - d / 2, cut + d - d / 2),
        })
    }
}

/// One video track's picture at a moment: a clip, or a transition between two.
pub enum VLayer<'a> {
    Clip(&'a Clip),
    /// `a` (outgoing, may be missing) to `b` (incoming), `p` = 0..1 through it.
    Trans { a: Option<&'a Clip>, b: &'a Clip, p: f32 },
}

/// The clip that starts where `c` ends on its track.
pub fn next_adjacent<'a>(clips: &'a [Clip], c: &Clip) -> Option<&'a Clip> {
    clips.iter().filter(|o| o.track == c.track && o.id != c.id && (o.start - c.end()).abs() <= MIN_DUR / 4).min_by_key(|o| o.start)
}

/// The clip that ends where `c` starts on its track.
pub fn prev_adjacent<'a>(clips: &'a [Clip], c: &Clip) -> Option<&'a Clip> {
    clips.iter().filter(|o| o.track == c.track && o.id != c.id && (o.end() - c.start).abs() <= MIN_DUR / 4).max_by_key(|o| o.start)
}

/// Snapshot handed to the preview / export threads.
pub struct Timeline {
    pub clips: Vec<Clip>,
    pub media: Vec<Arc<MediaShared>>,
    pub tracks: Vec<TrackInfo>,
    pub fps: u32,
}

impl Timeline {
    pub fn end(&self) -> i64 {
        end_of(&self.clips)
    }

    /// What's visible at `t`, bottom layer (V1) first: per shown video track, a clip or
    /// a transition.
    pub fn video_layers_at(&self, t: i64) -> Vec<VLayer<'_>> {
        let mut v = Vec::new();
        for tr in tracks_of(&self.tracks, TrackKind::Video) {
            if self.tracks[tr].off {
                continue;
            }
            let trans = self.clips.iter().filter(|c| c.track == tr && c.tin.is_some()).find_map(|b| {
                let a = prev_adjacent(&self.clips, b);
                let (r0, r1) = b.trans_range(a.is_some())?;
                (t >= r0 && t < r1).then(|| VLayer::Trans { a, b, p: ((t - r0) as f64 / (r1 - r0).max(1) as f64) as f32 })
            });
            if let Some(l) = trans {
                v.push(l);
            } else if let Some(c) = self.clips.iter().filter(|c| c.track == tr && c.contains(t)).max_by_key(|c| c.start) {
                v.push(VLayer::Clip(c));
            }
        }
        v
    }

    /// Does this clip's sound play (audio track, not muted, solo rules)?
    pub fn audible(&self, c: &Clip) -> bool {
        let Some(t) = self.tracks.get(c.track) else { return false };
        if t.kind != TrackKind::Audio || t.off || c.muted || (c.volume.v <= 0.0 && !c.volume.animated()) || c.is_generated() {
            return false;
        }
        let any_solo = self.tracks.iter().any(|t| t.kind == TrackKind::Audio && t.solo);
        !any_solo || t.solo
    }
}

pub fn end_of(clips: &[Clip]) -> i64 {
    clips.iter().map(|c| c.end()).max().unwrap_or(0)
}

pub fn find(clips: &[Clip], id: u32) -> Option<usize> {
    clips.iter().position(|c| c.id == id)
}

/// The clip on `track` under time `t`.
pub fn clip_at(clips: &[Clip], track: usize, t: i64) -> Option<usize> {
    clips.iter().enumerate().filter(|(_, c)| c.track == track && c.contains(t)).max_by_key(|(_, c)| c.start).map(|(i, _)| i)
}

/// Every clip start / end plus 0, sorted (for jumping between edits and snapping).
pub fn edit_points(clips: &[Clip], skip: Option<u32>) -> Vec<i64> {
    let mut v = vec![0];
    for c in clips.iter().filter(|c| Some(c.id) != skip) {
        v.push(c.start);
        v.push(c.end());
    }
    v.sort_unstable();
    v.dedup();
    v
}

/// The ids linked with `id` (including itself).
pub fn group(clips: &[Clip], id: u32) -> Vec<u32> {
    let Some(i) = find(clips, id) else { return Vec::new() };
    let link = clips[i].link;
    if link == 0 {
        return vec![id];
    }
    clips.iter().filter(|c| c.link == link).map(|c| c.id).collect()
}

pub struct Ids(pub u32);

impl Ids {
    pub fn next(&mut self) -> u32 {
        self.0 += 1;
        self.0
    }
}

/// Overwrite edit: make room for [s, e) on `track` by trimming, splitting or removing
/// whatever is there (except the clips in `keep`).
pub fn clear_range(clips: &mut Vec<Clip>, track: usize, s: i64, e: i64, keep: &[u32], ids: &mut Ids) {
    let mut add = Vec::new();
    clips.retain_mut(|c| {
        if c.track != track || keep.contains(&c.id) || c.end() <= s || c.start >= e {
            return true;
        }
        let (cs, ce) = (c.start, c.end());
        if cs >= s && ce <= e {
            return false;
        }
        if cs < s && ce > e {
            let mut r = c.clone();
            r.id = ids.next();
            r.src_in = c.src_at(e);
            r.shift_remap(e - c.start);
            r.start = e;
            r.fade_in = 0.0;
            r.link = 0;
            r.tin = None;
            c.src_out = c.src_at(s);
            c.fade_out = 0.0;
            add.push(r);
        } else if cs < s {
            c.src_out = c.src_at(s);
            c.fade_out = 0.0;
        } else {
            c.src_in = c.src_at(e);
            let d = e - c.start;
            c.shift_remap(d);
            c.start = e;
            c.fade_in = 0.0;
            c.tin = None;
        }
        c.dur() >= MIN_DUR / 2
    });
    clips.extend(add);
}

/// Cut clip `id` in two at `t`. Returns the new right-hand clip's id.
pub fn split(clips: &mut Vec<Clip>, id: u32, t: i64, ids: &mut Ids) -> Option<u32> {
    let i = find(clips, id)?;
    let c = &clips[i];
    if t < c.start + MIN_DUR / 2 || t > c.end() - MIN_DUR / 2 {
        return None;
    }
    let mut r = c.clone();
    r.id = ids.next();
    let at = c.src_at(t);
    r.src_in = at;
    r.shift_remap(t - c.start);
    r.start = t;
    r.fade_in = 0.0;
    r.tin = None;
    clips[i].src_out = at;
    clips[i].fade_out = 0.0;
    let nid = r.id;
    clips.push(r);
    Some(nid)
}

/// Split a clip and everything linked to it at `t`; the right-hand pieces stay linked
/// to each other. Returns what was split: (left piece = the old id, right piece).
pub fn split_group(clips: &mut Vec<Clip>, id: u32, t: i64, ids: &mut Ids) -> Vec<(u32, u32)> {
    let members = group(clips, id);
    let mut rights = Vec::new();
    let mut done = Vec::new();
    for m in members {
        if let Some(r) = split(clips, m, t, ids) {
            rights.push(r);
            done.push((m, r));
        }
    }
    if rights.len() > 1 {
        let link = ids.next();
        for r in &rights {
            if let Some(i) = find(clips, *r) {
                clips[i].link = link;
            }
        }
    } else {
        for r in &rights {
            if let Some(i) = find(clips, *r) {
                clips[i].link = 0;
            }
        }
    }
    done
}

/// How far each clip moved: (id, delta).
pub type Moves = Vec<(u32, i64)>;

/// Magnetic track: pack the clips of `track` one after another from 0, in order.
pub fn compact(clips: &mut [Clip], track: usize) -> Moves {
    let mut idx: Vec<usize> = (0..clips.len()).filter(|&i| clips[i].track == track).collect();
    idx.sort_by_key(|&i| (clips[i].start, clips[i].id));
    let mut t = 0;
    let mut moves = Vec::new();
    for i in idx {
        if clips[i].start != t {
            moves.push((clips[i].id, t - clips[i].start));
        }
        clips[i].start = t;
        t += clips[i].dur();
    }
    moves
}

/// Magnetic move: put clip `id` between the clips around time `at` (its new start),
/// then pack the track.
pub fn reorder(clips: &mut [Clip], id: u32, at: i64) -> Moves {
    let Some(i) = find(clips, id) else { return Vec::new() };
    let track = clips[i].track;
    let mid = at + clips[i].dur() / 2;
    let mut order: Vec<usize> = (0..clips.len()).filter(|&k| k != i && clips[k].track == track).collect();
    order.sort_by_key(|&k| (clips[k].start, clips[k].id));
    let pos = order.iter().take_while(|&&k| clips[k].start + clips[k].dur() / 2 < mid).count();
    order.insert(pos, i);
    let mut t = 0;
    let mut moves = Vec::new();
    for k in order {
        if clips[k].start != t {
            moves.push((clips[k].id, t - clips[k].start));
        }
        clips[k].start = t;
        t += clips[k].dur();
    }
    moves
}

/// Move the clips linked to moved clips by the same amount (e.g. the sound of a video
/// clip that the magnetic track shifted).
pub fn follow_links(clips: &mut [Clip], moves: &Moves) {
    let moved: HashMap<u32, i64> = moves.iter().copied().collect();
    let mut by_link: HashMap<u32, i64> = HashMap::new();
    for c in clips.iter() {
        if c.link != 0 {
            if let Some(d) = moved.get(&c.id) {
                by_link.insert(c.link, *d);
            }
        }
    }
    for c in clips.iter_mut() {
        if c.link != 0 && !moved.contains_key(&c.id) {
            if let Some(d) = by_link.get(&c.link) {
                c.start += d;
            }
        }
    }
}

/// Clips on other tracks (sound effects, titles, ...) belong to the moment of the main
/// track they start on. After an edit of the main track from `before` to `clips`, put them
/// back on that moment. What was moved by the edit itself is left where it is, unless
/// `all` (a ripple edit shifts whole tracks, not knowing what belongs where). Returns
/// whether the main track's clips changed.
pub fn follow_main(before: &[Clip], clips: &mut [Clip], main: usize, tracks: &[TrackInfo], all: bool) -> bool {
    let sorted = |v: &[Clip]| {
        let mut m: Vec<Clip> = v.iter().filter(|c| c.track == main).cloned().collect();
        m.sort_by_key(|c| c.start);
        m
    };
    let (old, new) = (sorted(before), sorted(clips));
    let places = |v: &[Clip]| -> Vec<(u32, i64, i64, i64)> { v.iter().map(|c| (c.id, c.start, c.end(), c.src_in)).collect() };
    if places(&old) == places(&new) {
        return false;
    }
    // Linked to the main track: `follow_links` moves these.
    let on_main: Vec<u32> = old.iter().chain(&new).map(|c| c.link).filter(|l| *l != 0).collect();
    // Clips linked to each other move together, with the first of them.
    let mut lead: HashMap<u32, (i64, i64)> = HashMap::new();
    let mut to: Vec<(usize, i64)> = Vec::new();
    for (i, c) in clips.iter().enumerate() {
        if c.track == main || on_main.contains(&c.link) || tracks.get(c.track).is_none_or(|t| t.locked) {
            continue;
        }
        let Some(b) = before.iter().find(|b| b.id == c.id) else { continue };
        if b.track != c.track || (b.start != c.start && !all) {
            continue;
        }
        let by = moment_after(&old, &new, b.start) - b.start;
        if c.link != 0 {
            let l = lead.entry(c.link).or_insert((b.start, by));
            if b.start < l.0 {
                *l = (b.start, by);
            }
        }
        to.push((i, b.start));
        if c.link == 0 {
            lead.insert(u32::MAX - i as u32, (b.start, by));
        }
    }
    for (i, start) in to {
        let key = if clips[i].link != 0 { clips[i].link } else { u32::MAX - i as u32 };
        clips[i].start = (start + lead[&key].1).max(0);
    }
    true
}

/// Where the moment at `t` of the main track `old` is in `new` (both in order of time).
fn moment_after(old: &[Clip], new: &[Clip], t: i64) -> i64 {
    let now = |c: &Clip| new.iter().find(|n| n.id == c.id);
    let near = |a: i64| if (a - t).abs() <= 2 { t } else { a };
    let Some(last) = old.last() else { return t };
    if t >= last.end() {
        // After the end: stays as far behind it.
        return old.iter().filter_map(now).map(|n| n.end()).max().map_or(t, |e| near(t + e - last.end()));
    }
    let Some(k) = old.iter().position(|c| c.contains(t)) else {
        // In a gap: moves with what comes next.
        return old.iter().filter(|c| c.start > t).find_map(|c| now(c).map(|n| near(t + n.start - c.start))).unwrap_or(t);
    };
    let o = &old[k];
    let src = o.src_at(t);
    if let Some(n) = now(o) {
        // (slipped: other pictures, but at the same place)
        if n.start == o.start && n.dur() == o.dur() {
            return t;
        }
        if let Some(a) = time_of(o, n, t, src) {
            return near(a);
        }
    }
    // A piece that was cut off in the same edit.
    let pieces = new.iter().filter(|n| n.media == o.media && !old.iter().any(|c| c.id == n.id));
    if let Some(a) = pieces.filter_map(|n| time_of(o, n, t, src)).next() {
        return near(a);
    }
    // That moment was cut out: where the pictures before and after it meet now.
    let before = old[..=k].iter().rev().find_map(|c| {
        let n = now(c)?;
        let left = time_in(c, n.src_out);
        (left <= t || c.id != o.id).then(|| n.end() - left)
    });
    let after = old[k..].iter().find_map(|c| {
        let n = now(c)?;
        (time_in(c, n.src_in) > t || c.start > t).then_some(n.start)
    });
    match (before, after) {
        (Some(by), Some(next)) => near((t + by).min(next)),
        (Some(by), None) => near(t + by),
        (None, Some(next)) => next,
        (None, None) => t,
    }
}

/// When `n`, which was `o`, shows what `o` showed at `t` (`src`), if it still does.
fn time_of(o: &Clip, n: &Clip, t: i64, src: i64) -> Option<i64> {
    let same = n.start + t - o.start;
    if n.src_in == o.src_in && n.contains(same) && n.src_at(same) == src {
        return Some(same);
    }
    let at = time_in(n, src);
    n.contains(at).then_some(at)
}

/// When `c` shows `src`, also before its start and after its end if it isn't in there.
fn time_in(c: &Clip, src: i64) -> i64 {
    let outside = |from: i64, d: i64| from + (d as f64 / c.speed.max(0.01) as f64).round() as i64;
    if !c.remapped() {
        return outside(c.start, src - c.src_in);
    }
    let (mut a, mut b) = (c.start, c.end());
    if src < c.src_at(a) {
        return outside(a, src - c.src_at(a)).min(a - 1);
    }
    if src > c.src_at(b) {
        return outside(b, src - c.src_at(b)).max(b);
    }
    while a < b {
        let m = a + (b - a) / 2;
        if c.src_at(m) < src { a = m + 1 } else { b = m }
    }
    a
}

/// The clips that go when the main track's `ids` are deleted: they start on one of them and
/// are over when it is (or half a second later). Music that plays on isn't one. None if the main track
/// would be empty, there's nothing left to be in time with then.
pub fn attached(clips: &[Clip], ids: &[u32], main: usize, tracks: &[TrackInfo]) -> Vec<u32> {
    let gone: Vec<&Clip> = clips.iter().filter(|c| c.track == main && ids.contains(&c.id)).collect();
    if gone.is_empty() || clips.iter().all(|c| c.track != main || ids.contains(&c.id)) {
        return Vec::new();
    }
    let on_main = |c: &Clip| c.link != 0 && clips.iter().any(|m| m.track == main && m.link == c.link);
    let goes = |c: &&Clip| {
        let inside: i64 = gone.iter().map(|g| (c.end().min(g.end()) - c.start.max(g.start)).max(0)).sum();
        c.track != main
            && !ids.contains(&c.id)
            && !on_main(c)
            && tracks.get(c.track).is_some_and(|t| !t.locked)
            && gone.iter().any(|g| g.contains(c.start))
            && inside * 2 > c.dur()
            && c.dur() - inside <= HNS / 2
    };
    clips.iter().filter(goes).map(|c| c.id).collect()
}

/// Clips that came to lie on top of each other when they followed the main track: the later
/// one goes to a free track (a new one if none is).
pub fn untangle(clips: &mut [Clip], main: usize, tracks: &mut Vec<TrackInfo>) {
    let on_main: Vec<u32> = clips.iter().filter(|c| c.track == main && c.link != 0).map(|c| c.link).collect();
    let free = |c: &Clip, tracks: &[TrackInfo]| c.track != main && !on_main.contains(&c.link) && tracks.get(c.track).is_some_and(|t| !t.locked);
    let mut wait: Vec<usize> = (0..clips.len()).filter(|&i| free(&clips[i], tracks)).collect();
    wait.sort_by_key(|&i| (clips[i].start, clips[i].id));
    let mut placed: Vec<usize> = (0..clips.len()).filter(|i| !wait.contains(i)).collect();
    for i in wait {
        let (s, e, tr) = (clips[i].start, clips[i].end(), clips[i].track);
        // (a hair is rounding)
        let taken = |tr: usize| placed.iter().any(|&k| clips[k].track == tr && clips[k].end().min(e) - clips[k].start.max(s) > 100);
        if taken(tr) {
            let kind = tracks[tr].kind;
            // Rather one above / below it, and none where another clip that waits is.
            let mut other: Vec<usize> = tracks_of(tracks, kind).into_iter().filter(|&k| k != main && k != tr && !tracks[k].locked).collect();
            other.sort_by_key(|&k| (k < tr, k));
            let busy = |tr: usize| clips.iter().enumerate().any(|(k, c)| k != i && c.track == tr && c.end().min(e) - c.start.max(s) > 100);
            let to = other.into_iter().find(|&k| !busy(k)).unwrap_or_else(|| {
                tracks.push(TrackInfo::new(kind));
                tracks.len() - 1
            });
            clips[i].track = to;
        }
        placed.push(i);
    }
}

/// Remove clips; with `ripple`, later clips on the same track move left to close the gap.
pub fn delete(clips: &mut Vec<Clip>, ids: &[u32], ripple: bool) {
    let mut gaps: Vec<(usize, i64, i64)> = clips.iter().filter(|c| ids.contains(&c.id)).map(|c| (c.track, c.start, c.end())).collect();
    clips.retain(|c| !ids.contains(&c.id));
    if ripple {
        gaps.sort_by_key(|g| std::cmp::Reverse(g.1));
        for (track, s, e) in gaps {
            for c in clips.iter_mut().filter(|c| c.track == track && c.start >= e) {
                c.start -= e - s;
            }
        }
    }
}

/// Q / W: trim the clip under `t` on `track` (and its linked clips) to `t` and close the
/// gap. `head` trims the start (returns the new playhead: the clip's start), else the end.
pub fn ripple_trim(clips: &mut [Clip], track: usize, t: i64, head: bool) -> Option<i64> {
    let i = clip_at(clips, track, t)?;
    let (start, end) = (clips[i].start, clips[i].end());
    if t - start < MIN_DUR / 2 || end - t < MIN_DUR / 2 {
        return None;
    }
    let members = group(clips, clips[i].id);
    for id in members {
        let Some(k) = find(clips, id) else { continue };
        if !clips[k].contains(t) {
            continue;
        }
        let (tr, s0, e0) = (clips[k].track, clips[k].start, clips[k].end());
        if head {
            let d = t - s0;
            clips[k].src_in = clips[k].src_at(t);
            for c in clips.iter_mut().filter(|c| c.track == tr && c.id != id && c.start > s0) {
                c.start -= d;
            }
        } else {
            let d = e0 - t;
            clips[k].src_out = clips[k].src_at(t);
            for c in clips.iter_mut().filter(|c| c.track == tr && c.id != id && c.start >= e0) {
                c.start -= d;
            }
        }
    }
    Some(if head { start } else { t })
}

/// Change a clip's speed; later clips on its track move with its new end.
pub fn set_speed(clips: &mut [Clip], id: u32, speed: f32) {
    let Some(i) = find(clips, id) else { return };
    let (track, old_end) = (clips[i].track, clips[i].end());
    clips[i].speed = speed;
    let d = clips[i].end() - old_end;
    for c in clips.iter_mut().filter(|c| c.track == track && c.id != id && c.start >= old_end) {
        c.start += d;
    }
}

// ------------------------------------------------------------------ trim tools
//
// Each takes the timeline before the drag started and the drag distance, and applies the
// edit clamped to what the media allows. `len(clip)` is the source length (None for
// photos and titles, which can be any length).

/// Ripple edit (B): trim an edge; later clips on the track move to keep it gapless.
/// Returns the delta actually applied.
pub fn ripple_edit(clips: &mut [Clip], id: u32, head: bool, delta: i64, len: Option<i64>) -> i64 {
    let Some(i) = find(clips, id) else { return 0 };
    let orig = clips[i].clone();
    let sp = orig.speed as f64;
    // Largest allowed delta in each direction.
    let mut d = delta;
    if head {
        // positive = trim away the start; negative = reveal earlier source
        d = d.min(orig.dur() - MIN_DUR).max(-((orig.src_in as f64) / sp) as i64);
        clips[i].src_in = orig.src_in + (d as f64 * sp) as i64;
        for c in clips.iter_mut().filter(|c| c.track == orig.track && c.id != id && c.start > orig.start) {
            c.start -= d;
        }
    } else {
        d = d.max(MIN_DUR - orig.dur());
        if let Some(l) = len {
            d = d.min(((l - orig.src_out) as f64 / sp) as i64);
        }
        clips[i].src_out = orig.src_out + (d as f64 * sp) as i64;
        for c in clips.iter_mut().filter(|c| c.track == orig.track && c.id != id && c.start >= orig.end()) {
            c.start += d;
        }
    }
    d
}

/// Rolling edit (N): move the cut between `left` and `right` (adjacent on one track).
pub fn roll_edit(clips: &mut [Clip], left: u32, right: u32, delta: i64, len_l: Option<i64>, len_r: Option<i64>) -> i64 {
    let (Some(li), Some(ri)) = (find(clips, left), find(clips, right)) else { return 0 };
    let (l, r) = (clips[li].clone(), clips[ri].clone());
    let (sl, sr) = (l.speed as f64, r.speed as f64);
    let mut d = delta.clamp(MIN_DUR - l.dur(), r.dur() - MIN_DUR);
    if let Some(len) = len_l {
        d = d.min(((len - l.src_out) as f64 / sl) as i64);
    }
    d = d.max(-((r.src_in as f64) / sr) as i64);
    clips[li].src_out = l.src_out + (d as f64 * sl) as i64;
    clips[ri].src_in = r.src_in + (d as f64 * sr) as i64;
    clips[ri].start = r.start + d;
    let _ = len_r;
    d
}

/// Rate stretch (R): drag an edge to change the clip's length by changing its speed.
pub fn rate_stretch(clips: &mut [Clip], id: u32, head: bool, delta: i64) -> i64 {
    let Some(i) = find(clips, id) else { return 0 };
    let o = clips[i].clone();
    let src = (o.src_out - o.src_in) as f64;
    let min_d = (src / 10.0).max(MIN_DUR as f64) as i64; // at most 10x faster
    let max_d = (src / 0.1) as i64; // at most 10x slower
    let new_dur = if head { o.dur() - delta } else { o.dur() + delta }.clamp(min_d, max_d);
    clips[i].speed = (src / new_dur as f64) as f32;
    if head {
        clips[i].start = o.end() - clips[i].dur();
    }
    if head { o.dur() - new_dur } else { new_dur - o.dur() }
}

/// Slip (Y): show a different part of the source without moving the clip.
pub fn slip(clips: &mut [Clip], id: u32, delta: i64, len: Option<i64>) -> i64 {
    let Some(i) = find(clips, id) else { return 0 };
    let o = clips[i].clone();
    let sp = o.speed as f64;
    let mut ds = (delta as f64 * sp) as i64;
    ds = ds.max(-o.src_in);
    if let Some(l) = len {
        ds = ds.min(l - o.src_out);
    }
    clips[i].src_in = o.src_in + ds;
    clips[i].src_out = o.src_out + ds;
    ds
}

/// Slide (U): move a clip between its neighbours, which trim to keep the track gapless.
pub fn slide(clips: &mut [Clip], id: u32, delta: i64, len_left: Option<i64>) -> i64 {
    let Some(i) = find(clips, id) else { return 0 };
    let o = clips[i].clone();
    let left = clips.iter().position(|c| c.track == o.track && c.id != id && (c.end() - o.start).abs() <= 1);
    let right = clips.iter().position(|c| c.track == o.track && c.id != id && (c.start - o.end()).abs() <= 1);
    let mut d = delta.max(-o.start);
    if let Some(li) = left {
        let l = &clips[li];
        d = d.max(MIN_DUR - l.dur());
        if let Some(len) = len_left {
            d = d.min(((len - l.src_out) as f64 / l.speed as f64) as i64);
        }
    }
    if let Some(ri) = right {
        let r = &clips[ri];
        d = d.min(r.dur() - MIN_DUR);
        d = d.max(-((r.src_in as f64) / r.speed as f64) as i64);
    }
    clips[i].start = o.start + d;
    if let Some(li) = left {
        let sp = clips[li].speed as f64;
        clips[li].src_out += (d as f64 * sp) as i64;
    }
    if let Some(ri) = right {
        let sp = clips[ri].speed as f64;
        clips[ri].src_in += (d as f64 * sp) as i64;
        clips[ri].start += d;
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    const V1: usize = 0;
    const A1: usize = 2;

    fn c(id: u32, start: i64, len: i64) -> Clip {
        Clip::new(id, V1, 0, start * HNS, 0, len * HNS)
    }

    #[test]
    fn tracks_order_and_names() {
        let t = default_tracks();
        assert_eq!(display_order(&t), vec![1, 0, 2, 3]);
        assert_eq!(track_name(&t, 1), "V2");
        assert_eq!(track_name(&t, 3), "A2");
        assert_eq!(main_track(&t), Some(0));
    }

    #[test]
    fn split_and_compact() {
        let mut v = vec![c(1, 0, 10)];
        let mut ids = Ids(10);
        let n = split(&mut v, 1, 4 * HNS, &mut ids).unwrap();
        let r = &v[find(&v, n).unwrap()];
        assert_eq!((r.start, r.src_in, r.end()), (4 * HNS, 4 * HNS, 10 * HNS));
        delete(&mut v, &[1], false);
        compact(&mut v, V1);
        assert_eq!(v[0].start, 0);
    }

    #[test]
    fn effects_follow_the_main_track() {
        let tracks = default_tracks();
        // Three pieces of video, sounds at 2, 12 and 25 s, music from the start, one after the end.
        let sound = |id: u32, start: i64, len: i64, track: usize| {
            let mut s = c(id, start, len);
            (s.track, s.media) = (track, 1);
            s
        };
        let base = || vec![c(1, 0, 10), {
            let mut b = c(2, 10, 10);
            (b.src_in, b.src_out) = (10 * HNS, 20 * HNS);
            b
        }, {
            let mut b = c(3, 20, 10);
            (b.src_in, b.src_out) = (20 * HNS, 30 * HNS);
            b
        }, sound(4, 2, 1, 3), sound(5, 12, 1, 3), sound(6, 25, 1, 3), sound(7, 0, 28, A1), sound(8, 32, 1, 3)];
        let starts = |v: &[Clip]| -> Vec<i64> { (4..=8).map(|id| find(v, id).map_or(-1, |i| v[i].start / (HNS / 10))).collect() };
        let edit = |f: &dyn Fn(&mut Vec<Clip>)| {
            let before = base();
            let mut v = base();
            f(&mut v);
            let m = compact(&mut v, V1);
            follow_links(&mut v, &m);
            assert!(follow_main(&before, &mut v, V1, &tracks, false));
            v
        };
        // The middle piece goes, with its sound; the music stays.
        assert_eq!(attached(&base(), &[2], V1, &tracks), vec![5]);
        assert_eq!(attached(&base(), &[1], V1, &tracks), vec![4]);
        assert!(attached(&base(), &[1, 2, 3], V1, &tracks).is_empty());
        let mut long = base();
        long.push(sound(9, 11, 10, A1));
        assert_eq!(attached(&long, &[2], V1, &tracks), vec![5]);
        assert_eq!(starts(&edit(&|v| delete(v, &[2, 5], false))), vec![20, -1, 150, 0, 220]);
        // (kept, it's where the pieces meet)
        assert_eq!(starts(&edit(&|v| delete(v, &[2], false))), vec![20, 100, 150, 0, 220]);
        // The first piece is cut from the left and right.
        assert_eq!(starts(&edit(&|v| v[0].src_in = HNS)), vec![10, 110, 240, 0, 310]);
        assert_eq!(starts(&edit(&|v| v[0].src_in = 5 * HNS)), vec![0, 70, 200, 0, 270]);
        assert_eq!(starts(&edit(&|v| v[0].src_out = 5 * HNS)), vec![20, 70, 200, 0, 270]);
        // Twice as fast: still on the same picture.
        assert_eq!(starts(&edit(&|v| v[1].speed = 2.0)), vec![20, 110, 200, 0, 270]);
        // Another order.
        assert_eq!(starts(&edit(&|v| {
            reorder(v, 3, 0);
        })), vec![120, 220, 50, 100, 320]);
        // Something new in between.
        assert_eq!(starts(&edit(&|v| {
            v.push(c(9, 10, 5));
            reorder(v, 9, 9 * HNS);
        })), vec![20, 170, 300, 0, 370]);
        // Cut at 11 s and the left part deleted.
        let mut before = base();
        let r = split(&mut before, 2, 11 * HNS, &mut Ids(20)).unwrap();
        let mut v = before.clone();
        delete(&mut v, &[2], false);
        compact(&mut v, V1);
        follow_main(&before, &mut v, V1, &tracks, false);
        assert_eq!((v[find(&v, r).unwrap()].start, starts(&v)), (10 * HNS, vec![20, 110, 240, 0, 310]));
        // Neither a cut, a rolled edge nor a slipped clip moves anything.
        let still = |f: &dyn Fn(&mut Vec<Clip>)| assert_eq!(starts(&edit(f)), vec![20, 120, 250, 0, 320]);
        still(&|v| {
            split(v, 1, HNS, &mut Ids(20));
        });
        still(&|v| {
            roll_edit(v, 1, 2, 3 * HNS, None, None);
        });
        still(&|v| {
            slip(v, 2, HNS, None);
        });
        // Locked tracks stay, and what the edit itself moved.
        let mut locked = default_tracks();
        locked[3].locked = true;
        let mut v = base();
        delete(&mut v, &[2], true);
        follow_main(&base(), &mut v, V1, &locked, true);
        assert_eq!(starts(&v), vec![20, 120, 250, 0, 320]);
        let mut v = base();
        delete(&mut v, &[2], true);
        let i = find(&v, 5).unwrap();
        v[i].start = 3 * HNS;
        follow_main(&base(), &mut v, V1, &tracks, false);
        assert_eq!(starts(&v), vec![20, 30, 150, 0, 220]);
        // Nothing on the main track changed.
        let mut v = base();
        delete(&mut v, &[4], true);
        assert!(!follow_main(&base(), &mut v, V1, &tracks, true));
    }

    #[test]
    fn followers_make_room() {
        let mut tracks = default_tracks();
        let sound = |id: u32, start: i64, len: i64| {
            let mut s = c(id, start, len);
            s.track = 3;
            s
        };
        let mut v = vec![c(1, 0, 20), sound(2, 1, 4), sound(3, 3, 1), sound(4, 3, 1), sound(5, 5, 1)];
        untangle(&mut v, V1, &mut tracks);
        let tr: Vec<usize> = v.iter().map(|c| c.track).collect();
        assert_eq!((tr, tracks.len(), tracks[4].kind), (vec![0, 3, 2, 4, 3], 5, TrackKind::Audio));
        let same = v.clone();
        untangle(&mut v, V1, &mut tracks);
        assert!(v.iter().zip(&same).all(|(a, b)| a.track == b.track) && tracks.len() == 5);
    }

    #[test]
    fn linked_split_keeps_pairs() {
        let mut a = c(2, 0, 10);
        a.track = A1;
        let mut v0 = c(1, 0, 10);
        v0.link = 7;
        a.link = 7;
        let mut v = vec![v0, a];
        let mut ids = Ids(10);
        let done = split_group(&mut v, 1, 3 * HNS, &mut ids);
        assert_eq!(done.iter().map(|d| d.0).collect::<Vec<_>>(), [1, 2]);
        assert!(done.iter().all(|d| v.iter().any(|c| c.id == d.1 && c.start == 3 * HNS)));
        let rights: Vec<&Clip> = v.iter().filter(|c| c.start == 3 * HNS).collect();
        assert_eq!(rights.len(), 2);
        assert!(rights[0].link != 0 && rights[0].link == rights[1].link && rights[0].link != 7);
    }

    #[test]
    fn magnet_moves_linked_sound() {
        let mut a = c(3, 5, 4);
        a.track = A1;
        a.link = 9;
        let mut b = c(2, 5, 4);
        b.link = 9;
        let mut v = vec![c(1, 0, 2), b, a];
        let moves = compact(&mut v, V1);
        follow_links(&mut v, &moves);
        assert_eq!(v[1].start, 2 * HNS);
        assert_eq!(v[2].start, 2 * HNS);
    }

    #[test]
    fn overwrite_splits_middle() {
        let mut v = vec![c(1, 0, 10)];
        let mut ids = Ids(10);
        clear_range(&mut v, V1, 3 * HNS, 5 * HNS, &[], &mut ids);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].end(), 3 * HNS);
        assert_eq!(v[1].start, 5 * HNS);
        assert_eq!(v[1].src_in, 5 * HNS);
    }

    #[test]
    fn ripple_delete_and_trim() {
        let mut v = vec![c(1, 0, 4), c(2, 4, 4), c(3, 8, 4)];
        delete(&mut v, &[2], true);
        assert_eq!(v[1].start, 4 * HNS);
        let ph = ripple_trim(&mut v, V1, 2 * HNS, true).unwrap();
        assert_eq!(ph, 0);
        assert_eq!(v[0].dur(), 2 * HNS);
        assert_eq!(v[1].start, 2 * HNS);
    }

    #[test]
    fn reorder_magnetic() {
        let mut v = vec![c(1, 0, 4), c(2, 4, 4), c(3, 8, 4)];
        reorder(&mut v, 3, 0);
        assert_eq!(v[2].start, 0);
        assert_eq!(v[0].start, 4 * HNS);
        assert_eq!(v[1].start, 8 * HNS);
    }

    #[test]
    fn speed_moves_followers() {
        let mut v = vec![c(1, 0, 4), c(2, 4, 4)];
        set_speed(&mut v, 1, 2.0);
        assert_eq!(v[0].dur(), 2 * HNS);
        assert_eq!(v[1].start, 2 * HNS);
    }

    #[test]
    fn ripple_edit_tail_and_head() {
        // source is 10 s long, clip uses 0..4
        let mut v = vec![c(1, 0, 4), c(2, 4, 4)];
        let d = ripple_edit(&mut v, 1, false, 2 * HNS, Some(10 * HNS));
        assert_eq!(d, 2 * HNS);
        assert_eq!(v[0].end(), 6 * HNS);
        assert_eq!(v[1].start, 6 * HNS);
        // head: trim 1 s off the start; the clip stays at 0, the next one moves left
        let d = ripple_edit(&mut v, 1, true, HNS, Some(10 * HNS));
        assert_eq!(d, HNS);
        assert_eq!((v[0].start, v[0].src_in, v[0].dur()), (0, HNS, 5 * HNS));
        assert_eq!(v[1].start, 5 * HNS);
        // can't reveal source before 0
        let d = ripple_edit(&mut v, 1, true, -5 * HNS, Some(10 * HNS));
        assert_eq!(d, -HNS);
    }

    #[test]
    fn roll_moves_the_cut_only() {
        let mut v = vec![c(1, 0, 4), c(2, 4, 4)];
        v[1].src_in = 2 * HNS;
        v[1].src_out = 6 * HNS;
        let d = roll_edit(&mut v, 1, 2, -HNS, Some(10 * HNS), Some(10 * HNS));
        assert_eq!(d, -HNS);
        assert_eq!(v[0].end(), 3 * HNS);
        assert_eq!((v[1].start, v[1].src_in, v[1].end()), (3 * HNS, HNS, 8 * HNS));
        // right clip can't reveal before its source start
        let d = roll_edit(&mut v, 1, 2, -5 * HNS, Some(10 * HNS), Some(10 * HNS));
        assert_eq!(d, -HNS);
    }

    #[test]
    fn rate_stretch_changes_speed() {
        let mut v = vec![c(1, 0, 4)];
        rate_stretch(&mut v, 1, false, 4 * HNS);
        assert!((v[0].speed - 0.5).abs() < 1e-3);
        assert_eq!(v[0].dur(), 8 * HNS);
    }

    #[test]
    fn slip_and_slide() {
        let mut v = vec![c(1, 0, 4), c(2, 4, 4), c(3, 8, 4)];
        v[1].src_in = 2 * HNS;
        v[1].src_out = 6 * HNS;
        let d = slip(&mut v, 2, -5 * HNS, Some(10 * HNS));
        assert_eq!(d, -2 * HNS);
        assert_eq!((v[1].src_in, v[1].start), (0, 4 * HNS));
        // slide the middle clip 1 s right: left neighbour grows, right one shrinks
        v[2].src_in = 2 * HNS;
        v[2].src_out = 6 * HNS;
        let d = slide(&mut v, 2, HNS, Some(10 * HNS));
        assert_eq!(d, HNS);
        assert_eq!(v[0].end(), 5 * HNS);
        assert_eq!(v[1].start, 5 * HNS);
        assert_eq!((v[2].start, v[2].dur()), (9 * HNS, 3 * HNS));
    }
}
