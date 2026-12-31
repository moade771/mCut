//! Pop-up windows drawn with the same kit: drop-down lists, the menu bar's menus
//! (ticks, shortcut text, separators, arrow-key navigation) and hover hints.

use std::time::Instant;
#[cfg(windows)]
use windows::Win32::Foundation::*;
#[cfg(windows)]
use windows::Win32::Graphics::Gdi::*;
#[cfg(windows)]
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
#[cfg(windows)]
use windows::Win32::UI::Input::KeyboardAndMouse::*;
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::*;
#[cfg(windows)]
use windows::core::{PCWSTR, w};

use super::*;
use crate::platform::WinHandle;
use crate::ui::{Align, Canvas, Font, rgb, rgba, solid};

const ROW: f32 = 24.0;
const SEP_H: f32 = 9.0;
const MAX_ROWS: usize = 14;
const TIP_W: f32 = 290.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum PopKind {
    Select(W),
    Menu(usize),
    /// Right-click menu.
    Context,
}

pub(super) struct PopRow {
    label: String,
    right: String,
    check: Option<bool>,
    enabled: bool,
    sep: bool,
    cmd: Option<Command>,
}

pub(super) struct Popup {
    pub hwnd: WinHandle,
    pub kind: PopKind,
    rows: Vec<PopRow>,
    sel: Option<usize>,
    hover: Option<usize>,
    scroll: usize,
    /// Rows shown at once (more scroll).
    max: usize,
}

#[cfg(windows)]
pub(super) fn register_popup_classes(hinst: HINSTANCE) -> windows::core::Result<()> {
    unsafe {
        let pc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(popup_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("mcut_popup"),
            ..Default::default()
        };
        RegisterClassExW(&pc);
        let tc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(tip_proc),
            hInstance: hinst,
            lpszClassName: w!("mcut_tip"),
            ..Default::default()
        };
        RegisterClassExW(&tc);
    }
    Ok(())
}

fn row_h(r: &PopRow) -> f32 {
    if r.sep { SEP_H } else { ROW }
}

fn visible(p: &Popup) -> usize {
    (p.rows.len() - p.scroll).min(p.max)
}

fn text_width(a: &App, s: &str, font: Font) -> f32 {
    a.fonts.measure_width(font, s) / a.scale
}

/// Open a pop-up under `anchor` (logical rect in the main window).
fn open(kind: PopKind, rows: Vec<PopRow>, anchor: R, width: f32, sel: Option<usize>) {
    let blocked = with_app(|a| a.popup_closed.is_some_and(|(k, tm)| k == kind && tm.elapsed().as_millis() < 250)).unwrap_or(false);
    if blocked || rows.is_empty() {
        return;
    }
    let Some((hwnd, scale, rtl, lw)) = with_app(|a| (a.hwnd, a.scale, a.rtl(), a.lay.w)) else { return };
    let r = R::new(anchor.x, anchor.y, width, anchor.h);
    let x = if rtl { lw - r.x - width } else { r.x };

    #[cfg(windows)]
    {
        let mut pt = POINT { x: (x * scale) as i32, y: ((anchor.y + anchor.h + 1.0) * scale) as i32 };
        let mut top = POINT { x: 0, y: (anchor.y * scale) as i32 };
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe {
            let _ = ClientToScreen(HWND(hwnd as *mut _), &mut pt);
            let _ = ClientToScreen(HWND(hwnd as *mut _), &mut top);
            let _ = GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), &mut mi);
        }
        let work = mi.rcWork;
        let fit = (((work.bottom - work.top) as f32 / scale - 12.0) / ROW).max(4.0) as usize;
        let max = if matches!(kind, PopKind::Select(_)) { MAX_ROWS } else { 40 }.min(fit);
        let scroll = match sel {
            Some(s) if rows.len() > max => s.saturating_sub(max - 1).min(rows.len() - max),
            _ => 0,
        };
        let h: f32 = rows.iter().skip(scroll).take(max).map(row_h).sum::<f32>() + 6.0;
        unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(PCWSTR::null()).unwrap_or_default().into();
            let (pw, ph) = ((width * scale) as i32, (h * scale) as i32);
            if pt.y + ph > work.bottom {
                pt.y = if top.y - ph >= work.top { top.y - ph } else { (work.bottom - ph).max(work.top) };
            }
            if pt.x + pw > work.right {
                pt.x = (work.right - pw).max(work.left);
            }
            pt.x = pt.x.max(work.left);
            let Ok(popup) = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, w!("mcut_popup"), w!(""), WS_POPUP, pt.x, pt.y, pw, ph, Some(HWND(hwnd as *mut _)), None, Some(hinst), None) else {
                return;
            };
            let rad = if th().flat { (th().radius * 2.0 * scale) as i32 } else { (8.0 * scale) as i32 };
            if rad > 0 {
                SetWindowRgn(popup, Some(CreateRoundRectRgn(0, 0, pw + 1, ph + 1, rad, rad)), false);
            }
            with_app(|a| {
                close_tip(a);
                a.popup = Some(Popup { hwnd: popup.0 as isize, kind, rows, sel, hover: None, scroll, max });
                invalidate(a);
            });
            let _ = ShowWindow(popup, SW_SHOW);
            let _ = SetForegroundWindow(popup);
        }
    }

    #[cfg(target_os = "macos")]
    {
        let (mut sx, mut sy) = host::client_to_screen(hwnd, (x * scale) as i32, ((anchor.y + anchor.h + 1.0) * scale) as i32);
        let (_, top_y) = host::client_to_screen(hwnd, 0, (anchor.y * scale) as i32);
        let work = host::work_area(hwnd);
        let fit = (((work.bottom - work.top) as f32 / scale - 12.0) / ROW).max(4.0) as usize;
        let max = if matches!(kind, PopKind::Select(_)) { MAX_ROWS } else { 40 }.min(fit);
        let scroll = match sel {
            Some(s) if rows.len() > max => s.saturating_sub(max - 1).min(rows.len() - max),
            _ => 0,
        };
        let h: f32 = rows.iter().skip(scroll).take(max).map(row_h).sum::<f32>() + 6.0;
        let (pw, ph) = ((width * scale) as i32, (h * scale) as i32);
        if sy + ph > work.bottom {
            sy = if top_y - ph >= work.top { top_y - ph } else { (work.bottom - ph).max(work.top) };
        }
        if sx + pw > work.right {
            sx = (work.right - pw).max(work.left);
        }
        sx = sx.max(work.left);
        let rad = if th().flat { th().radius * scale } else { 6.0 * scale };
        let popup = host::create_popup(hwnd, sx, sy, pw, ph, rad);
        if popup == 0 {
            return;
        }
        with_app(|a| {
            close_tip(a);
            a.popup = Some(Popup { hwnd: popup, kind, rows, sel, hover: None, scroll, max });
            invalidate(a);
        });
        host::invalidate(popup);
    }
}

pub(super) fn open_select(w: W) {
    let Some((r, options, sel)) = with_app(|a| {
        let r = layout::items(a).into_iter().find(|i| i.w == w).map(|i| i.r)?;
        let (o, s) = select_options(a, w);
        Some((r, o, s))
    })
    .flatten() else {
        return;
    };
    let rows = options.into_iter().map(|label| PopRow { label, right: String::new(), check: None, enabled: true, sep: false, cmd: None }).collect();
    open(PopKind::Select(w), rows, r, r.w, Some(sel));
}

pub(super) fn open_menu(m: usize) {
    let Some((anchor, rows, width)) = with_app(|a| {
        let (x, w) = *a.menu_x.get(m)?;
        let mut lw: f32 = 0.0;
        let mut rw: f32 = 0.0;
        let rows: Vec<PopRow> = MENUS[m]
            .1
            .iter()
            .map(|e| match e.2 {
                None => PopRow { label: String::new(), right: String::new(), check: None, enabled: false, sep: true, cmd: None },
                Some(c) => {
                    let label = t(e.0).to_string();
                    let right = shortcut(a, c, e.1);
                    lw = lw.max(text_width(a, &label, Font::Normal));
                    rw = rw.max(text_width(a, &right, Font::Normal));
                    PopRow { label, right, check: cmd_checked(a, c), enabled: cmd_enabled(a, c), sep: false, cmd: Some(c) }
                }
            })
            .collect();
        a.hover = Some(W::Menu(m));
        invalidate(a);
        Some((R::new(x, 0.0, w, layout::MENU_H), rows, (28.0 + lw + 36.0 + rw + 16.0).max(180.0)))
    })
    .flatten() else {
        return;
    };
    open(PopKind::Menu(m), rows, anchor, width, None);
}

/// Right-click menu at logical point (x, y); an empty key is a separator.
pub(super) fn open_context(entries: Vec<(&'static str, &'static str, Command)>, x: f32, y: f32) {
    let Some((rows, width)) = with_app(|a| {
        let mut lw: f32 = 0.0;
        let mut rw: f32 = 0.0;
        let rows: Vec<PopRow> = entries
            .iter()
            .map(|(key, short, c)| {
                if key.is_empty() {
                    return PopRow { label: String::new(), right: String::new(), check: None, enabled: false, sep: true, cmd: None };
                }
                let label = t(key).to_string();
                let right = if short.is_empty() { String::new() } else { shortcut(a, *c, short) };
                lw = lw.max(text_width(a, &label, Font::Normal));
                rw = rw.max(text_width(a, &right, Font::Normal));
                PopRow { label, right, check: cmd_checked(a, *c), enabled: cmd_enabled(a, *c), sep: false, cmd: Some(*c) }
            })
            .collect();
        (rows, (28.0 + lw + 36.0 + rw + 16.0).max(170.0))
    }) else {
        return;
    };
    with_app(|a| a.popup_closed = None);
    open(PopKind::Context, rows, R::new(x, y, 0.0, 0.0), width, None);
}

/// The shortcut shown in a menu: the command's current key, else the fixed text.
fn shortcut(a: &App, c: Command, fixed: &str) -> String {
    let k = a.keymap.text_of(c);
    if k.is_empty() && keys::ACTIONS.iter().any(|x| x.2 == keys::Act::Cmd(c)) { String::new() } else if k.is_empty() { fixed.to_string() } else { k }
}

pub(super) fn close_popup() {
    let pair = with_app(|a| {
        schedule_tip(a, None);
        let p = a.popup.take()?;
        a.popup_closed = Some((p.kind, Instant::now()));
        if matches!(p.kind, PopKind::Menu(_)) {
            a.hover = None;
        }
        invalidate(a);
        Some((a.hwnd, p.hwnd))
    })
    .flatten();
    if let Some((parent, h)) = pair {
        #[cfg(windows)]
        unsafe {
            let _ = parent;
            let _ = DestroyWindow(HWND(h as *mut _));
        }
        #[cfg(target_os = "macos")]
        {
            host::destroy_popup(parent, h);
        }
    }
}

/// Pick row `i`: apply the drop-down choice or run the menu command.
fn choose(i: usize) {
    let Some((kind, cmd, ok, main)) = with_app(|a| {
        let p = a.popup.as_ref()?;
        let r = p.rows.get(i)?;
        Some((p.kind, r.cmd, r.enabled && !r.sep, a.hwnd))
    })
    .flatten() else {
        return;
    };
    if !ok {
        return;
    }
    close_popup();
    match kind {
        PopKind::Select(w) => {
            with_app(|a| apply_select(a, w, i));
        }
        PopKind::Menu(_) | PopKind::Context => {
            if let Some(c) = cmd {
                run_command(main, c);
            }
        }
    }
}

fn render_popup_surface(a: &App, dw: u32, dh: u32) -> Option<Surface> {
    let p = a.popup.as_ref()?;
    let mut sf = Surface::new(dw, dh)?;
    let s = a.scale;
    let (w, h) = (dw as f32 / s, dh as f32 / s);
    let sdc = sf.dc;
    let th = th();
    let menu = matches!(p.kind, PopKind::Menu(_) | PopKind::Context);
    {
        let mut cv = Canvas::new(sf.pixmap(), s, w, a.rtl());
        cv.popup_bg_rounded(w, h);
        let mut y = 3.0;
        for i in p.scroll..p.scroll + visible(p) {
            let row = &p.rows[i];
            let rh = row_h(row);
            if row.sep {
                cv.rect(R::new(8.0, y + 4.0, w - 16.0, 1.0), &solid(rgba(128, 128, 140, 110)));
                y += rh;
                continue;
            }
            let r = R::new(3.0, y, w - 6.0, rh);
            let hl = p.hover == Some(i) && row.enabled;
            let selected = p.sel == Some(i);
            if hl {
                cv.selection(r, true);
            } else if selected {
                cv.selection(r, false);
            }
            let on = hl || (selected && !th.flat);
            let col = if !row.enabled {
                th.dim
            } else if on {
                if th.flat { th.on_sel } else { ui::ON_SELECTION }
            } else {
                th.text
            };
            let tx = if menu { 28.0 } else { 8.0 };
            if row.check == Some(true) {
                let mut pb = tiny_skia::PathBuilder::new();
                let (cx, cy) = (r.x + 12.0, r.y + rh / 2.0);
                pb.move_to(cx - 4.5, cy);
                pb.line_to(cx - 1.5, cy + 3.5);
                pb.line_to(cx + 4.5, cy - 4.0);
                let c = if on && th.on_sel == 0 { rgb(0, 0, 0) } else if on || th.dark { rgb(240, 240, 245) } else { rgb(30, 30, 36) };
                cv.stroke(&pb.finish(), &solid(c), 1.8);
            }
            let font = if selected && !menu { Font::Bold } else { Font::Normal };
            cv.text(R::new(r.x + tx, r.y, r.w - tx - 8.0, rh), row.label.clone(), col, font, Align::Left, on && !th.flat);
            if !row.right.is_empty() {
                cv.text(R::new(r.x + 8.0, r.y, r.w - 18.0, rh), row.right.clone(), if on { col } else { th.dim }, Font::Normal, Align::Right, false);
            }
            y += rh;
        }
        if p.rows.len() > p.max {
            let frac = p.max as f32 / p.rows.len() as f32;
            let thh = (h - 6.0) * frac;
            let ty = 3.0 + (h - 6.0 - thh) * (p.scroll as f32 / (p.rows.len() - p.max) as f32);
            cv.fill(&ui::rrect(w - 6.0, ty, 3.0, thh, 1.5), &solid(rgba(128, 160, 200, 160)));
        }
        cv.flush_text(sdc, &a.fonts);
    }
    Some(sf)
}

#[cfg(windows)]
fn paint_popup(hwnd: HWND, hdc: HDC) {
    with_app(|a| {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(hwnd, &mut rc);
        }
        let (dw, dh) = (rc.right.max(1) as u32, rc.bottom.max(1) as u32);
        let Some(sf) = render_popup_surface(a, dw, dh) else { return };
        unsafe {
            let _ = BitBlt(hdc, 0, 0, dw as i32, dh as i32, Some(sf.dc), 0, 0, SRCCOPY);
        }
    });
}

fn row_at_y(y_px: f32) -> Option<usize> {
    with_app(|a| {
        let p = a.popup.as_ref()?;
        let y = y_px / a.scale;
        let mut top = 3.0;
        for i in p.scroll..p.scroll + visible(p) {
            let h = row_h(&p.rows[i]);
            if y >= top && y < top + h {
                return (!p.rows[i].sep).then_some(i);
            }
            top += h;
        }
        None
    })
    .flatten()
}

/// Move the keyboard highlight by `d` rows, skipping separators and disabled rows.
fn step_hover(a: &mut App, d: i32) {
    let Some(p) = a.popup.as_mut() else { return };
    let n = p.rows.len() as i32;
    let mut i = p.hover.or(p.sel).map(|v| v as i32).unwrap_or(if d > 0 { -1 } else { n });
    for _ in 0..n {
        i = (i + d).rem_euclid(n);
        let r = &p.rows[i as usize];
        if !r.sep && r.enabled {
            break;
        }
    }
    let i = i as usize;
    p.hover = Some(i);
    if i < p.scroll {
        p.scroll = i;
    } else if i >= p.scroll + p.max {
        p.scroll = i + 1 - p.max;
    }
    invalidate_win(p.hwnd);
}

#[cfg(target_os = "macos")]
pub(super) fn on_popup_event_mac(hwnd: WinHandle, ev: u32, wp: usize, lp: isize) {
    match ev {
        host::EV_PAINT => {
            with_app(|a| {
                let (dw, dh) = host::client_size(hwnd);
                if let Some(mut sf) = render_popup_surface(a, dw, dh) {
                    host::present(hwnd, sf.bytes(), dw, dh);
                }
            });
        }
        host::EV_MOUSEMOVE => {
            let y = ((lp >> 16) & 0xFFFF) as i16 as f32;
            let r = row_at_y(y);
            with_app(|a| {
                if let Some(p) = a.popup.as_mut() {
                    if p.hover != r {
                        p.hover = r;
                        invalidate_win(hwnd);
                    }
                }
            });
        }
        host::EV_WHEEL => {
            let delta = ((wp >> 16) & 0xFFFF) as i16;
            with_app(|a| {
                if let Some(p) = a.popup.as_mut() {
                    let max = p.rows.len().saturating_sub(p.max);
                    p.scroll = if delta > 0 { p.scroll.saturating_sub(3) } else { (p.scroll + 3).min(max) };
                    invalidate_win(hwnd);
                }
            });
        }
        host::EV_LBUTTONUP => {
            let y = ((lp >> 16) & 0xFFFF) as i16 as f32;
            if let Some(i) = row_at_y(y) {
                choose(i);
            }
        }
        host::EV_KEYDOWN => {
            let vk = wp as u16;
            if vk == 0x1B {
                close_popup();
            } else if vk == 0x28 || vk == 0x26 {
                with_app(|a| step_hover(a, if vk == 0x28 { 1 } else { -1 }));
            } else if vk == 0x0D || vk == 0x20 {
                if let Some(i) = with_app(|a| a.popup.as_ref().and_then(|p| p.hover)).flatten() {
                    choose(i);
                }
            } else if vk == 0x25 || vk == 0x27 {
                let next = with_app(|a| match a.popup.as_ref().map(|p| p.kind) {
                    Some(PopKind::Menu(m)) => {
                        let n = MENUS.len();
                        let fwd = (vk == 0x27) != a.rtl();
                        Some(if fwd { (m + 1) % n } else { (m + n - 1) % n })
                    }
                    _ => None,
                })
                .flatten();
                if let Some(m) = next {
                    close_popup();
                    with_app(|a| a.popup_closed = None);
                    open_menu(m);
                    with_app(|a| step_hover(a, 1));
                }
            }
        }
        host::EV_DEACTIVATE => {
            close_popup();
        }
        _ => {}
    }
}

#[cfg(windows)]
unsafe extern "system" fn popup_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            paint_popup(hwnd, hdc);
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEMOVE => {
            let r = row_at_y(((lp.0 >> 16) & 0xFFFF) as i16 as f32);
            with_app(|a| {
                if let Some(p) = a.popup.as_mut() {
                    if p.hover != r {
                        p.hover = r;
                        unsafe {
                            let _ = InvalidateRect(Some(hwnd), None, false);
                        }
                    }
                }
            });
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xFFFF) as i16;
            with_app(|a| {
                if let Some(p) = a.popup.as_mut() {
                    let max = p.rows.len().saturating_sub(p.max);
                    p.scroll = if delta > 0 { p.scroll.saturating_sub(3) } else { (p.scroll + 3).min(max) };
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Some(i) = row_at_y(((lp.0 >> 16) & 0xFFFF) as i16 as f32) {
                choose(i);
            }
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wp.0 as u16;
            if vk == VK_ESCAPE.0 {
                close_popup();
            } else if vk == VK_DOWN.0 || vk == VK_UP.0 {
                with_app(|a| step_hover(a, if vk == VK_DOWN.0 { 1 } else { -1 }));
            } else if vk == VK_RETURN.0 || vk == VK_SPACE.0 {
                if let Some(i) = with_app(|a| a.popup.as_ref().and_then(|p| p.hover)).flatten() {
                    choose(i);
                }
            } else if vk == VK_LEFT.0 || vk == VK_RIGHT.0 {
                let next = with_app(|a| match a.popup.as_ref().map(|p| p.kind) {
                    Some(PopKind::Menu(m)) => {
                        let n = MENUS.len();
                        let fwd = (vk == VK_RIGHT.0) != a.rtl();
                        Some(if fwd { (m + 1) % n } else { (m + n - 1) % n })
                    }
                    _ => None,
                })
                .flatten();
                if let Some(m) = next {
                    close_popup();
                    with_app(|a| a.popup_closed = None);
                    open_menu(m);
                    with_app(|a| step_hover(a, 1));
                }
            }
            LRESULT(0)
        }
        WM_ACTIVATE if (wp.0 & 0xFFFF) as u32 == WA_INACTIVE => {
            close_popup();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

// ------------------------------------------------------------------ hover hints

pub(super) fn close_tip(a: &mut App) {
    if let Some(h) = a.tip {
        #[cfg(windows)]
        unsafe {
            let _ = ShowWindow(HWND(h as *mut _), SW_HIDE);
        }
        #[cfg(target_os = "macos")]
        {
            host::hide_tip(h);
        }
    }
    a.tip_key = None;
}

pub(super) fn schedule_tip(a: &mut App, key: Option<W>) {
    if key.is_some() && (key == a.tip_key || key == a.tip_pending) {
        return;
    }
    close_tip(a);
    a.tip_pending = key;
    if key.is_some() {
        set_timer(a.hwnd, TIMER_TIP, 550);
    } else {
        kill_timer(a.hwnd, TIMER_TIP);
    }
}

pub(super) fn fire_tip(a: &mut App) {
    kill_timer(a.hwnd, TIMER_TIP);
    let Some(w) = a.tip_pending.take() else { return };
    if a.popup.is_some() || a.drag.is_some() {
        return;
    }
    if let Some(text) = hint_text(a, w) {
        show_tip(a, w, &text);
    }
}

fn show_tip(a: &mut App, key: W, text: &str) {
    let s = a.scale;
    #[cfg(windows)]
    unsafe {
        let wide: Vec<u16> = text.encode_utf16().collect();
        let mdc = CreateCompatibleDC(None);
        let old = SelectObject(mdc, a.fonts.get(Font::Normal).into());
        let mut rc = RECT { left: 0, top: 0, right: ((TIP_W - 22.0) * s) as i32, bottom: 0 };
        let mut buf = wide.clone();
        DrawTextW(mdc, &mut buf, &mut rc, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX);
        SelectObject(mdc, old);
        let _ = DeleteDC(mdc);
        let lh = (rc.bottom as f32 / s) + 18.0;
        let (dw, dh) = ((TIP_W * s).ceil() as u32, (lh * s).ceil() as u32);
        let mut pos = POINT::default();
        let _ = GetCursorPos(&mut pos);
        pos.x += (14.0 * s) as i32;
        pos.y += (22.0 * s) as i32;
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(pos, MONITOR_DEFAULTTONEAREST), &mut mi);
        let wk = mi.rcWork;
        pos.x = pos.x.min(wk.right - dw as i32).max(wk.left);
        pos.y = pos.y.min(wk.bottom - dh as i32).max(wk.top);
        if a.tip.is_none() {
            let hinst: HINSTANCE = GetModuleHandleW(PCWSTR::null()).unwrap_or_default().into();
            let Ok(h) = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("mcut_tip"),
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(hinst),
                None,
            ) else {
                return;
            };
            a.tip = Some(h.0 as isize);
        }
        let hwnd = HWND(a.tip.unwrap() as *mut _);
        let Some(mut sf) = Surface::new(dw, dh) else { return };
        let sdc = sf.dc;
        let th = th();
        {
            let mut cv = Canvas::new(sf.pixmap(), s, TIP_W, a.rtl());
            let shape = ui::rrect(0.5, 0.5, TIP_W - 1.0, lh - 1.0, 6.0);
            cv.fill(&shape, &solid(rgb(0, 0, 0)));
            cv.popup_bg_rounded(TIP_W, lh);
            cv.text_wrap(R::new(11.0, 9.0, TIP_W - 22.0, lh - 14.0), text, th.text, Font::Normal);
            cv.flush_text(sdc, &a.fonts);
        }
        {
            let mut pm = sf.pixmap();
            for px in pm.data_mut().chunks_exact_mut(4) {
                if px[3] == 0 && (px[0] | px[1] | px[2]) != 0 {
                    px[3] = 255;
                }
            }
        }
        let size = SIZE { cx: dw as i32, cy: dh as i32 };
        let src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 245, AlphaFormat: AC_SRC_ALPHA as u8 };
        let screen = GetDC(None);
        let _ = UpdateLayeredWindow(hwnd, Some(screen), Some(&pos), Some(&size), Some(sdc), Some(&src), COLORREF(0), Some(&blend), ULW_ALPHA);
        ReleaseDC(None, screen);
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }

    #[cfg(target_os = "macos")]
    {
        let mac_text = text
            .replace("Ctrl+Shift+", "Cmd+Shift+")
            .replace("Ctrl+", "Cmd+")
            .replace("Strg+Umschalt+", "Cmd+Shift+")
            .replace("Strg+", "Cmd+")
            .replace("Alt+", "Opt+");
        let text = mac_text.as_str();
        let th_px = host::measure_wrapped_height(a.fonts.get(Font::Normal), text, (TIP_W - 22.0) * s);
        let lh = (th_px / s) + 20.0;
        let (dw, dh) = ((TIP_W * s).ceil().max(1.0) as u32, (lh * s).ceil().max(1.0) as u32);
        let (mut px, mut py) = host::cursor_pos();
        px += (14.0 * s) as i32;
        py += (22.0 * s) as i32;
        let wk = host::work_area(a.hwnd);
        px = px.min(wk.right - dw as i32).max(wk.left);
        py = py.min(wk.bottom - dh as i32).max(wk.top);
        if a.tip.is_none() {
            let h = host::create_tip();
            if h == 0 {
                return;
            }
            a.tip = Some(h);
        }
        let tip_h = a.tip.unwrap();
        let Some(mut sf) = Surface::new(dw, dh) else { return };
        let sdc = sf.dc;
        let th = th();
        {
            let mut cv = Canvas::new(sf.pixmap(), s, TIP_W, a.rtl());
            let shape = ui::rrect(0.5, 0.5, TIP_W - 1.0, lh - 1.0, 6.0);
            cv.fill(&shape, &solid(rgb(0, 0, 0)));
            cv.popup_bg_rounded(TIP_W, lh);
            cv.text_wrap(R::new(11.0, 9.0, TIP_W - 22.0, lh - 14.0), text, th.text, Font::Normal);
            cv.flush_text(sdc, &a.fonts);
        }
        host::show_tip(tip_h, px, py, sf.bytes(), dw, dh);
    }

    a.tip_key = Some(key);
}

#[cfg(windows)]
unsafe extern "system" fn tip_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
