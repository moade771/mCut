//! Bins: folders in the Project panel (in the list view). A bin row opens and
//! closes with a click, renames on double-click, and takes files dropped on it; files in
//! an open bin are listed under it, indented. Files not in a bin come after the bins.

use super::*;
use crate::ui::{Align, Canvas, Font, rgb, rgba, solid};

pub(super) struct Bin {
    pub name: String,
    pub open: bool,
}

/// One line of the Project list.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PRow {
    Bin(usize),
    /// (media index, inside a bin)
    Media(usize, bool),
}

/// The bin of media `i` (0 = none, k = `bins[k - 1]`).
pub(super) fn bin_of(a: &App, i: usize) -> usize {
    a.media_bin.get(i).copied().unwrap_or(0)
}

pub(super) fn set_bin(a: &mut App, i: usize, b: usize) {
    if a.media_bin.len() <= i {
        a.media_bin.resize(i + 1, 0);
    }
    a.media_bin[i] = b;
}

pub(super) fn rows(a: &App) -> Vec<PRow> {
    let mut v = Vec::new();
    for (k, b) in a.bins.iter().enumerate() {
        v.push(PRow::Bin(k));
        if b.open {
            v.extend((0..a.media.len()).filter(|i| bin_of(a, *i) == k + 1).map(|i| PRow::Media(i, true)));
        }
    }
    v.extend((0..a.media.len()).filter(|i| bin_of(a, *i) == 0).map(|i| PRow::Media(i, false)));
    v
}

pub(super) fn new_bin(a: &mut App) {
    let mut n = a.bins.len() + 1;
    while a.bins.iter().any(|b| b.name == t("bin_default").replace("{n}", &n.to_string())) {
        n += 1;
    }
    a.bins.push(Bin { name: t("bin_default").replace("{n}", &n.to_string()), open: true });
    // Selected file goes in the new bin, ("new bin from selection").
    if let Some(i) = a.media_sel {
        set_bin(a, i, a.bins.len());
    }
    start_rename(a, a.bins.len() - 1);
    invalidate(a);
}

/// Remove bin `k`; its files go back to the top level.
pub(super) fn delete_bin(a: &mut App, k: usize) {
    if k >= a.bins.len() {
        return;
    }
    a.bins.remove(k);
    for b in a.media_bin.iter_mut() {
        if *b == k + 1 {
            *b = 0;
        } else if *b > k + 1 {
            *b -= 1;
        }
    }
    a.bin_edit = None;
    a.grid_bin = None;
    sync_edit(a);
    invalidate(a);
}

pub(super) fn start_rename(a: &mut App, k: usize) {
    a.bin_edit = Some(k);
    a.edit_for = None;
    sync_edit(a);
    unsafe {
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(a.edit));
        SendMessageW(a.edit, windows::Win32::UI::Controls::EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
    }
}

/// Files dropped on the Project list: into the bin under the pointer (or its file's
/// bin), or out to the top level below the bins. True if it was a drop on the list.
pub(super) fn drop_media(a: &mut App, idx: usize, x: f32, y: f32) -> bool {
    if a.lay.pane_at(x, y) != Some(super::layout::Pane::Project) {
        return false;
    }
    let target = layout::main_items(a).into_iter().find(|i| i.r.contains(x, y)).and_then(|i| match i.w {
        W::BinRow(k) => Some(k + 1),
        W::MediaRow(m) => Some(bin_of(a, m)),
        W::GridBack => Some(0),
        _ => None,
    });
    // In a bin's grid, empty space means that bin.
    let here = if a.s.grid { a.grid_bin.map_or(0, |k| k + 1) } else { 0 };
    let b = target.unwrap_or(here);
    if bin_of(a, idx) != b {
        set_bin(a, idx, b);
        if b > 0 {
            a.bins[b - 1].open = true;
        }
        invalidate(a);
    }
    true
}

pub(super) fn draw_row(a: &App, cv: &mut Canvas, k: usize, r: R, hover: bool) {
    let th = th();
    let Some(b) = a.bins.get(k) else { return };
    if hover {
        cv.selection(r, false);
    }
    // disclosure triangle
    let (cx, cy) = (r.x + 10.0, r.y + r.h / 2.0);
    let mut pb = tiny_skia::PathBuilder::new();
    if b.open {
        pb.move_to(cx - 4.0, cy - 2.0);
        pb.line_to(cx + 4.0, cy - 2.0);
        pb.line_to(cx, cy + 3.0);
    } else {
        pb.move_to(cx - 2.0, cy - 4.0);
        pb.line_to(cx + 3.0, cy);
        pb.line_to(cx - 2.0, cy + 4.0);
    }
    pb.close();
    cv.fill(&pb.finish(), &solid(rgba(170, 176, 190, 230)));
    cv.icon(&a.ic.folder, r.x + 20.0, r.y + (r.h - a.ic.folder.height() as f32 / a.scale) / 2.0);
    let n = (0..a.media.len()).filter(|i| bin_of(a, *i) == k + 1).count();
    if a.bin_edit != Some(k) {
        cv.text(R::new(r.x + 46.0, r.y, r.w - 90.0, r.h), b.name.clone(), th.text, Font::Bold, Align::Left, false);
    }
    cv.text(R::new(r.x + r.w - 44.0, r.y, 38.0, r.h), n.to_string(), th.dim, Font::Small, Align::Right, false);
}

// ------------------------------------------------------------------ grid view

/// Tiles shrink to fit at least two columns in a narrow panel.
const TILE_MIN_W: f32 = 88.0;

/// (columns, tile width, tile height, picture height) for panel `p`.
fn tile_geo(p: R) -> (usize, f32, f32, f32) {
    let n = (((p.w - 8.0) / (TILE_MIN_W + 4.0)).floor() as usize).clamp(1, (((p.w - 8.0) / 122.0).ceil() as usize).max(1));
    let tw = ((p.w - 8.0) / n as f32 - 4.0).min(150.0);
    let ph = (tw * 0.56).round();
    (n, tw, ph + 44.0, ph)
}

/// One tile of the grid: back out of the bin, a bin, or a file.
#[derive(Clone, Copy)]
enum GEntry {
    Back,
    Bin(usize),
    Media(usize),
}

fn grid_entries(a: &App) -> Vec<GEntry> {
    let mut v = Vec::new();
    match a.grid_bin.filter(|k| *k < a.bins.len()) {
        Some(k) => {
            v.push(GEntry::Back);
            v.extend((0..a.media.len()).filter(|i| bin_of(a, *i) == k + 1).map(GEntry::Media));
        }
        None => {
            v.extend((0..a.bins.len()).map(GEntry::Bin));
            v.extend((0..a.media.len()).filter(|i| bin_of(a, *i) == 0).map(GEntry::Media));
        }
    }
    v
}

fn cols(p: R) -> usize {
    tile_geo(p).0
}

/// Height of one scroll step (a list row or a row of tiles).
pub(super) fn line_h(a: &App) -> f32 {
    if a.s.grid { tile_geo(layout::project_rect(a)).2 + 4.0 } else { layout::ROW_H }
}

/// How many list rows / tile rows there are, and how many fit.
pub(super) fn lines(a: &App) -> usize {
    if a.s.grid { grid_entries(a).len().div_ceil(cols(layout::project_rect(a))) } else { rows(a).len() }
}

pub(super) fn visible_lines(a: &App) -> usize {
    if a.s.grid {
        let p = layout::project_rect(a);
        (((p.y + p.h - 40.0) - (p.y + 64.0)) / (tile_geo(p).2 + 4.0)).floor().max(1.0) as usize
    } else {
        layout::media_rows(a)
    }
}

pub(super) fn grid_items(a: &App, p: R, v: &mut Vec<Item>) {
    let (n, tw, th, _) = tile_geo(p);
    let gap = ((p.w - 8.0 - n as f32 * tw) / n as f32).max(4.0);
    let entries = grid_entries(a);
    let first = a.media_scroll * n;
    for (k, e) in entries.iter().enumerate().skip(first).take(visible_lines(a) * n) {
        let k = k - first;
        let (row, col) = ((k / n) as f32, (k % n) as f32);
        let r = R::new(p.x + 4.0 + gap / 2.0 + col * (tw + gap), p.y + 64.0 + row * (th + 4.0), tw, th);
        let w = match e {
            GEntry::Back => W::GridBack,
            GEntry::Bin(b) => W::BinRow(*b),
            GEntry::Media(i) => W::MediaRow(*i),
        };
        v.push(it(w, r, Kind::GridItem, ""));
    }
}

pub(super) fn draw_tile(a: &mut App, cv: &mut Canvas, w: W, r: R, hover: bool) {
    let th = th();
    let sel = matches!(w, W::MediaRow(i) if a.media_sel == Some(i));
    if sel {
        cv.selection(r, true);
    } else if hover {
        cv.selection(r, false);
    }
    let pic = R::new(r.x + 5.0, r.y + 5.0, r.w - 10.0, r.h - 44.0);
    let (ty, dy) = (pic.y + pic.h + 3.0, pic.y + pic.h + 19.0);
    let text_col = if sel { super::draw::on_sel_color() } else { th.text };
    let dim_col = if sel { super::draw::on_sel_color() } else { th.dim };
    match w {
        W::GridBack => {
            cv.fill(&ui::rrect(pic.x, pic.y, pic.w, pic.h, 4.0), &solid(rgba(128, 136, 150, 40)));
            cv.text(pic, "\u{2190}", th.text, Font::Title, Align::Center, false);
            let name = a.grid_bin.and_then(|k| a.bins.get(k)).map(|b| b.name.clone()).unwrap_or_default();
            cv.text(R::new(r.x + 4.0, ty, r.w - 8.0, 16.0), t("grid_back"), th.text, Font::Bold, Align::Center, false);
            cv.text(R::new(r.x + 4.0, dy, r.w - 8.0, 14.0), name, th.dim, Font::Small, Align::Center, false);
        }
        W::BinRow(k) => {
            let Some(b) = a.bins.get(k) else { return };
            cv.fill(&ui::rrect(pic.x, pic.y, pic.w, pic.h, 4.0), &solid(rgba(240, 180, 60, 36)));
            let (iw, ih) = (a.ic.folder.width() as f32 / a.scale, a.ic.folder.height() as f32 / a.scale);
            cv.icon(&a.ic.folder, pic.x + (pic.w - iw) / 2.0, pic.y + (pic.h - ih) / 2.0);
            let n = (0..a.media.len()).filter(|i| bin_of(a, *i) == k + 1).count();
            if a.bin_edit != Some(k) {
                cv.text(R::new(r.x + 4.0, ty, r.w - 8.0, 16.0), b.name.clone(), text_col, Font::Bold, Align::Center, false);
            }
            cv.text(R::new(r.x + 4.0, dy, r.w - 8.0, 14.0), t("n_items").replace("{n}", &n.to_string()), dim_col, Font::Small, Align::Center, false);
        }
        W::MediaRow(idx) => {
            cv.fill(&ui::rrect(pic.x, pic.y, pic.w, pic.h, 4.0), &solid(rgb(10, 11, 13)));
            let m = a.media[idx].clone();
            if let Some(pm) = a.thumb(idx).cloned() {
                let (pw, ph) = (pm.width() as f32, pm.height() as f32);
                let k = (pic.w / pw).min(pic.h / ph);
                let tile = R::new(pic.x + (pic.w - pw * k) / 2.0, pic.y + (pic.h - ph * k) / 2.0, pw * k, ph * k);
                cv.image(&pm, tile, tile);
            } else if m.kind() == Some(crate::media::MediaKind::Audio) {
                let (iw, ih) = (a.ic.note.width() as f32 / a.scale, a.ic.note.height() as f32 / a.scale);
                cv.icon(&a.ic.note, pic.x + (pic.w - iw) / 2.0, pic.y + (pic.h - ih) / 2.0);
            }
            // length in the corner of the picture
            if let Some(info) = m.info.get() {
                if info.kind != crate::media::MediaKind::Image {
                    let d = dur_str(info.duration);
                    let b = R::new(pic.x + pic.w - 46.0, pic.y + pic.h - 17.0, 43.0, 15.0);
                    cv.fill(&ui::rrect(b.x, b.y, b.w, b.h, 3.0), &solid(rgba(0, 0, 0, 170)));
                    cv.text(b, d, 0xFFFFFF, Font::Small, Align::Center, false);
                }
            }
            let failed = m.failed.get().is_some();
            cv.text(R::new(r.x + 4.0, ty, r.w - 8.0, 16.0), m.name.clone(), if failed { th.rec } else { text_col }, Font::Bold, Align::Center, false);
            let detail = match m.info.get() {
                Some(i) if i.width > 0 => format!("{} x {}", i.width, i.height),
                Some(_) => t("kind_audio").to_string(),
                None if failed => t("m_failed").replace("{err}", ""),
                None => t("m_loading").to_string(),
            };
            cv.text(R::new(r.x + 4.0, dy, r.w - 8.0, 14.0), detail, dim_col, Font::Small, Align::Center, false);
        }
        _ => {}
    }
}

/// The list / grid switch: shows the view you'd switch to.
pub(super) fn draw_view_toggle(a: &App, cv: &mut Canvas, r: R) {
    let col = solid(if th().dark { crate::ui::rgb(225, 228, 236) } else { crate::ui::rgb(40, 44, 52) });
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    if a.s.grid {
        // list lines
        for k in 0..3 {
            let y = cy - 5.0 + k as f32 * 5.0;
            cv.rect(R::new(cx - 7.0, y - 1.0, 2.5, 2.5), &col);
            cv.rect(R::new(cx - 3.0, y - 0.5, 10.0, 1.6), &col);
        }
    } else {
        // 2 x 2 squares
        for (dx, dy) in [(-7.0, -7.0), (1.0, -7.0), (-7.0, 1.0), (1.0, 1.0)] {
            cv.fill(&ui::rrect(cx + dx, cy + dy, 6.0, 6.0, 1.0), &col);
        }
    }
}
