//! macOS window loop, AppKit event callbacks and native menu bar.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use super::*;

pub(super) fn handle_close_mac(hwnd: WinHandle) {
    let exporting = with_app(|a| a.export.is_some()).unwrap_or(false);
    if exporting && !confirm(hwnd, t("confirm_quit")) {
        with_app(|a| a.restart = false);
        return;
    }
    with_app(|a| {
        if let Some(st) = &a.export {
            st.cancel.store(true, Ordering::Relaxed);
        }
        let (w, h, max) = host::get_window_frame(hwnd);
        if w > 100 && h > 100 {
            a.s.win_w = w;
            a.s.win_h = h;
        }
        a.s.maximized = max;
        a.s.save();
        if let Some(e) = &a.engine {
            e.send(Cmd::Stop);
        }
    });
    host::destroy_window(hwnd);
    host::quit_event_loop();
}

#[unsafe(no_mangle)]
pub extern "C" fn mcut_rust_gui_event(win: isize, is_popup: bool, ev: u32, wp: usize, lp: isize) {
    if is_popup {
        popup::on_popup_event_mac(win, ev, wp, lp);
        return;
    }
    match ev {
        host::EV_PAINT => {
            with_app(draw::paint_main_mac);
        }
        host::EV_SIZE => {
            with_app(|a| {
                a.relayout();
                if !a.in_sizemove {
                    a.send_size();
                }
                invalidate(a);
            });
        }
        host::EV_ENTER_RESIZE => {
            with_app(|a| a.in_sizemove = true);
        }
        host::EV_EXIT_RESIZE => {
            with_app(|a| {
                a.in_sizemove = false;
                a.send_size();
            });
        }
        host::EV_DPI => {
            let dpi = wp as u32;
            let ui = with_app(|a| a.s.ui_scale).unwrap_or(1);
            with_app(|a| apply_scale(a, scale_for(dpi, ui)));
        }
        host::EV_MOUSEMOVE => {
            let d = with_app(|a| {
                let (x, y) = mouse_pos_xy(lp, a);
                if a.drag.is_some() {
                    timeline::drag_move(a, x, y);
                    return None;
                }
                let h = hit(a, x, y);
                let hw = h.map(|(w, _, _)| w);
                a.cursor = cursor_for(a, h, x, y);
                let razor = (a.tool == Tool::Razor && hw == Some(W::Timeline) && x >= a.lay.lane_x).then(|| {
                    let tm = a.x_to_t(x).max(0);
                    let tm = timeline::snap_preview(a, tm);
                    (tm, y)
                });
                if razor != a.razor_at {
                    a.razor_at = razor;
                    invalidate_parts(a, false, true);
                }
                if hw != a.hover {
                    let tl_only = matches!(hw, Some(W::Timeline | W::HScroll)) && matches!(a.hover, Some(W::Timeline | W::HScroll) | None);
                    a.hover = hw;
                    if tl_only {
                        invalidate_parts(a, false, true);
                    } else {
                        invalidate(a);
                    }
                }
                let mut d = None;
                if let (Some(W::Menu(m)), Some(p)) = (hw, a.popup.as_ref()) {
                    if matches!(p.kind, PopKind::Menu(cur) if cur != m) {
                        d = Some(Deferred::OpenMenu(m));
                    }
                }
                if a.popup.is_none() {
                    schedule_tip(a, hw.filter(|w| !matches!(w, W::Timeline | W::HScroll | W::Menu(_) | W::SplitZ(_) | W::SplitH)));
                }
                d
            })
            .flatten();
            if let Some(Deferred::OpenMenu(m)) = d {
                close_popup();
                open_menu(m);
            }
        }
        host::EV_MOUSELEAVE => {
            with_app(|a| {
                if a.popup.is_none() {
                    schedule_tip(a, None);
                }
                if a.hover.is_some() {
                    a.hover = None;
                    invalidate(a);
                }
            });
        }
        host::EV_SETCURSOR => {
            let cur = with_app(|a| a.cursor).unwrap_or(Cur::Arrow);
            let k = match cur {
                Cur::Arrow => 0,
                Cur::Hand => 1,
                Cur::SizeWE => 2,
                Cur::SizeNS => 3,
                Cur::Cross => 4,
                Cur::Move => 5,
            };
            host::set_cursor(k);
        }
        host::EV_LBUTTONDOWN => on_mouse_down(win, lp, false),
        host::EV_LBUTTONDBL => on_mouse_down(win, lp, true),
        host::EV_LBUTTONUP => handle_lbutton_up(win, lp),
        host::EV_RBUTTONUP => handle_rbutton_up(lp),
        host::EV_MBUTTONDOWN => {
            with_app(|a| {
                let (x, y) = mouse_pos_xy(lp, a);
                if a.modal.is_none() && a.drag.is_none() && a.lay.tl.contains(x, y) {
                    a.drag = Some(Drag::Pan { x0: x, scroll0: a.scroll, y0: y, v0: a.vscroll });
                    a.cursor = Cur::Move;
                    host::set_cursor(5);
                }
            });
        }
        host::EV_MBUTTONUP => {
            with_app(|a| {
                if matches!(a.drag, Some(Drag::Pan { .. })) {
                    timeline::drag_end(a);
                }
            });
        }
        host::EV_WHEEL => {
            let delta = ((wp >> 16) & 0xFFFF) as i16 as f32 / 120.0;
            handle_wheel_client(lp, delta);
        }
        host::EV_HWHEEL => {
            // Native MacBook trackpad horizontal two-finger scroll pans the timeline!
            let delta = ((wp >> 16) & 0xFFFF) as i16 as f32 / 120.0;
            with_app(|a| {
                let (x, y) = mouse_pos_xy(lp, a);
                if a.modal.is_none() && a.lay.tl.contains(x, y) {
                    let step = (90.0 / a.zoom * HNS as f32) as i64;
                    a.scroll = (a.scroll - (delta * step as f32) as i64).max(0);
                    invalidate_parts(a, false, true);
                }
            });
        }
        host::EV_KEYDOWN | host::EV_KEYUP => {
            let vk = wp as u32;
            if matches!(vk, 0x10 | 0x11 | 0x12) && with_app(|a| matches!(a.drag, Some(Drag::Gizmo(_)))).unwrap_or(false) {
                with_app(|a| gizmo::rekey(a));
                return;
            }
            if ev == host::EV_KEYDOWN {
                let (ctrl, shift, alt) = keys();
                if let Some((true, d)) = with_app(|a| on_key(a, vk, ctrl, shift, alt)) {
                    run_deferred(win, d);
                }
            }
        }
        host::EV_EDIT_CHANGE => {
            let id = wp as i32;
            if id == ID_SEARCH {
                with_app(|a| {
                    a.fx_query = text_of(a.edit_search);
                    a.lib_scroll = 0;
                    invalidate(a);
                });
            } else if id == ID_TEXT_EDIT || id == ID_TEXT_BOX {
                with_app(on_edit_change);
            }
        }
        host::EV_EDIT_FOCUS => {
            let id = wp as i32;
            if id == ID_TEXT_EDIT || id == ID_TEXT_BOX {
                with_app(|a| {
                    a.edit_ckpt = false;
                    invalidate(a);
                });
            }
        }
        host::EV_EDIT_BLUR => {
            let id = wp as i32;
            if id == ID_TEXT_EDIT || id == ID_TEXT_BOX {
                with_app(|a| {
                    if a.num_edit.is_some() {
                        end_num_edit(a, true);
                    }
                    if a.bin_edit.take().is_some() {
                        sync_edit(a);
                    }
                    invalidate(a);
                });
            }
        }
        host::EV_EDIT_KEY => {
            let id = wp as i32;
            let vk = lp as u32;
            if id == ID_SEARCH && vk == 0x1B {
                with_app(|a| {
                    set_edit_text(a.edit_search, "");
                    a.fx_query.clear();
                    host::focus_main(a.hwnd);
                    invalidate(a);
                });
            } else if id == ID_TEXT_EDIT && (vk == 0x0D || vk == 0x1B) {
                with_app(|a| {
                    if a.num_edit.is_some() {
                        end_num_edit(a, vk == 0x0D);
                    } else if a.bin_edit.take().is_some() {
                        host::focus_main(a.hwnd);
                        sync_edit(a);
                        invalidate(a);
                    }
                });
            }
        }
        host::EV_MAGNIFY => {
            let mag = (wp as isize) as f32 / 1000.0;
            with_app(|a| {
                if a.modal.is_some() {
                    return;
                }
                let (x, y) = mouse_pos_xy(lp, a);
                let factor = (1.0 + mag).clamp(0.5, 2.0);
                if a.lay.tl.contains(x, y) {
                    zoom_by(a, factor, Some(x));
                } else {
                    zoom_by(a, factor, None);
                }
            });
        }
        host::EV_TIMER => handle_timer(wp),
        host::EV_CLOSE => handle_close_mac(win),
        host::EV_DESTROY => {
            with_app(|a| {
                if let Some(e) = &a.engine {
                    e.send(Cmd::Stop);
                }
            });
            host::quit_event_loop();
        }
        _ => {}
    }
}



const TAG_RECENT_BASE: i32 = 10_000;
const TAG_RECENT_CLEAR: i32 = 10_100;
const TAG_THEME_BASE: i32 = 20_000;

fn mac_key_equiv(a: &App, cmd: Command) -> (String, u32) {
    let chord = keys::ACTIONS
        .iter()
        .position(|act| act.2 == keys::Act::Cmd(cmd))
        .and_then(|i| a.keymap.keys.get(i))
        .and_then(|ks| ks.iter().find(|c| c.ctrl).copied());
    let Some(ch) = chord else {
        return (String::new(), 0);
    };
    let key = match ch.vk {
        0x41..=0x5A => ((ch.vk as u8) + 32) as char,
        0x30..=0x39 => (ch.vk as u8) as char,
        0xBB => '=',
        0xBD => '-',
        0xBC => ',',
        0xBE => '.',
        0xDC => '\\',
        0xDB => '[',
        0xDD => ']',
        0xBF => '/',
        _ => return (String::new(), 0),
    };
    let mut mask = host::MOD_CMD;
    if ch.shift {
        mask |= host::MOD_SHIFT;
    }
    if ch.alt {
        mask |= host::MOD_OPT;
    }
    (key.to_string(), mask)
}

pub(super) fn sync_mac_menu(a: &App) {
    let about_label = t("mi_about");
    let prefs_label = t("mi_prefs");
    let upd_label = t("mi_check_update");
    let quit_label = format!("Quit {APP_NAME}");
    host::menu_begin(
        about_label,
        prefs_label,
        upd_label,
        &quit_label,
        Command::About as i32,
        Command::Prefs as i32,
        Command::CheckUpdate as i32,
        Command::Exit as i32,
    );

    for (m_idx, (title_key, entries)) in MENUS.iter().enumerate() {
        let is_help = *title_key == "m_help";
        let menu = host::menu_add_top(t(title_key), is_help);
        let mut prev_sep = true;
        for e in *entries {
            match e.2 {
                None => {
                    if !prev_sep {
                        host::menu_add_sep(menu);
                        prev_sep = true;
                    }
                }
                Some(cmd) => {
                    // Move macOS App-menu items out of File / Edit / Help per Apple HIG.
                    if matches!(cmd, Command::Exit | Command::Prefs | Command::About | Command::CheckUpdate) {
                        continue;
                    }
                    let (ke, mask) = mac_key_equiv(a, cmd);
                    host::menu_add_item(menu, t(e.0), cmd as i32, &ke, mask);
                    prev_sep = false;

                    // Add native "Open Recent" submenu right after "Open Project..."
                    if m_idx == 0 && cmd == Command::Open {
                        let rec = host::menu_add_submenu(menu, t("start_recent"));
                        if a.s.recent.is_empty() {
                            host::menu_add_item(rec, "No Recent Projects", TAG_RECENT_CLEAR + 1, "", 0);
                        } else {
                            for (ri, p) in a.s.recent.iter().take(10).enumerate() {
                                let name = std::path::Path::new(p)
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| p.clone());
                                host::menu_add_item(rec, &name, TAG_RECENT_BASE + ri as i32, "", 0);
                            }
                            host::menu_add_sep(rec);
                            host::menu_add_item(rec, "Clear Menu", TAG_RECENT_CLEAR, "", 0);
                        }
                    }
                }
            }
        }
        // Add standard macOS "Close Window (Cmd+W)" at the end of File menu.
        if m_idx == 0 {
            if !prev_sep {
                host::menu_add_sep(menu);
            }
            host::menu_add_standard_close(menu, "Close Window");
        }
        // Add Theme switcher & native Full Screen toggle in the View menu.
        if *title_key == "m_view" {
            if !prev_sep {
                host::menu_add_sep(menu);
            }
            let theme_sub = host::menu_add_submenu(menu, t("l_theme"));
            for (ti, key) in ui::THEME_KEYS.iter().enumerate() {
                host::menu_add_item(theme_sub, t(key), TAG_THEME_BASE + ti as i32, "", 0);
            }
            host::menu_add_sep(menu);
            host::menu_add_standard_fullscreen(menu, "Toggle Full Screen");
        }
    }
    host::menu_commit();
}

pub(super) fn sync_mac_title(a: &App) {
    let edited = !a.clips.is_empty() && (a.project.is_none() || a.edits != a.saved_edits);
    let title = match &a.project {
        Some(p) => p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| APP_NAME.to_string()),
        None => APP_NAME.to_string(),
    };
    host::set_window_document(a.hwnd, &title, a.project.as_deref(), edited);
}

#[unsafe(no_mangle)]
pub extern "C" fn mcut_rust_menu_action(tag: i32) {
    if tag == TAG_RECENT_CLEAR {
        with_app(|a| {
            a.s.recent.clear();
            a.s.save();
            sync_mac_menu(a);
            invalidate(a);
        });
        return;
    }
    if (TAG_RECENT_BASE..TAG_RECENT_CLEAR).contains(&tag) {
        let idx = (tag - TAG_RECENT_BASE) as usize;
        let path = with_app(|a| a.s.recent.get(idx).cloned()).flatten();
        if let Some(p) = path {
            let pb = PathBuf::from(&p);
            if pb.exists() {
                open_project_path(pb);
            } else {
                with_app(|a| {
                    a.s.recent.retain(|r| r != &p);
                    a.s.save();
                    sync_mac_menu(a);
                    invalidate(a);
                });
            }
        }
        return;
    }
    if (TAG_THEME_BASE..TAG_THEME_BASE + ui::THEME_KEYS.len() as i32).contains(&tag) {
        let ti = (tag - TAG_THEME_BASE) as usize;
        with_app(|a| apply_select(a, W::Theme, ti));
        return;
    }
    if let Some(cmd) = Command::from_tag(tag) {
        if let Some(hwnd) = with_app(|a| a.hwnd) {
            run_command(hwnd, cmd);
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn mcut_rust_menu_validate(tag: i32, enabled: *mut bool, state: *mut i32) {
    let (en, st) = if tag == TAG_RECENT_CLEAR {
        let any = with_app(|a| !a.s.recent.is_empty()).unwrap_or(false);
        (any, 0)
    } else if tag == TAG_RECENT_CLEAR + 1 {
        (false, 0)
    } else if (TAG_RECENT_BASE..TAG_RECENT_CLEAR).contains(&tag) {
        (true, 0)
    } else if (TAG_THEME_BASE..TAG_THEME_BASE + ui::THEME_KEYS.len() as i32).contains(&tag) {
        let ti = (tag - TAG_THEME_BASE) as usize;
        let cur = with_app(|a| a.s.theme == ti).unwrap_or(false);
        (true, i32::from(cur))
    } else if let Some(cmd) = Command::from_tag(tag) {
        with_app(|a| {
            let e = cmd_enabled(a, cmd);
            let s = i32::from(cmd_checked(a, cmd).unwrap_or(false));
            (e, s)
        })
        .unwrap_or((false, 0))
    } else {
        (false, 0)
    };
    if !enabled.is_null() {
        unsafe { *enabled = en };
    }
    if !state.is_null() {
        unsafe { *state = st };
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn mcut_rust_open_files(paths: *const *const std::ffi::c_char, count: usize) {
    if paths.is_null() || count == 0 {
        return;
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let p = unsafe { *paths.add(i) };
        if !p.is_null() {
            if let Ok(s) = unsafe { std::ffi::CStr::from_ptr(p) }.to_str() {
                let pb = PathBuf::from(s);
                if pb.exists() {
                    out.push(pb);
                }
            }
        }
    }
    if !out.is_empty() {
        with_app(|a| a.modal = None);
        open_paths(out);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn mcut_rust_drop_files(
    _win: isize,
    paths: *const *const std::ffi::c_char,
    count: usize,
    x_px: i32,
    y_px: i32,
) {
    if paths.is_null() || count == 0 {
        return;
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let p = unsafe { *paths.add(i) };
        if !p.is_null() {
            if let Ok(s) = unsafe { std::ffi::CStr::from_ptr(p) }.to_str() {
                out.push(PathBuf::from(s));
            }
        }
    }
    if out.is_empty() {
        return;
    }
    let lp2 = ((y_px as u16 as isize) << 16) | (x_px as u16 as isize);
    let target = with_app(|a| {
        let (x, y) = mouse_pos_xy(lp2, a);
        timeline::drop_target(a, x, y)
    })
    .flatten();
    open_paths_at(out, target);
}

pub fn run() -> Result<()> {
    host::init_app();
    crate::platform::set_app_msg_handler(|_hwnd, msg, wp, lp| handle_app_msg(msg, wp, lp));

    let s = Settings::load();
    i18n::set_lang(s.language);
    ui::set_theme(s.theme);
    media::set_gpu(s.gpu);
    crate::proxy::set_mode(s.proxy_mode as u8);
    crate::proxy::set_use(s.use_proxies);

    let app_icon = icons::play_ball(256, false);
    host::set_app_icon(app_icon.data(), app_icon.width(), app_icon.height());

    let wk = host::work_area(0);
    let (ww, wh) = (wk.right - wk.left, wk.bottom - wk.top);
    let (ow, oh) = if s.win_w > 200 && s.win_h > 200 {
        (s.win_w.min(ww), s.win_h.min(wh))
    } else {
        (ww * 85 / 100, wh * 85 / 100)
    };

    let hwnd = host::create_main_window(APP_NAME, ow, oh, MIN_W as i32, MIN_H as i32);
    host::set_window_frame(hwnd, wk.left + (ww - ow) / 2, wk.top + (wh - oh) / 2, ow, oh);
    let dpi = host::dpi(hwnd);
    let scale = scale_for(dpi, s.ui_scale);
    let fonts = Fonts::new(scale);

    let edit = host::edit_create(hwnd, ID_TEXT_EDIT, false);
    let edit_ml = host::edit_create(hwnd, ID_TEXT_BOX, true);
    let edit_search = host::edit_create(hwnd, ID_SEARCH, false);
    set_cue(edit_search);

    let maximized = s.maximized;
    let s_dock = s.dock.clone();
    let mut app = App {
        hwnd,
        scale,
        fonts,
        surface: None,
        ic: make_icons(scale),
        s,
        engine: Some(Engine::start(hwnd)),
        lay: Layout::default(),
        menu_x: Vec::new(),
        media: Vec::new(),
        proxy_posted: Arc::new(AtomicBool::new(false)),
        thumbs: HashMap::new(),
        heads: HashMap::new(),
        head_of: HashMap::new(),
        head_reader: {
            let hw = hwnd;
            crate::heads::Heads::start(move || {
                post_app_msg(hw, WM_HEAD_READY, 0, 0);
            })
        },
        media_sel: None,
        media_scroll: 0,
        loading: 0,
        tracks: default_tracks(),
        target_v: 0,
        target_a: 2,
        ctx_track: None,
        vscroll: 0.0,
        clips: Vec::new(),
        ids: Ids(0),
        sel: Vec::new(),
        markers: Vec::new(),
        mark_in: None,
        mark_out: None,
        range_inout: false,
        undo: Vec::new(),
        redo: Vec::new(),
        clipboard: Vec::new(),
        project: None,
        playhead: 0,
        playing: false,
        rate: 1.0,
        zoom: 40.0,
        scroll: 0,
        tool: Tool::Select,
        hover: None,
        pressed: None,
        drag: None,
        cursor: Cur::Arrow,
        snap_line: None,
        popup: None,
        popup_closed: None,
        tip: None,
        tip_key: None,
        tip_pending: None,
        msg: None,
        modal: None,
        in_sizemove: false,
        fx_scroll: 0.0,
        lib_scroll: 0,
        lib_sel: None,
        sel_trans: None,
        ctx_key: None,
        fx_err_seen: 0,
        presets: crate::store::load_presets(),
        keymap: keys::KeyMap::load(),
        key_capture: None,
        keys_scroll: 0,
        bins: Vec::new(),
        media_bin: Vec::new(),
        bin_edit: None,
        grid_bin: None,
        ctx_bin: None,
        ctx_media: None,
        meter: [0.0; 2],
        meter_peak: [0.0; 2],
        meter_peak_at: [Instant::now(); 2],
        meter_at: Instant::now(),
        seq: None,
        dock: Dock::parse(&s_dock),
        dlg_preset: 1,
        dlg_fps: 2,
        dlg_w: 1920,
        dlg_h: 1080,
        dlg_name: String::new(),
        dlg_dir: crate::store::default_project_dir(),
        dlg_magnet: true,
        dlg_import: false,
        recent_info: Vec::new(),
        ctx_recent: None,
        pending: Vec::new(),
        pending_at: (0, None),
        ctx_preset: None,
        ctx_fav: None,
        restart: false,
        export: None,
        edit,
        edit_for: None,
        edit_ml,
        edit_search,
        fx_query: String::new(),
        razor_at: None,
        graph: false,
        graph_param: None,
        graph_sel: Vec::new(),
        graph_ctx: false,
        graph_all: false,
        graph_closed: Vec::new(),
        graph_scroll: 0.0,
        graph_clip: None,
        num_edit: None,
        pref_tab: 0,
        edits: 0,
        settled: (Vec::new(), None),
        rippled: false,
        saved_edits: 0,
        last_save: std::time::Instant::now(),
        edit_ckpt: false,
        dirty_full: true,
        dirty_prev: false,
        dirty_tl: false,
        dirty_status: false,
        dirty_zone: None,
        dirty_frame: false,
        prev_cache: Vec::new(),
        tl_cache: Vec::new(),
    };
    remake_edit_brush(&mut app);
    app.relayout();
    app.send_size();
    app.engine().send(Cmd::AutoRes(app.s.auto_res));
    app.send_tl();
    {
        let posted = app.proxy_posted.clone();
        crate::proxy::set_notify(Box::new(move || {
            if !posted.swap(true, Ordering::AcqRel) {
                post_app_msg(hwnd, WM_PROXY_UPDATE, 0, 0);
            }
        }));
    }
    {
        crate::update::set_notify(Box::new(move || {
            post_app_msg(hwnd, WM_UPDATE_STATE, 0, 0);
        }));
        crate::update::clean_up();
        if app.s.check_updates {
            crate::update::check(true);
        }
    }
    sync_mac_menu(&app);
    sync_mac_title(&app);
    APP.with(|a| *a.borrow_mut() = Some(app));

    set_timer(hwnd, TIMER_FX, 1000);
    set_timer(hwnd, TIMER_AUTOSAVE, 20_000);
    host::show_window(hwnd, maximized);

    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).filter(|p| p.exists()).collect();
    if !args.is_empty() {
        open_paths(args);
    } else {
        with_app(|a| {
            if a.s.show_start {
                open_modal(a, Modal::Start);
            }
        });
    }
    host::app_mark_ready();
    with_app(invalidate);

    host::run_event_loop();

    let app = APP.with(|a| a.borrow_mut().take());
    let again = app.as_ref().filter(|a| a.restart).map(|a| a.project.clone());
    drop(app);
    if let Some(project) = again {
        crate::update::start_again(project);
    }
    Ok(())
}

