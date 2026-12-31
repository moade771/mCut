//! Painting the main window: menu bar, Project / Titles, program monitor, Properties,
//! tools bar, timeline, status bar and the dialogs. The monitor and timeline panels are
//! cached so a playback frame only restores them and draws the picture and playhead.

use tiny_skia::PathBuilder;
#[cfg(windows)]
use windows::Win32::Graphics::Gdi::*;

use super::*;
use crate::media::MediaKind;
use crate::ui::{Align, Canvas, Font, radial, rgb, rgba, solid, vgrad};

fn on_sel() -> u32 {
    let t = th();
    if t.flat { t.on_sel } else { ui::ON_SELECTION }
}

/// Text colour on a selection highlight.
pub(super) fn on_sel_color() -> u32 {
    on_sel()
}

#[cfg(windows)]
pub(super) fn paint_main(a: &mut App, hdc: HDC, rc: RECT) {
    let _t = crate::prof::time(if a.dirty_full { "ui.paint (full)" } else { "ui.paint (partial)" });
    crate::prof::event("paint");
    let s = a.scale;
    let (dw, dh) = ((a.lay.w * s).ceil() as u32, (a.lay.h * s).ceil() as u32);
    if a.surface.as_ref().is_none_or(|sf| sf.w != dw || sf.h != dh) {
        a.surface = Surface::new(dw.max(1), dh.max(1));
        a.dirty_full = true;
    }
    let Some(mut surface) = a.surface.take() else { return };
    let dc = surface.dc;
    render_main_into(a, &mut surface);
    let (x0, y0) = (rc.left.max(0), rc.top.max(0));
    let (x1, y1) = (rc.right.min(dw as i32), rc.bottom.min(dh as i32));
    unsafe {
        if x1 > x0 && y1 > y0 {
            let _ = BitBlt(hdc, x0, y0, x1 - x0, y1 - y0, Some(dc), x0, y0, SRCCOPY);
        }
    }
    a.surface = Some(surface);
}

#[cfg(target_os = "macos")]
pub(super) fn paint_main_mac(a: &mut App) {
    let _t = crate::prof::time(if a.dirty_full { "ui.paint (full)" } else { "ui.paint (partial)" });
    crate::prof::event("paint");
    let s = a.scale;
    let (dw, dh) = ((a.lay.w * s).ceil() as u32, (a.lay.h * s).ceil() as u32);
    if a.surface.as_ref().is_none_or(|sf| sf.w != dw || sf.h != dh) {
        a.surface = Surface::new(dw.max(1), dh.max(1));
        a.dirty_full = true;
    }
    let Some(mut surface) = a.surface.take() else { return };
    render_main_into(a, &mut surface);
    let (sw, sh) = (surface.w, surface.h);
    host::present(a.hwnd, surface.bytes(), sw, sh);
    a.surface = Some(surface);
}

fn render_main_into(a: &mut App, surface: &mut Surface) {
    let s = a.scale;
    let dc = surface.dc;
    let (full, prev, tl, frame) = (a.dirty_full, a.dirty_prev, a.dirty_tl, a.dirty_frame || a.dirty_zone.is_some());
    if full || prev || tl || frame {
        let (center, tlr) = (a.lay.center, a.lay.tl);
        let mut cv = Canvas::new(surface.pixmap(), s, a.lay.w, a.rtl());
        // 1. Static parts; the monitor and timeline pixels are kept for playback frames.
        if full {
            draw_all(a, &mut cv);
        } else {
            if let Some(z) = a.dirty_zone {
                draw_zone(a, &mut cv, z);
            }
            if prev {
                draw_preview(a, &mut cv);
            }
            if tl {
                timeline::draw(a, &mut cv);
            }
        }
        cv.flush_text(dc, &a.fonts);
        #[cfg(windows)]
        unsafe {
            let _ = GdiFlush();
        }
        let mut late = false;
        if full || prev {
            save_region(&mut cv, center, &mut a.prev_cache);
        } else if !restore_region(&mut cv, center, &a.prev_cache) {
            draw_preview(a, &mut cv);
            late = true;
        }
        if full || tl {
            save_region(&mut cv, tlr, &mut a.tl_cache);
        } else if !restore_region(&mut cv, tlr, &a.tl_cache) {
            timeline::draw(a, &mut cv);
            late = true;
        }
        if late {
            cv.flush_text(dc, &a.fonts);
            #[cfg(windows)]
            unsafe {
                let _ = GdiFlush();
            }
            save_region(&mut cv, center, &mut a.prev_cache);
            save_region(&mut cv, tlr, &mut a.tl_cache);
        }
        // 2. The moving parts.
        preview_overlay(a, &mut cv);
        timeline::overlay(a, &mut cv);
        cv.flush_text(dc, &a.fonts);
        draw_pane_drop(a, &mut cv);
        cv.flush_text(dc, &a.fonts);
        // 3. A dialog on top.
        if let Some(m) = a.modal {
            draw_modal(a, &mut cv, m);
            cv.flush_text(dc, &a.fonts);
        }
    }
    if a.dirty_status && !full {
        let mut cv = Canvas::new(surface.pixmap(), s, a.lay.w, a.rtl());
        draw_status(a, &mut cv);
        cv.flush_text(dc, &a.fonts);
    }
    a.dirty_status = false;
    a.dirty_full = false;
    a.dirty_prev = false;
    a.dirty_tl = false;
    a.dirty_frame = false;
    a.dirty_zone = None;
}

fn inside(r: R, area: R) -> bool {
    r.x >= area.x && r.y >= area.y && r.x + r.w <= area.x + area.w + 0.5 && r.y + r.h <= area.y + area.h + 0.5
}

fn label(cv: &mut Canvas, x: f32, y: f32, w: f32, key: &str) {
    cv.text(R::new(x, y, w, 26.0), t(key), th().dim, Font::Normal, Align::Left, false);
}

fn draw_all(a: &mut App, cv: &mut Canvas) {
    let l = a.lay;
    {
        let _t = crate::prof::time("ui.all.background");
        cv.background(l.w, l.h);
        if l.menu.h > 0.0 {
            cv.bar(l.menu, false);
        }
        cv.bar(l.tools, false);
    }
    {
        let _t = crate::prof::time("ui.all.panes");
        draw_panes(a, cv);
        draw_status(a, cv);
    }
    let its = {
        let _t = crate::prof::time("ui.all.main_items");
        layout::main_items(a)
    };
    {
        let _t = crate::prof::time("ui.all.items");
        for i in its.iter().filter(|i| i.kind != Kind::Area && !inside(i.r, l.center) && !inside(i.r, l.tl)) {
            draw_item(a, cv, i);
        }
    }
    {
        let _t = crate::prof::time("ui.all.preview");
        draw_preview(a, cv);
    }
    timeline::draw(a, cv);
}

/// Redraw one docking zone over the last picture (clipped to it): what `draw_all` would
/// draw there.
fn draw_zone(a: &mut App, cv: &mut Canvas, z: R) {
    let _t = crate::prof::time("ui.zone");
    let l = a.lay;
    cv.set_clip(Some(z));
    cv.background_in(z, l.h);
    cv.panel(z, "", None);
    draw_pane_content(a, cv, Some(z));
    let its = layout::main_items(a);
    let meets = |r: R| r.x < z.x + z.w && r.x + r.w > z.x && r.y < z.y + z.h && r.y + r.h > z.y;
    for i in its.iter().filter(|i| i.kind != Kind::Area && meets(i.r) && !inside(i.r, l.center) && !inside(i.r, l.tl)) {
        draw_item(a, cv, i);
    }
    cv.set_clip(None);
}

pub(super) fn status_line(a: &App) -> (String, u32) {
    let th = th();
    if let Some(st) = &a.export {
        return (t("st_exporting").replace("{pct}", &st.pct.load(Ordering::Relaxed).to_string()), th.warn);
    }
    if let Some(m) = &a.msg {
        return (m.clone(), th.accent);
    }
    if a.loading > 0 {
        return (t("st_loading").replace("{n}", &a.loading.to_string()), th.dim);
    }
    if let Some((m, pct)) = proxy_progress(a) {
        let left = crate::proxy::pending().max(1);
        return (t("st_proxies").replace("{name}", &m.name).replace("{pct}", &pct.to_string()).replace("{n}", &left.to_string()), th.dim);
    }
    (String::new(), th.dim)
}

/// The video whose proxy is being made, and how far along it is (percent).
fn proxy_progress(a: &App) -> Option<(&MediaShared, u8)> {
    a.media.iter().filter_map(|m| {
        let p = m.proxy_pct.load(Ordering::Relaxed);
        (p != NO_PROXY).then_some((&**m, p))
    }).max_by_key(|x| x.1)
}

fn draw_status(a: &mut App, cv: &mut Canvas) {
    let th = th();
    let r = a.lay.status;
    cv.bar(r, true);
    // Only what matters right now: export / loading progress, messages and errors.
    let (msg, col) = status_line(a);
    cv.text(R::new(r.x + 10.0, r.y, r.w - 180.0, r.h), msg, col, Font::Small, Align::Left, false);
    let rx = r.x + r.w - 10.0;
    let progress = if let Some(st) = &a.export {
        Some(st.pct.load(Ordering::Relaxed) as f32 / 100.0)
    } else if a.loading > 0 {
        // Media being read: a moving stripe (no total is known up front).
        None
    } else if let Some((_, pct)) = proxy_progress(a) {
        Some(pct as f32 / 100.0)
    } else {
        return;
    };
    let bar = R::new(rx - 160.0, r.y + 6.0, 160.0, r.h - 12.0);
    cv.field(bar, false);
    match progress {
        Some(pct) => cv.rect(R::new(bar.x + 1.0, bar.y + 1.0, (bar.w - 2.0) * pct, bar.h - 2.0), &solid(rgb(80, 160, 240))),
        None => {
            let phase = (a.meter_at.elapsed().as_millis() % 1200) as f32 / 1200.0;
            let x = bar.x + 1.0 + (bar.w - 42.0) * phase;
            cv.rect(R::new(x, bar.y + 1.0, 40.0, bar.h - 2.0), &solid(rgb(80, 160, 240)));
        }
    }
    let _ = th;
}

/// The dock zones' panels and each open panel's own drawing.
fn draw_panes(a: &mut App, cv: &mut Canvas) {
    for z in 0..4 {
        let r = a.lay.zones[z];
        if r.w > 1.0 {
            cv.panel(r, "", None);
        }
    }
    draw_pane_content(a, cv, None);
}

/// The panels' own contents (only those inside `only`, when given).
fn draw_pane_content(a: &mut App, cv: &mut Canvas, only: Option<R>) {
    let th = th();
    let want = |p: Pane| a.lay.pane(p).filter(|r| only.is_none_or(|z| z.contains(r.x + 1.0, r.y + 1.0)));
    if let Some(l) = want(Pane::Project) {
        if a.media.is_empty() {
            cv.text_wrap(R::new(l.x + 18.0, l.y + 90.0, l.w - 36.0, 120.0), t("media_empty"), th.dim, Font::Big);
        }
        let rows = bins::visible_lines(a);
        let n = bins::lines(a);
        if n > rows {
            let total = rows as f32 * bins::line_h(a) - 4.0;
            let hh = total * rows as f32 / n as f32;
            let y = l.y + 64.0 + (total - hh) * (a.media_scroll as f32 / (n - rows) as f32);
            cv.fill(&ui::rrect(l.x + l.w - 8.0, y, 3.0, hh, 1.5), &solid(rgba(128, 160, 200, 160)));
        }
    }
    if want(Pane::Effects).is_some() {
        fxpanel::lib_draw(a, cv);
    }
    if want(Pane::Controls).is_some() {
        fxpanel::draw(a, cv);
    }
}

/// While a panel's tab is dragged: where it can go.
fn draw_pane_drop(a: &mut App, cv: &mut Canvas) {
    let Some(Drag::Pane { active: true, over, .. }) = &a.drag else { return };
    let over = *over;
    for (z, r) in layout::drop_zones(a) {
        let hot = over == Some(z);
        cv.fill(&ui::rrect(r.x, r.y, r.w, r.h, 6.0), &solid(rgba(90, 160, 240, if hot { 90 } else { 26 })));
        cv.stroke(&ui::rrect(r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h - 2.0, 6.0), &solid(rgba(90, 160, 240, if hot { 230 } else { 110 })), if hot { 2.5 } else { 1.0 });
    }
}



/// Vector glyphs for the tools that have no picture icon (simple editing-tool shapes).
fn tool_glyph(cv: &mut Canvas, w: W, r: R, col: tiny_skia::Color) {
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let p = solid(col);
    let mut pb = PathBuilder::new();
    let arrow = |pb: &mut PathBuilder, x: f32, dir: f32| {
        pb.move_to(x, cy);
        pb.line_to(x - 3.5 * dir, cy - 3.5);
        pb.move_to(x, cy);
        pb.line_to(x - 3.5 * dir, cy + 3.5);
    };
    match w {
        W::Tool(Tool::TrackSel) => {
            for x in [cx - 6.0, cx + 1.0] {
                pb.move_to(x - 3.0, cy);
                pb.line_to(x + 4.0, cy);
                arrow(&mut pb, x + 4.0, 1.0);
            }
            pb.move_to(cx - 9.0, cy - 6.0);
            pb.line_to(cx - 9.0, cy + 6.0);
        }
        W::Tool(Tool::Ripple) => {
            pb.move_to(cx - 2.0, cy - 7.0);
            pb.line_to(cx - 6.0, cy - 7.0);
            pb.line_to(cx - 6.0, cy + 7.0);
            pb.line_to(cx - 2.0, cy + 7.0);
            pb.move_to(cx - 3.0, cy);
            pb.line_to(cx + 7.0, cy);
            arrow(&mut pb, cx + 7.0, 1.0);
        }
        W::Tool(Tool::Roll) => {
            pb.move_to(cx - 5.0, cy - 7.0);
            pb.line_to(cx - 1.5, cy - 7.0);
            pb.line_to(cx - 1.5, cy + 7.0);
            pb.line_to(cx - 5.0, cy + 7.0);
            pb.move_to(cx + 5.0, cy - 7.0);
            pb.line_to(cx + 1.5, cy - 7.0);
            pb.line_to(cx + 1.5, cy + 7.0);
            pb.line_to(cx + 5.0, cy + 7.0);
            pb.move_to(cx - 9.0, cy);
            pb.line_to(cx - 5.5, cy);
            arrow(&mut pb, cx - 9.0, -1.0);
            pb.move_to(cx + 5.5, cy);
            pb.line_to(cx + 9.0, cy);
            arrow(&mut pb, cx + 9.0, 1.0);
        }
        W::Tool(Tool::Rate) => {
            pb.move_to(cx - 8.0, cy - 7.0);
            pb.line_to(cx - 8.0, cy + 7.0);
            pb.move_to(cx + 8.0, cy - 7.0);
            pb.line_to(cx + 8.0, cy + 7.0);
            pb.move_to(cx - 5.0, cy);
            pb.line_to(cx + 5.0, cy);
            arrow(&mut pb, cx - 5.0, -1.0);
            arrow(&mut pb, cx + 5.0, 1.0);
            pb.move_to(cx - 3.0, cy - 5.0);
            pb.line_to(cx + 3.0, cy - 5.0);
        }
        W::Tool(Tool::Slip) => {
            pb.move_to(cx - 6.0, cy - 7.0);
            pb.line_to(cx - 6.0, cy + 7.0);
            pb.move_to(cx + 6.0, cy - 7.0);
            pb.line_to(cx + 6.0, cy + 7.0);
            pb.move_to(cx - 3.5, cy);
            pb.line_to(cx + 3.5, cy);
            arrow(&mut pb, cx - 3.5, -1.0);
            arrow(&mut pb, cx + 3.5, 1.0);
        }
        W::Tool(Tool::Slide) => {
            pb.move_to(cx - 9.0, cy - 6.0);
            pb.line_to(cx - 9.0, cy + 6.0);
            pb.move_to(cx + 9.0, cy - 6.0);
            pb.line_to(cx + 9.0, cy + 6.0);
            cv.stroke(&ui::rrect(cx - 5.0, cy - 4.0, 10.0, 8.0, 1.5), &p, 1.4);
            pb.move_to(cx - 8.0, cy);
            pb.line_to(cx - 5.0, cy);
            pb.move_to(cx + 5.0, cy);
            pb.line_to(cx + 8.0, cy);
        }
        W::Linked => {
            cv.stroke(&ui::rrect(cx - 8.0, cy - 3.5, 9.0, 7.0, 3.5), &p, 1.6);
            cv.stroke(&ui::rrect(cx - 1.0, cy - 3.5, 9.0, 7.0, 3.5), &p, 1.6);
        }

        _ => {}
    }
    cv.stroke(&pb.finish(), &p, 1.5);
}

/// Small vector glyphs for the transport buttons.
fn glyph(cv: &mut Canvas, w: W, r: R, color: tiny_skia::Color, playing: bool) {
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let p = solid(color);
    let tri = |cv: &mut Canvas, x: f32, dir: f32| {
        let mut pb = PathBuilder::new();
        pb.move_to(x - 4.0 * dir, cy - 5.5);
        pb.line_to(x + 4.0 * dir, cy);
        pb.line_to(x - 4.0 * dir, cy + 5.5);
        pb.close();
        cv.fill(&pb.finish(), &p);
    };
    let bar = |cv: &mut Canvas, x: f32| cv.rect(R::new(x - 1.2, cy - 5.5, 2.4, 11.0), &p);
    match w {
        W::GoStart => {
            bar(cv, cx - 5.0);
            tri(cv, cx + 1.5, -1.0);
        }
        W::StepBack => {
            tri(cv, cx - 1.5, -1.0);
            bar(cv, cx + 5.0);
        }
        W::StepFwd => {
            bar(cv, cx - 5.0);
            tri(cv, cx + 1.5, 1.0);
        }
        W::GoEnd => {
            tri(cv, cx - 1.5, 1.0);
            bar(cv, cx + 5.0);
        }
        W::PlayT => {
            if playing {
                bar(cv, cx - 3.0);
                bar(cv, cx + 3.0);
            } else {
                tri(cv, cx + 1.0, 1.0);
            }
        }
        W::DlgClose => {
            let mut pb = PathBuilder::new();
            pb.move_to(cx - 4.5, cy - 4.5);
            pb.line_to(cx + 4.5, cy + 4.5);
            pb.move_to(cx + 4.5, cy - 4.5);
            pb.line_to(cx - 4.5, cy + 4.5);
            cv.stroke(&pb.finish(), &p, 1.6);
        }
        _ => {}
    }
}

pub(super) fn draw_item(a: &mut App, cv: &mut Canvas, i: &Item) {
    let th = th();
    let hover = a.hover == Some(i.w);
    let pressed = a.pressed == Some(i.w) && hover;
    let en = enabled(a, i.w);
    let glyph_col = |accent: bool| if accent && th.on_sel == 0 { rgb(0, 0, 0) } else if accent || th.dark { rgb(236, 240, 246) } else { rgb(40, 44, 52) };
    match i.kind {
        Kind::Button | Kind::Accent => {
            let accent = i.kind == Kind::Accent;
            cv.button(i.r, hover, pressed, accent, en);
            let col = if accent { on_sel() } else { th.text };
            if matches!(i.w, W::GoStart | W::StepBack | W::PlayT | W::StepFwd | W::GoEnd) {
                glyph(cv, i.w, i.r, glyph_col(accent), a.playing);
            } else if i.w == W::NewItem {
                let (cx, cy) = (i.r.x + i.r.w / 2.0, i.r.y + i.r.h / 2.0);
                let p = solid(if th.dark { rgb(225, 228, 236) } else { rgb(40, 44, 52) });
                cv.rect(R::new(cx - 7.0, cy - 1.0, 14.0, 2.0), &p);
                cv.rect(R::new(cx - 1.0, cy - 7.0, 2.0, 14.0), &p);
            } else if i.w == W::ViewToggle {
                bins::draw_view_toggle(a, cv, i.r);
            } else if i.w == W::NewBin {
                cv.icon(&a.ic.folder, i.r.x + (i.r.w - a.ic.folder.width() as f32 / a.scale) / 2.0 - 3.0, i.r.y + 4.0);
                cv.text(R::new(i.r.x + i.r.w - 13.0, i.r.y - 2.0, 12.0, 16.0), "+", th.accent, Font::Bold, Align::Center, false);
            } else if i.w == W::Import {
                cv.icon(&a.ic.folder, i.r.x + 7.0, i.r.y + 4.0);
                cv.text(R::new(i.r.x + 28.0, i.r.y, i.r.w - 32.0, i.r.h), i.label.clone(), col, Font::Normal, Align::Center, !th.flat && th.dark);
            } else {
                let font = if accent { Font::Big } else { Font::Normal };
                cv.text(i.r, i.label.clone(), col, font, Align::Center, !th.flat && (accent || th.dark));
            }
        }
        Kind::Close => {
            if hover {
                cv.fill(&ui::rrect(i.r.x, i.r.y, i.r.w, i.r.h, th.radius), &solid(rgba(232, 17, 35, 220)));
            }
            glyph(cv, W::DlgClose, i.r, if hover { rgb(255, 255, 255) } else { glyph_col(false) }, false);
        }
        Kind::Select => {
            let open = a.popup.as_ref().is_some_and(|p| p.kind == PopKind::Select(i.w));
            cv.select(i.r, hover, open, en);
            cv.text(R::new(i.r.x + 9.0, i.r.y, i.r.w - 34.0, i.r.h), select_text(a, i.w), th.text, Font::Normal, Align::Left, !th.flat && th.dark);
        }
        Kind::Check => {
            cv.checkbox(i.r.x, i.r.y + 5.0, check_value(a, i.w), hover, en);
            cv.text(R::new(i.r.x + 24.0, i.r.y, i.r.w - 24.0, i.r.h), i.label.clone(), th.text, Font::Normal, Align::Left, false);
        }
        Kind::Slider => {
            let (f, val) = slider_value(a, i.w);
            let dragging = matches!(a.drag, Some(Drag::Slider(w, _)) if w == i.w);
            cv.slider(R::new(i.r.x + 8.0, i.r.y, i.r.w - 16.0, i.r.h), f, hover || dragging, en);
            if !val.is_empty() {
                cv.text(R::new(i.r.x + i.r.w + 2.0, i.r.y, 48.0, i.r.h), val, th.text, Font::Normal, Align::Right, false);
            }
        }
        Kind::Toggle | Kind::Tool => {
            let on = match i.w {
                W::Tool(t) => a.tool == t,
                W::Magnet => a.s.magnetic,
                W::Snap => a.s.snap,
                W::Linked => a.s.linked,
                W::PrefTab(k) => a.pref_tab == k as usize,
                _ => false,
            };
            if on {
                cv.selection(i.r, true);
            } else if hover {
                cv.button(i.r, hover, pressed, false, true);
            }
            let icon = match i.w {
                W::Tool(Tool::Select) => Some(&a.ic.arrow),
                W::Tool(Tool::Razor) => Some(&a.ic.scissors),
                W::Tool(Tool::Hand) => Some(&a.ic.hand),
                W::Tool(Tool::Type) => Some(&a.ic.type_t),
                W::Magnet => Some(&a.ic.magnet),
                W::Snap => Some(&a.ic.snap),
                _ => None,
            };
            let gcol = if on { if th.on_sel == 0 { rgb(0, 0, 0) } else { rgb(255, 255, 255) } } else if th.dark { rgb(225, 228, 236) } else { rgb(40, 44, 52) };
            match icon {
                Some(icon) => {
                    let ix = if i.label.is_empty() { i.r.x + (i.r.w - icon.width() as f32 / a.scale) / 2.0 } else { i.r.x + 7.0 };
                    cv.icon(icon, ix, i.r.y + (i.r.h - icon.height() as f32 / a.scale) / 2.0);
                }
                None => tool_glyph(cv, i.w, i.r, gcol),
            }
            if i.kind == Kind::Toggle && !i.label.is_empty() {
                let col = if on { on_sel() } else { th.text };
                if matches!(i.w, W::PrefTab(_)) {
                    cv.text(i.r, i.label.clone(), col, if on { Font::Bold } else { Font::Normal }, Align::Center, false);
                } else {
                    cv.text(R::new(i.r.x + 28.0, i.r.y, i.r.w - 30.0, i.r.h), i.label.clone(), col, Font::Normal, Align::Left, false);
                }
            }
        }
        Kind::Tab if matches!(i.w, W::MonTab(_)) => {
            let on = true;
            cv.tab(i.r, on, false);
            cv.icon(&a.ic.play, i.r.x + 6.0, i.r.y + 3.0);
            cv.text(R::new(i.r.x + 28.0, i.r.y, i.r.w - 30.0, i.r.h), i.label.clone(), if on { th.head } else { th.dim }, if on { Font::Bold } else { Font::Normal }, Align::Left, false);
        }
        Kind::Tab => {
            let W::PaneTab(z, n) = i.w else { return };
            let on = a.dock.active[z as usize] == n as usize;
            cv.tab(i.r, on, hover);
            let icon = match a.dock.zones[z as usize].get(n as usize) {
                Some(Pane::Project) => &a.ic.film,
                _ => &a.ic.sliders,
            };
            cv.icon(icon, i.r.x + 6.0, i.r.y + 3.0);
            cv.text(R::new(i.r.x + 28.0, i.r.y, i.r.w - 30.0, i.r.h), i.label.clone(), if on { th.head } else { th.dim }, if on { Font::Bold } else { Font::Normal }, Align::Left, false);
        }
        Kind::Menu => {
            let open = a.popup.as_ref().is_some_and(|p| matches!(p.kind, PopKind::Menu(m) if W::Menu(m) == i.w));
            if open || hover {
                cv.selection(R::new(i.r.x, i.r.y + 2.0, i.r.w, i.r.h - 4.0), open);
            }
            let col = if open { on_sel() } else { th.text };
            cv.text(i.r, i.label.clone(), col, Font::Normal, Align::Center, false);
        }
        Kind::Row if matches!(i.w, W::Recent(_)) => {
            let W::Recent(k) = i.w else { return };
            let Some(info) = a.recent_info.get(k) else { return };
            if hover {
                cv.selection(i.r, false);
            }
            let p = &info.path;
            let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let dir = p.parent().map(|d| d.display().to_string()).unwrap_or_default();
            // a small frame in the project's shape
            let (fw, fh) = info.seq.map_or((16.0, 9.0), |(w, h, _)| (w as f32, h as f32));
            let k2 = (34.0 / fw).min(30.0 / fh);
            let fr = R::new(i.r.x + 6.0 + (34.0 - fw * k2) / 2.0, i.r.y + 9.0 + (30.0 - fh * k2) / 2.0, fw * k2, fh * k2);
            cv.fill(&ui::rrect(fr.x, fr.y, fr.w, fr.h, 2.0), &solid(if info.exists { rgb(70, 124, 200) } else { rgb(90, 90, 98) }));
            let col = if info.exists { th.text } else { th.dim };
            let when = info.modified.map(ago).unwrap_or_default();
            cv.text(R::new(i.r.x + 48.0, i.r.y + 3.0, i.r.w - 150.0, 20.0), name, col, Font::Bold, Align::Left, false);
            cv.text(R::new(i.r.x + i.r.w - 104.0, i.r.y + 3.0, 98.0, 20.0), when, th.dim, Font::Small, Align::Right, false);
            let detail = if !info.exists {
                t("recent_missing").to_string()
            } else {
                let fmt = info.seq.map_or(t("seq_auto_short").to_string(), |(w, h, fps)| format!("{w} x {h}  {fps} fps"));
                format!("{fmt}   ·   {}   ·   {dir}", t("n_clips").replace("{n}", &info.clips.to_string()))
            };
            cv.text(R::new(i.r.x + 48.0, i.r.y + 24.0, i.r.w - 54.0, 18.0), detail, th.dim, Font::Small, Align::Left, false);
        }
        Kind::Tile => {
            let W::StartTemplate(k) = i.w else { return };
            let (key, w, h) = TEMPLATES[k as usize % TEMPLATES.len()];
            cv.button(i.r, hover, pressed, false, true);
            let k2 = (34.0 / w as f32).min(30.0 / h as f32);
            let (fw, fh) = (w as f32 * k2, h as f32 * k2);
            let fr = R::new(i.r.x + 8.0 + (34.0 - fw) / 2.0, i.r.y + (i.r.h - fh) / 2.0, fw, fh);
            cv.fill(&ui::rrect(fr.x, fr.y, fr.w, fr.h, 2.0), &solid(rgb(90, 160, 240)));
            cv.text(R::new(i.r.x + 48.0, i.r.y + 10.0, i.r.w - 52.0, 20.0), t(key), th.text, Font::Bold, Align::Left, false);
            cv.text(R::new(i.r.x + 48.0, i.r.y + 32.0, i.r.w - 52.0, 18.0), format!("{w} x {h}"), th.dim, Font::Small, Align::Left, false);
        }
        Kind::Row => {
            let W::MediaRow(idx) = i.w else { return };
            let sel = a.media_sel == Some(idx);
            if sel {
                cv.selection(i.r, true);
            } else if hover {
                cv.selection(i.r, false);
            }
            let r = i.r;
            let tr = R::new(r.x + 4.0, r.y + 3.0, 64.0, 36.0);
            cv.fill(&ui::rrect(tr.x, tr.y, tr.w, tr.h, 3.0), &solid(rgb(10, 11, 13)));
            let m = a.media[idx].clone();
            if let Some(pm) = a.thumb(idx).cloned() {
                let (pw, ph) = (pm.width() as f32, pm.height() as f32);
                let k = (tr.w / pw).min(tr.h / ph);
                let tile = R::new(tr.x + (tr.w - pw * k) / 2.0, tr.y + (tr.h - ph * k) / 2.0, pw * k, ph * k);
                cv.image(&pm, tile, tile);
            } else if m.kind() == Some(MediaKind::Audio) {
                cv.icon(&a.ic.note, tr.x + 22.0, tr.y + 8.0);
            }
            let col = if sel { on_sel() } else { th.text };
            cv.text(R::new(r.x + 76.0, r.y + 3.0, r.w - 82.0, 18.0), m.name.clone(), col, Font::Bold, Align::Left, false);
            let detail = if let Some(e) = m.failed.get() {
                t("m_failed").replace("{err}", e)
            } else if let Some(info) = m.info.get() {
                let kind = match info.kind {
                    MediaKind::Video => t("kind_video"),
                    MediaKind::Audio => t("kind_audio"),
                    MediaKind::Image => t("kind_image"),
                };
                match info.kind {
                    MediaKind::Video => format!("{kind} · {} · {}x{} · {:.0} fps", dur_str(info.duration), info.width, info.height, info.fps),
                    MediaKind::Audio => format!("{kind} · {}", dur_str(info.duration)),
                    MediaKind::Image => format!("{kind} · {}x{}", info.width, info.height),
                }
            } else {
                t("m_loading").to_string()
            };
            let dcol = if m.failed.get().is_some() { th.rec } else if sel { on_sel() } else { th.dim };
            cv.text(R::new(r.x + 76.0, r.y + 21.0, r.w - 82.0, 18.0), detail, dcol, Font::Small, Align::Left, false);
        }
        Kind::Mini => fxpanel::draw_mini(a, cv, i.w, i.r, hover),
        Kind::GridItem => bins::draw_tile(a, cv, i.w, i.r, hover),
        Kind::BinItem => {
            if let W::BinRow(k) = i.w {
                bins::draw_row(a, cv, k, i.r, hover);
            }
        }
        Kind::KeyItem => {
            if let W::KeyRow(k) = i.w {
                keys::draw_row(a, cv, k as usize, i.r, hover);
            }
        }
        Kind::Scrub => {
            let dragging = matches!(a.drag, Some(Drag::Value { w, .. }) if w == i.w);
            if hover || dragging {
                cv.fill(&ui::rrect(i.r.x, i.r.y + 3.0, i.r.w, i.r.h - 6.0, 3.0), &solid(rgba(90, 160, 240, 40)));
            }
            let (_, val) = slider_value(a, i.w);
            let col = if th.dark { 0x5BA8FF } else { 0x1F6FD0 };
            cv.text(R::new(i.r.x + 4.0, i.r.y, i.r.w - 8.0, i.r.h), val, col, Font::Normal, Align::Left, false);
        }
        Kind::LibItem => fxpanel::draw_lib_item(a, cv, i.w, i.r, hover),
        Kind::Field => {
            let focused = any_edit_focused(a);
            cv.field(i.r, focused);
        }
        Kind::Area => {}
    }
}

/// The program monitor panel without the picture and the playhead timecode.
fn draw_preview(a: &mut App, cv: &mut Canvas) {
    let th = th();
    let c = a.lay.center;
    cv.panel(c, "", None);
    // Right of the title: the format and the length.
    let info = {
        let s = a.seq();
        let fmt = if a.seq.is_some() { format!("{} x {}  {} fps", s.w, s.h, s.fps) } else { t("seq_auto_short").to_string() };
        format!("{fmt}     {}", tc(a.end(), a.fps()))
    };
    cv.text(R::new(c.x + 118.0, c.y + 3.0, c.w - 128.0, 22.0), info, th.dim, Font::Mono, Align::Right, false);
    let v = a.lay.vid;
    let frame = frame_rect(a);
    cv.fill_rrect(v, 2.0, Some(if th.dark { rgb(20, 21, 24) } else { rgb(60, 62, 68) }), None);
    cv.rect(frame, &solid(rgb(0, 0, 0)));
    cv.stroke(&ui::rrect(frame.x - 0.5, frame.y - 0.5, frame.w + 1.0, frame.h + 1.0, 0.0), &solid(rgba(255, 255, 255, 46)), 1.0);
    let its = layout::main_items(a);
    for i in its.iter().filter(|i| inside(i.r, c)) {
        draw_item(a, cv, i);
    }
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// "today", "yesterday", "5 days ago" or a date.
fn ago(t0: std::time::SystemTime) -> String {
    let secs = std::time::SystemTime::now().duration_since(t0).map(|d| d.as_secs()).unwrap_or(0);
    let days = secs / 86_400;
    match days {
        0 => t("when_today").to_string(),
        1 => t("when_yesterday").to_string(),
        2..=30 => t("when_days").replace("{n}", &days.to_string()),
        _ => {
            // civil date from days since 1970 (Howard Hinnant's algorithm)
            let z = t0.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() / 86_400).unwrap_or(0) as i64 + 719_468;
            let era = z.div_euclid(146_097);
            let doe = z - era * 146_097;
            let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let day = doy - (153 * mp + 2) / 5 + 1;
            let month = if mp < 10 { mp + 3 } else { mp - 9 };
            let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
            format!("{year}-{month:02}-{day:02}")
        }
    }
}

/// The picture's place in the monitor (the sequence's shape, fitted).
pub(super) fn frame_rect(a: &App) -> R {
    let v = a.lay.vid;
    let (fw, fh) = a.aspect();
    let k = (v.w / fw.max(1) as f32).min(v.h / fh.max(1) as f32);
    let (w, h) = (fw as f32 * k, fh as f32 * k);
    R::new((v.x + (v.w - w) / 2.0).round(), (v.y + (v.h - h) / 2.0).round(), w.round(), h.round())
}

/// What changes every frame in the monitor: the picture and the current timecode.
fn preview_overlay(a: &mut App, cv: &mut Canvas) {
    let th = th();
    let ph = if a.playing { a.engine().shared.pos.load(Ordering::Relaxed) } else { a.playhead };
    let ty = a.lay.transport_y;
    cv.text(R::new(a.lay.vid.x + 2.0, ty, tc_width(a.fps()), 26.0), tc(ph, a.fps()), th.accent, Font::Mono, Align::Left, false);
    let empty = a.clips.is_empty();
    {
        let f = a.engine().shared.frame.lock().unwrap();
        if f.w == 0 || f.data.len() != (f.w * f.h * 4) as usize || empty {
            return;
        }
        blit_frame(a, cv, &f);
    }
    gizmo::draw(a, cv);
}

fn blit_frame(a: &App, cv: &mut Canvas, f: &crate::engine::OutFrame) {
    let _t = crate::prof::time("ui.blit_frame");
    // Fitted into the picture area: a lower playback resolution is scaled up (bilinear)
    // so the picture keeps its size.
    let (vx, vy, vw, vh) = cv.dev(a.lay.vid);
    if f.w == 0 || f.h == 0 || vw <= 0 || vh <= 0 {
        return;
    }
    let k = (vw as f32 / f.w as f32).min(vh as f32 / f.h as f32);
    let (mut dw, mut dh) = (((f.w as f32 * k).round() as i32).max(1), ((f.h as f32 * k).round() as i32).max(1));
    // The preview is rendered at the size it's shown (rounded to even numbers): within a
    // couple of pixels, copy it 1:1 instead of resampling the whole picture.
    if (dw - f.w as i32).abs() <= 2 && (dh - f.h as i32).abs() <= 2 {
        (dw, dh) = (f.w as i32, f.h as i32);
    }
    let (ox, oy) = (vx + (vw - dw) / 2, vy + (vh - dh) / 2);
    let pw = cv.pm.width() as i32;
    let ph = cv.pm.height() as i32;
    let data = cv.pm.data_mut();
    let (x0, x1) = (ox.max(vx).max(0), (ox + dw).min(vx + vw).min(pw));
    let (y0, y1) = (oy.max(vy).max(0), (oy + dh).min(vy + vh).min(ph));
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let (sw, sh) = (f.w as i32, f.h as i32);
    if dw == sw && dh == sh {
        for dy in y0..y1 {
            let y = dy - oy;
            let src = &f.data[((y * sw + (x0 - ox)) * 4) as usize..((y * sw + (x1 - ox)) * 4) as usize];
            let o = ((dy * pw + x0) * 4) as usize;
            data[o..o + src.len()].copy_from_slice(src);
        }
        return;
    }
    // 16.16 fixed point source positions for each column.
    let fx = |d: i32, dn: i32, sn: i32| -> (usize, usize, u32) {
        let s = (((d as i64 * 2 + 1) * sn as i64 * 65536) / (dn as i64 * 2) - 32768).clamp(0, (sn as i64 - 1) * 65536);
        let i0 = (s >> 16) as usize;
        (i0, (i0 + 1).min(sn as usize - 1), ((s & 0xFFFF) >> 8) as u32)
    };
    let cols: Vec<(usize, usize, u32)> = (x0..x1).map(|dx| fx(dx - ox, dw, sw)).collect();
    let stride = sw as usize * 4;
    for dy in y0..y1 {
        let (j0, j1, wy) = fx(dy - oy, dh, sh);
        let (r0, r1) = (&f.data[j0 * stride..(j0 + 1) * stride], &f.data[j1 * stride..(j1 + 1) * stride]);
        let o = ((dy * pw + x0) * 4) as usize;
        let out = &mut data[o..o + cols.len() * 4];
        for (k, &(i0, i1, wx)) in cols.iter().enumerate() {
            for c in 0..3 {
                let top = r0[i0 * 4 + c] as u32 * (256 - wx) + r0[i1 * 4 + c] as u32 * wx;
                let bot = r1[i0 * 4 + c] as u32 * (256 - wx) + r1[i1 * 4 + c] as u32 * wx;
                out[k * 4 + c] = ((top * (256 - wy) + bot * wy) >> 16) as u8;
            }
            out[k * 4 + 3] = 255;
        }
    }
}

fn dev_clip(cv: &Canvas, r: R) -> (usize, usize, usize, usize, usize) {
    let (x, y, w, h) = cv.dev(r);
    let (pw, ph) = (cv.pm.width() as i32, cv.pm.height() as i32);
    let (x0, y0, x1, y1) = (x.max(0), y.max(0), (x + w).min(pw), (y + h).min(ph));
    (x0 as usize, y0 as usize, (x1 - x0).max(0) as usize, (y1 - y0).max(0) as usize, pw as usize)
}

fn save_region(cv: &mut Canvas, r: R, out: &mut Vec<u8>) {
    let (x, y, w, h, pw) = dev_clip(cv, r);
    let data = cv.pm.data_mut();
    out.clear();
    for row in y..y + h {
        out.extend_from_slice(&data[(row * pw + x) * 4..(row * pw + x + w) * 4]);
    }
}

fn restore_region(cv: &mut Canvas, r: R, src: &[u8]) -> bool {
    let (x, y, w, h, pw) = dev_clip(cv, r);
    if src.len() != w * h * 4 || w == 0 {
        return false;
    }
    let data = cv.pm.data_mut();
    for (k, row) in (y..y + h).enumerate() {
        data[(row * pw + x) * 4..(row * pw + x + w) * 4].copy_from_slice(&src[k * w * 4..(k + 1) * w * 4]);
    }
    true
}

// ------------------------------------------------------------------ dialogs

fn draw_update(cv: &mut Canvas, d: R) {
    use crate::update::{State, VERSION, state};
    let th = th();
    let st = state();
    let v = match &st {
        State::Available(r) | State::Downloading(r, _) => r.version.clone(),
        State::Ready(v) => v.clone(),
        _ => VERSION.to_string(),
    };
    let (head, body) = match &st {
        State::Idle | State::Checking => (t("upd_checking").to_string(), String::new()),
        State::Newest => (t("upd_newest").to_string(), format!("mCut {VERSION}")),
        State::Available(r) => (t("upd_available").replace("{v}", &v), if r.notes.is_empty() { t("upd_from").replace("{v}", VERSION) } else { r.notes.clone() }),
        State::Downloading(..) => (t("upd_downloading").replace("{v}", &v), t("upd_go_on").to_string()),
        State::Ready(_) => (t("upd_ready").replace("{v}", &v), t("upd_ready_text").to_string()),
        State::Failed(e) => (t("upd_failed").to_string(), format!("{e}\n\n{}", t("upd_failed_text"))),
    };
    cv.text(R::new(d.x + 18.0, d.y + 42.0, d.w - 36.0, 28.0), head, th.head, Font::Title, Align::Left, false);
    cv.text_wrap(R::new(d.x + 18.0, d.y + 78.0, d.w - 36.0, d.h - 78.0 - 64.0), body, th.text, Font::Normal);
    if let State::Downloading(_, pct) = st {
        let r = R::new(d.x + 18.0, d.y + d.h - 48.0, d.w - 36.0, 26.0);
        cv.field(r, false);
        cv.rect(R::new(r.x + 1.0, r.y + 1.0, (r.w - 2.0) * pct as f32 / 100.0, r.h - 2.0), &solid(rgb(45, 116, 218)));
        cv.text(r, format!("{pct}%"), 0xFFFFFF, Font::Bold, Align::Center, true);
    }
}

fn draw_modal(a: &mut App, cv: &mut Canvas, m: Modal) {
    let th = th();
    cv.rect(R::new(0.0, 0.0, a.lay.w, a.lay.h), &solid(rgba(0, 0, 0, 130)));
    let d = layout::modal_rect(a, m);
    // soft shadow
    for k in 1..6 {
        let o = k as f32 * 2.0;
        cv.fill(&ui::rrect(d.x - o, d.y - o + 4.0, d.w + 2.0 * o, d.h + 2.0 * o, 8.0 + o), &solid(rgba(0, 0, 0, 14)));
    }
    let title = match m {
        Modal::Export => "dlg_export",
        Modal::Prefs => "dlg_prefs",
        Modal::Keys => "dlg_keys",
        Modal::About => "dlg_about",
        Modal::Update => "dlg_update",
        Modal::Start => "dlg_start",
        Modal::NewProject => "dlg_new_project",
        Modal::SeqSettings => "dlg_seq_settings",
    };
    cv.panel(d, t(title), None);
    match m {
        Modal::Export => {
            for (i, key) in ["l_res", "l_fps", "l_quality", "l_range"].iter().enumerate() {
                let (lx, _) = layout::dlg_row(d, i);
                label(cv, lx, layout::dlg_row(d, i).1.y, 138.0, key);
            }
            let (w, h) = a.export_size();
            let len = if a.range_inout() { a.export_range().map_or(0, |(i, o)| o - i) } else { a.end() };
            let summary = if a.clips.is_empty() {
                t("ex_nothing").to_string()
            } else {
                t("ex_summary")
                    .replace("{w}", &w.to_string())
                    .replace("{h}", &h.to_string())
                    .replace("{mbps}", &format!("{:.1}", a.export_bitrate() as f32 / 1e6))
                    .replace("{dur}", &dur_str(len))
            };
            cv.text_wrap(R::new(d.x + 18.0, layout::dlg_row(d, 4).1.y + 4.0, d.w - 36.0, 40.0), summary, th.dim, Font::Small);
            if let Some(st) = &a.export {
                let pct = st.pct.load(Ordering::Relaxed) as f32 / 100.0;
                let r = R::new(d.x + 18.0, d.y + d.h - 52.0, d.w - 36.0 - 120.0, 34.0);
                cv.field(r, false);
                let fw = ((r.w - 4.0) * pct).max(6.0);
                cv.fill(&ui::rrect(r.x + 2.0, r.y + 2.0, fw, r.h - 4.0, 3.0), &ui::paint(vgrad(r.y, r.y + r.h, &[(0.0, rgb(110, 178, 248)), (1.0, rgb(36, 92, 170))])));
                cv.text(r, format!("{:.0}%", pct * 100.0), 0xFFFFFF, Font::Bold, Align::Center, true);
            }
        }
        Modal::Prefs => {
            cv.rect(R::new(d.x + 18.0, d.y + 74.0, d.w - 36.0, 1.0), &solid(rgba(128, 136, 150, 70)));
            for (i, (key, _, kind)) in layout::pref_rows(a).into_iter().enumerate() {
                if kind != Kind::Check {
                    let r = layout::pref_row(d, i);
                    label(cv, d.x + 18.0, r.y, 205.0, key);
                }
            }
            let hint_raw = t(["ph_general", "ph_editing", "ph_playback"][a.pref_tab.min(2)]);
            #[cfg(target_os = "macos")]
            let hint_owned = hint_raw
                .replace("Ctrl+Shift+", "Cmd+Shift+")
                .replace("Ctrl+", "Cmd+")
                .replace("Strg+Umschalt+", "Cmd+Shift+")
                .replace("Strg+", "Cmd+")
                .replace("Alt+", "Opt+");
            #[cfg(target_os = "macos")]
            let hint = hint_owned.as_str();
            #[cfg(not(target_os = "macos"))]
            let hint = hint_raw;
            cv.text_wrap(R::new(d.x + 18.0, d.y + d.h - 40.0, d.w - 36.0, 30.0), hint, th.dim, Font::Small);
        }
        Modal::Keys => keys::draw_footer(a, cv, d),
        Modal::Start => {
            cv.icon(&a.ic.play, d.x + 22.0, d.y + 40.0);
            cv.text(R::new(d.x + 46.0, d.y + 34.0, 200.0, 28.0), format!("mCut {}", env!("CARGO_PKG_VERSION")), th.head, Font::Title, Align::Left, false);
            cv.text(R::new(d.x + 20.0, d.y + 164.0, 246.0, 22.0), t("start_quick"), th.dim, Font::Bold, Align::Left, false);
            // a line between the two columns
            cv.rect(R::new(d.x + 280.0, d.y + 40.0, 1.0, d.h - 58.0), &solid(rgba(128, 136, 150, 60)));
            cv.text(R::new(d.x + 290.0, d.y + 40.0, d.w - 308.0, 24.0), t("start_recent"), th.dim, Font::Bold, Align::Left, false);
            if a.s.recent.is_empty() {
                cv.text_wrap(R::new(d.x + 290.0, d.y + 76.0, d.w - 308.0, 80.0), t("start_no_recent"), th.dim, Font::Normal);
            }
            cv.text_wrap(R::new(d.x + 20.0, d.y + 334.0, 246.0, 60.0), t("start_hint"), th.dim, Font::Small);
        }
        Modal::NewProject | Modal::SeqSettings => {
            let rows = layout::seq_rows(m);
            for (i, (key, w)) in rows.iter().enumerate() {
                let (lx, r) = layout::dlg_row(d, i);
                label(cv, lx, r.y, 138.0, key);
                match w {
                    W::DlgBrowse => {
                        let path = a.dlg_dir.display().to_string();
                        cv.field(R::new(r.x, r.y, r.w - 102.0, 26.0), false);
                        cv.text(R::new(r.x + 8.0, r.y, r.w - 118.0, 26.0), path, th.text, Font::Small, Align::Left, false);
                    }
                    W::SeqW => {
                        let half = (r.w - 30.0) / 2.0;
                        cv.text(R::new(r.x + half, r.y, 30.0, 26.0), "x", th.dim, Font::Normal, Align::Center, false);
                        for rr in [R::new(r.x, r.y, half, 26.0), R::new(r.x + half + 30.0, r.y, half, 26.0)] {
                            cv.stroke(&ui::rrect(rr.x, rr.y + 2.0, rr.w, rr.h - 4.0, 3.0), &solid(rgba(128, 136, 150, if a.dlg_preset == 0 { 40 } else { 110 })), 1.0);
                        }
                    }
                    _ => {}
                }
            }
            // summary: size, shape, rate, sound
            let n = rows.len() + if m == Modal::NewProject { 2 } else { 0 };
            let y = layout::dlg_row(d, n).1.y + 8.0;
            let fps = FPS[a.dlg_fps.min(FPS.len() - 1)];
            let summary = if a.dlg_preset == 0 {
                format!("{}   ·   {fps} fps", t("seq_auto_hint"))
            } else {
                let g = gcd(a.dlg_w, a.dlg_h).max(1);
                format!("{} x {}   ·   {}:{}   ·   {fps} fps   ·   {}", a.dlg_w, a.dlg_h, a.dlg_w / g, a.dlg_h / g, t("seq_audio"))
            };
            cv.text_wrap(R::new(d.x + 18.0, y, d.w - 200.0, 40.0), summary, th.accent, Font::Small);
            if m == Modal::NewProject {
                cv.text_wrap(R::new(d.x + 18.0, d.y + d.h - 50.0, d.w - 200.0, 40.0), t("seq_hint"), th.dim, Font::Small);
            }
        }
        Modal::Update => {}
        Modal::About => {
            cv.icon(&a.ic.play, d.x + 22.0, d.y + 48.0);
            cv.text(R::new(d.x + 48.0, d.y + 40.0, d.w - 60.0, 30.0), format!("mCut {}", env!("CARGO_PKG_VERSION")), th.head, Font::Title, Align::Left, false);
            #[cfg(target_os = "macos")]
            let about = "A light, fast video editor for macOS: simple to start with, with the tools of a full editor. Native AppKit & CoreText UI, Metal GPU compositing, and AVFoundation / VideoToolbox hardware codecs.";
            #[cfg(not(target_os = "macos"))]
            let about = t("about_text");
            cv.text_wrap(R::new(d.x + 22.0, d.y + 84.0, d.w - 44.0, d.h - 100.0), about, th.text, Font::Normal);
        }
    }
    if m == Modal::Update {
        draw_update(cv, d);
    }
    for i in layout::modal_items(a, m) {
        draw_item(a, cv, &i);
    }
    let _ = (radial, PathBuilder::new());
}
