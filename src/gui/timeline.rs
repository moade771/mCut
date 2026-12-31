//! The timeline: drawing (track headers, tracks, ruler, clips with thumbnails and
//! waveforms, markers, In / Out, playhead) and mouse editing with the editing tools:
//! selection, track select forward, ripple, rolling, rate stretch, razor, slip, slide,
//! hand and type; plus dropping media from the bin, moving clips between tracks,
//! track height and vertical scrolling, panel splitters and snapping.

use tiny_skia::{PathBuilder, Rect};

use super::*;
use crate::media::MediaKind;
use crate::ui::{Align, Canvas, Font, rgb, rgba, solid, vgrad};

/// Gap between tracks, and between the video and audio sections.
const ROW_GAP: f32 = 2.0;
const SECTION_GAP: f32 = 6.0;

// ------------------------------------------------------------------ geometry

/// Lane rectangles of all tracks in screen order (scrolled; may be off-screen).
/// Room above the top video track and below the last audio track: drop a file there
/// to put it on a new track.
const TOP_PAD: f32 = 30.0;
const BOTTOM_PAD: f32 = 40.0;
/// `over` track values meaning "a new video track" / "a new audio track".
pub(super) const NEW_VTRACK: usize = usize::MAX - 7;
pub(super) const NEW_ATRACK: usize = usize::MAX - 8;

pub(super) fn rows(a: &App) -> Vec<(usize, R)> {
    let l = &a.lay.lanes;
    let mut y = l.y - a.vscroll + TOP_PAD;
    let mut prev_kind = None;
    let mut v = Vec::new();
    for tr in display_order(&a.tracks) {
        let t = &a.tracks[tr];
        if prev_kind == Some(TrackKind::Video) && t.kind == TrackKind::Audio {
            y += SECTION_GAP;
        }
        prev_kind = Some(t.kind);
        v.push((tr, R::new(l.x, y, l.w, t.height)));
        y += t.height + ROW_GAP;
    }
    v
}

fn content_h(a: &App) -> f32 {
    let r = rows(a);
    r.last().map_or(0.0, |(_, r)| r.y + r.h + a.vscroll - a.lay.lanes.y) + BOTTOM_PAD
}

/// Where something dropped at (x, y) goes: (time, track). Above the top track or below
/// the last one means a new video / audio track.
pub(super) fn drop_target(a: &mut App, x: f32, y: f32) -> Option<(i64, Option<usize>)> {
    if !a.lay.tl_area.contains(x, y) || x < a.lay.lane_x || y < a.lay.lanes.y {
        return None;
    }
    let tm = a.x_to_t(x).max(0);
    let tm = snap_t(a, tm, &[]);
    let r = rows(a);
    let tr = track_at(a, y).or_else(|| {
        let first = r.first()?.1;
        let last = r.last()?.1;
        if y < first.y {
            Some(NEW_VTRACK)
        } else if y >= last.y + last.h {
            Some(NEW_ATRACK)
        } else {
            None
        }
    });
    Some((tm, tr))
}

pub(super) fn clamp_vscroll(a: &mut App) {
    let max = (content_h(a) - a.lay.lanes.h + 4.0).max(0.0);
    a.vscroll = a.vscroll.clamp(0.0, max);
}

pub(super) fn row_rect(a: &App, tr: usize) -> Option<R> {
    rows(a).into_iter().find(|(t, _)| *t == tr).map(|(_, r)| r)
}

pub(super) fn track_at(a: &App, y: f32) -> Option<usize> {
    if y < a.lay.lanes.y || y >= a.lay.lanes.y + a.lay.lanes.h {
        return None;
    }
    rows(a).into_iter().find(|(_, r)| y >= r.y && y < r.y + r.h + ROW_GAP).map(|(t, _)| t)
}

fn kind_of(a: &App, tr: usize) -> TrackKind {
    a.tracks.get(tr).map_or(TrackKind::Video, |t| t.kind)
}

fn locked(a: &App, tr: usize) -> bool {
    a.tracks.get(tr).is_some_and(|t| t.locked)
}

/// Track header buttons: (target box, lock, eye / mute, solo).
fn header_buttons(a: &App, row: R) -> [R; 4] {
    let x = a.lay.head.x;
    let y = row.y + 4.0;
    [R::new(x + 3.0, y, 28.0, 18.0), R::new(x + 34.0, y, 20.0, 18.0), R::new(x + 56.0, y, 20.0, 18.0), R::new(x + 78.0, y, 20.0, 18.0)]
}

pub(super) fn keep_visible(a: &mut App, tm: i64) {
    let x = a.t_to_x(tm);
    if x > a.lay.lane_x + a.lay.lane_w - 12.0 {
        a.scroll = tm - a.view_len() / 10;
        invalidate_parts(a, false, true);
    } else if x < a.lay.lane_x {
        a.scroll = (tm - a.view_len() / 10).max(0);
        invalidate_parts(a, false, true);
    }
}

// ------------------------------------------------------------------ snapping

pub(super) fn snap_points(a: &App, skip: &[u32]) -> Vec<i64> {
    let mut v = vec![0, a.playhead];
    for c in a.clips.iter().filter(|c| !skip.contains(&c.id)) {
        v.push(c.start);
        v.push(c.end());
    }
    v.extend(a.markers.iter().copied());
    v.extend(a.mark_in);
    v.extend(a.mark_out);
    v
}

/// The nearest small tick of the ruler at the current zoom (the snapping grid).
pub(super) fn grid_t(a: &App, tm: i64) -> i64 {
    grid_of(tm, a.zoom, a.fps())
}

/// The nearest small ruler tick to `tm` at `zoom` (px per second) and `fps`.
pub(super) fn grid_of(tm: i64, zoom: f32, fps: u32) -> i64 {
    let (_, minor) = ruler_steps(zoom, fps);
    let step = frame_time(minor, fps).max(1);
    // Nearest multiple of `minor` frames, computed in frames so it lands on a tick exactly.
    let n = frame_of(tm.max(0) + step / 2, fps).div_euclid(minor) * minor;
    frame_time(n, fps)
}

/// Snap a time (when snapping is on): to an edit point (clip edge, playhead, marker,
/// In / Out) within 8 px, else to the ruler's grid at this zoom.
pub(super) fn snap_t(a: &mut App, tm: i64, skip: &[u32]) -> i64 {
    a.snap_line = None;
    if !a.s.snap {
        return tm;
    }
    let thr = (8.0 / a.zoom * HNS as f32) as i64;
    let best = snap_points(a, skip).into_iter().filter(|p| (p - tm).abs() <= thr).min_by_key(|p| (p - tm).abs());
    if let Some(p) = best {
        a.snap_line = Some(p);
        return p;
    }
    grid_t(a, tm)
}

/// Where `snap_t` would put `tm`, without showing the snap line (hover previews).
pub(super) fn snap_preview(a: &App, tm: i64) -> i64 {
    if !a.s.snap {
        return tm;
    }
    let thr = (8.0 / a.zoom * HNS as f32) as i64;
    snap_points(a, &[]).into_iter().filter(|p| (p - tm).abs() <= thr).min_by_key(|p| (p - tm).abs()).unwrap_or_else(|| grid_t(a, tm))
}

/// Snap a span [s, s + d) by either edge.
pub(super) fn snap_span(a: &mut App, s: i64, d: i64, skip: &[u32]) -> i64 {
    a.snap_line = None;
    if !a.s.snap {
        return s;
    }
    let thr = (8.0 / a.zoom * HNS as f32) as i64;
    let mut best: Option<(i64, i64)> = None;
    for p in snap_points(a, skip) {
        for edge in [s, s + d] {
            let dl = p - edge;
            if dl.abs() <= thr && best.is_none_or(|b| dl.abs() < b.0.abs()) {
                best = Some((dl, p));
            }
        }
    }
    if let Some((dl, p)) = best {
        a.snap_line = Some(p);
        return s + dl;
    }
    // No edit point near: the clip's start goes on the ruler's grid.
    grid_t(a, s)
}

// ------------------------------------------------------------------ drawing

fn clip_colors(a: &App, c: &Clip) -> (tiny_skia::Color, tiny_skia::Color) {
    if let Some(g) = &c.drawn {
        let col = g.color;
        let (r, gg, b) = ((col >> 16) as u8, (col >> 8) as u8, col as u8);
        let mix = |v: u8, k: f32| (v as f32 * k + 60.0 * (1.0 - k)) as u8;
        (rgb(mix(r, 0.7), mix(gg, 0.7), mix(b, 0.7)), rgb(mix(r, 0.4), mix(gg, 0.4), mix(b, 0.4)))
    } else if c.is_adjust() {
        (rgb(200, 150, 70), rgb(130, 86, 30))
    } else if c.is_title() {
        (rgb(150, 90, 214), rgb(82, 40, 136))
    } else if kind_of(a, c.track) == TrackKind::Audio {
        (rgb(60, 160, 90), rgb(24, 90, 48))
    } else {
        (rgb(70, 124, 200), rgb(30, 62, 120))
    }
}

fn draw_wave(a: &App, cv: &mut Canvas, wave: &[u8], c: &Clip, area: R, col: tiny_skia::Color) {
    if wave.is_empty() || area.w < 1.0 {
        return;
    }
    let mut pb = PathBuilder::new();
    let gain = c.volume.v.min(1.6);
    let mut x = area.x;
    while x < area.x + area.w {
        let tm = a.x_to_t(x + 1.0);
        let idx = (c.src_at(tm) / (HNS / 100)).max(0) as usize;
        if let Some(&v) = wave.get(idx) {
            let h = ((v as f32 / 255.0) * gain * c.fade_gain(tm)).min(1.0) * area.h;
            if h >= 0.5 {
                if let Some(r) = Rect::from_xywh(x, area.y + (area.h - h) / 2.0, 1.6, h) {
                    pb.push_rect(r);
                }
            }
        }
        x += 2.0;
    }
    cv.fill(&pb.finish(), &solid(col));
}

fn draw_clip(a: &mut App, cv: &mut Canvas, c: &Clip, row: R, ghost: bool, missing: &mut Vec<crate::heads::Want>) {
    let (x0, x1) = (a.t_to_x(c.start), a.t_to_x(c.end()));
    let (vx0, vx1) = (x0.max(a.lay.lane_x), x1.min(a.lay.lane_x + a.lay.lane_w));
    if vx1 <= vx0 + 0.5 {
        return;
    }
    let r = R::new(vx0, row.y + 2.0, vx1 - vx0, row.h - 4.0);
    let (top, bot) = clip_colors(a, c);
    let shape = ui::rrect(r.x, r.y, r.w, r.h, 4.0);
    let flat = ui::th().flat;
    if flat {
        // Modern themes: one plain colour, between the two of the glossy ones.
        let mid = |a: f32, b: f32| (a + b) / 2.0;
        let col = tiny_skia::Color::from_rgba(mid(top.red(), bot.red()), mid(top.green(), bot.green()), mid(top.blue(), bot.blue()), 1.0).unwrap_or(top);
        cv.fill(&shape, &solid(col));
    } else {
        cv.fill(&shape, &ui::paint(vgrad(r.y, r.y + r.h, &[(0.0, top), (1.0, bot)])));
    }
    let m = a.media.get(c.media).cloned();
    let audio = kind_of(a, c.track) == TrackKind::Audio;
    if audio {
        if let Some(w) = m.as_ref().and_then(|m| m.wave.lock().ok()) {
            draw_wave(a, cv, &w, c, R::new(r.x + 1.0, r.y + 14.0, r.w - 2.0, r.h - 16.0), rgba(190, 255, 200, 220));
        }
    } else if !c.is_generated() {
        // Only the clip's first frame, at its start.
        let th_h = r.h - 2.0;
        let size = m.as_ref().and_then(|m| m.thumb.get()).map(|f| (f.w as f32, f.h.max(1) as f32));
        if let Some(th_w) = size.map(|(w, h)| th_h * w / h).filter(|w| x0 + 1.0 + w > r.x) {
            if let Some(pm) = a.head(c, missing).cloned() {
                let (ax0, ax1) = (r.x + 1.0, (x0 + 1.0 + th_w).min(r.x + r.w - 1.0));
                if ax1 > ax0 {
                    cv.image(&pm, R::new(ax0, r.y + 1.0, ax1 - ax0, th_h), R::new(x0 + 1.0, r.y + 1.0, th_w, th_h));
                }
            }
        }
    }
    if !flat {
        cv.fill(&ui::rrect(r.x + 1.0, r.y + 1.0, r.w - 2.0, (r.h * 0.4).min(14.0), 3.0), &solid(rgba(255, 255, 255, 34)));
    }
    let fade_tri = |cv: &mut Canvas, from: f32, to: f32| {
        let mut pb = PathBuilder::new();
        pb.move_to(from, r.y + 1.0);
        pb.line_to(to, r.y + 1.0);
        pb.line_to(from, r.y + r.h * 0.6);
        pb.close();
        cv.fill(&pb.finish(), &solid(rgba(0, 0, 0, 110)));
    };
    if c.fade_in > 0.0 && x0 >= a.lay.lane_x {
        fade_tri(cv, x0 + 1.0, (x0 + c.fade_in * a.zoom).min(x1));
    }
    if c.fade_out > 0.0 && x1 <= a.lay.lane_x + a.lay.lane_w {
        fade_tri(cv, x1 - 1.0, (x1 - c.fade_out * a.zoom).max(x0));
    }
    let mut name = if let Some(g) = &c.drawn {
        if g.mode == 1 { t("shape_blur").to_string() } else { t(["shape_solid", "shape_rect", "shape_ellipse"][g.shape.min(2) as usize]).to_string() }
    } else if c.is_adjust() {
        t("adjust_name").to_string()
    } else if c.is_title() {
        format!("T  {}", c.text.replace('\n', " "))
    } else {
        m.as_ref().map(|m| m.name.clone()).unwrap_or_default()
    };
    if c.remapped() {
        name = format!("\u{23F1} {name}");
    }
    if (c.speed - 1.0).abs() > 1e-3 {
        name = format!("{:.2}x  {name}", c.speed).replace(".00x", "x");
    }
    if c.link != 0 && !c.is_generated() {
        name = format!("{name}  [{}]", if audio { "A" } else { "V" });
    }
    if c.muted {
        name = format!("\u{1F507} {name}");
    }
    if r.w > 18.0 {
        cv.text(R::new(r.x + 6.0, r.y + 1.0, r.w - 10.0, 16.0), name, 0xFFFFFF, Font::Small, Align::Left, true);
    }
    if !c.fx.is_empty() && r.w > 30.0 {
        let b = R::new(r.x + r.w - 22.0, r.y + 2.0, 18.0, 12.0);
        let on = c.fx.iter().any(|f| f.on);
        cv.fill(&ui::rrect(b.x, b.y, b.w, b.h, 2.5), &solid(if on { rgba(150, 110, 240, 230) } else { rgba(90, 90, 100, 200) }));
        cv.text(b, "fx", 0xFFFFFF, Font::Small, Align::Center, false);
    }
    if !ghost && fxpanel::target_clip(a).is_some_and(|t| t.id == c.id) {
        let y = r.y + r.h - 6.0;
        for k in fxpanel::key_times(c) {
            let x = a.t_to_x(k);
            if x < r.x || x > r.x + r.w {
                continue;
            }
            let mut pb = PathBuilder::new();
            pb.move_to(x, y - 4.0);
            pb.line_to(x + 4.0, y);
            pb.line_to(x, y + 4.0);
            pb.line_to(x - 4.0, y);
            pb.close();
            let p = pb.finish();
            cv.fill(&p, &solid(rgb(255, 255, 255)));
            cv.stroke(&p, &solid(rgba(0, 0, 0, 200)), 1.0);
        }
    }
    if a.tracks.get(c.track).is_some_and(|t| t.off) {
        cv.fill(&shape, &solid(rgba(0, 0, 0, 120)));
    }
    let sel = a.sel.contains(&c.id);
    if ghost {
        cv.stroke(&shape, &solid(rgba(255, 255, 255, 200)), 1.5);
    } else if sel {
        cv.stroke(&shape, &solid(rgb(255, 206, 70)), 2.0);
    } else {
        cv.stroke(&shape, &solid(rgba(0, 0, 0, 170)), 1.0);
    }
}

/// Start time of frame `n` at `fps`, rounded up to the next 100 ns unit so that
/// `frame_of(frame_time(n)) == n` always holds.
pub(super) fn frame_time(n: i64, fps: u32) -> i64 {
    let f = fps.max(1) as i128;
    (n as i128 * HNS as i128 + f - 1).div_euclid(f) as i64
}

/// The frame at or before time `tm`.
pub(super) fn frame_of(tm: i64, fps: u32) -> i64 {
    (tm as i128 * fps.max(1) as i128).div_euclid(HNS as i128) as i64
}

/// Ruler spacing in frames: (labelled ticks, small ticks). Labels at least ~90 px apart,
/// small ticks at least ~7 px, both whole frames, and steps that divide evenly (frames,
/// then seconds, then minutes).
pub(super) fn ruler_steps(zoom: f32, fps: u32) -> (i64, i64) {
    let fps = fps.max(1) as i64;
    let frame_px = zoom as f64 / fps as f64;
    let mut majors: Vec<i64> = [1i64, 2, 3, 5, 10, 15].into_iter().filter(|f| *f < fps && fps % f == 0).collect();
    if fps > 60 {
        majors.extend([30i64, 60].into_iter().filter(|f| *f < fps && fps % f == 0));
    }
    majors.extend([1i64, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200].iter().map(|s| s * fps));
    let major = majors.iter().copied().find(|m| *m as f64 * frame_px >= 90.0).unwrap_or(7200 * fps);
    // The finest even division of the labelled step that's still readable.
    let minor = [10i64, 5, 4, 2, 1]
        .into_iter()
        .filter(|d| major % d == 0)
        .map(|d| major / d)
        .find(|m| *m as f64 * frame_px >= 7.0)
        .unwrap_or(major);
    (major, minor)
}

#[cfg(test)]
mod ruler_tests {
    use super::*;

    #[test]
    fn ruler_steps_are_whole_frames_and_readable() {
        for fps in [24u32, 25, 30, 50, 60, 120] {
            for zoom in [0.3f32, 2.0, 10.0, 40.0, 100.0, 400.0, 2000.0, 8000.0] {
                let (major, minor) = ruler_steps(zoom, fps);
                let px = |f: i64| f as f32 * zoom / fps as f32;
                assert!(major % minor == 0, "{fps} fps zoom {zoom}: {major} / {minor}");
                assert!(px(major) >= 89.0 || major >= 7200 * fps as i64, "labels too close: {fps} fps zoom {zoom}");
                assert!(px(minor) >= 6.9 || minor == major, "ticks too close: {fps} fps zoom {zoom}");
            }
        }
        // Frame times are exact (no drift): frame 30 at 30 fps is exactly 1 s.
        assert_eq!(frame_time(30, 30), HNS);
        for fps in [24u32, 25, 30, 60, 120] {
            for n in [0i64, 1, 2, 29, 31, 12345, 99999] {
                assert_eq!(frame_of(frame_time(n, fps), fps), n, "{fps} fps frame {n}");
            }
        }
        assert_eq!(ruler_label(30 * 62 + 7, 15, 30), "1:02:07");
        assert_eq!(ruler_label(120 * 62 + 7, 15, 120), "1:02:007");
        // The snapping grid is the ruler's small ticks: every result is on a tick, the
        // nearest one.
        for (zoom, fps) in [(30.0f32, 30u32), (400.0, 25), (2000.0, 60), (3.0, 24), (400.0, 120)] {
            let (_, minor) = ruler_steps(zoom, fps);
            let step = minor as f64 * HNS as f64 / fps as f64;
            for tm in [0i64, 1, 1234567, 33_333_333, 987_654_321] {
                let g = grid_of(tm, zoom, fps);
                let n = frame_of(g, fps);
                assert_eq!(n % minor, 0, "zoom {zoom} fps {fps}: {g} is not on a tick");
                assert!((g - tm).abs() as f64 <= step / 2.0 + 1.0, "zoom {zoom} fps {fps}: {tm} -> {g}");
            }
        }
        assert_eq!(ruler_label(25 * 3725, 25 * 60, 25), "1:02:05");
    }
}

/// A ruler label for frame `n`: seconds (m:ss or h:mm:ss), plus the frame when the
/// labelled step is shorter than a second.
pub(super) fn ruler_label(n: i64, major: i64, fps: u32) -> String {
    let fps = fps.max(1) as i64;
    let s = n.div_euclid(fps);
    let f = n.rem_euclid(fps);
    let base = if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) };
    let digits = if fps > 100 { 3 } else { 2 };
    if major < fps { format!("{base}:{f:0digits$}") } else { base }
}

/// `x` moved to the middle of a screen pixel, so 1-pixel lines are sharp and the ruler
/// ticks, playhead and clip edges line up exactly.
pub(super) fn crisp(a: &App, x: f32) -> f32 {
    let s = a.scale.max(0.5);
    ((x * s).floor() + 0.5) / s
}

/// Small toggle in a track header: lit when `on`.
fn head_toggle(cv: &mut Canvas, r: R, on: bool, glyph: &str, on_col: tiny_skia::Color) {
    let th = th();
    let shape = ui::rrect(r.x, r.y, r.w, r.h, 3.0);
    if on {
        cv.fill(&shape, &solid(on_col));
    } else {
        cv.stroke(&shape, &solid(rgba(128, 128, 140, 120)), 1.0);
    }
    let col = if on { 0x101010 } else { th.dim };
    cv.text(r, glyph, col, Font::Small, Align::Center, false);
}

/// Lock / eye glyphs drawn as shapes (text has no good symbols for them).
fn lock_glyph(cv: &mut Canvas, r: R, on: bool) {
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let col = if on { rgb(16, 16, 16) } else { rgba(170, 170, 182, 220) };
    if on {
        cv.fill(&ui::rrect(r.x, r.y, r.w, r.h, 3.0), &solid(rgb(240, 180, 60)));
    } else {
        cv.stroke(&ui::rrect(r.x, r.y, r.w, r.h, 3.0), &solid(rgba(128, 128, 140, 120)), 1.0);
    }
    cv.fill(&ui::rrect(cx - 4.5, cy - 1.0, 9.0, 6.5, 1.0), &solid(col));
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 3.0, cy - 1.0);
    pb.line_to(cx - 3.0, cy - 3.5);
    pb.quad_to(cx, cy - 7.0, cx + 3.0, cy - 3.5);
    if on {
        pb.line_to(cx + 3.0, cy - 1.0);
    }
    cv.stroke(&pb.finish(), &solid(col), 1.4);
}

fn eye_glyph(cv: &mut Canvas, r: R, shown: bool) {
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let col = rgba(200, 200, 212, 230);
    cv.stroke(&ui::rrect(r.x, r.y, r.w, r.h, 3.0), &solid(rgba(128, 128, 140, 120)), 1.0);
    let mut pb = PathBuilder::new();
    pb.move_to(cx - 6.0, cy);
    pb.quad_to(cx, cy - 6.0, cx + 6.0, cy);
    pb.quad_to(cx, cy + 6.0, cx - 6.0, cy);
    pb.close();
    cv.stroke(&pb.finish(), &solid(col), 1.2);
    cv.fill(&PathBuilder::from_circle(cx, cy, 1.8), &solid(col));
    if !shown {
        let mut pb = PathBuilder::new();
        pb.move_to(cx - 6.0, cy + 5.0);
        pb.line_to(cx + 6.0, cy - 5.0);
        cv.stroke(&pb.finish(), &solid(rgb(255, 90, 80)), 1.8);
    }
}

/// The timeline panel without the playhead (that's `overlay`, redrawn every frame).
pub(super) fn draw(a: &mut App, cv: &mut Canvas) {
    let _t = crate::prof::time("ui.timeline_draw");
    let th = th();
    let tl = a.lay.tl;
    clamp_vscroll(a);
    cv.panel(tl, "", None);
    cv.tab(R::new(tl.x + 4.0, tl.y + 2.0, 110.0, 24.0), true, false);
    cv.icon(&a.ic.tr_film, tl.x + 12.0, tl.y + 6.0);
    cv.text(R::new(tl.x + 34.0, tl.y + 2.0, 80.0, 24.0), t("tab_timeline"), th.head, Font::Bold, Align::Left, false);
    let lanes = a.lay.lanes;
    cv.set_clip(Some(R::new(a.lay.head.x, lanes.y, a.lay.vbar.x + a.lay.vbar.w - a.lay.head.x, lanes.h)));
    let rows = rows(a);
    let t_heads = crate::prof::time("ui.tl.headers");
    for (tr, r) in &rows {
        if r.y + r.h < lanes.y || r.y > lanes.y + lanes.h {
            continue;
        }
        let info = a.tracks[*tr].clone();
        let hr = R::new(a.lay.head.x, r.y, a.lay.head.w, r.h);
        cv.button(hr, false, false, false, true);
        let b = header_buttons(a, *r);
        let target = if info.kind == TrackKind::Video { a.target_v == *tr } else { a.target_a == *tr };
        let tcol = if info.kind == TrackKind::Video { rgb(90, 150, 230) } else { rgb(80, 190, 110) };
        head_toggle(cv, b[0], target, &track_name(&a.tracks, *tr), tcol);
        lock_glyph(cv, b[1], info.locked);
        if info.kind == TrackKind::Video {
            eye_glyph(cv, b[2], !info.off);
        } else {
            head_toggle(cv, b[2], info.off, "M", rgb(240, 90, 80));
            head_toggle(cv, b[3], info.solo, "S", rgb(240, 200, 60));
        }
        cv.field(*r, false);
        if info.locked {
            let mut pb = PathBuilder::new();
            let mut x = r.x - r.h;
            while x < r.x + r.w {
                pb.move_to(x, r.y + r.h);
                pb.line_to(x + r.h, r.y);
                x += 12.0;
            }
            cv.stroke(&pb.finish(), &solid(rgba(128, 128, 140, 40)), 1.0);
        }
    }
    // In / Out shading across the tracks
    if let Some((i, o)) = a.export_range() {
        let (x0, x1) = (a.t_to_x(i).max(a.lay.lane_x), a.t_to_x(o).min(a.lay.lane_x + a.lay.lane_w));
        if x1 > x0 {
            cv.rect(R::new(x0, lanes.y, x1 - x0, lanes.h), &solid(rgba(90, 160, 235, 20)));
        }
    }
    drop(t_heads);
    let t_clips = crate::prof::time("ui.tl.clips");
    // clips (selected last so their outline is on top)
    a.take_heads();
    let mut missing = Vec::new();
    let mut order: Vec<Clip> = a.clips.clone();
    order.sort_by_key(|c| a.sel.contains(&c.id));
    for c in &order {
        if let Some(r) = rows.iter().find(|(t, _)| *t == c.track).map(|(_, r)| *r) {
            if r.y + r.h >= lanes.y && r.y <= lanes.y + lanes.h {
                draw_clip(a, cv, c, r, false, &mut missing);
            }
        }
    }
    // While a clip's start is being dragged it changes all the time: read it when let go.
    if !matches!(a.drag, Some(Drag::Trim { .. } | Drag::Shift { .. })) {
        a.head_reader.want(missing);
    }
    drop(t_clips);
    // transitions
    for (id, r) in fxpanel::trans_rects(a) {
        if r.x + r.w < a.lay.lane_x || r.x > a.lay.lane_x + a.lay.lane_w || r.y + r.h < lanes.y || r.y > lanes.y + lanes.h {
            continue;
        }
        let shape = ui::rrect(r.x, r.y, r.w, r.h, 3.0);
        cv.fill(&shape, &solid(rgba(110, 150, 235, 215)));
        let mut pb = PathBuilder::new();
        pb.move_to(r.x + 1.0, r.y + r.h - 1.0);
        pb.line_to(r.x + r.w - 1.0, r.y + 1.0);
        cv.stroke(&pb.finish(), &solid(rgba(255, 255, 255, 120)), 1.0);
        if r.w > 44.0 {
            let name = find(&a.clips, id).and_then(|i| a.clips[i].tin.as_ref()).map(|t| t.name.clone()).unwrap_or_default();
            cv.text(R::new(r.x + 4.0, r.y, r.w - 8.0, r.h), name, 0xFFFFFF, Font::Small, Align::Left, true);
        }
        if a.sel_trans == Some(id) {
            cv.stroke(&shape, &solid(rgb(255, 206, 70)), 2.0);
        } else {
            cv.stroke(&shape, &solid(rgba(0, 0, 0, 170)), 1.0);
        }
    }
    // where a dragged effect / transition would go
    if let Some(Drag::Fx { active: true, over: Some(id), transition, .. }) = &a.drag {
        if let Some(i) = find(&a.clips, *id) {
            let c = a.clips[i].clone();
            if let Some(row) = row_rect(a, c.track) {
                let r = if *transition {
                    let x = a.t_to_x(c.start);
                    R::new(x - 0.4 * a.zoom, row.y + 2.0, 0.8 * a.zoom, row.h - 4.0)
                } else {
                    R::new(a.t_to_x(c.start), row.y + 2.0, a.t_to_x(c.end()) - a.t_to_x(c.start), row.h - 4.0)
                };
                cv.stroke(&ui::rrect(r.x, r.y, r.w, r.h, 4.0), &solid(rgb(150, 120, 255)), 2.5);
            }
        }
    }
    // ghost of a file being dragged in from the media bin
    if let Some(Drag::Media { idx, active: true, over: Some((at, vtr)), .. }) = &a.drag {
        let (idx, at, vtr) = (*idx, *at, *vtr);
        if let Some(info) = a.media.get(idx).and_then(|m| m.info.get()).cloned() {
            let len = if info.kind == MediaKind::Image { a.still_len() } else { info.duration };
            let (vt, at_) = drop_tracks(a, info.kind, info.has_audio, vtr);
            for tr in [vt, at_].into_iter().flatten() {
                if let Some(r) = row_rect(a, tr) {
                    let g = Clip::new(0, tr, idx, at, 0, len);
                    draw_clip(a, cv, &g, r, true, &mut Vec::new());
                }
            }
        }
    }
    // The keyframe panel, over the tracks above the selected clip.
    graph::draw(a, cv);
    cv.set_clip(None);
    // ruler
    let ruler = a.lay.ruler;
    if th.flat {
        cv.rect(ruler, &solid(if th.dark { rgba(255, 255, 255, 8) } else { rgba(0, 0, 0, 10) }));
    } else {
        cv.rect(ruler, &ui::paint(vgrad(ruler.y, ruler.y + ruler.h, &[(0.0, rgba(255, 255, 255, if th.dark { 26 } else { 160 })), (1.0, rgba(0, 0, 0, 30))])));
    }
    if let Some((i, o)) = a.export_range().or(a.mark_in.map(|i| (i, i)).filter(|_| a.mark_out.is_none())) {
        let (x0, x1) = (a.t_to_x(i).max(a.lay.lane_x), a.t_to_x(o).min(a.lay.lane_x + a.lay.lane_w));
        if x1 > x0 {
            cv.rect(R::new(x0, ruler.y, x1 - x0, ruler.h), &solid(rgba(90, 160, 235, 90)));
        }
        for m in [a.mark_in, a.mark_out].into_iter().flatten() {
            let x = a.t_to_x(m);
            if (a.lay.lane_x..=a.lay.lane_x + a.lay.lane_w).contains(&x) {
                cv.rect(R::new(x - 1.0, ruler.y, 2.0, ruler.h), &solid(rgb(90, 160, 235)));
            }
        }
    }
    // Ticks on whole frames: tall + label every `major` frames, medium at half way,
    // small every `minor` frames. Each tick is computed from its frame number (no
    // adding up of rounded steps), on a pixel centre.
    let fps = a.fps();
    let (major, minor) = ruler_steps(a.zoom, fps);
    let px = 1.0 / a.scale.max(0.5);
    let lane_end = a.lay.lane_x + a.lay.lane_w;
    let first = frame_of(a.x_to_t(a.lay.lane_x - 1.0).max(0), fps);
    let mut n = first.div_euclid(minor) * minor;
    let (mut small, mut big) = (PathBuilder::new(), PathBuilder::new());
    let base = ruler.y + ruler.h;
    let mut labels: Vec<(f32, i64)> = Vec::new();
    loop {
        let x = a.t_to_x(frame_time(n, fps));
        if x > lane_end + 1.0 {
            break;
        }
        if x >= a.lay.lane_x - 0.5 && n >= 0 {
            let xc = crisp(a, x);
            let (h, pb) = if n % major == 0 {
                labels.push((xc, n));
                (ruler.h * 0.5, &mut big)
            } else if major % 2 == 0 && n % (major / 2) == 0 {
                (ruler.h * 0.3, &mut small)
            } else {
                (ruler.h * 0.18, &mut small)
            };
            if let Some(r) = Rect::from_xywh(xc - px / 2.0, base - h, px, h) {
                pb.push_rect(r);
            }
        }
        n += minor;
    }
    cv.fill(&small.finish(), &solid(rgba(150, 160, 175, 150)));
    cv.fill(&big.finish(), &solid(rgba(190, 198, 210, 230)));
    // Labels just right of their tick, in the upper half; the last one may not run
    // past the ruler.
    for (xc, n) in labels {
        let txt = ruler_label(n, major, fps);
        let w = (lane_end - xc - 4.0).min(84.0);
        if w > 12.0 {
            cv.text(R::new(xc + 4.0, ruler.y + 1.0, w, ruler.h * 0.5), txt, th.dim, Font::Small, Align::Left, false);
        }
    }
    for m in a.markers.clone() {
        let x = a.t_to_x(m);
        if (a.lay.lane_x..=a.lay.lane_x + a.lay.lane_w).contains(&x) {
            let mut pb = PathBuilder::new();
            pb.move_to(x - 5.0, ruler.y + 2.0);
            pb.line_to(x + 5.0, ruler.y + 2.0);
            pb.line_to(x, ruler.y + 10.0);
            pb.close();
            cv.fill(&pb.finish(), &solid(rgb(90, 220, 120)));
        }
    }
    // Razor: a red line where a click would cut (across the linked clips too).
    if let (Tool::Razor, Some((rt, ry)), None) = (a.tool, a.razor_at.filter(|(rt, ry)| !graph::contains(a, a.t_to_x(*rt), *ry)), a.drag.as_ref()) {
        let rx = a.t_to_x(rt);
        if let Some((i, _)) = clip_hit(a, rx, ry) {
            let c = &a.clips[i];
            let alt = keys().2;
            let cut: Vec<usize> = if a.s.linked && !alt && c.link != 0 {
                a.clips.iter().filter(|o| o.link == c.link && o.start < rt && o.end() > rt).map(|o| o.track).collect()
            } else {
                vec![c.track]
            };
            for (tr, r) in rows.iter().copied() {
                if cut.contains(&tr) && r.y + r.h > lanes.y && r.y < lanes.y + lanes.h {
                    let y0 = r.y.max(lanes.y);
                    let y1 = (r.y + r.h).min(lanes.y + lanes.h);
                    cv.rect(R::new(rx - 1.0, y0, 2.0, y1 - y0), &solid(rgb(255, 70, 60)));
                }
            }
        }
    }
    if let Some(sx) = a.snap_line.map(|s| a.t_to_x(s)) {
        if (a.lay.lane_x..=a.lay.lane_x + a.lay.lane_w).contains(&sx) && a.drag.is_some() {
            cv.rect(R::new(sx - 0.5, ruler.y, 1.5, lanes.y + lanes.h - ruler.y), &solid(rgb(255, 214, 70)));
        }
    }
    draw_meter_scale(a, cv);
    // scroll bars
    let bar_bg = solid(rgba(0, 0, 0, if th.dark { 70 } else { 30 }));
    let hs = a.lay.hscroll;
    cv.fill(&ui::rrect(hs.x, hs.y, hs.w, hs.h, 5.0), &bar_bg);
    let (tx, tw) = scroll_thumb(a);
    let hot = a.hover == Some(W::HScroll) || matches!(a.drag, Some(Drag::HScroll { .. }));
    let thumb = |hot: bool| solid(if hot { rgba(120, 180, 250, 230) } else { rgba(140, 150, 170, 170) });
    cv.fill(&ui::rrect(tx, hs.y + 1.0, tw, hs.h - 2.0, 4.0), &thumb(hot));
    if let Some((ty, thh)) = vscroll_thumb(a) {
        let vb = a.lay.vbar;
        cv.fill(&ui::rrect(vb.x, vb.y, vb.w, vb.h, 4.0), &bar_bg);
        cv.fill(&ui::rrect(vb.x + 1.0, ty, vb.w - 2.0, thh, 3.0), &thumb(matches!(a.drag, Some(Drag::VScroll { .. }))));
    }
}

/// Level in dB shown at the bottom of the meters.
const METER_FLOOR: f32 = -48.0;

fn meter_y(m: R, level: f32) -> f32 {
    let db = if level > 1e-5 { 20.0 * level.log10() } else { METER_FLOOR };
    let f = ((db - METER_FLOOR) / -METER_FLOOR).clamp(0.0, 1.0);
    m.y + 14.0 + (m.h - 18.0) * (1.0 - f)
}

/// The meters' scale (static part, cached with the panel).
fn draw_meter_scale(a: &App, cv: &mut Canvas) {
    let th = th();
    let m = a.lay.meter;
    cv.fill(&ui::rrect(m.x, m.y + 12.0, m.w, m.h - 14.0, 3.0), &solid(rgba(0, 0, 0, if th.dark { 110 } else { 50 })));
    cv.text(R::new(m.x - 4.0, m.y - 2.0, m.w + 8.0, 14.0), "dB", th.dim, Font::Small, Align::Center, false);
    for db in [0.0f32, -12.0, -24.0, -36.0] {
        let y = meter_y(m, 10f32.powf(db / 20.0));
        cv.rect(R::new(m.x + m.w - 3.0, y, 3.0, 1.0), &solid(rgba(160, 170, 185, 160)));
    }
}

/// The meter bars (every frame while playing).
fn draw_meters(a: &mut App, cv: &mut Canvas) {
    let now = Instant::now();
    let dt = now.duration_since(a.meter_at).as_secs_f32().min(0.2);
    a.meter_at = now;
    if !a.playing {
        // No frames come while stopped, so nothing could fall: clear at once.
        a.meter = [0.0; 2];
        a.meter_peak = [0.0; 2];
    }
    let peaks = if a.playing { crate::audio_out::take_peaks() } else { [0.0; 2] };
    let m = a.lay.meter;
    let bw = (m.w - 8.0) / 2.0;
    for ch in 0..2 {
        // Rise at once, fall about 20 dB per second.
        let fall = a.meter[ch] * 10f32.powf(-20.0 * dt / 20.0);
        a.meter[ch] = peaks[ch].max(fall);
        if a.meter[ch] >= a.meter_peak[ch] || now.duration_since(a.meter_peak_at[ch]).as_secs_f32() > 1.5 {
            a.meter_peak[ch] = a.meter[ch];
            a.meter_peak_at[ch] = now;
        }
        let x = m.x + 2.0 + ch as f32 * (bw + 1.0);
        let bottom = m.y + m.h - 4.0;
        let y = meter_y(m, a.meter[ch]);
        if bottom - y > 0.5 {
            let top = m.y + 14.0;
            if ui::th().flat {
                // Green, then yellow, then red: plain bands.
                let h = bottom - top;
                for (from, to, col) in [(0.0, 0.08, rgb(232, 72, 62)), (0.08, 0.24, rgb(226, 190, 70)), (0.24, 1.0, rgb(62, 172, 96))] {
                    let (y0, y1) = ((top + h * from).max(y), top + h * to);
                    if y1 > y0 {
                        cv.rect(R::new(x, y0, bw, y1 - y0), &solid(col));
                    }
                }
            } else {
                let grad = vgrad(top, bottom, &[(0.0, rgb(240, 70, 60)), (0.12, rgb(240, 200, 60)), (0.3, rgb(90, 210, 110)), (1.0, rgb(40, 150, 80))]);
                cv.rect(R::new(x, y, bw, bottom - y), &ui::paint(grad));
            }
        }
        if a.meter_peak[ch] > 1e-4 {
            let py = meter_y(m, a.meter_peak[ch]);
            let col = if a.meter_peak[ch] >= 0.99 { rgb(255, 60, 50) } else { rgb(230, 230, 235) };
            cv.rect(R::new(x, py, bw, 1.5), &solid(col));
        }
    }
}

/// The playhead (and the timecode in the header corner), drawn over the cached panel.
pub(super) fn overlay(a: &mut App, cv: &mut Canvas) {
    draw_meters(a, cv);
    let ph = if a.playing { a.engine().shared.pos.load(Ordering::Relaxed) } else { a.playhead };
    let th = th();
    let corner = R::new(a.lay.head.x, a.lay.ruler.y, a.lay.head.w, a.lay.ruler.h);
    cv.text(corner, tc(ph, a.fps()), th.accent, Font::Mono, Align::Center, false);
    let x = a.t_to_x(ph);
    if (a.lay.lane_x - 1.0..=a.lay.lane_x + a.lay.lane_w + 1.0).contains(&x) {
        let red = rgb(255, 80, 70);
        let bottom = a.lay.lanes.y + a.lay.lanes.h;
        // On the same pixel centre as the ruler ticks: an odd number of pixels wide.
        let x = crisp(a, x);
        let s = a.scale.max(0.5);
        let half = (((s - 1.0) / 2.0).round().max(0.0) + 0.5) / s;
        cv.rect(R::new(x - half, a.lay.ruler.y, half * 2.0, bottom - a.lay.ruler.y), &solid(red));
        let y = a.lay.ruler.y;
        let mut pb = PathBuilder::new();
        pb.move_to(x - 6.0, y);
        pb.line_to(x + 6.0, y);
        pb.line_to(x + 6.0, y + 8.0);
        pb.line_to(x, y + 14.0);
        pb.line_to(x - 6.0, y + 8.0);
        pb.close();
        let head = pb.finish();
        cv.fill(&head, &solid(red));
        cv.stroke(&head, &solid(rgba(60, 0, 0, 200)), 1.0);
    }
}

/// Horizontal scroll bar thumb: (x, width).
pub(super) fn scroll_thumb(a: &App) -> (f32, f32) {
    let hs = a.lay.hscroll;
    let total = (a.end() + 10 * HNS).max(a.view_len());
    let tw = (a.view_len() as f32 / total as f32 * hs.w).clamp(30.0, hs.w);
    let tx = hs.x + (a.scroll as f32 / total as f32 * hs.w).min(hs.w - tw);
    (tx, tw)
}

/// Vertical scroll bar thumb (y, height), if the tracks don't all fit.
fn vscroll_thumb(a: &App) -> Option<(f32, f32)> {
    let total = content_h(a) + 4.0;
    let vb = a.lay.vbar;
    if total <= a.lay.lanes.h + 0.5 {
        return None;
    }
    let th = (a.lay.lanes.h / total * vb.h).clamp(24.0, vb.h);
    let ty = vb.y + (a.vscroll / (total - a.lay.lanes.h)) * (vb.h - th);
    Some((ty, th))
}

// ------------------------------------------------------------------ mouse

/// Clip under the pointer: (index, Some(true) = head edge / Some(false) = tail edge).
pub(super) fn clip_hit(a: &App, x: f32, y: f32) -> Option<(usize, Option<bool>)> {
    let tr = track_at(a, y)?;
    for (i, c) in a.clips.iter().enumerate().rev() {
        if c.track != tr {
            continue;
        }
        let (x0, x1) = (a.t_to_x(c.start), a.t_to_x(c.end()));
        if x >= x0 - 1.0 && x <= x1 + 1.0 {
            let edge = if x1 - x0 > 14.0 {
                if x - x0 < 6.0 {
                    Some(true)
                } else if x1 - x < 6.0 {
                    Some(false)
                } else {
                    None
                }
            } else {
                None
            };
            return Some((i, edge));
        }
    }
    None
}

/// The clip right next to `c` at its head (`head`) or tail, on the same track.
fn neighbour(clips: &[Clip], c: &Clip, head: bool) -> Option<u32> {
    clips
        .iter()
        .find(|o| o.track == c.track && o.id != c.id && if head { (o.end() - c.start).abs() <= HNS / 1000 } else { (o.start - c.end()).abs() <= HNS / 1000 })
        .map(|o| o.id)
}

/// A keyframe diamond of the Effect Controls clip under the pointer: (clip id, time).
fn key_hit(a: &App, x: f32, y: f32) -> Option<(u32, i64)> {
    let c = fxpanel::target_clip(a)?;
    let row = row_rect(a, c.track)?;
    let dy = row.y + 2.0 + (row.h - 4.0) - 6.0;
    if (y - dy).abs() > 6.0 {
        return None;
    }
    fxpanel::key_times(c).into_iter().filter(|k| (a.t_to_x(*k) - x).abs() <= 5.0).min_by(|p, q| (a.t_to_x(*p) - x).abs().total_cmp(&(a.t_to_x(*q) - x).abs())).map(|k| (c.id, k))
}

pub(super) fn cursor(a: &App, x: f32, y: f32) -> Cur {
    if a.lay.ruler.contains(x, y) {
        return Cur::Arrow;
    }
    if let Some(c) = graph::cursor(a, x, y) {
        return c;
    }
    if a.tool == Tool::Select && key_hit(a, x, y).is_some() {
        return Cur::SizeWE;
    }
    if x < a.lay.lane_x {
        let on_edge = rows(a).iter().any(|(_, r)| (y - (r.y + r.h)).abs() <= 3.0);
        return if on_edge { Cur::SizeNS } else { Cur::Arrow };
    }
    match a.tool {
        Tool::Hand => return Cur::Move,
        Tool::Type | Tool::Razor => return if clip_hit(a, x, y).is_some() || a.tool == Tool::Type { Cur::Cross } else { Cur::Arrow },
        Tool::Slip | Tool::Slide => return if clip_hit(a, x, y).is_some() { Cur::SizeWE } else { Cur::Arrow },
        _ => {}
    }
    match clip_hit(a, x, y) {
        Some((_, Some(_))) => Cur::SizeWE,
        _ => Cur::Arrow,
    }
}

fn select_clip(a: &mut App, id: u32, ctrl: bool, alt: bool) {
    let members = if a.s.linked && !alt { group(&a.clips, id) } else { vec![id] };
    if ctrl {
        if a.sel.contains(&id) {
            a.sel.retain(|s| !members.contains(s));
        } else {
            a.sel.extend(members);
        }
    } else if !a.sel.contains(&id) {
        a.sel = members;
    }
    sync_edit(a);
}

/// The clips that follow `id` in an edit: its linked clips unless Alt is held.
fn members(a: &App, id: u32, alt: bool) -> Vec<u32> {
    if a.s.linked && !alt { group(&a.clips, id) } else { vec![id] }
}

fn snap_shot(a: &App, before: &[Clip]) -> Snapshot {
    Snapshot { clips: before.to_vec(), markers: a.markers.clone(), tracks: a.tracks.clone() }
}

/// Clicks in the track headers. Returns true if handled.
fn header_down(a: &mut App, x: f32, y: f32) -> bool {
    for (tr, r) in rows(a) {
        if (y - (r.y + r.h)).abs() <= 3.0 {
            a.drag = Some(Drag::TrackH { tr, y0: y, h0: a.tracks[tr].height });
            return true;
        }
        if y < r.y || y >= r.y + r.h {
            continue;
        }
        let b = header_buttons(a, r);
        let kind = a.tracks[tr].kind;
        checkpoint(a);
        if b[0].contains(x, y) {
            if kind == TrackKind::Video {
                a.target_v = tr;
            } else {
                a.target_a = tr;
            }
            a.undo.pop();
        } else if b[1].contains(x, y) {
            a.tracks[tr].locked = !a.tracks[tr].locked;
            a.sel.retain(|id| find(&a.clips, *id).is_some_and(|i| a.clips[i].track != tr));
        } else if b[2].contains(x, y) {
            a.tracks[tr].off = !a.tracks[tr].off;
        } else if b[3].contains(x, y) && kind == TrackKind::Audio {
            a.tracks[tr].solo = !a.tracks[tr].solo;
        } else {
            a.undo.pop();
            return true;
        }
        changed(a);
        return true;
    }
    false
}

pub(super) fn down(a: &mut App, x: f32, y: f32, ctrl: bool) {
    let (_, shift, alt) = keys();
    if y < a.lay.ruler.y + a.lay.ruler.h && x >= a.lay.lane_x {
        stop(a);
        a.drag = Some(Drag::Scrub);
        let tm = a.x_to_t(x).max(0);
        let tm = snap_t(a, tm, &[]);
        seek(a, tm);
        return;
    }
    if a.lay.vbar.contains(x, y) {
        if let Some((ty, th)) = vscroll_thumb(a) {
            let grab = if y >= ty && y <= ty + th { y - ty } else { th / 2.0 };
            a.drag = Some(Drag::VScroll { grab });
            drag_move(a, x, y);
        }
        return;
    }
    if x < a.lay.lane_x {
        header_down(a, x, y);
        return;
    }
    let tm = a.x_to_t(x).max(0);
    if a.tool == Tool::Select {
        if let Some((id, at)) = key_hit(a, x, y) {
            let before = a.clips.clone();
            a.drag = Some(Drag::Key { id, at, before, moved: false });
            return;
        }
    }
    a.sel_trans = None;
    if matches!(a.tool, Tool::Select | Tool::Ripple | Tool::Roll | Tool::Rate) {
        if let Some((id, _)) = fxpanel::trans_rects(a).into_iter().rev().find(|(_, r)| r.contains(x, y)) {
            a.sel.clear();
            a.sel_trans = Some(id);
            sync_edit(a);
            invalidate(a);
            return;
        }
    }
    match a.tool {
        Tool::Hand => {
            a.drag = Some(Drag::Pan { x0: x, scroll0: a.scroll, y0: y, v0: a.vscroll });
            return;
        }
        Tool::Type => {
            let at = snap_t(a, tm, &[]);
            let tr = track_at(a, y).filter(|t| kind_of(a, *t) == TrackKind::Video && !locked(a, *t));
            add_text_on(a, Some(at), tr);
            // One text per click, then back to the Selection tool to move / trim it.
            a.tool = Tool::Select;
            return;
        }
        _ => {}
    }
    let hit = clip_hit(a, x, y).filter(|(i, _)| !locked(a, a.clips[*i].track));
    if a.tool == Tool::TrackSel {
        // Select everything from here on (Shift: this track only), then drag it.
        let tr = track_at(a, y);
        a.sel = a
            .clips
            .iter()
            .filter(|c| c.end() > tm && !locked(a, c.track) && (!shift || Some(c.track) == tr))
            .map(|c| c.id)
            .collect();
        sync_edit(a);
        let grab_id = hit.map(|(i, _)| a.clips[i].id).or_else(|| a.sel.iter().copied().min_by_key(|id| find(&a.clips, *id).map_or(0, |i| a.clips[i].start)));
        if let Some(id) = grab_id {
            let i = find(&a.clips, id).unwrap_or(0);
            let before = a.clips.clone();
            let moving = a.sel.clone();
            a.drag = Some(Drag::Move { id, grab: tm - a.clips[i].start, x0: x, y0: y, before, moved: false, moving });
        }
        invalidate(a);
        return;
    }
    let Some((idx, edge)) = hit else {
        if !ctrl {
            a.sel.clear();
            sync_edit(a);
        }
        stop(a);
        a.drag = Some(Drag::Scrub);
        seek(a, tm);
        invalidate(a);
        return;
    };
    let id = a.clips[idx].id;
    if a.tool == Tool::Razor {
        let st = snap_t(a, tm, &[]);
        checkpoint(a);
        let done = split_clip(a, id, st, a.s.linked && !alt);
        after_split(a, &done);
        return;
    }
    select_clip(a, id, ctrl, alt);
    let before = a.clips.clone();
    let group = members(a, id, alt);
    match (a.tool, edge) {
        (Tool::Slip | Tool::Slide, _) => {
            a.drag = Some(Drag::Shift { id, slide: a.tool == Tool::Slide, x0: x, before, moved: false, members: group });
        }
        (tool, Some(head)) => {
            let mode = match tool {
                Tool::Ripple => TrimMode::Ripple,
                Tool::Rate => TrimMode::Rate,
                Tool::Roll => match neighbour(&a.clips, &a.clips[idx], head) {
                    Some(_) => TrimMode::Roll,
                    None => TrimMode::Plain,
                },
                _ => TrimMode::Plain,
            };
            a.drag = Some(Drag::Trim { id, head, before, moved: false, mode, members: group });
        }
        (_, None) => {
            let c = &a.clips[idx];
            let main = main_track(&a.tracks);
            let moving = if a.s.magnetic && Some(c.track) == main {
                group
            } else {
                let mut m: Vec<u32> = a.sel.clone();
                for g in group {
                    if !m.contains(&g) {
                        m.push(g);
                    }
                }
                m
            };
            a.drag = Some(Drag::Move { id, grab: tm - c.start, x0: x, y0: y, before, moved: false, moving });
        }
    }
    invalidate(a);
}

pub(super) fn source_len(a: &App, c: &Clip) -> Option<i64> {
    let info = a.media.get(c.media)?.info.get()?;
    match info.kind {
        MediaKind::Video | MediaKind::Audio => Some(info.duration),
        MediaKind::Image => None,
    }
}

/// Which tracks a dropped file goes to: (video track, audio track).
pub(super) fn drop_tracks(a: &App, kind: MediaKind, has_audio: bool, over: Option<usize>) -> (Option<usize>, Option<usize>) {
    let ok = |t: usize, k: TrackKind| a.tracks.get(t).is_some_and(|x| x.kind == k && !x.locked);
    let pick = |k: TrackKind, target: usize| -> Option<usize> {
        if let Some(o) = over.filter(|o| ok(*o, k)) {
            return Some(o);
        }
        if ok(target, k) {
            return Some(target);
        }
        tracks_of(&a.tracks, k).into_iter().find(|t| ok(*t, k))
    };
    match kind {
        MediaKind::Audio => (None, pick(TrackKind::Audio, a.target_a)),
        MediaKind::Image => (pick(TrackKind::Video, a.target_v), None),
        MediaKind::Video => (pick(TrackKind::Video, a.target_v), if has_audio { pick(TrackKind::Audio, a.target_a) } else { None }),
    }
}

/// Move the clips of the grabbed clip's kind by `dpos` places among that kind's tracks.
fn shift_tracks(a: &mut App, moving: &[u32], grabbed_track: usize, target: Option<usize>) {
    let Some(target) = target else { return };
    let kind = kind_of(a, grabbed_track);
    if kind_of(a, target) != kind {
        return;
    }
    let order: Vec<usize> = display_order(&a.tracks).into_iter().filter(|t| a.tracks[*t].kind == kind).collect();
    let (Some(p0), Some(p1)) = (order.iter().position(|t| *t == grabbed_track), order.iter().position(|t| *t == target)) else { return };
    let d = p1 as i32 - p0 as i32;
    if d == 0 {
        return;
    }
    let mut new_tracks = Vec::new();
    for c in a.clips.iter().filter(|c| moving.contains(&c.id) && kind_of(a, c.track) == kind) {
        let Some(p) = order.iter().position(|t| *t == c.track) else { return };
        let np = p as i32 + d;
        if np < 0 || np >= order.len() as i32 || a.tracks[order[np as usize]].locked {
            return;
        }
        new_tracks.push((c.id, order[np as usize]));
    }
    for (id, tr) in new_tracks {
        if let Some(i) = find(&a.clips, id) {
            a.clips[i].track = tr;
        }
    }
}

pub(super) fn drag_move(a: &mut App, x: f32, y: f32) {
    let Some(mut drag) = a.drag.take() else { return };
    match &mut drag {
        Drag::Slider(w, r) => {
            let (w, r) = (*w, *r);
            set_slider(a, w, (x - r.x - 8.0) / (r.w - 16.0));
        }
        Drag::Value { w, f0, acc, anchor, x0, moved } => {
            // The pointer is put back where the drag started after every move, so only
            // the travel counts and it never stops at the screen edge. 400 px across the
            // whole range; Ctrl for fine steps.
            let dx = x - *x0;
            if dx.abs() >= 0.01 && (*moved || dx.abs() >= 3.0) {
                if !*moved {
                    *moved = true;
                    unsafe {
                        windows::Win32::UI::WindowsAndMessaging::ShowCursor(false);
                    }
                }
                let (ctrl, _, _) = keys();
                *acc += if ctrl { dx / 10.0 } else { dx };
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::SetCursorPos(anchor.0, anchor.1);
                }
                let (w, f) = (*w, *f0 + *acc / 400.0);
                set_slider(a, w, f);
            }
        }
        Drag::Gizmo(d) => gizmo::drag(a, d, x, y),
        Drag::Graph(d) => graph::drag(a, d, x, y),
        Drag::Scrub => {
            let tm = a.x_to_t(x).max(0);
            let tm = snap_t(a, tm, &[]);
            seek(a, tm);
        }
        Drag::Pan { x0, scroll0, y0, v0 } => {
            let dt = ((x - *x0) / a.zoom * HNS as f32) as i64;
            a.scroll = (*scroll0 - dt).max(0);
            a.vscroll = *v0 - (y - *y0);
            clamp_vscroll(a);
            invalidate_parts(a, false, true);
        }
        Drag::Pane { pane, x0, y0, active, over } => {
            if !*active && ((x - *x0).abs() > 8.0 || (y - *y0).abs() > 8.0) {
                *active = true;
            }
            if *active {
                let _ = pane;
                *over = layout::drop_zones(a).into_iter().find(|(_, r)| r.contains(x, y)).map(|(z, _)| z);
                invalidate(a);
            }
        }
        Drag::Split { which, grab } => {
            let (which, grab) = (*which, *grab);
            let lay = a.lay;
            match which {
                W::SplitZ(0) => a.s.left_w = x - grab - lay.zones[0].x + 3.0,
                W::SplitZ(1) => a.s.right_w = lay.w - layout::GAP - (x - grab + 3.0 + layout::GAP),
                W::SplitZ(2) => a.s.bl_w = x - grab - lay.zones[2].x + 3.0,
                W::SplitZ(3) => a.s.br_w = lay.w - layout::GAP - (x - grab + 3.0 + layout::GAP),
                _ => a.s.tl_h = lay.status.y - layout::GAP - (y - grab + 3.0 + layout::GAP),
            }
            a.relayout();
            invalidate(a);
        }
        Drag::HScroll { grab } => {
            let total = (a.end() + 10 * HNS).max(a.view_len());
            let f = (x - *grab - a.lay.hscroll.x) / a.lay.hscroll.w;
            a.scroll = ((f * total as f32) as i64).clamp(0, (total - a.view_len()).max(0));
            invalidate_parts(a, false, true);
        }
        Drag::VScroll { grab } => {
            if let Some((_, th)) = vscroll_thumb(a) {
                let vb = a.lay.vbar;
                let total = content_h(a) + 4.0;
                let f = ((y - *grab - vb.y) / (vb.h - th).max(1.0)).clamp(0.0, 1.0);
                a.vscroll = f * (total - a.lay.lanes.h);
                clamp_vscroll(a);
                invalidate_parts(a, false, true);
            }
        }
        Drag::TrackH { tr, y0, h0 } => {
            if let Some(t) = a.tracks.get_mut(*tr) {
                t.height = (*h0 + y - *y0).clamp(28.0, 300.0);
            }
            invalidate_parts(a, false, true);
        }
        Drag::Fx { x0, y0, active, over, transition, audio, preset, .. } => {
            if !*active && ((x - *x0).abs() > 4.0 || (y - *y0).abs() > 4.0) {
                *active = true;
            }
            if *active {
                *over = None;
                if a.lay.tl_area.contains(x, y) && x >= a.lay.lane_x {
                    let want = if *audio { TrackKind::Audio } else { TrackKind::Video };
                    if let Some(tr) = track_at(a, y).filter(|t| (*preset || kind_of(a, *t) == want) && !locked(a, *t)) {
                        *over = if *transition { fxpanel::cut_at(a, x, tr) } else { clip_hit(a, x, y).map(|(i, _)| a.clips[i].id) };
                    }
                }
                invalidate_parts(a, false, true);
            }
        }
        Drag::Key { id, at, before, moved } => {
            if let Some(ci) = find(&a.clips, *id) {
                if !*moved {
                    *moved = true;
                    let s = snap_shot(a, before);
                    a.undo.push(s);
                    a.redo.clear();
                }
                let to = a.x_to_t(x).clamp(a.clips[ci].start, a.clips[ci].end() - 1);
                let tol = HNS / a.fps().max(1) as i64 / 2;
                fxpanel::move_keys(a, ci, *at, to, tol);
                *at = to;
                a.send_tl();
                invalidate(a);
            }
        }
        Drag::Media { x0, y0, active, over, at, .. } => {
            *at = (x, y);
            if !*active && ((x - *x0).abs() > 4.0 || (y - *y0).abs() > 4.0) {
                *active = true;
            }
            if *active {
                *over = drop_target(a, x, y);
                invalidate_parts(a, false, true);
            }
        }
        Drag::Move { id, grab, x0, y0, before, moved, moving } => {
            if !*moved && (x - *x0).abs() < 3.0 && (y - *y0).abs() < 6.0 {
                a.drag = Some(drag);
                return;
            }
            if !*moved {
                *moved = true;
                let s = snap_shot(a, before);
                a.undo.push(s);
                a.redo.clear();
            }
            let Some(gi) = find(before, *id) else {
                a.drag = Some(drag);
                return;
            };
            let orig = before[gi].clone();
            let ns = a.x_to_t(x) - *grab;
            let ns = snap_span(a, ns, orig.dur(), moving);
            let min_start = before.iter().filter(|c| moving.contains(&c.id)).map(|c| c.start).min().unwrap_or(0);
            let delta = (ns - orig.start).max(-min_start);
            a.clips = before.clone();
            for c in a.clips.iter_mut().filter(|c| moving.contains(&c.id)) {
                c.start += delta;
            }
            let target = track_at(a, y);
            let moving = moving.clone();
            shift_tracks(a, &moving, orig.track, target);
            invalidate_parts(a, false, true);
        }
        Drag::Trim { id, head, before, moved, mode, members } => {
            if !*moved {
                *moved = true;
                let s = snap_shot(a, before);
                a.undo.push(s);
                a.redo.clear();
            }
            let Some(gi) = find(before, *id) else {
                a.drag = Some(drag);
                return;
            };
            let orig = before[gi].clone();
            let edge = if *head { orig.start } else { orig.end() };
            let tm = a.x_to_t(x);
            let tm = snap_t(a, tm, members);
            let d = tm - edge;
            a.clips = before.clone();
            let ms = members.clone();
            for m in &ms {
                let Some(i) = find(&a.clips, *m) else { continue };
                let c = a.clips[i].clone();
                let len = source_len(a, &c);
                match mode {
                    TrimMode::Plain => plain_trim(&mut a.clips[i], *head, d, len),
                    TrimMode::Ripple => {
                        ripple_edit(&mut a.clips, *m, *head, d, len);
                    }
                    TrimMode::Rate => {
                        rate_stretch(&mut a.clips, *m, *head, d);
                    }
                    TrimMode::Roll => {
                        if let Some(n) = neighbour(&a.clips, &c, *head) {
                            let (l, r) = if *head { (n, *m) } else { (*m, n) };
                            let ll = find(&a.clips, l).and_then(|k| source_len(a, &a.clips[k].clone()));
                            let rl = find(&a.clips, r).and_then(|k| source_len(a, &a.clips[k].clone()));
                            roll_edit(&mut a.clips, l, r, d, ll, rl);
                        }
                    }
                }
            }
            if *mode == TrimMode::Plain && a.s.magnetic {
                if let Some(main) = main_track(&a.tracks) {
                    let moves = compact(&mut a.clips, main);
                    follow_links(&mut a.clips, &moves);
                }
            }
            follow(a, *mode == TrimMode::Ripple);
            invalidate_parts(a, false, true);
        }
        Drag::Shift { id, slide: is_slide, x0, before, moved, members } => {
            if !*moved && (x - *x0).abs() < 2.0 {
                a.drag = Some(drag);
                return;
            }
            if !*moved {
                *moved = true;
                let s = snap_shot(a, before);
                a.undo.push(s);
                a.redo.clear();
            }
            let d = ((x - *x0) / a.zoom * HNS as f32) as i64;
            a.clips = before.clone();
            let ms = members.clone();
            let _ = id;
            for m in &ms {
                let Some(i) = find(&a.clips, *m) else { continue };
                let c = a.clips[i].clone();
                let len = source_len(a, &c);
                if *is_slide {
                    let left_len = neighbour(&a.clips, &c, true).and_then(|n| find(&a.clips, n)).and_then(|k| source_len(a, &a.clips[k].clone()));
                    slide(&mut a.clips, *m, d, left_len);
                } else {
                    slip(&mut a.clips, *m, -d, len);
                }
            }
            invalidate_parts(a, true, true);
            a.engine().send(Cmd::Timeline(a.timeline()));
        }
    }
    a.drag = Some(drag);
}

/// Selection-tool trim: move one edge, limited by the source.
fn plain_trim(c: &mut Clip, head: bool, d: i64, len: Option<i64>) {
    let o = c.clone();
    let sp = o.speed as f64;
    if head {
        let mut ns = (o.start + d).min(o.end() - MIN_DUR).max(0);
        let mut si = o.src_in + ((ns - o.start) as f64 * sp) as i64;
        if len.is_some() && si < 0 {
            si = 0;
            ns = o.start - (o.src_in as f64 / sp) as i64;
        }
        c.start = ns;
        c.src_in = si;
    } else {
        let ne = (o.end() + d).max(o.start + MIN_DUR);
        let mut so = o.src_in + ((ne - o.start) as f64 * sp) as i64;
        if let Some(l) = len {
            so = so.min(l);
        }
        c.src_out = so;
    }
}

pub(super) fn drag_end(a: &mut App) {
    let Some(drag) = a.drag.take() else { return };
    a.snap_line = None;
    let main = main_track(&a.tracks);
    match drag {
        Drag::Value { w, moved, .. } => {
            if moved {
                unsafe {
                    windows::Win32::UI::WindowsAndMessaging::ShowCursor(true);
                }
                invalidate(a);
            } else {
                // A click: type the value.
                a.undo.pop();
                begin_num_edit(a, w);
            }
        }
        Drag::Slider(..) | Drag::Pan { .. } | Drag::VScroll { .. } => invalidate(a),
        Drag::TrackH { .. } => changed(a),
        Drag::Gizmo(d) => gizmo::drag_end(a, d),
        Drag::Graph(d) => graph::drag_end(a, d),
        Drag::Pane { pane, active: true, over: Some(z), .. } => {
            if a.dock.zone_of(pane).map(|(zz, _)| zz) != Some(z) {
                a.dock.move_to(pane, z);
            }
            a.s.dock = a.dock.to_text();
            a.s.save();
            a.relayout();
            a.send_size();
            invalidate(a);
        }
        Drag::Split { .. } => {
            a.s.save();
            a.send_size();
            invalidate(a);
        }
        Drag::Move { id, moved: true, moving, before, .. } => {
            let was_main = find(&before, id).map(|i| before[i].track) == main;
            let now = find(&a.clips, id).map(|i| a.clips[i].track);
            if a.s.magnetic && was_main && now == main {
                let at = find(&a.clips, id).map(|i| a.clips[i].start).unwrap_or(0);
                let moves = reorder(&mut a.clips, id, at);
                follow_links(&mut a.clips, &moves);
            } else {
                for mid in &moving {
                    if let Some(i) = find(&a.clips, *mid) {
                        let (tr, s, e) = (a.clips[i].track, a.clips[i].start, a.clips[i].end());
                        if !(a.s.magnetic && Some(tr) == main) {
                            clear_range(&mut a.clips, tr, s, e, &moving, &mut a.ids);
                        }
                    }
                }
            }
            changed(a);
        }
        Drag::Trim { moved: true, mode, members, .. } => {
            a.rippled = mode == TrimMode::Ripple;
            // (on the magnetic main track the others make room)
            let on_main = a.s.magnetic && a.s.attach && members.iter().any(|m| find(&a.clips, *m).is_some_and(|i| Some(a.clips[i].track) == main));
            if matches!(mode, TrimMode::Plain | TrimMode::Rate) && !on_main {
                for m in &members {
                    if let Some(i) = find(&a.clips, *m) {
                        let (tr, s, e) = (a.clips[i].track, a.clips[i].start, a.clips[i].end());
                        if !(a.s.magnetic && Some(tr) == main) {
                            clear_range(&mut a.clips, tr, s, e, &members, &mut a.ids);
                        }
                    }
                }
            }
            changed(a);
        }
        Drag::Shift { moved: true, .. } => changed(a),
        Drag::Media { idx, active: true, over: Some((at, tr)), .. } => {
            add_media_on(a, idx, Some(at), tr);
        }
        Drag::Media { idx, active: true, over: None, at, .. } => {
            bins::drop_media(a, idx, at.0, at.1);
            invalidate(a);
        }
        Drag::Fx { name, transition, preset, active: true, over: Some(id), .. } => {
            let ids = if a.sel.contains(&id) { a.sel.clone() } else { vec![id] };
            if preset {
                fxpanel::apply_preset(a, &name, &ids);
            } else if transition {
                fxpanel::apply_transition(a, &name, id);
            } else {
                fxpanel::apply_effect(a, &name, &ids);
            }
        }
        Drag::Key { moved: true, .. } => changed(a),
        _ => invalidate(a),
    }
}

/// Right-click: select what's under the pointer and say which context menu to show.
pub(super) fn context(a: &mut App, x: f32, y: f32) -> Option<Vec<(&'static str, &'static str, Command)>> {
    if !a.lay.tl_area.contains(x, y) || y < a.lay.lanes.y {
        return None;
    }
    if graph::contains(a, x, y) {
        return graph::context(a, x, y).filter(|m| !m.is_empty());
    }
    let tr = track_at(a, y)?;
    if x < a.lay.lane_x {
        a.ctx_track = Some(tr);
        return Some(vec![
            ("mi_add_vtrack", "", Command::AddVTrack),
            ("mi_add_atrack", "", Command::AddATrack),
            ("mi_delete_track", "", Command::DeleteTrack),
            ("mi_delete_empty_tracks", "", Command::DeleteEmptyTracks),
        ]);
    }
    if let Some((id, _)) = fxpanel::trans_rects(a).into_iter().rev().find(|(_, r)| r.contains(x, y)) {
        a.sel.clear();
        a.sel_trans = Some(id);
        invalidate(a);
        return Some(vec![("mi_delete", "Del", Command::Delete)]);
    }
    let (idx, _) = clip_hit(a, x, y)?;
    let id = a.clips[idx].id;
    a.sel_trans = None;
    if !a.sel.contains(&id) {
        select_clip(a, id, false, false);
    }
    invalidate(a);
    Some(vec![
        ("mi_keyframes", "Alt+K", Command::ToggleGraph),
        ("", "", Command::Split),
        ("mi_split", "Ctrl+K", Command::Split),
        ("mi_delete", "Del", Command::Delete),
        ("mi_ripple_delete", "Shift+Del", Command::RippleDelete),
        ("", "", Command::Split),
        ("mi_link", "", Command::Link),
        ("mi_unlink", "", Command::Unlink),
        ("", "", Command::Split),
        ("mi_mute", "", Command::Mute),
        ("mi_fill", "", Command::Fill),
        ("mi_reset", "", Command::ResetClip),
        ("", "", Command::Split),
        ("mi_apply_trans", "Ctrl+D", Command::ApplyTransition),
        ("mi_apply_atrans", "Ctrl+Shift+D", Command::ApplyAudioTransition),
        ("mi_remove_fx", "", Command::RemoveEffects),
        ("mi_save_preset", "", Command::SavePreset),
    ])
}
