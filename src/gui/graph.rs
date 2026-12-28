//! The keyframe panel: opens on the selected clip in the timeline (right-click >
//! Keyframes, Alt+K, or the Graph button), right above the clip and lined up with it
//! (times match the ruler and playhead). It lists the clip's animated parameters by
//! section (Motion, Color, each effect, Text...) with their keyframes as diamonds.
//! Click a parameter's name to open its curve:
//! - drag keyframes (time and value; Shift keeps to one direction, Ctrl+click picks
//!   several), drag a selected key's handles to shape the curve (they stay in line;
//!   Alt moves one alone), double-click to add a keyframe;
//! - the buttons on the row: Linear / Ease In / Ease Out / Ease In and Out for the
//!   selected keys (or the one at the playhead), and previous / add-remove / next key.
//! Diamonds in a closed row can be dragged in time. Delete removes the selected keys;
//! right-click a key for its interpolation. "All parameters" lists the ones without
//! keyframes too, to start animating from here.

use tiny_skia::PathBuilder;

use super::fxpanel::{self, ERow, PRef};
use super::*;
use crate::effects::{Ease, FLAT_H, Key, Param};
use crate::ui::{Align, Canvas, Font, rgb, rgba, solid};

const ROW_H: f32 = 22.0;
const HEAD_H: f32 = 22.0;
const GRAPH_H: f32 = 120.0;
/// Space above and below the curve inside its box.
const PAD: f32 = 14.0;
const GRAB: f32 = 7.0;
const LABEL_W: f32 = 120.0;
const MIN_W: f32 = 380.0;
/// Influence of the ease presets (fraction of the segment).
const EASE_INF: f32 = 0.45;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Part {
    Key(usize),
    /// (key, out handle?)
    Handle(usize, bool),
}

#[derive(Clone, Debug)]
pub(super) struct GDrag {
    clip: u32,
    r: PRef,
    part: Part,
    /// Dragging a diamond in a closed row: time only.
    time_only: bool,
    x0: f32,
    y0: f32,
    keys0: Vec<Key>,
    /// The curve box and value range when the drag started.
    graph: R,
    vr: (f32, f32),
    moved: bool,
}

#[derive(Clone, Debug)]
enum RowKind {
    Group(String),
    Param { r: PRef, label: String, open: bool },
    /// "All parameters" switch (or the hint when nothing is animated).
    ShowAll,
}

#[derive(Clone, Debug)]
struct Row {
    kind: RowKind,
    /// The header line (for an open parameter, its curve is `graph` below it).
    rect: R,
    graph: Option<R>,
}

struct Panel {
    ci: usize,
    rect: R,
    rows: Vec<Row>,
    /// Height of everything in it (more than `rect` when it scrolls).
    content_h: f32,
}

/// The ease / navigation buttons on an open parameter's row: (which, rect).
/// 0 linear, 1 ease in, 2 ease out, 3 ease in-out, 4 previous, 5 add / remove, 6 next.
fn buttons(row: R) -> Vec<(u8, R)> {
    let mut v = Vec::new();
    let mut x = row.x + row.w - 4.0;
    for b in [6u8, 5, 4] {
        x -= 18.0;
        v.push((b, R::new(x, row.y + 2.0, 18.0, row.h - 4.0)));
    }
    x -= 8.0;
    for b in [3u8, 2, 1, 0] {
        x -= 24.0;
        v.push((b, R::new(x, row.y + 2.0, 22.0, row.h - 4.0)));
    }
    v
}

fn animated(a: &App, r: PRef) -> bool {
    fxpanel::clip_for(a, r).and_then(|ci| fxpanel::param(&a.clips[ci], r)).is_some_and(|p| p.animated())
}

fn panel(a: &App) -> Option<Panel> {
    if !a.graph {
        return None;
    }
    let fxpanel::Target::Clip(ci) = fxpanel::target(a) else { return None };
    let c = &a.clips[ci];
    // Only on the clip it was opened on: select something else and it's closed.
    if a.graph_clip != Some(c.id) {
        return None;
    }
    let row = timeline::row_rect(a, c.track)?;
    let lanes = a.lay.lanes;
    // Sections and their parameters, as Effect Controls lists them.
    // (name, parameters shown, any animated?)
    let mut groups: Vec<(String, Vec<(PRef, String)>, bool)> = Vec::new();
    for er in fxpanel::rows(a) {
        match er {
            ERow::Head { label, .. } => groups.push((label, Vec::new(), false)),
            ERow::Num { r, label, key: true } => {
                if groups.is_empty() {
                    groups.push((String::new(), Vec::new(), false));
                }
                let anim = animated(a, r);
                let g = groups.last_mut().unwrap();
                if anim || a.graph_all || a.graph_param == Some(r) {
                    g.1.push((r, label));
                }
                g.2 |= anim || a.graph_param == Some(r);
            }
            _ => {}
        }
    }
    groups.retain(|(_, ps, _)| !ps.is_empty());
    let mut kinds: Vec<RowKind> = Vec::new();
    for (name, ps, anim) in groups {
        // With all parameters listed, sections without keyframes start folded; a click
        // flips a section from its default.
        let default_closed = a.graph_all && !anim;
        let closed = default_closed != a.graph_closed.contains(&name);
        kinds.push(RowKind::Group(name));
        if !closed {
            for (r, label) in ps {
                kinds.push(RowKind::Param { r, label, open: a.graph_param == Some(r) });
            }
        }
    }
    kinds.push(RowKind::ShowAll);
    let h: f32 = kinds
        .iter()
        .map(|k| match k {
            RowKind::Group(_) => HEAD_H,
            RowKind::Param { open: true, .. } => ROW_H + GRAPH_H,
            _ => ROW_H,
        })
        .sum::<f32>()
        + 4.0;
    // Never taller than the timeline: the rest scrolls (mouse wheel).
    let content_h = h;
    let h = content_h.min(lanes.h - 4.0);
    // Across the clip (at least MIN_W wide), above it, or below when there's no room.
    // The names sit left of the clip's start where there's room, so keyframes near the
    // start stay visible.
    let (mut x0, mut x1) = ((a.t_to_x(c.start) - LABEL_W - 8.0).max(lanes.x), a.t_to_x(c.end()).min(lanes.x + lanes.w));
    if x1 - x0 < MIN_W {
        x1 = (x0 + MIN_W).min(lanes.x + lanes.w);
        x0 = (x1 - MIN_W).max(lanes.x);
    }
    let above = row.y - 2.0 - h;
    let below = row.y + row.h + 2.0;
    let y0 = if above >= lanes.y {
        above
    } else if below + h <= lanes.y + lanes.h {
        below
    } else {
        lanes.y
    };
    let rect = R::new(x0, y0, x1 - x0, h);
    let mut rows = Vec::new();
    let scroll = a.graph_scroll.clamp(0.0, (content_h - h).max(0.0));
    let mut y = y0 + 2.0 - scroll;
    for k in kinds {
        let hh = if matches!(k, RowKind::Group(_)) { HEAD_H } else { ROW_H };
        let r = R::new(x0 + 2.0, y, rect.w - 4.0, hh);
        y += hh;
        let graph = if matches!(k, RowKind::Param { open: true, .. }) {
            let g = R::new(x0 + 2.0, y, rect.w - 4.0, GRAPH_H);
            y += GRAPH_H;
            Some(g)
        } else {
            None
        };
        rows.push(Row { kind: k, rect: r, graph });
    }
    Some(Panel { ci, rect, rows, content_h })
}

/// Keyframe time (source time; clip time for Time Remapping) at timeline time `tm`.
fn key_t(c: &Clip, r: PRef, tm: i64) -> i64 {
    if r == PRef::Remap { tm - c.start } else { c.src_at(tm) }
}

fn to_x(a: &App, c: &Clip, r: PRef, k: i64) -> f32 {
    a.t_to_x(fxpanel::key_time_on_timeline(c, r, k))
}

fn to_y(g: R, vr: (f32, f32), v: f32) -> f32 {
    let h = (g.h - 2.0 * PAD).max(10.0);
    g.y + PAD + (vr.1 - v) / (vr.1 - vr.0).max(1e-6) * h
}

fn from_y(g: R, vr: (f32, f32), y: f32) -> f32 {
    let h = (g.h - 2.0 * PAD).max(10.0);
    vr.1 - (y - g.y - PAD) / h * (vr.1 - vr.0)
}

/// Handle positions (key time, value) of key `i`: (in, out). Segments that aren't
/// Bezier show where their handle would be.
fn handles(p: &Param, i: usize) -> (Option<(f64, f32)>, Option<(f64, f32)>) {
    let k = &p.keys;
    let inh = (i > 0).then(|| {
        let prev = k[i - 1];
        let h = match prev.ease {
            Ease::Bezier => k[i].in_h,
            Ease::Linear => [1.0 / 3.0, (prev.v - k[i].v) / 3.0],
            _ => FLAT_H,
        };
        (k[i].t as f64 - h[0] as f64 * (k[i].t - prev.t) as f64, k[i].v + h[1])
    });
    let outh = (i + 1 < k.len()).then(|| {
        let next = k[i + 1];
        let h = match k[i].ease {
            Ease::Bezier => k[i].out_h,
            Ease::Linear => [1.0 / 3.0, (next.v - k[i].v) / 3.0],
            _ => FLAT_H,
        };
        (k[i].t as f64 + h[0] as f64 * (next.t - k[i].t) as f64, k[i].v + h[1])
    });
    (inh, outh)
}

fn selected(a: &App, r: PRef, i: usize) -> bool {
    a.graph_sel.contains(&(r, i))
}

/// The values the curve box shows: the curve over the clip, the keys and the selected
/// keys' handles, with a margin.
fn value_range(a: &App, c: &Clip, r: PRef, p: &Param) -> (f32, f32) {
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    let mut add = |v: f32| {
        lo = lo.min(v);
        hi = hi.max(v);
    };
    for j in 0..=200 {
        let tm = c.start + (c.end() - c.start) * j / 200;
        add(p.at(key_t(c, r, tm)));
    }
    for (i, k) in p.keys.iter().enumerate() {
        add(k.v);
        if selected(a, r, i) {
            let (hi_, ho) = handles(p, i);
            for h in [hi_, ho].into_iter().flatten() {
                add(h.1);
            }
        }
    }
    let (rlo, rhi) = fxpanel::range(c, r);
    let span = (hi - lo).max((rhi - rlo).abs() * 0.05).max(1e-3);
    let mid = (hi + lo) / 2.0;
    (mid - span * 0.6, mid + span * 0.6)
}

fn diamond(cv: &mut Canvas, x: f32, y: f32, s: f32, fill: tiny_skia::Color) {
    let mut pb = PathBuilder::new();
    pb.move_to(x, y - s);
    pb.line_to(x + s, y);
    pb.line_to(x, y + s);
    pb.line_to(x - s, y);
    pb.close();
    let d = pb.finish();
    cv.fill(&d, &solid(fill));
    cv.stroke(&d, &solid(rgba(0, 0, 0, 200)), 1.0);
}

/// Little curve pictures for the ease buttons.
fn ease_glyph(cv: &mut Canvas, b: u8, r: R, col: tiny_skia::Color) {
    let (x0, y0, x1, y1) = (r.x + 5.0, r.y + r.h - 4.0, r.x + r.w - 5.0, r.y + 4.0);
    let mut pb = PathBuilder::new();
    pb.move_to(x0, y0);
    match b {
        0 => pb.line_to(x1, y1),
        1 => pb.cubic_to(x0 + (x1 - x0) * 0.6, y0, x1, y1 + (y0 - y1) * 0.1, x1, y1),
        2 => pb.cubic_to(x0, y0 - (y0 - y1) * 0.1, x0 + (x1 - x0) * 0.4, y1, x1, y1),
        _ => pb.cubic_to(x0 + (x1 - x0) * 0.55, y0, x0 + (x1 - x0) * 0.45, y1, x1, y1),
    }
    cv.stroke(&pb.finish(), &solid(col), 1.6);
}

pub(super) fn draw(a: &mut App, cv: &mut Canvas) {
    // Clicking away from the clip closes the panel for good: Alt+K opens it again.
    let cur = match fxpanel::target(a) {
        fxpanel::Target::Clip(i) => Some(a.clips[i].id),
        _ => None,
    };
    if a.graph && cur != a.graph_clip {
        a.graph = false;
        a.graph_clip = None;
        a.graph_sel.clear();
    }
    let Some(pn) = panel(a) else { return };
    let th = th();
    let c = a.clips[pn.ci].clone();
    let accent = rgb(90, 160, 240);
    let fg = if th.dark { rgb(222, 225, 232) } else { rgb(48, 52, 60) };
    // The clip and the panel, outlined together.
    if let Some(row) = timeline::row_rect(a, c.track) {
        let (cx0, cx1) = (a.t_to_x(c.start), a.t_to_x(c.end()));
        cv.stroke(&ui::rrect(cx0, row.y + 1.0, cx1 - cx0, row.h - 2.0, 4.0), &solid(rgb(255, 255, 255)), 2.0);
    }
    let r = pn.rect;
    cv.cover_text(r);
    cv.fill(&ui::rrect(r.x, r.y, r.w, r.h, 5.0), &solid(if th.dark { rgb(30, 31, 36) } else { rgb(246, 247, 250) }));
    cv.stroke(&ui::rrect(r.x, r.y, r.w, r.h, 5.0), &solid(rgb(255, 255, 255)), 1.6);
    cv.set_clip(Some(r));
    for row in &pn.rows {
        let rr = row.rect;
        match &row.kind {
            RowKind::Group(name) => {
                cv.rect(rr, &solid(rgba(128, 140, 160, if th.dark { 40 } else { 50 })));
                let idx = pn.rows.iter().position(|x| std::ptr::eq(x, row)).unwrap_or(0);
                let closed = !matches!(pn.rows.get(idx + 1).map(|x| &x.kind), Some(RowKind::Param { .. }));
                cv.text(R::new(rr.x + 8.0, rr.y, rr.w - 16.0, rr.h), format!("{name}  {}", if closed { "\u{25BC}" } else { "\u{25B2}" }), th.head, Font::Bold, Align::Left, false);
            }
            RowKind::ShowAll => {
                let any = pn.rows.iter().any(|x| matches!(x.kind, RowKind::Param { .. }));
                let txt = if a.graph_all { t("kf_hide_all") } else if any { t("kf_show_all") } else { t("kf_none") };
                cv.text(R::new(rr.x + 8.0, rr.y, rr.w - 16.0, rr.h), txt, th.accent, Font::Small, Align::Left, false);
            }
            RowKind::Param { r: pr, label, open } => {
                let pr = *pr;
                cv.rect(R::new(rr.x, rr.y + rr.h - 1.0, rr.w, 1.0), &solid(rgba(128, 136, 150, 50)));
                let Some(pc) = fxpanel::clip_for(a, pr) else { continue };
                let pclip = a.clips[pc].clone();
                let Some(p) = fxpanel::param(&pclip, pr).cloned() else { continue };
                // Diamonds on the line (closed rows).
                if !open {
                    for (i, k) in p.keys.iter().enumerate() {
                        let kx = to_x(a, &pclip, pr, k.t);
                        if kx >= rr.x && kx <= rr.x + rr.w {
                            diamond(cv, kx, rr.y + rr.h / 2.0, 5.0, if selected(a, pr, i) { accent } else { rgb(255, 255, 255) });
                        }
                    }
                }
                let lab = R::new(rr.x + 4.0, rr.y, LABEL_W, rr.h);
                cv.fill(&ui::rrect(lab.x, lab.y + 2.0, lab.w, lab.h - 4.0, 3.0), &solid(if th.dark { rgba(30, 31, 36, 170) } else { rgba(246, 247, 250, 170) }));
                let col = if p.animated() { th.text } else { th.dim };
                cv.text(R::new(lab.x + 4.0, lab.y, lab.w - 8.0, lab.h), format!("{label}  {}", if *open { "\u{25B2}" } else { "\u{25BC}" }), col, Font::Normal, Align::Left, false);
                if let (true, Some(g)) = (*open, row.graph) {
                    draw_curve(a, cv, &pclip, pr, &p, g);
                    for (b, br) in buttons(rr) {
                        match b {
                            0..=3 => ease_glyph(cv, b, br, fg),
                            4 | 6 => {
                                let (cx, cy) = (br.x + br.w / 2.0, br.y + br.h / 2.0);
                                let d = if b == 4 { -1.0 } else { 1.0 };
                                let mut pb = PathBuilder::new();
                                pb.move_to(cx - 2.5 * d, cy - 4.0);
                                pb.line_to(cx + 2.5 * d, cy);
                                pb.line_to(cx - 2.5 * d, cy + 4.0);
                                cv.stroke(&pb.finish(), &solid(fg), 1.5);
                            }
                            _ => {
                                let (s, tol) = fxpanel::key_now(a, &pclip, pr);
                                let (cx, cy) = (br.x + br.w / 2.0, br.y + br.h / 2.0);
                                if p.key_near(s, tol).is_some() {
                                    diamond(cv, cx, cy, 5.0, accent);
                                } else {
                                    let mut pb = PathBuilder::new();
                                    pb.move_to(cx, cy - 5.0);
                                    pb.line_to(cx + 5.0, cy);
                                    pb.line_to(cx, cy + 5.0);
                                    pb.line_to(cx - 5.0, cy);
                                    pb.close();
                                    cv.stroke(&pb.finish(), &solid(fg), 1.3);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    cv.set_clip(Some(a.lay.lanes));
}

fn draw_curve(a: &App, cv: &mut Canvas, c: &Clip, r: PRef, p: &Param, g: R) {
    let th = th();
    let accent = rgb(90, 160, 240);
    let vr = match &a.drag {
        Some(Drag::Graph(d)) if d.r == r && !d.time_only => d.vr,
        _ => value_range(a, c, r, p),
    };
    cv.rect(g, &solid(if th.dark { rgb(22, 23, 27) } else { rgb(234, 236, 240) }));
    // Dotted grid and the range's values.
    for j in 0..=4 {
        let y = g.y + PAD + (g.h - 2.0 * PAD) * j as f32 / 4.0;
        let mut x = g.x;
        while x < g.x + g.w {
            cv.rect(R::new(x, y, 2.0, 1.0), &solid(rgba(128, 136, 150, 70)));
            x += 6.0;
        }
    }
    let (top, bot) = (fxpanel::text_of_value(a, c, r, vr.1), fxpanel::text_of_value(a, c, r, vr.0));
    cv.text(R::new(g.x + 6.0, g.y, 120.0, PAD), top, th.dim, Font::Small, Align::Left, false);
    cv.text(R::new(g.x + 6.0, g.y + g.h - PAD, 120.0, PAD), bot, th.dim, Font::Small, Align::Left, false);
    // The curve over the clip (flat before / after it).
    let mut pb = PathBuilder::new();
    let mut x = g.x;
    let mut first = true;
    while x <= g.x + g.w {
        let tm = a.x_to_t(x).clamp(c.start, c.end());
        let y = to_y(g, vr, p.at(key_t(c, r, tm)));
        if first {
            pb.move_to(x, y);
            first = false;
        } else {
            pb.line_to(x, y);
        }
        x += 2.0;
    }
    cv.stroke(&pb.finish(), &solid(rgb(255, 196, 70)), 1.8);
    for i in 0..p.keys.len() {
        let k = p.keys[i];
        let (kx, ky) = (to_x(a, c, r, k.t), to_y(g, vr, k.v));
        if selected(a, r, i) {
            let (hin, hout) = handles(p, i);
            for h in [hin, hout].into_iter().flatten() {
                let (hx, hy) = (to_x(a, c, r, h.0.round() as i64), to_y(g, vr, h.1));
                let mut pb = PathBuilder::new();
                pb.move_to(kx, ky);
                pb.line_to(hx, hy);
                cv.stroke(&pb.finish(), &solid(rgba(200, 210, 230, 180)), 1.0);
                let dot = PathBuilder::from_circle(hx, hy, 3.8);
                cv.fill(&dot, &solid(rgb(255, 255, 255)));
                cv.stroke(&dot, &solid(accent), 1.2);
            }
        }
        diamond(cv, kx, ky, 5.5, if selected(a, r, i) { accent } else { rgb(70, 200, 210) });
    }
    if let Some(Drag::Graph(d)) = &a.drag {
        if d.r == r {
            let i = match d.part {
                Part::Key(i) | Part::Handle(i, _) => i,
            };
            if let Some(k) = p.keys.get(i) {
                cv.text(R::new(g.x + g.w - 160.0, g.y + g.h - PAD, 154.0, PAD), fxpanel::text_of_value(a, c, r, k.v), th.text, Font::Bold, Align::Right, false);
            }
        }
    }
}

/// What's under the pointer in a curve box: a handle of a selected key, or a key.
#[allow(clippy::too_many_arguments)]
fn part_at(a: &App, c: &Clip, r: PRef, p: &Param, g: R, vr: (f32, f32), x: f32, y: f32) -> Option<Part> {
    let near = |px: f32, py: f32| (px - x).abs() <= GRAB && (py - y).abs() <= GRAB;
    for i in 0..p.keys.len() {
        if !selected(a, r, i) {
            continue;
        }
        let (hin, hout) = handles(p, i);
        if let Some(h) = hout {
            if near(to_x(a, c, r, h.0.round() as i64), to_y(g, vr, h.1)) {
                return Some(Part::Handle(i, true));
            }
        }
        if let Some(h) = hin {
            if near(to_x(a, c, r, h.0.round() as i64), to_y(g, vr, h.1)) {
                return Some(Part::Handle(i, false));
            }
        }
    }
    p.keys.iter().enumerate().rev().find(|(_, k)| near(to_x(a, c, r, k.t), to_y(g, vr, k.v))).map(|(i, _)| Part::Key(i))
}

fn select(a: &mut App, r: PRef, i: usize, ctrl: bool) {
    if ctrl {
        if let Some(k) = a.graph_sel.iter().position(|s| *s == (r, i)) {
            a.graph_sel.remove(k);
        } else {
            a.graph_sel.push((r, i));
        }
    } else if !selected(a, r, i) {
        a.graph_sel = vec![(r, i)];
    }
}

/// The wheel over the panel scrolls it. False when not over it.
pub(super) fn wheel(a: &mut App, x: f32, y: f32, delta: f32) -> bool {
    let Some(pn) = panel(a) else { return false };
    if !pn.rect.contains(x, y) {
        return false;
    }
    let max = (pn.content_h - pn.rect.h).max(0.0);
    a.graph_scroll = (a.graph_scroll.min(max) - delta * 44.0).clamp(0.0, max);
    invalidate_parts(a, false, true);
    true
}

/// Is the point over the open panel?
pub(super) fn contains(a: &App, x: f32, y: f32) -> bool {
    panel(a).is_some_and(|p| p.rect.contains(x, y))
}

/// Mouse down. Returns false when the point isn't on the panel.
pub(super) fn down(a: &mut App, x: f32, y: f32, dbl: bool, ctrl: bool) -> bool {
    let Some(pn) = panel(a) else { return false };
    if !pn.rect.contains(x, y) {
        return false;
    }
    let Some(row) = pn.rows.iter().find(|r| r.rect.contains(x, y) || r.graph.is_some_and(|g| g.contains(x, y))).cloned() else { return true };
    match row.kind {
        RowKind::Group(name) => {
            if let Some(k) = a.graph_closed.iter().position(|n| *n == name) {
                a.graph_closed.remove(k);
            } else {
                a.graph_closed.push(name);
            }
        }
        RowKind::ShowAll => {
            a.graph_all = !a.graph_all;
            a.graph_closed.clear();
            a.graph_scroll = 0.0;
        }
        RowKind::Param { r, open, .. } => {
            let Some(ci) = fxpanel::clip_for(a, r) else { return true };
            let c = a.clips[ci].clone();
            let Some(p) = fxpanel::param(&c, r).cloned() else { return true };
            let in_graph = row.graph.is_some_and(|g| g.contains(x, y));
            if !in_graph {
                // Header line: buttons, the name (opens / closes the curve), diamonds.
                if open {
                    if let Some((b, _)) = buttons(row.rect).into_iter().find(|(_, br)| br.contains(x, y)) {
                        button(a, ci, r, b);
                        return true;
                    }
                }
                if x < row.rect.x + 4.0 + LABEL_W {
                    a.graph_param = if open { None } else { Some(r) };
                    invalidate(a);
                    return true;
                }
                if !open {
                    let hit = p.keys.iter().enumerate().rev().find(|(_, k)| (to_x(a, &c, r, k.t) - x).abs() <= GRAB).map(|(i, _)| i);
                    if let Some(i) = hit {
                        select(a, r, i, ctrl);
                        let tm = fxpanel::key_time_on_timeline(&c, r, p.keys[i].t).clamp(c.start, c.end() - 1);
                        seek(a, tm);
                        a.drag = Some(Drag::Graph(GDrag { clip: c.id, r, part: Part::Key(i), time_only: true, x0: x, y0: y, keys0: p.keys.clone(), graph: row.rect, vr: (0.0, 1.0), moved: false }));
                        invalidate(a);
                        return true;
                    }
                    if dbl {
                        add_key(a, ci, r, x, None);
                        return true;
                    }
                }
                empty_click(a, x, ctrl);
                return true;
            }
            let g = row.graph.unwrap_or(row.rect);
            let vr = value_range(a, &c, r, &p);
            match part_at(a, &c, r, &p, g, vr, x, y) {
                Some(part) => {
                    if let Part::Key(i) = part {
                        select(a, r, i, ctrl);
                        let tm = fxpanel::key_time_on_timeline(&c, r, p.keys[i].t).clamp(c.start, c.end() - 1);
                        seek(a, tm);
                    }
                    a.drag = Some(Drag::Graph(GDrag { clip: c.id, r, part, time_only: false, x0: x, y0: y, keys0: p.keys.clone(), graph: g, vr, moved: false }));
                }
                None if dbl => add_key(a, ci, r, x, Some((g, vr, y))),
                None => empty_click(a, x, ctrl),
            }
        }
    }
    invalidate(a);
    true
}

/// A click on empty space in the panel: clear the selection, move the playhead there.
fn empty_click(a: &mut App, x: f32, ctrl: bool) {
    if !ctrl {
        a.graph_sel.clear();
    }
    stop(a);
    let tm = a.x_to_t(x).max(0);
    seek(a, tm);
    invalidate(a);
}

/// Double-click: a keyframe at that time; in a curve box with the value under the
/// pointer (or on the curve when the pointer is close to it).
fn add_key(a: &mut App, ci: usize, r: PRef, x: f32, curve: Option<(R, (f32, f32), f32)>) {
    let c = &a.clips[ci];
    let tm = a.x_to_t(x).clamp(c.start, c.end() - 1);
    let s = key_t(c, r, tm);
    let Some(p) = fxpanel::param(c, r) else { return };
    let on_curve = p.at(s);
    let v = match curve {
        Some((g, vr, y)) if (to_y(g, vr, on_curve) - y).abs() >= 10.0 => from_y(g, vr, y),
        _ => on_curve,
    };
    let (lo, hi) = fxpanel::range(c, r);
    let v = v.clamp(lo.min(hi), hi.max(lo));
    let tol = fxpanel::key_now(a, c, r).1;
    checkpoint(a);
    if let Some(p) = fxpanel::param_mut(&mut a.clips[ci], r) {
        if p.keys.is_empty() {
            p.v = v;
            p.toggle_anim(s);
        } else {
            p.set_at(s, v, tol);
        }
        a.graph_sel = p.key_near(s, tol).map(|i| (r, i)).into_iter().collect();
    }
    changed(a);
}

/// The keys an ease applies to: the selected ones of `r`, else the one at (or just
/// before) the playhead.
fn targets(a: &App, ci: usize, r: PRef) -> Vec<usize> {
    let sel: Vec<usize> = a.graph_sel.iter().filter(|(pr, _)| *pr == r).map(|(_, i)| *i).collect();
    if !sel.is_empty() {
        return sel;
    }
    let c = &a.clips[ci];
    let Some(p) = fxpanel::param(c, r) else { return Vec::new() };
    let (s, tol) = fxpanel::key_now(a, c, r);
    p.key_near(s, tol).or_else(|| p.keys.iter().rposition(|k| k.t < s)).into_iter().collect()
}

/// Ease presets on a key: 0 linear (both sides), 1 ease in (slow into the key),
/// 2 ease out (slow out of it), 3 both.
pub(super) fn ease_preset(p: &mut Param, i: usize, kind: u8) {
    if i >= p.keys.len() {
        return;
    }
    if kind == 0 {
        if i > 0 {
            p.keys[i - 1].ease = Ease::Linear;
        }
        p.keys[i].ease = Ease::Linear;
        return;
    }
    if matches!(kind, 1 | 3) && i > 0 {
        p.make_bezier(i - 1);
        p.keys[i].in_h = [EASE_INF, 0.0];
    }
    if matches!(kind, 2 | 3) && i + 1 < p.keys.len() {
        p.make_bezier(i);
        p.keys[i].out_h = [EASE_INF, 0.0];
    }
}

fn button(a: &mut App, ci: usize, r: PRef, b: u8) {
    let c = a.clips[ci].clone();
    let (s, tol) = fxpanel::key_now(a, &c, r);
    match b {
        0..=3 => {
            let keys = targets(a, ci, r);
            if keys.is_empty() {
                say(a, "kf_pick_key");
                return;
            }
            checkpoint(a);
            if let Some(p) = fxpanel::param_mut(&mut a.clips[ci], r) {
                for i in keys {
                    ease_preset(p, i, b);
                }
            }
            changed(a);
        }
        4 | 6 => {
            let k = fxpanel::param(&c, r).and_then(|p| if b == 4 { p.prev_key(s, tol) } else { p.next_key(s, tol) });
            if let Some(k) = k {
                stop(a);
                seek(a, fxpanel::key_time_on_timeline(&c, r, k).clamp(c.start, c.end() - 1));
            }
        }
        _ => {
            if a.playhead < c.start || a.playhead >= c.end() {
                say(a, "msg_playhead_clip");
                return;
            }
            checkpoint(a);
            if let Some(p) = fxpanel::param_mut(&mut a.clips[ci], r) {
                if p.keys.is_empty() {
                    p.toggle_anim(s);
                } else {
                    p.toggle_key(s, tol);
                }
            }
            a.graph_sel.clear();
            changed(a);
        }
    }
}

pub(super) fn drag(a: &mut App, d: &mut GDrag, x: f32, y: f32) {
    // The clip the drag started on (the parameter may belong to its linked sound).
    let Some(ci) = fxpanel::clip_for(a, d.r).filter(|ci| a.clips[*ci].id == d.clip) else { return };
    if !d.moved {
        if (x - d.x0).abs() < 3.0 && (y - d.y0).abs() < 3.0 {
            return;
        }
        checkpoint(a);
        d.moved = true;
    }
    let (_, shift, alt) = keys();
    let c = a.clips[ci].clone();
    let r = d.r;
    let frame = HNS / a.fps().max(1) as i64;
    let (mut dx, mut dy) = (x - d.x0, y - d.y0);
    if d.time_only {
        dy = 0.0;
    } else if shift {
        if dx.abs() > dy.abs() { dy = 0.0 } else { dx = 0.0 }
    }
    let (g, vr) = (d.graph, d.vr);
    let dv = if d.time_only { 0.0 } else { from_y(g, vr, d.y0 + dy) - from_y(g, vr, d.y0) };
    let (lo, hi) = fxpanel::range(&c, r);
    let (lo, hi) = (lo.min(hi), hi.max(lo));
    let mut keys = d.keys0.clone();
    match d.part {
        Part::Key(_) => {
            let t0 = a.x_to_t(d.x0);
            let t1 = a.x_to_t(d.x0 + dx);
            let dt_tl = ((t1 - t0) as f64 / frame as f64).round() as i64 * frame;
            let sel: Vec<usize> = a.graph_sel.iter().filter(|(pr, i)| *pr == r && *i < keys.len()).map(|(_, i)| *i).collect();
            for &i in &sel {
                let k0 = d.keys0[i];
                let tl = fxpanel::key_time_on_timeline(&c, r, k0.t) + dt_tl;
                let mut nt = key_t(&c, r, tl.clamp(c.start, c.end() - 1));
                if let Some(pv) = (0..i).rev().find(|j| !sel.contains(j)).map(|j| d.keys0[j].t + 1) {
                    nt = nt.max(pv);
                }
                if let Some(nx) = (i + 1..keys.len()).find(|j| !sel.contains(j)).map(|j| d.keys0[j].t - 1) {
                    nt = nt.min(nx);
                }
                keys[i].t = nt;
                if dv != 0.0 {
                    keys[i].v = (k0.v + dv).clamp(lo, hi);
                }
            }
        }
        Part::Handle(i, out) => {
            let mut p = Param { v: 0.0, keys: keys.clone() };
            if out {
                p.make_bezier(i);
            } else if i > 0 {
                p.make_bezier(i - 1);
            }
            let k = p.keys[i];
            let pt = key_t(&c, r, a.x_to_t(x));
            let pv = from_y(g, vr, y);
            if out && i + 1 < p.keys.len() {
                let dtn = (p.keys[i + 1].t - k.t).max(1) as f32;
                let fx = ((pt - k.t) as f32 / dtn).clamp(0.01, 1.0);
                p.keys[i].out_h = [fx, pv - k.v];
                if !alt && i > 0 && p.keys[i - 1].ease == Ease::Bezier {
                    let dtp = (k.t - p.keys[i - 1].t).max(1) as f32;
                    let slope = (pv - k.v) / (fx * dtn);
                    p.keys[i].in_h[1] = -slope * p.keys[i].in_h[0] * dtp;
                }
            } else if !out && i > 0 {
                let dtp = (k.t - p.keys[i - 1].t).max(1) as f32;
                let fx = ((k.t - pt) as f32 / dtp).clamp(0.01, 1.0);
                p.keys[i].in_h = [fx, pv - k.v];
                if !alt && i + 1 < p.keys.len() && p.keys[i].ease == Ease::Bezier {
                    let dtn = (p.keys[i + 1].t - k.t).max(1) as f32;
                    let slope = -(pv - k.v) / (fx * dtp);
                    p.keys[i].out_h[1] = slope * p.keys[i].out_h[0] * dtn;
                }
            }
            keys = p.keys;
        }
    }
    if let Some(p) = fxpanel::param_mut(&mut a.clips[ci], r) {
        p.keys = keys;
    }
    a.send_tl();
    invalidate(a);
}

pub(super) fn drag_end(a: &mut App, d: GDrag) {
    if d.moved {
        if let (Part::Key(i), Some(ci)) = (d.part, fxpanel::clip_for(a, d.r)) {
            let c = &a.clips[ci];
            if let Some(k) = fxpanel::param(c, d.r).and_then(|p| p.keys.get(i)) {
                let tm = fxpanel::key_time_on_timeline(c, d.r, k.t).clamp(c.start, c.end() - 1);
                seek(a, tm);
            }
        }
        changed(a);
    } else {
        invalidate(a);
    }
}

pub(super) fn cursor(a: &App, x: f32, y: f32) -> Option<Cur> {
    let pn = panel(a)?;
    if !pn.rect.contains(x, y) {
        return None;
    }
    for row in &pn.rows {
        let RowKind::Param { r, .. } = row.kind else { continue };
        let Some(ci) = fxpanel::clip_for(a, r) else { continue };
        let c = &a.clips[ci];
        let Some(p) = fxpanel::param(c, r) else { continue };
        if let Some(g) = row.graph.filter(|g| g.contains(x, y)) {
            let vr = value_range(a, c, r, p);
            return Some(if part_at(a, c, r, p, g, vr, x, y).is_some() { Cur::Hand } else { Cur::Cross });
        }
        if row.rect.contains(x, y) && x > row.rect.x + 4.0 + LABEL_W && p.keys.iter().any(|k| (to_x(a, c, r, k.t) - x).abs() <= GRAB) {
            return Some(Cur::SizeWE);
        }
    }
    Some(Cur::Arrow)
}

/// Delete the selected keyframes. False when there are none (so Delete does its usual).
pub(super) fn delete(a: &mut App) -> bool {
    if panel(a).is_none() || a.graph_sel.is_empty() {
        return false;
    }
    checkpoint(a);
    let mut sel = std::mem::take(&mut a.graph_sel);
    sel.sort_by(|x, y| y.1.cmp(&x.1));
    for (r, i) in sel {
        let Some(ci) = fxpanel::clip_for(a, r) else { continue };
        if let Some(p) = fxpanel::param_mut(&mut a.clips[ci], r) {
            if i < p.keys.len() {
                p.keys.remove(i);
            }
        }
    }
    changed(a);
    true
}

/// Right-click in the panel: a key's interpolation. None when not on the panel.
pub(super) fn context(a: &mut App, x: f32, y: f32) -> Option<Vec<(&'static str, &'static str, Command)>> {
    let pn = panel(a)?;
    if !pn.rect.contains(x, y) {
        return None;
    }
    for row in &pn.rows {
        let RowKind::Param { r, .. } = row.kind else { continue };
        let Some(ci) = fxpanel::clip_for(a, r) else { continue };
        let c = a.clips[ci].clone();
        let Some(p) = fxpanel::param(&c, r).cloned() else { continue };
        let hit = match row.graph.filter(|g| g.contains(x, y)) {
            Some(g) => match part_at(a, &c, r, &p, g, value_range(a, &c, r, &p), x, y) {
                Some(Part::Key(i)) => Some(i),
                _ => None,
            },
            None if row.rect.contains(x, y) => p.keys.iter().position(|k| (to_x(a, &c, r, k.t) - x).abs() <= GRAB),
            None => None,
        };
        if let Some(i) = hit {
            if !selected(a, r, i) {
                a.graph_sel = vec![(r, i)];
            }
        }
    }
    if a.graph_sel.is_empty() {
        return Some(Vec::new());
    }
    a.graph_ctx = true;
    Some(vec![
        ("mi_key_linear", "", Command::KeyLinear),
        ("mi_key_ease_in", "", Command::KeyEaseIn),
        ("mi_key_ease_out", "", Command::KeyEaseOut),
        ("mi_key_ease", "", Command::KeyEase),
        ("mi_key_hold", "", Command::KeyHold),
        ("mi_key_bezier", "", Command::KeyBezier),
    ])
}

/// An interpolation from the panel's menu, for the selected keys. False when the menu
/// came from Effect Controls instead. `preset`: Some(1 | 2) for Ease In / Out.
pub(super) fn set_ease(a: &mut App, ease: Ease, preset: Option<u8>) -> bool {
    if !std::mem::take(&mut a.graph_ctx) {
        return false;
    }
    checkpoint(a);
    for (r, i) in a.graph_sel.clone() {
        let Some(ci) = fxpanel::clip_for(a, r) else { continue };
        if let Some(p) = fxpanel::param_mut(&mut a.clips[ci], r) {
            match preset {
                Some(k) => ease_preset(p, i, k),
                None => p.set_ease(i, ease),
            }
        }
    }
    changed(a);
    true
}

/// Open / close the panel (the selected clip's keyframes).
pub(super) fn toggle(a: &mut App) {
    let cur = match fxpanel::target(a) {
        fxpanel::Target::Clip(i) => Some(a.clips[i].id),
        _ => None,
    };
    a.graph_sel.clear();
    a.graph_scroll = 0.0;
    if panel(a).is_some() {
        // Open on this clip: close it.
        a.graph = false;
        a.graph_clip = None;
    } else if cur.is_some() {
        a.graph = true;
        a.graph_clip = cur;
    } else {
        a.graph = false;
        say(a, "kf_select_clip");
    }
    invalidate(a);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ease_presets_shape_the_curve() {
        let mut p = Param::new(0.0);
        p.keys = vec![Key::new(0, 0.0, Ease::Linear), Key::new(1000, 100.0, Ease::Linear), Key::new(2000, 0.0, Ease::Linear)];
        // Ease In on the middle key: it arrives slowly (ahead of the straight line, then flat).
        ease_preset(&mut p, 1, 1);
        assert!(p.at(900) > 90.0 && p.at(950) > 95.0, "{} {}", p.at(900), p.at(950));
        assert!(p.at(990) <= 100.0 && p.at(990) > p.at(950));
        // Ease Out: it leaves slowly.
        ease_preset(&mut p, 1, 2);
        assert!(p.at(1050) > 95.0, "{}", p.at(1050));
        // Linear puts both sides back.
        ease_preset(&mut p, 1, 0);
        assert!((p.at(500) - 50.0).abs() < 0.01 && (p.at(1500) - 50.0).abs() < 0.01);
    }
}
