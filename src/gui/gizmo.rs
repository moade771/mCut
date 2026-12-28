//! Handles on the Program monitor: click a picture, text or shape to select it, drag it
//! to move it, drag a corner to scale, the round handle above it to rotate (Shift: 15
//! degree steps), and for shapes the side handles change width / height. Works with
//! keyframes like the sliders (sets one at the playhead when the value is animated).
//! Hidden while playing.

use tiny_skia::PathBuilder;

use super::*;
use crate::effects::MotionAt;
use crate::ui::{Canvas, rgb, rgba, solid};
use windows::Win32::UI::Controls::EM_SETSEL;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Grip {
    Move,
    /// 0 = top-left, 1 = top-right, 2 = bottom-right, 3 = bottom-left.
    Corner(u8),
    /// 0 = top, 1 = right, 2 = bottom, 3 = left (shapes).
    Edge(u8),
    Rotate,
}

#[derive(Clone, Debug)]
pub(super) struct GDrag {
    id: u32,
    grip: Grip,
    /// Pointer at the start, in frame pixels.
    m0: [f32; 2],
    mot: MotionAt,
    /// The layer's rect before Motion (frame pixels: x, y, w, h).
    rect: [f32; 4],
    /// Text size at the start (text clips scale their font, so they stay sharp).
    size0: f32,
    moved: bool,
    /// Alignment guides shown while moving (frame px line segments): where an edge or
    /// the centre lines up with the frame or another layer.
    guides: Vec<([f32; 2], [f32; 2])>,
    /// The pointer's last position (window px), to redo the drag when a key changes.
    last: [f32; 2],
}

/// Screen distance for grabbing a handle.
const GRAB: f32 = 8.0;
/// How far the rotate handle sits above the top edge (screen px).
const ROT_OFF: f32 = 26.0;

fn frame_size(a: &App) -> (f32, f32) {
    let (w, h) = a.aspect();
    (w.max(1) as f32, h.max(1) as f32)
}

/// Screen px per frame px, and the frame's top-left on screen.
fn view(a: &App) -> (f32, f32, f32) {
    let fr = draw::frame_rect(a);
    let (w, _) = frame_size(a);
    (fr.w / w, fr.x, fr.y)
}

fn to_screen(a: &App, p: [f32; 2]) -> [f32; 2] {
    let (k, x0, y0) = view(a);
    [x0 + p[0] * k, y0 + p[1] * k]
}

fn to_frame(a: &App, x: f32, y: f32) -> [f32; 2] {
    let (k, x0, y0) = view(a);
    [(x - x0) / k.max(1e-6), (y - y0) / k.max(1e-6)]
}

fn active(a: &App) -> bool {
    !a.playing && a.modal.is_none() && !a.clips.is_empty()
}

/// Is clip `ci` on a shown video track and under the playhead (not an adjustment layer)?
fn showing(a: &App, ci: usize) -> bool {
    let c = &a.clips[ci];
    a.tracks.get(c.track).is_some_and(|t| t.kind == TrackKind::Video && !t.off) && c.contains(a.playhead) && !c.is_adjust()
}

/// Rect before Motion (frame px) and Motion at the playhead of clip `ci`.
fn layer(a: &App, ci: usize) -> Option<([f32; 4], MotionAt)> {
    if !showing(a, ci) {
        return None;
    }
    let c = &a.clips[ci];
    let s = c.src_at(a.playhead);
    let mot = MotionAt::of(&c.motion, s);
    let (w, h) = frame_size(a);
    let rect = if c.is_title() {
        let (x, y, rw, rh) = crate::render::title_rect(c, s, w as u32, h as u32)?;
        [x * w, y * h, rw * w, rh * h]
    } else if let Some(g) = &c.drawn {
        if g.shape == 0 {
            [0.0, 0.0, w, h]
        } else {
            let (gw, gh) = (g.w.at(s) / 100.0 * w, g.h.at(s) / 100.0 * h);
            [(w - gw) / 2.0, (h - gh) / 2.0, gw, gh]
        }
    } else {
        let info = a.media.get(c.media)?.info.get()?;
        let (x, y, rw, rh) = crate::render::place(info.width, info.height, w as u32, h as u32, c.fill);
        [x as f32, y as f32, rw as f32, rh as f32]
    };
    Some((rect, mot))
}

/// Where frame point `p` goes after Motion (scaled / rotated about the frame centre, then moved).
fn apply(mot: &MotionAt, p: [f32; 2], w: f32, h: f32) -> [f32; 2] {
    let (cx, cy) = (w / 2.0, h / 2.0);
    let (sn, cs) = mot.rot.to_radians().sin_cos();
    let (dx, dy) = ((p[0] - cx) * mot.kx(), (p[1] - cy) * mot.ky());
    [cx + dx * cs - dy * sn + mot.x * w, cy + dx * sn + dy * cs + mot.y * h]
}

/// Corners (TL, TR, BR, BL) on screen.
fn corners(a: &App, rect: [f32; 4], mot: &MotionAt) -> [[f32; 2]; 4] {
    let (w, h) = frame_size(a);
    let [x, y, rw, rh] = rect;
    [[x, y], [x + rw, y], [x + rw, y + rh], [x, y + rh]].map(|p| to_screen(a, apply(mot, p, w, h)))
}

fn mid(p: [f32; 2], q: [f32; 2]) -> [f32; 2] {
    [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0]
}

fn dist(p: [f32; 2], q: [f32; 2]) -> f32 {
    ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt()
}

/// The rotate handle's position (screen): above the top edge, or just inside it when
/// that would leave the picture area.
fn rot_handle(a: &App, q: &[[f32; 2]; 4]) -> ([f32; 2], [f32; 2]) {
    let top = mid(q[0], q[1]);
    let c = mid(q[0], q[2]);
    let (dx, dy) = (top[0] - c[0], top[1] - c[1]);
    let l = (dx * dx + dy * dy).sqrt();
    let (ux, uy) = if l < 1e-3 { (0.0, -1.0) } else { (dx / l, dy / l) };
    let out = [top[0] + ux * ROT_OFF, top[1] + uy * ROT_OFF];
    let v = a.lay.vid;
    if v.contains(out[0], out[1]) || l < ROT_OFF * 1.5 {
        (top, out)
    } else {
        (top, [top[0] - ux * ROT_OFF, top[1] - uy * ROT_OFF])
    }
}

fn inside(q: &[[f32; 2]; 4], p: [f32; 2]) -> bool {
    let mut sign = 0.0f32;
    for i in 0..4 {
        let (u, v) = (q[i], q[(i + 1) % 4]);
        let cr = (v[0] - u[0]) * (p[1] - u[1]) - (v[1] - u[1]) * (p[0] - u[0]);
        if cr.abs() < 1e-6 {
            continue;
        }
        if sign == 0.0 {
            sign = cr.signum();
        } else if cr.signum() != sign {
            return false;
        }
    }
    sign != 0.0
}

/// The selected clip that has handles now.
fn selected(a: &App) -> Option<usize> {
    a.sel.iter().filter_map(|id| find(&a.clips, *id)).find(|i| showing(a, *i))
}


fn grip_at(a: &App, ci: usize, x: f32, y: f32) -> Option<Grip> {
    let (rect, mot) = layer(a, ci)?;
    let q = corners(a, rect, &mot);
    let p = [x, y];
    if dist(rot_handle(a, &q).1, p) <= GRAB {
        return Some(Grip::Rotate);
    }
    if let Some(k) = (0..4).find(|k| dist(q[*k], p) <= GRAB) {
        return Some(Grip::Corner(k as u8));
    }
    if let Some(k) = (0..4).find(|k| dist(mid(q[*k], q[(*k + 1) % 4]), p) <= GRAB) {
        return Some(Grip::Edge(k as u8));
    }
    inside(&q, p).then_some(Grip::Move)
}

/// The top layer under a point (screen).
fn layer_at(a: &App, x: f32, y: f32) -> Option<usize> {
    for tr in tracks_of(&a.tracks, TrackKind::Video).into_iter().rev() {
        let Some(ci) = (0..a.clips.len()).filter(|i| a.clips[*i].track == tr && showing(a, *i)).max_by_key(|i| a.clips[*i].start) else { continue };
        if let Some((rect, mot)) = layer(a, ci) {
            if mot.opacity > 0.0 && inside(&corners(a, rect, &mot), [x, y]) {
                return Some(ci);
            }
        }
    }
    None
}

/// Mouse down in the monitor. Returns true when a handle drag started.
pub(super) fn down(a: &mut App, x: f32, y: f32, dbl: bool) -> bool {
    // Handles work anywhere in the monitor panel (a scaled-up picture's corners can be
    // outside the picture area); picking a layer only inside the picture area.
    if !active(a) || !a.lay.center.contains(x, y) {
        return false;
    }
    let in_vid = a.lay.vid.contains(x, y);
    let found = selected(a).and_then(|ci| grip_at(a, ci, x, y).map(|g| (ci, g))).or_else(|| if in_vid { layer_at(a, x, y).map(|ci| (ci, Grip::Move)) } else { None });
    if found.is_none() && !in_vid {
        return false;
    }
    let Some((ci, grip)) = found else {
        if !a.sel.is_empty() {
            a.sel.clear();
            a.sel_trans = None;
            sync_edit(a);
            invalidate(a);
        }
        return false;
    };
    let id = a.clips[ci].id;
    if !a.sel.contains(&id) {
        a.sel = vec![id];
        a.sel_trans = None;
        sync_edit(a);
    }
    if dbl && a.clips[ci].is_title() {
        unsafe {
            let _ = SetFocus(Some(a.edit_ml));
            SendMessageW(a.edit_ml, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        }
        invalidate(a);
        return false;
    }
    let Some((rect, mot)) = layer(a, ci) else { return false };
    let c = &a.clips[ci];
    let size0 = c.style.size.at(c.src_at(a.playhead));
    a.drag = Some(Drag::Gizmo(GDrag { id, grip, m0: to_frame(a, x, y), mot, rect, size0, moved: false, guides: Vec::new(), last: [x, y] }));
    invalidate(a);
    true
}

pub(super) fn drag(a: &mut App, d: &mut GDrag, x: f32, y: f32) {
    let Some(ci) = find(&a.clips, d.id) else { return };
    d.last = [x, y];
    let (w, h) = frame_size(a);
    let (k, _, _) = view(a);
    let m = to_frame(a, x, y);
    if !d.moved {
        let (sx, sy) = ((m[0] - d.m0[0]) * k, (m[1] - d.m0[1]) * k);
        if sx.abs() < 2.0 && sy.abs() < 2.0 {
            return;
        }
        checkpoint(a);
        d.moved = true;
    }
    // Shift: keep proportions / straight lines / 15 degree steps; Alt: from the centre;
    // Ctrl: no snapping.
    let (ctrl, shift, alt) = keys();
    let mot = d.mot;
    let rc = [d.rect[0] + d.rect[2] / 2.0, d.rect[1] + d.rect[3] / 2.0];
    // The layer's centre on the frame (kept still while rotating).
    let q = apply(&mot, rc, w, h);
    // Motion offset that puts the layer's centre at `t` with scales `kx` / `ky` and
    // rotation `r`.
    let offset_at = |kx: f32, ky: f32, r: f32, t: [f32; 2]| -> (f32, f32) {
        let (sn, cs) = r.to_radians().sin_cos();
        let (dx, dy) = ((rc[0] - w / 2.0) * kx, (rc[1] - h / 2.0) * ky);
        ((t[0] - w / 2.0 - (dx * cs - dy * sn)) / w, (t[1] - h / 2.0 - (dx * sn + dy * cs)) / h)
    };
    let tol = 7.0 / k.max(1e-6);
    let mut set: Vec<(usize, f32)> = Vec::new();
    let mut shape: Option<(Option<f32>, Option<f32>)> = None;
    // New font size, which corner (signs) and the half size before.
    let mut text_size: Option<(f32, [f32; 2], [f32; 2])> = None;
    let is_title = a.clips[ci].is_title();
    d.guides.clear();
    match d.grip {
        Grip::Move => {
            let (mut dx, mut dy) = (m[0] - d.m0[0], m[1] - d.m0[1]);
            // Shift: only along the axis moved most.
            let (lock_x, lock_y) = if shift { (dx.abs() < dy.abs(), dx.abs() >= dy.abs()) } else { (false, false) };
            if lock_x {
                dx = 0.0;
            }
            if lock_y {
                dy = 0.0;
            }
            // Edges and centre stick to the frame's and the other layers'.
            if !ctrl {
                let bb = bbox(&mot, d.rect, w, h);
                let (tx, ty) = targets(a, ci, w, h);
                let mx = [bb[0], (bb[0] + bb[2]) / 2.0, bb[2]];
                let my = [bb[1], (bb[1] + bb[3]) / 2.0, bb[3]];
                if !lock_x {
                    dx += snap(&mx.map(|v| v + dx), &tx, tol);
                }
                if !lock_y {
                    dy += snap(&my.map(|v| v + dy), &ty, tol);
                }
                let b = [bb[0] + dx, bb[1] + dy, bb[2] + dx, bb[3] + dy];
                d.guides = guides(&b, &tx, &ty);
            }
            set.push((0, mot.x + dx / w));
            set.push((1, mot.y + dy / h));
        }
        Grip::Corner(c) if is_title => {
            // Text corners change the font size (so it stays sharp), always in
            // proportion; the opposite corner stays put (Alt: about the centre).
            let g = [[-1.0, 1.0, 1.0, -1.0][c as usize & 3], [-1.0, -1.0, 1.0, 1.0][c as usize & 3]];
            let (hx0, hy0) = ((d.rect[2] * mot.kx() / 2.0).max(0.5), (d.rect[3] * mot.ky() / 2.0).max(0.5));
            let (sn, cs) = mot.rot.to_radians().sin_cos();
            let (vx, vy) = (m[0] - d.m0[0], m[1] - d.m0[1]);
            let dm = [vx * cs + vy * sn, -vx * sn + vy * cs];
            let hp = [g[0] * hx0 + dm[0], g[1] * hy0 + dm[1]];
            let (_, _, f) = resize(g, [hx0, hy0], hp, true, alt);
            text_size = Some(((d.size0 * f).clamp(4.0, 1000.0), g, [hx0, hy0]));
        }
        Grip::Corner(_) | Grip::Edge(_) => {
            // Which side moves: -1 / +1 along the layer's own x and y (0: that axis stays).
            let (gx, gy): (f32, f32) = match d.grip {
                Grip::Corner(c) => ([-1.0, 1.0, 1.0, -1.0][c as usize & 3], [-1.0, -1.0, 1.0, 1.0][c as usize & 3]),
                Grip::Edge(e) => ([0.0, 1.0, 0.0, -1.0][e as usize & 3], [-1.0, 0.0, 1.0, 0.0][e as usize & 3]),
                _ => (0.0, 0.0),
            };
            let (rw, rh) = (d.rect[2].max(1e-3), d.rect[3].max(1e-3));
            let (kx0, ky0) = (mot.kx(), mot.ky());
            // Half width / height on the frame now.
            let (hx0, hy0) = ((rw * kx0 / 2.0).max(0.5), (rh * ky0 / 2.0).max(0.5));
            let (sn, cs) = mot.rot.to_radians().sin_cos();
            let local = |v: [f32; 2]| [v[0] * cs + v[1] * sn, -v[0] * sn + v[1] * cs];
            let world = |v: [f32; 2]| [v[0] * cs - v[1] * sn, v[0] * sn + v[1] * cs];
            // The handle, in the layer's axes from its centre, after the pointer's move.
            let dm = local([m[0] - d.m0[0], m[1] - d.m0[1]]);
            let mut hp = [gx * hx0 + dm[0], gy * hy0 + dm[1]];
            // The moving side sticks to the guides (unrotated layers, free resizing).
            let straight = (mot.rot % 360.0).abs() < 0.01;
            let (tx, ty) = if !ctrl && !shift && straight { targets(a, ci, w, h) } else { (Vec::new(), Vec::new()) };
            if gx != 0.0 {
                hp[0] += snap(&[q[0] + hp[0]], &tx, tol);
            }
            if gy != 0.0 {
                hp[1] += snap(&[q[1] + hp[1]], &ty, tol);
            }
            let ([hx, hy], c, f) = resize([gx, gy], [hx0, hy0], hp, shift, alt);
            let off = world(c);
            let qn = [q[0] + off[0], q[1] + off[1]];
            if straight && !tx.is_empty() {
                let b = [qn[0] - hx, qn[1] - hy, qn[0] + hx, qn[1] + hy];
                let only = |v: Vec<(f32, f32, f32)>, side: f32, lo: f32, hi: f32| -> Vec<(f32, f32, f32)> {
                    // Only guides for the side being dragged.
                    v.into_iter().filter(|t| (side < 0.0 && (t.0 - lo).abs() < 0.5) || (side > 0.0 && (t.0 - hi).abs() < 0.5)).collect()
                };
                d.guides = guides(&b, &only(tx, gx, b[0], b[2]), &only(ty, gy, b[1], b[3]));
            }
            let (kx, ky) = (2.0 * hx / rw, 2.0 * hy / rh);
            if a.clips[ci].drawn.as_ref().is_some_and(|g| g.shape > 0) {
                // Shapes change their own size (sharp edges); they sit at the frame centre.
                shape = Some((Some(2.0 * hx / kx0.max(1e-4) / w * 100.0), Some(2.0 * hy / ky0.max(1e-4) / h * 100.0)));
                set.extend([(0, (qn[0] - w / 2.0) / w), (1, (qn[1] - h / 2.0) / h)]);
            } else if shift {
                // Back to the shape at the start, scaled: Scale changes, the stretch is
                // the one from before the drag. (Every value is written each time, from
                // the drag's start, so pressing / releasing keys mid-drag never mixes.)
                let sc = mot.scale * f;
                let (ox, oy) = offset_at(sc * mot.sx, sc * mot.sy, mot.rot, qn);
                set.extend([(2, sc * 100.0), (5, mot.sx * 100.0), (6, mot.sy * 100.0), (0, ox), (1, oy)]);
            } else {
                // Stretch: Scale stays, Scale Width / Height take the difference.
                let sc = mot.scale.max(1e-4);
                let (ox, oy) = offset_at(kx, ky, mot.rot, qn);
                set.extend([(2, mot.scale * 100.0), (5, kx / sc * 100.0), (6, ky / sc * 100.0), (0, ox), (1, oy)]);
            }
        }
        Grip::Rotate => {
            let ang = |p: [f32; 2]| (p[1] - q[1]).atan2(p[0] - q[0]).to_degrees();
            let mut da = ang(m) - ang(d.m0);
            if da > 180.0 {
                da -= 360.0;
            } else if da < -180.0 {
                da += 360.0;
            }
            let mut r = mot.rot + da;
            if shift {
                r = (r / 15.0).round() * 15.0;
            }
            let (ox, oy) = offset_at(mot.kx(), mot.ky(), r, q);
            set.extend([(3, r), (0, ox), (1, oy)]);
        }
    }
    let tol = ((HNS / a.fps().max(1) as i64 / 2) as f64 * a.clips[ci].speed as f64).max(1.0) as i64;
    let s = a.clips[ci].src_at(a.playhead);
    let keys0 = super::fxpanel::key_times(&a.clips[ci]).len();
    let c = &mut a.clips[ci];
    for (k, v) in set {
        c.motion.param_mut(k).set_at(s, v, tol);
    }
    if let (Some((gw, gh)), Some(g)) = (shape, c.drawn.as_mut()) {
        if let Some(v) = gw {
            g.w.set_at(s, v.clamp(0.5, 400.0), tol);
        }
        if let Some(v) = gh {
            g.h.set_at(s, v.clamp(0.5, 400.0), tol);
        }
    }
    if let Some((sz, g, h0)) = text_size {
        c.style.size.set_at(s, sz, tol);
        // The text block's new size is measured (it isn't exactly in proportion), and
        // its centre placed so the opposite corner stays where it was (Alt: the centre).
        if let Some((r2, _)) = layer(a, ci) {
            let rc2 = [r2[0] + r2[2] / 2.0, r2[1] + r2[3] / 2.0];
            let (sn, cs) = mot.rot.to_radians().sin_cos();
            let target = if alt {
                q
            } else {
                let (hx, hy) = (r2[2] * mot.kx() / 2.0, r2[3] * mot.ky() / 2.0);
                let (lx, ly) = (g[0] * (hx - h0[0]), g[1] * (hy - h0[1]));
                [q[0] + lx * cs - ly * sn, q[1] + lx * sn + ly * cs]
            };
            let (dx, dy) = ((rc2[0] - w / 2.0) * mot.kx(), (rc2[1] - h / 2.0) * mot.ky());
            let (ox, oy) = ((target[0] - w / 2.0 - (dx * cs - dy * sn)) / w, (target[1] - h / 2.0 - (dx * sn + dy * cs)) / h);
            let c = &mut a.clips[ci];
            c.motion.param_mut(0).set_at(s, ox, tol);
            c.motion.param_mut(1).set_at(s, oy, tol);
        }
    }
    a.send_tl();
    // Moving the picture leaves the timeline as it was, unless a keyframe was added.
    if super::fxpanel::key_times(&a.clips[ci]).len() != keys0 {
        invalidate(a);
    } else {
        invalidate_live(a);
    }
}

/// Shift / Ctrl / Alt went down or up during a drag: redo it at the same pointer
/// position, so the change shows without moving the mouse. False when not dragging.
pub(super) fn rekey(a: &mut App) -> bool {
    let Some(Drag::Gizmo(mut d)) = a.drag.take() else { return false };
    let [x, y] = d.last;
    if d.moved {
        drag(a, &mut d, x, y);
    }
    a.drag = Some(Drag::Gizmo(d));
    true
}

pub(super) fn drag_end(a: &mut App, d: GDrag) {
    if d.moved {
        changed(a);
    } else {
        invalidate(a);
    }
}

pub(super) fn cursor(a: &App, x: f32, y: f32) -> Option<Cur> {
    if !active(a) || !a.lay.center.contains(x, y) {
        return None;
    }
    if let Some(g) = selected(a).and_then(|ci| grip_at(a, ci, x, y)) {
        return Some(match g {
            Grip::Move => Cur::Move,
            Grip::Rotate => Cur::Hand,
            _ => Cur::Cross,
        });
    }
    if !a.lay.vid.contains(x, y) {
        return None;
    }
    layer_at(a, x, y).map(|_| Cur::Move)
}

/// Axis-aligned bounds (x0, y0, x1, y1, frame px) of a layer after Motion.
fn bbox(mot: &MotionAt, rect: [f32; 4], w: f32, h: f32) -> [f32; 4] {
    let [x, y, rw, rh] = rect;
    let q = [[x, y], [x + rw, y], [x + rw, y + rh], [x, y + rh]].map(|p| apply(mot, p, w, h));
    let (mut b0, mut b1) = ([f32::MAX; 2], [f32::MIN; 2]);
    for p in q {
        for i in 0..2 {
            b0[i] = b0[i].min(p[i]);
            b1[i] = b1[i].max(p[i]);
        }
    }
    [b0[0], b0[1], b1[0], b1[1]]
}

/// How far to move so the nearest of `mine` lands on a target (0 when none is within
/// `tol`). Targets: (position, extent start, extent end).
fn snap(mine: &[f32], targets: &[(f32, f32, f32)], tol: f32) -> f32 {
    let mut best: Option<f32> = None;
    for v in mine {
        for (t, _, _) in targets {
            let off = t - v;
            if off.abs() < tol && best.is_none_or(|b| off.abs() < b.abs()) {
                best = Some(off);
            }
        }
    }
    best.unwrap_or(0.0)
}

/// Resizing by a handle, in the layer's own axes from its centre. `g`: which sides move
/// (-1 / +1, 0: that axis stays), `h0`: half width / height before, `hp`: where the
/// handle is now. The far side stays put (Alt: both sides move, about the centre);
/// Shift keeps the proportions. Returns the new half size, the centre's move and the
/// proportional factor (1 without Shift).
fn resize(g: [f32; 2], h0: [f32; 2], hp: [f32; 2], shift: bool, alt: bool) -> ([f32; 2], [f32; 2], f32) {
    let half = |i: usize| -> f32 {
        if g[i] == 0.0 {
            h0[i]
        } else if alt {
            (g[i] * hp[i]).max(0.5)
        } else {
            ((hp[i] + g[i] * h0[i]) * g[i] / 2.0).max(0.5)
        }
    };
    let mut hh = [half(0), half(1)];
    let mut f = 1.0;
    if shift {
        // The original proportions. A corner follows the pointer along the diagonal
        // (from the far corner, or the centre with Alt); a side follows its own axis.
        f = if g[0] != 0.0 && g[1] != 0.0 {
            let k = if alt { 1.0 } else { 2.0 };
            let v0 = [g[0] * h0[0] * k, g[1] * h0[1] * k];
            let v = if alt { hp } else { [hp[0] + g[0] * h0[0], hp[1] + g[1] * h0[1]] };
            (v[0] * v0[0] + v[1] * v0[1]) / (v0[0] * v0[0] + v0[1] * v0[1]).max(1e-6)
        } else if g[0] != 0.0 {
            hh[0] / h0[0]
        } else {
            hh[1] / h0[1]
        };
        f = f.max(0.5 / h0[0].min(h0[1]));
        hh = [h0[0] * f, h0[1] * f];
    }
    let centre = |i: usize| if g[i] == 0.0 || alt { 0.0 } else { g[i] * (hh[i] - h0[i]) };
    (hh, [centre(0), centre(1)], f)
}

/// Snap targets on each axis: (position, extent start, extent end) for the frame's
/// edges and centre and every other visible layer's.
fn targets(a: &App, ci: usize, w: f32, h: f32) -> (Vec<(f32, f32, f32)>, Vec<(f32, f32, f32)>) {
    let mut tx = vec![(0.0, 0.0, h), (w / 2.0, 0.0, h), (w, 0.0, h)];
    let mut ty = vec![(0.0, 0.0, w), (h / 2.0, 0.0, w), (h, 0.0, w)];
    for i in (0..a.clips.len()).filter(|i| *i != ci) {
        let Some((r, m)) = layer(a, i) else { continue };
        if m.opacity <= 0.0 {
            continue;
        }
        let o = bbox(&m, r, w, h);
        for v in [o[0], (o[0] + o[2]) / 2.0, o[2]] {
            tx.push((v, o[1], o[3]));
        }
        for v in [o[1], (o[1] + o[3]) / 2.0, o[3]] {
            ty.push((v, o[0], o[2]));
        }
    }
    (tx, ty)
}

/// Guide lines for the targets bounds `b` (x0, y0, x1, y1) lines up with, each from
/// the layer to what it lines up with.
fn guides(b: &[f32; 4], tx: &[(f32, f32, f32)], ty: &[(f32, f32, f32)]) -> Vec<([f32; 2], [f32; 2])> {
    let mut out: Vec<([f32; 2], [f32; 2])> = Vec::new();
    let mx = [b[0], (b[0] + b[2]) / 2.0, b[2]];
    let my = [b[1], (b[1] + b[3]) / 2.0, b[3]];
    for (t, lo, hi) in tx {
        if mx.iter().any(|v| (v - t).abs() < 0.5) && !out.iter().any(|g| g.0[0] == g.1[0] && (g.0[0] - t).abs() < 0.5) {
            out.push(([*t, lo.min(b[1])], [*t, hi.max(b[3])]));
        }
    }
    for (t, lo, hi) in ty {
        if my.iter().any(|v| (v - t).abs() < 0.5) && !out.iter().any(|g| g.0[1] == g.1[1] && (g.0[1] - t).abs() < 0.5) {
            out.push(([lo.min(b[0]), *t], [hi.max(b[2]), *t]));
        }
    }
    out
}

/// The outline and handles of the selected layer.
pub(super) fn draw(a: &App, cv: &mut Canvas) {
    if !active(a) {
        return;
    }
    let Some(ci) = selected(a) else { return };
    let Some((rect, mot)) = layer(a, ci) else { return };
    let q = corners(a, rect, &mot);
    // A scaled-up picture's outline stays inside the monitor panel.
    cv.set_clip(Some(a.lay.vid));
    if let Some(Drag::Gizmo(d)) = &a.drag {
        if d.id == a.clips[ci].id && !d.guides.is_empty() {
            let mut pb = PathBuilder::new();
            for (p0, p1) in &d.guides {
                let (s0, s1) = (to_screen(a, *p0), to_screen(a, *p1));
                pb.move_to(s0[0].round() + 0.5, s0[1].round() + 0.5);
                pb.line_to(s1[0].round() + 0.5, s1[1].round() + 0.5);
            }
            let path = pb.finish();
            cv.stroke(&path, &solid(rgba(0, 0, 0, 120)), 3.0);
            cv.stroke(&path, &solid(rgb(255, 50, 60)), 1.0);
        }
    }
    draw_handles(a, cv, &q);
    cv.set_clip(None);
}

fn draw_handles(a: &App, cv: &mut Canvas, q: &[[f32; 2]; 4]) {
    let q = *q;
    let accent = rgb(90, 160, 240);
    let shadow = rgba(0, 0, 0, 140);
    let mut pb = PathBuilder::new();
    pb.move_to(q[0][0], q[0][1]);
    for p in &q[1..] {
        pb.line_to(p[0], p[1]);
    }
    pb.close();
    let (top, rh) = rot_handle(a, &q);
    pb.move_to(top[0], top[1]);
    pb.line_to(rh[0], rh[1]);
    let path = pb.finish();
    cv.stroke(&path, &solid(shadow), 3.0);
    cv.stroke(&path, &solid(accent), 1.2);
    let mut handles: Vec<[f32; 2]> = q.to_vec();
    handles.extend((0..4).map(|k| mid(q[k], q[(k + 1) % 4])));
    for p in handles {
        let r = ui::rrect(p[0] - 4.5, p[1] - 4.5, 9.0, 9.0, 1.5);
        cv.fill(&r, &solid(rgb(255, 255, 255)));
        cv.stroke(&r, &solid(accent), 1.2);
    }
    let c = PathBuilder::from_circle(rh[0], rh[1], 5.0);
    cv.fill(&c, &solid(rgb(255, 255, 255)));
    cv.stroke(&c, &solid(accent), 1.2);
    // Centre cross.
    let c = mid(q[0], q[2]);
    let mut pb = PathBuilder::new();
    pb.move_to(c[0] - 5.0, c[1]);
    pb.line_to(c[0] + 5.0, c[1]);
    pb.move_to(c[0], c[1] - 5.0);
    pb.line_to(c[0], c[1] + 5.0);
    let path = pb.finish();
    cv.stroke(&path, &solid(shadow), 3.0);
    cv.stroke(&path, &solid(rgb(255, 255, 255)), 1.2);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_matches_motion_quad() {
        let mot = MotionAt { x: 0.1, y: -0.05, scale: 1.3, rot: 25.0, opacity: 1.0, sx: 1.0, sy: 1.0 };
        let q = mot.quad((100, 50, 300, 200), 640, 360);
        let p = apply(&mot, [100.0, 50.0], 640.0, 360.0);
        assert!((p[0] - q[0][0]).abs() < 1e-3 && (p[1] - q[0][1]).abs() < 1e-3);
        let p = apply(&mot, [400.0, 250.0], 640.0, 360.0);
        assert!((p[0] - q[3][0]).abs() < 1e-3 && (p[1] - q[3][1]).abs() < 1e-3);
    }

    #[test]
    fn point_in_rotated_quad() {
        let q = [[0.0, 0.0], [10.0, 2.0], [8.0, 12.0], [-2.0, 10.0]];
        assert!(inside(&q, [4.0, 5.0]));
        assert!(!inside(&q, [12.0, 5.0]));
        let q2 = [q[0], q[3], q[2], q[1]];
        assert!(inside(&q2, [4.0, 5.0]));
    }

    #[test]
    fn resize_modes() {
        let h0 = [50.0, 25.0];
        // Right edge dragged 20 px out: 20 wider, the left side stays (centre moves 10).
        let (hh, c, _) = resize([1.0, 0.0], h0, [70.0, 0.0], false, false);
        assert_eq!((hh, c), ([60.0, 25.0], [10.0, 0.0]));
        // Alt: about the centre, both sides move.
        let (hh, c, _) = resize([1.0, 0.0], h0, [70.0, 0.0], false, true);
        assert_eq!((hh, c), ([70.0, 25.0], [0.0, 0.0]));
        // Free corner (bottom-right) stretch: each axis on its own.
        let (hh, c, _) = resize([1.0, 1.0], h0, [70.0, 45.0], false, false);
        assert_eq!((hh, c), ([60.0, 35.0], [10.0, 10.0]));
        // Shift: proportions kept, following the pointer along the diagonal from the far
        // corner: (120, 51) on (100, 50) -> 14550 / 12500.
        let (hh, c, f) = resize([1.0, 1.0], h0, [70.0, 26.0], true, false);
        assert!((f - 1.164).abs() < 1e-4 && (hh[0] / hh[1] - 2.0).abs() < 1e-5);
        // ... with the far corner still in place.
        assert!((c[0] - (hh[0] - 50.0)).abs() < 1e-4 && (c[1] - (hh[1] - 25.0)).abs() < 1e-4);
        // Shift + Alt: about the centre, along the diagonal from it.
        let (hh, c, f) = resize([1.0, 1.0], h0, [60.0, 30.0], true, true);
        assert!((f - 1.2).abs() < 1e-5 && (hh[0] - 60.0).abs() < 1e-4 && c == [0.0, 0.0]);
        // Shift after a free stretch: the same pointer always gives the same, original
        // proportions (nothing carried over from earlier moves).
        let a1 = resize([1.0, 1.0], h0, [90.0, 10.0], true, false);
        let _ = resize([1.0, 1.0], h0, [90.0, 10.0], false, false);
        assert_eq!(a1, resize([1.0, 1.0], h0, [90.0, 10.0], true, false));
        // Shift on an edge: the other axis grows too, centred.
        let (hh, c, f) = resize([0.0, -1.0], h0, [0.0, -35.0], true, false);
        assert!((f - 1.2).abs() < 1e-5 && (hh[0] - 60.0).abs() < 1e-4 && c[0] == 0.0 && (c[1] + 5.0).abs() < 1e-4);
        // Dragged past the far side: stops at a small size, never flips.
        let (hh, _, _) = resize([1.0, 0.0], h0, [-80.0, 0.0], false, false);
        assert_eq!(hh[0], 0.5);
        // Stretch on the Motion side: Scale Width / Height scale the axes apart.
        let m = MotionAt { x: 0.0, y: 0.0, scale: 1.0, rot: 0.0, opacity: 1.0, sx: 2.0, sy: 0.5 };
        let b = bbox(&m, [40.0, 40.0, 20.0, 20.0], 100.0, 100.0);
        assert!((b[0] - 30.0).abs() < 1e-4 && (b[2] - 70.0).abs() < 1e-4 && (b[1] - 45.0).abs() < 1e-4 && (b[3] - 55.0).abs() < 1e-4);
    }

    #[test]
    fn snaps_to_nearest_target_within_reach() {
        let t = [(0.0, 0.0, 10.0), (50.0, 0.0, 10.0), (100.0, 0.0, 10.0)];
        // Right edge 3 px from 100, centre 8 px from 50: the closer one wins.
        assert_eq!(snap(&[94.0, 42.0, 97.0], &t, 6.0), 3.0);
        assert_eq!(snap(&[20.0, 30.0, 40.0], &t, 6.0), 0.0);
        let b = bbox(&MotionAt { x: 0.0, y: 0.0, scale: 1.0, rot: 90.0, opacity: 1.0, sx: 1.0, sy: 1.0 }, [40.0, 45.0, 20.0, 10.0], 100.0, 100.0);
        assert!((b[0] - 45.0).abs() < 1e-3 && (b[1] - 40.0).abs() < 1e-3 && (b[2] - 55.0).abs() < 1e-3 && (b[3] - 60.0).abs() < 1e-3);
    }
}
