//! Native windowing bridge for `gui/*` on macOS (AppKit `NSWindow`, popups, native text
//! fields, file/color panels, menu bar, Dock progress, and timers via `src/mac/app_bridge.m`).

use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Path, PathBuf};

use crate::platform::WinHandle;

#[derive(Clone, Copy, Default, Debug)]
pub struct DevRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

// Event constants matching `src/mac/app_bridge.m`
pub const EV_PAINT: u32 = 1;
pub const EV_SIZE: u32 = 2;
pub const EV_CLOSE: u32 = 3;
pub const EV_DESTROY: u32 = 4;
pub const EV_MOUSEMOVE: u32 = 5;
pub const EV_MOUSELEAVE: u32 = 6;
pub const EV_LBUTTONDOWN: u32 = 7;
pub const EV_LBUTTONDBL: u32 = 8;
pub const EV_LBUTTONUP: u32 = 9;
pub const EV_RBUTTONUP: u32 = 11;
pub const EV_MBUTTONDOWN: u32 = 12;
pub const EV_MBUTTONUP: u32 = 13;
pub const EV_WHEEL: u32 = 14;
pub const EV_HWHEEL: u32 = 15;
pub const EV_KEYDOWN: u32 = 16;
pub const EV_KEYUP: u32 = 17;
pub const EV_TIMER: u32 = 18;
pub const EV_EDIT_CHANGE: u32 = 19;
pub const EV_EDIT_FOCUS: u32 = 20;
pub const EV_EDIT_BLUR: u32 = 21;
pub const EV_EDIT_KEY: u32 = 22;
pub const EV_DEACTIVATE: u32 = 23;
pub const EV_DPI: u32 = 24;
pub const EV_SETCURSOR: u32 = 25;
pub const EV_ENTER_RESIZE: u32 = 26;
pub const EV_EXIT_RESIZE: u32 = 27;
pub const EV_MAGNIFY: u32 = 28;

pub const MOD_CMD: u32 = 1;
pub const MOD_SHIFT: u32 = 2;
pub const MOD_OPT: u32 = 4;

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn mcut_free(ptr: *mut c_void);
    fn mcut_app_init();
    fn mcut_app_mark_ready();
    fn mcut_app_set_icon(bgra: *const u8, w: u32, h: u32);
    fn mcut_menu_begin(
        about_title: *const c_char,
        prefs_title: *const c_char,
        upd_title: *const c_char,
        quit_title: *const c_char,
        about_tag: i32,
        prefs_tag: i32,
        upd_tag: i32,
        quit_tag: i32,
    );
    fn mcut_menu_add_top(title: *const c_char, is_help: bool) -> *mut c_void;
    fn mcut_menu_add_submenu(parent: *mut c_void, title: *const c_char) -> *mut c_void;
    fn mcut_menu_add_item(menu: *mut c_void, title: *const c_char, tag: i32, key_equiv: *const c_char, mod_mask: u32);
    fn mcut_menu_add_sep(menu: *mut c_void);
    fn mcut_menu_add_standard_fullscreen(menu: *mut c_void, title: *const c_char);
    fn mcut_menu_add_standard_close(menu: *mut c_void, title: *const c_char);
    fn mcut_menu_commit();
    fn mcut_dock_set_progress(progress: f32);
    fn mcut_dock_bounce(critical: bool);
    fn mcut_prevent_sleep(active: bool);
    fn mcut_win_set_document(win: isize, title: *const c_char, path: *const c_char, edited: bool);
    fn mcut_win_create(title: *const c_char, w_px: i32, h_px: i32, min_w_pt: i32, min_h_pt: i32) -> isize;
    fn mcut_win_set_appearance(win: isize, dark: bool, bar_rgb: u32);
    fn mcut_win_show(win: isize, maximized: bool);
    fn mcut_win_set_frame(win: isize, x_px: i32, y_px: i32, w_px: i32, h_px: i32);
    fn mcut_win_get_frame(win: isize, w_px: *mut i32, h_px: *mut i32, maximized: *mut bool);
    fn mcut_win_get_client_size(win: isize, w_px: *mut u32, h_px: *mut u32);
    fn mcut_win_dpi(win: isize) -> u32;
    fn mcut_win_invalidate(win: isize);
    fn mcut_win_present(win: isize, bgra: *const u8, w: u32, h: u32);
    fn mcut_win_destroy(win: isize);
    fn mcut_app_run();
    fn mcut_app_quit();

    fn mcut_work_area(win: isize, l: *mut i32, t: *mut i32, r: *mut i32, b: *mut i32);
    fn mcut_client_to_screen(win: isize, cx: i32, cy: i32, sx: *mut i32, sy: *mut i32);
    fn mcut_cursor_pos(sx: *mut i32, sy: *mut i32);
    fn mcut_set_cursor_pos(sx: i32, sy: i32);
    fn mcut_show_cursor(show: bool);
    fn mcut_set_cursor(kind: u32);
    fn mcut_modifier_keys(ctrl: *mut bool, shift: *mut bool, alt: *mut bool);
    fn mcut_timer_set(win: isize, id: usize, ms: u32);
    fn mcut_timer_kill(id: usize);

    fn mcut_popup_create(parent: isize, x: i32, y: i32, w: i32, h: i32, corner_rad: f32) -> isize;
    fn mcut_popup_destroy(parent: isize, pop: isize);
    fn mcut_tip_create() -> isize;
    fn mcut_tip_show(tip: isize, x: i32, y: i32, bgra: *const u8, w: u32, h: u32);
    fn mcut_tip_hide(tip: isize);

    fn mcut_edit_create(parent: isize, ctrl_id: i32, multiline: bool) -> isize;
    fn mcut_edit_set_pos(parent: isize, edit: isize, x: i32, y: i32, w: i32, h: i32, show: bool);
    fn mcut_edit_set_style(edit: isize, bg_rgb: u32, fg_rgb: u32, font_pt: f32);
    fn mcut_edit_set_placeholder(edit: isize, utf8: *const c_char);
    fn mcut_edit_set_text(edit: isize, utf8: *const c_char);
    fn mcut_edit_get_text(edit: isize) -> *mut c_char;
    fn mcut_edit_focus(parent: isize, edit: isize, select_all: bool);
    fn mcut_edit_is_focused(parent: isize, edit: isize) -> bool;

    fn mcut_file_dialog(save: bool, title: *const c_char, default_name: *const c_char, ext_csv: *const c_char, multi: bool) -> *mut c_char;
    fn mcut_pick_folder(start_dir: *const c_char) -> *mut c_char;
    fn mcut_pick_color(cur_rgb: u32, out_rgb: *mut u32) -> i32;
    fn mcut_alert_error(title: *const c_char, msg: *const c_char);
    fn mcut_alert_confirm(title: *const c_char, msg: *const c_char) -> bool;
    fn mcut_open_external(target: *const c_char);

    fn mcut_ct_measure_wrapped_height(font: *mut c_void, utf8: *const c_char, len: usize, max_w: f32) -> f32;
    fn mcut_font_families() -> *mut c_char;
}

#[cfg(target_os = "macos")]
pub fn init_app() {
    unsafe { mcut_app_init() };
}

#[cfg(target_os = "macos")]
pub fn app_mark_ready() {
    unsafe { mcut_app_mark_ready() };
}

#[cfg(target_os = "macos")]
#[derive(Clone, Copy)]
pub struct MenuHandle(*mut c_void);

#[cfg(target_os = "macos")]
pub fn menu_begin(about: &str, prefs: &str, upd: &str, quit: &str, about_tag: i32, prefs_tag: i32, upd_tag: i32, quit_tag: i32) {
    let ca = CString::new(about).unwrap_or_default();
    let cp = CString::new(prefs).unwrap_or_default();
    let cu = CString::new(upd).unwrap_or_default();
    let cq = CString::new(quit).unwrap_or_default();
    unsafe { mcut_menu_begin(ca.as_ptr(), cp.as_ptr(), cu.as_ptr(), cq.as_ptr(), about_tag, prefs_tag, upd_tag, quit_tag) };
}

#[cfg(target_os = "macos")]
pub fn menu_add_top(title: &str, is_help: bool) -> MenuHandle {
    let ct = CString::new(title).unwrap_or_default();
    MenuHandle(unsafe { mcut_menu_add_top(ct.as_ptr(), is_help) })
}

#[cfg(target_os = "macos")]
pub fn menu_add_submenu(parent: MenuHandle, title: &str) -> MenuHandle {
    let ct = CString::new(title).unwrap_or_default();
    MenuHandle(unsafe { mcut_menu_add_submenu(parent.0, ct.as_ptr()) })
}

#[cfg(target_os = "macos")]
pub fn menu_add_item(menu: MenuHandle, title: &str, tag: i32, key_equiv: &str, mod_mask: u32) {
    let ct = CString::new(title).unwrap_or_default();
    let ck = CString::new(key_equiv).unwrap_or_default();
    unsafe { mcut_menu_add_item(menu.0, ct.as_ptr(), tag, ck.as_ptr(), mod_mask) };
}

#[cfg(target_os = "macos")]
pub fn menu_add_sep(menu: MenuHandle) {
    unsafe { mcut_menu_add_sep(menu.0) };
}

#[cfg(target_os = "macos")]
pub fn menu_add_standard_fullscreen(menu: MenuHandle, title: &str) {
    let ct = CString::new(title).unwrap_or_default();
    unsafe { mcut_menu_add_standard_fullscreen(menu.0, ct.as_ptr()) };
}

#[cfg(target_os = "macos")]
pub fn menu_add_standard_close(menu: MenuHandle, title: &str) {
    let ct = CString::new(title).unwrap_or_default();
    unsafe { mcut_menu_add_standard_close(menu.0, ct.as_ptr()) };
}

#[cfg(target_os = "macos")]
pub fn prevent_sleep(active: bool) {
    unsafe { mcut_prevent_sleep(active) };
}

#[cfg(target_os = "macos")]
pub fn menu_commit() {
    unsafe { mcut_menu_commit() };
}

#[cfg(target_os = "macos")]
pub fn dock_set_progress(progress: f32) {
    unsafe { mcut_dock_set_progress(progress) };
}

#[cfg(target_os = "macos")]
pub fn dock_bounce(critical: bool) {
    unsafe { mcut_dock_bounce(critical) };
}

#[cfg(target_os = "macos")]
pub fn set_window_document(win: WinHandle, title: &str, path: Option<&Path>, edited: bool) {
    let ct = CString::new(title).unwrap_or_default();
    let cp = path.and_then(|p| CString::new(p.as_os_str().as_encoded_bytes()).ok());
    unsafe { mcut_win_set_document(win, ct.as_ptr(), cp.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()), edited) };
}

#[cfg(target_os = "macos")]
pub fn set_app_icon(bgra: &[u8], w: u32, h: u32) {
    unsafe { mcut_app_set_icon(bgra.as_ptr(), w, h) };
}

#[cfg(target_os = "macos")]
pub fn create_main_window(title: &str, w_px: i32, h_px: i32, min_w_pt: i32, min_h_pt: i32) -> WinHandle {
    let ct = CString::new(title).unwrap_or_default();
    unsafe { mcut_win_create(ct.as_ptr(), w_px, h_px, min_w_pt, min_h_pt) }
}

#[cfg(target_os = "macos")]
pub fn set_window_appearance(win: WinHandle, dark: bool, bar_rgb: u32) {
    unsafe { mcut_win_set_appearance(win, dark, bar_rgb) };
}

#[cfg(target_os = "macos")]
pub fn show_window(win: WinHandle, maximized: bool) {
    unsafe { mcut_win_show(win, maximized) };
}

#[cfg(target_os = "macos")]
pub fn set_window_frame(win: WinHandle, x: i32, y: i32, w: i32, h: i32) {
    unsafe { mcut_win_set_frame(win, x, y, w, h) };
}

#[cfg(target_os = "macos")]
pub fn get_window_frame(win: WinHandle) -> (i32, i32, bool) {
    let (mut w, mut h, mut max) = (0, 0, false);
    unsafe { mcut_win_get_frame(win, &mut w, &mut h, &mut max) };
    (w, h, max)
}

#[cfg(target_os = "macos")]
pub fn client_size(win: WinHandle) -> (u32, u32) {
    let (mut w, mut h) = (1, 1);
    unsafe { mcut_win_get_client_size(win, &mut w, &mut h) };
    (w.max(1), h.max(1))
}

#[cfg(target_os = "macos")]
pub fn dpi(win: WinHandle) -> u32 {
    unsafe { mcut_win_dpi(win).max(96) }
}

#[cfg(target_os = "macos")]
pub fn invalidate(win: WinHandle) {
    unsafe { mcut_win_invalidate(win) };
}

#[cfg(target_os = "macos")]
pub fn present(win: WinHandle, bgra: &[u8], w: u32, h: u32) {
    unsafe { mcut_win_present(win, bgra.as_ptr(), w, h) };
}

#[cfg(target_os = "macos")]
pub fn destroy_window(win: WinHandle) {
    unsafe { mcut_win_destroy(win) };
}

#[cfg(target_os = "macos")]
pub fn run_event_loop() {
    unsafe { mcut_app_run() };
}

#[cfg(target_os = "macos")]
pub fn quit_event_loop() {
    unsafe { mcut_app_quit() };
}

#[cfg(target_os = "macos")]
pub fn work_area(win: WinHandle) -> DevRect {
    let (mut l, mut t, mut r, mut b) = (0, 0, 1440, 900);
    unsafe { mcut_work_area(win, &mut l, &mut t, &mut r, &mut b) };
    DevRect { left: l, top: t, right: r, bottom: b }
}

#[cfg(target_os = "macos")]
pub fn client_to_screen(win: WinHandle, cx: i32, cy: i32) -> (i32, i32) {
    let (mut sx, mut sy) = (cx, cy);
    unsafe { mcut_client_to_screen(win, cx, cy, &mut sx, &mut sy) };
    (sx, sy)
}

#[cfg(target_os = "macos")]
pub fn cursor_pos() -> (i32, i32) {
    let (mut x, mut y) = (0, 0);
    unsafe { mcut_cursor_pos(&mut x, &mut y) };
    (x, y)
}

#[cfg(target_os = "macos")]
pub fn set_cursor_pos(x: i32, y: i32) {
    unsafe { mcut_set_cursor_pos(x, y) };
}

#[cfg(target_os = "macos")]
pub fn show_cursor(show: bool) {
    unsafe { mcut_show_cursor(show) };
}

#[cfg(target_os = "macos")]
pub fn set_cursor(kind: u32) {
    unsafe { mcut_set_cursor(kind) };
}

#[cfg(target_os = "macos")]
pub fn modifier_keys() -> (bool, bool, bool) {
    let (mut c, mut s, mut a) = (false, false, false);
    unsafe { mcut_modifier_keys(&mut c, &mut s, &mut a) };
    (c, s, a)
}

#[cfg(target_os = "macos")]
pub fn set_timer(win: WinHandle, id: usize, ms: u32) {
    unsafe { mcut_timer_set(win, id, ms) };
}

#[cfg(target_os = "macos")]
pub fn kill_timer(_win: WinHandle, id: usize) {
    unsafe { mcut_timer_kill(id) };
}

#[cfg(target_os = "macos")]
pub fn create_popup(parent: WinHandle, x: i32, y: i32, w: i32, h: i32, corner_rad: f32) -> WinHandle {
    unsafe { mcut_popup_create(parent, x, y, w, h, corner_rad) }
}

#[cfg(target_os = "macos")]
pub fn destroy_popup(parent: WinHandle, pop: WinHandle) {
    unsafe { mcut_popup_destroy(parent, pop) };
}

#[cfg(target_os = "macos")]
pub fn create_tip() -> WinHandle {
    unsafe { mcut_tip_create() }
}

#[cfg(target_os = "macos")]
pub fn show_tip(tip: WinHandle, x: i32, y: i32, bgra: &[u8], w: u32, h: u32) {
    unsafe { mcut_tip_show(tip, x, y, bgra.as_ptr(), w, h) };
}

#[cfg(target_os = "macos")]
pub fn hide_tip(tip: WinHandle) {
    unsafe { mcut_tip_hide(tip) };
}

#[cfg(target_os = "macos")]
pub fn edit_create(parent: WinHandle, ctrl_id: i32, multiline: bool) -> WinHandle {
    unsafe { mcut_edit_create(parent, ctrl_id, multiline) }
}

#[cfg(target_os = "macos")]
pub fn edit_set_pos(parent: WinHandle, edit: WinHandle, r: DevRect, show: bool) {
    unsafe { mcut_edit_set_pos(parent, edit, r.left, r.top, r.right - r.left, r.bottom - r.top, show) };
}

#[cfg(target_os = "macos")]
pub fn edit_hide(parent: WinHandle, edit: WinHandle) {
    unsafe { mcut_edit_set_pos(parent, edit, 0, 0, 0, 0, false) };
}

#[cfg(target_os = "macos")]
pub fn edit_set_style(edit: WinHandle, bg_rgb: u32, fg_rgb: u32, font_pt: f32) {
    unsafe { mcut_edit_set_style(edit, bg_rgb, fg_rgb, font_pt) };
}

#[cfg(target_os = "macos")]
pub fn edit_set_placeholder(edit: WinHandle, text: &str) {
    let cs = CString::new(text).unwrap_or_default();
    unsafe { mcut_edit_set_placeholder(edit, cs.as_ptr()) };
}

#[cfg(target_os = "macos")]
pub fn edit_set_text(edit: WinHandle, text: &str) {
    let cs = CString::new(text).unwrap_or_default();
    unsafe { mcut_edit_set_text(edit, cs.as_ptr()) };
}

#[cfg(target_os = "macos")]
pub fn edit_get_text(edit: WinHandle) -> String {
    unsafe {
        let p = mcut_edit_get_text(edit);
        if p.is_null() {
            return String::new();
        }
        let s = CStr::from_ptr(p).to_string_lossy().into_owned();
        mcut_free(p as *mut c_void);
        s
    }
}

#[cfg(target_os = "macos")]
pub fn edit_focus(parent: WinHandle, edit: WinHandle, select_all: bool) {
    unsafe { mcut_edit_focus(parent, edit, select_all) };
}

#[cfg(target_os = "macos")]
pub fn focus_main(parent: WinHandle) {
    unsafe { mcut_edit_focus(parent, 0, false) };
}

#[cfg(target_os = "macos")]
pub fn edit_is_focused(parent: WinHandle, edit: WinHandle) -> bool {
    unsafe { mcut_edit_is_focused(parent, edit) }
}

#[cfg(target_os = "macos")]
pub fn file_dialog(save: bool, title: &str, default_name: &str, def_ext: &str, multi: bool) -> Vec<PathBuf> {
    let ct = CString::new(title).unwrap_or_default();
    let cd = CString::new(default_name).unwrap_or_default();
    let ce = CString::new(def_ext).unwrap_or_default();
    unsafe {
        let p = mcut_file_dialog(save, ct.as_ptr(), cd.as_ptr(), ce.as_ptr(), multi);
        if p.is_null() {
            return Vec::new();
        }
        let s = CStr::from_ptr(p).to_string_lossy().into_owned();
        mcut_free(p as *mut c_void);
        s.lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect()
    }
}

#[cfg(target_os = "macos")]
pub fn pick_folder(start: &Path) -> Option<PathBuf> {
    let cs = CString::new(start.as_os_str().as_encoded_bytes()).unwrap_or_default();
    unsafe {
        let p = mcut_pick_folder(cs.as_ptr());
        if p.is_null() {
            return None;
        }
        let s = CStr::from_ptr(p).to_string_lossy().into_owned();
        mcut_free(p as *mut c_void);
        (!s.is_empty()).then(|| PathBuf::from(s))
    }
}

#[cfg(target_os = "macos")]
pub fn pick_color(cur_rgb: u32) -> Option<u32> {
    let mut out = cur_rgb;
    let ok = unsafe { mcut_pick_color(cur_rgb, &mut out) };
    (ok != 0).then_some(out)
}

#[cfg(target_os = "macos")]
pub fn alert_error(title: &str, msg: &str) {
    let ct = CString::new(title).unwrap_or_default();
    let cm = CString::new(msg).unwrap_or_default();
    unsafe { mcut_alert_error(ct.as_ptr(), cm.as_ptr()) };
}

#[cfg(target_os = "macos")]
pub fn alert_confirm(title: &str, msg: &str) -> bool {
    let ct = CString::new(title).unwrap_or_default();
    let cm = CString::new(msg).unwrap_or_default();
    unsafe { mcut_alert_confirm(ct.as_ptr(), cm.as_ptr()) }
}

#[cfg(target_os = "macos")]
pub fn open_external(target: &str) {
    let cs = CString::new(target).unwrap_or_default();
    unsafe { mcut_open_external(cs.as_ptr()) };
}

#[cfg(target_os = "macos")]
pub fn measure_wrapped_height(font: crate::ui::FontHandle, text: &str, max_w: f32) -> f32 {
    unsafe { mcut_ct_measure_wrapped_height(font, text.as_ptr() as *const c_char, text.len(), max_w) }
}

#[cfg(target_os = "macos")]
pub fn font_families() -> Vec<String> {
    unsafe {
        let p = mcut_font_families();
        if p.is_null() {
            return vec!["Helvetica".into()];
        }
        let s = CStr::from_ptr(p).to_string_lossy().into_owned();
        mcut_free(p as *mut c_void);
        let mut v: Vec<String> = s.lines().filter(|l| !l.is_empty()).map(str::to_string).collect();
        if v.is_empty() {
            v.push("Helvetica".into());
        }
        v
    }
}
