//! Editing commands, the menus, the keyboard, media import and file dialogs.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
#[cfg(windows)]
use windows::Win32::Foundation::*;
#[cfg(windows)]
use windows::Win32::System::Com::*;
#[cfg(windows)]
use windows::Win32::UI::Controls::Dialogs::*;
#[cfg(windows)]
use windows::Win32::UI::Controls::EM_SETSEL;
#[cfg(windows)]
use windows::Win32::UI::Input::KeyboardAndMouse::*;
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::*;
#[cfg(windows)]
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

use super::*;
use crate::i18n::LANG_NAMES;
use crate::media::MediaKind;
use crate::platform::{WinHandle, init_thread_media, post_app_msg};
use crate::store::{self, DEFAULT_LEFT_W, DEFAULT_RIGHT_W, DEFAULT_TL_H};

pub(super) const MEDIA_FILTER: &str = "*.mp4;*.mov;*.mkv;*.avi;*.wmv;*.m4v;*.webm;*.mts;*.m2ts;*.3gp;*.mp3;*.wav;*.m4a;*.aac;*.flac;*.wma;*.ogg;*.opus;*.png;*.jpg;*.jpeg;*.jfif;*.bmp;*.gif;*.tif;*.tiff;*.webp";

// ------------------------------------------------------------------ menus

#[repr(i32)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Command {
    New = 0,
    Open,
    Save,
    SaveAs,
    Import,
    Export,
    Exit,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Delete,
    RippleDelete,
    SelectAll,
    Deselect,
    Prefs,
    Split,
    AddTitle,
    Mute,
    Fill,
    ResetClip,
    PlayPause,
    GoStart,
    GoEnd,
    MarkIn,
    MarkOut,
    ClearInOut,
    TrimStart,
    TrimEnd,
    Magnet,
    Attach,
    Snap,
    AddMarker,
    NextEdit,
    PrevEdit,
    ClearMarkers,
    ZoomIn,
    ZoomOut,
    ZoomFit,
    ResFull,
    ResHalf,
    ResQuarter,
    ResetLayout,
    UiBigger,
    UiSmaller,
    Keys,
    About,
    CheckUpdate,
    GetEffects,
    AddVTrack,
    AddATrack,
    DeleteTrack,
    DeleteEmptyTracks,
    Link,
    Unlink,
    LinkedSel,
    ApplyTransition,
    RemoveEffects,
    KeyLinear,
    KeyHold,
    KeyEase,
    KeyBezier,
    KeyEaseIn,
    KeyEaseOut,
    ToggleGraph,
    ApplyAudioTransition,
    AddAdjust,
    SavePreset,
    DeletePreset,
    ToggleFav,
    NewBin,
    RenameBin,
    DeleteBin,
    MoveToRoot,
    SeqSettings,
    StartWindow,
    RemoveRecent,
    AddSolid,
    AddRect,
    AddEllipse,
    AddBlurred,
}

impl Command {
    pub(super) fn from_tag(tag: i32) -> Option<Command> {
        const ALL: &[Command] = &[
            Command::New,
            Command::Open,
            Command::Save,
            Command::SaveAs,
            Command::Import,
            Command::Export,
            Command::Exit,
            Command::Undo,
            Command::Redo,
            Command::Cut,
            Command::Copy,
            Command::Paste,
            Command::Delete,
            Command::RippleDelete,
            Command::SelectAll,
            Command::Deselect,
            Command::Prefs,
            Command::Split,
            Command::AddTitle,
            Command::Mute,
            Command::Fill,
            Command::ResetClip,
            Command::PlayPause,
            Command::GoStart,
            Command::GoEnd,
            Command::MarkIn,
            Command::MarkOut,
            Command::ClearInOut,
            Command::TrimStart,
            Command::TrimEnd,
            Command::Magnet,
            Command::Attach,
            Command::Snap,
            Command::AddMarker,
            Command::NextEdit,
            Command::PrevEdit,
            Command::ClearMarkers,
            Command::ZoomIn,
            Command::ZoomOut,
            Command::ZoomFit,
            Command::ResFull,
            Command::ResHalf,
            Command::ResQuarter,
            Command::ResetLayout,
            Command::UiBigger,
            Command::UiSmaller,
            Command::Keys,
            Command::About,
            Command::CheckUpdate,
            Command::GetEffects,
            Command::AddVTrack,
            Command::AddATrack,
            Command::DeleteTrack,
            Command::DeleteEmptyTracks,
            Command::Link,
            Command::Unlink,
            Command::LinkedSel,
            Command::ApplyTransition,
            Command::RemoveEffects,
            Command::KeyLinear,
            Command::KeyHold,
            Command::KeyEase,
            Command::KeyBezier,
            Command::KeyEaseIn,
            Command::KeyEaseOut,
            Command::ToggleGraph,
            Command::ApplyAudioTransition,
            Command::AddAdjust,
            Command::SavePreset,
            Command::DeletePreset,
            Command::ToggleFav,
            Command::NewBin,
            Command::RenameBin,
            Command::DeleteBin,
            Command::MoveToRoot,
            Command::SeqSettings,
            Command::StartWindow,
            Command::RemoveRecent,
            Command::AddSolid,
            Command::AddRect,
            Command::AddEllipse,
            Command::AddBlurred,
        ];
        ALL.get(usize::try_from(tag).ok()?).copied()
    }
}

/// One menu row: translation key, shortcut text, command (None = separator).
pub(super) struct MenuEntry(pub &'static str, pub &'static str, pub Option<Command>);

const SEP: MenuEntry = MenuEntry("", "", None);
use Command as C;

pub(super) const MENUS: [(&str, &[MenuEntry]); 7] = [
    (
        "m_file",
        &[
            MenuEntry("mi_new", "Ctrl+N", Some(C::New)),
            MenuEntry("mi_open", "Ctrl+O", Some(C::Open)),
            MenuEntry("mi_start_window", "", Some(C::StartWindow)),
            SEP,
            MenuEntry("mi_save", "Ctrl+S", Some(C::Save)),
            MenuEntry("mi_save_as", "Ctrl+Shift+S", Some(C::SaveAs)),
            SEP,
            MenuEntry("mi_import", "Ctrl+I", Some(C::Import)),
            MenuEntry("mi_new_bin", "", Some(C::NewBin)),
            MenuEntry("mi_export", "Ctrl+M", Some(C::Export)),
            SEP,
            MenuEntry("mi_exit", "Alt+F4", Some(C::Exit)),
        ],
    ),
    (
        "m_edit",
        &[
            MenuEntry("mi_undo", "Ctrl+Z", Some(C::Undo)),
            MenuEntry("mi_redo", "Ctrl+Shift+Z", Some(C::Redo)),
            SEP,
            MenuEntry("mi_cut", "Ctrl+X", Some(C::Cut)),
            MenuEntry("mi_copy", "Ctrl+C", Some(C::Copy)),
            MenuEntry("mi_paste", "Ctrl+V", Some(C::Paste)),
            MenuEntry("mi_delete", "Del", Some(C::Delete)),
            MenuEntry("mi_ripple_delete", "Shift+Del", Some(C::RippleDelete)),
            SEP,
            MenuEntry("mi_select_all", "Ctrl+A", Some(C::SelectAll)),
            MenuEntry("mi_deselect", "Esc", Some(C::Deselect)),
            SEP,
            MenuEntry("mi_prefs", "Ctrl+,", Some(C::Prefs)),
        ],
    ),
    (
        "m_clip",
        &[
            MenuEntry("mi_split", "Ctrl+K", Some(C::Split)),
            MenuEntry("mi_add_title", "Ctrl+T", Some(C::AddTitle)),
            MenuEntry("mi_add_adjust", "", Some(C::AddAdjust)),
            SEP,
            MenuEntry("mi_link", "Ctrl+L", Some(C::Link)),
            MenuEntry("mi_unlink", "Ctrl+Shift+L", Some(C::Unlink)),
            MenuEntry("mi_linked_sel", "", Some(C::LinkedSel)),
            SEP,
            MenuEntry("mi_mute", "", Some(C::Mute)),
            MenuEntry("mi_fill", "", Some(C::Fill)),
            MenuEntry("mi_reset", "", Some(C::ResetClip)),
            MenuEntry("mi_remove_fx", "", Some(C::RemoveEffects)),
            MenuEntry("mi_save_preset", "", Some(C::SavePreset)),
        ],
    ),
    (
        "m_seq",
        &[
            MenuEntry("mi_seq_settings", "", Some(C::SeqSettings)),
            SEP,
            MenuEntry("mi_play", "Space", Some(C::PlayPause)),
            MenuEntry("mi_start", "Home", Some(C::GoStart)),
            MenuEntry("mi_end", "End", Some(C::GoEnd)),
            SEP,
            MenuEntry("mi_in", "I", Some(C::MarkIn)),
            MenuEntry("mi_out", "O", Some(C::MarkOut)),
            MenuEntry("mi_clear_io", "Alt+X", Some(C::ClearInOut)),
            SEP,
            MenuEntry("mi_trim_start", "Q", Some(C::TrimStart)),
            MenuEntry("mi_trim_end", "W", Some(C::TrimEnd)),
            MenuEntry("mi_apply_trans", "Ctrl+D", Some(C::ApplyTransition)),
            MenuEntry("mi_apply_atrans", "Ctrl+Shift+D", Some(C::ApplyAudioTransition)),
            SEP,
            MenuEntry("mi_magnet", "", Some(C::Magnet)),
            MenuEntry("mi_attach", "", Some(C::Attach)),
            MenuEntry("mi_snap", "S", Some(C::Snap)),
            SEP,
            MenuEntry("mi_add_vtrack", "", Some(C::AddVTrack)),
            MenuEntry("mi_add_atrack", "", Some(C::AddATrack)),
            MenuEntry("mi_delete_empty_tracks", "", Some(C::DeleteEmptyTracks)),
        ],
    ),
    (
        "m_markers",
        &[
            MenuEntry("mi_marker", "M", Some(C::AddMarker)),
            MenuEntry("mi_next_edit", "Down", Some(C::NextEdit)),
            MenuEntry("mi_prev_edit", "Up", Some(C::PrevEdit)),
            SEP,
            MenuEntry("mi_clear_markers", "", Some(C::ClearMarkers)),
        ],
    ),
    (
        "m_view",
        &[
            MenuEntry("mi_zoom_in", "=", Some(C::ZoomIn)),
            MenuEntry("mi_zoom_out", "-", Some(C::ZoomOut)),
            MenuEntry("mi_zoom_fit", "\\", Some(C::ZoomFit)),
            MenuEntry("mi_graph", "G", Some(C::ToggleGraph)),
            SEP,
            MenuEntry("mi_res_full", "", Some(C::ResFull)),
            MenuEntry("mi_res_half", "", Some(C::ResHalf)),
            MenuEntry("mi_res_quarter", "", Some(C::ResQuarter)),
            SEP,
            MenuEntry("mi_ui_bigger", "Ctrl+Shift+=", Some(C::UiBigger)),
            MenuEntry("mi_ui_smaller", "Ctrl+Shift+-", Some(C::UiSmaller)),
            MenuEntry("mi_reset_layout", "", Some(C::ResetLayout)),
        ],
    ),
    ("m_help", &[MenuEntry("mi_keys", "F1", Some(C::Keys)), MenuEntry("mi_get_fx", "", Some(C::GetEffects)), SEP, MenuEntry("mi_check_update", "", Some(C::CheckUpdate)), MenuEntry("mi_about", "", Some(C::About))]),
];

/// Tick shown next to a menu row (None = not a toggle).
pub(super) fn cmd_checked(a: &App, c: Command) -> Option<bool> {
    Some(match c {
        C::Magnet => a.s.magnetic,
        C::Attach => a.s.attach,
        C::Snap => a.s.snap,
        C::LinkedSel => a.s.linked,
        C::Mute => a.sel_media_clip().is_some_and(|c| c.muted),
        C::Fill => a.sel_media_clip().is_some_and(|c| c.fill),
        C::ResFull => a.s.preview_res == 0,
        C::ResHalf => a.s.preview_res == 2,
        C::ResQuarter => a.s.preview_res == 4,
        _ => return None,
    })
}

pub(super) fn cmd_enabled(a: &App, c: Command) -> bool {
    match c {
        C::Undo => !a.undo.is_empty(),
        C::Redo => !a.redo.is_empty(),
        C::Cut | C::Copy | C::Delete | C::RippleDelete | C::Deselect => !a.sel.is_empty(),
        C::Paste => !a.clipboard.is_empty(),
        C::Mute | C::Fill | C::ResetClip => a.sel_media_clip().is_some(),
        C::Split | C::SelectAll | C::Export | C::PlayPause | C::TrimStart | C::TrimEnd => !a.clips.is_empty(),
        C::ClearMarkers => !a.markers.is_empty(),
        C::ClearInOut => a.mark_in.is_some() || a.mark_out.is_some(),
        C::UiBigger => a.s.ui_scale + 1 < UI_SCALES.len(),
        C::UiSmaller => a.s.ui_scale > 0,
        C::Link => a.sel.len() >= 2,
        C::Unlink => a.sel.iter().any(|id| find(&a.clips, *id).is_some_and(|i| a.clips[i].link != 0)),
        C::DeleteTrack => a.ctx_track.is_some_and(|tr| !a.clips.iter().any(|c| c.track == tr)),
        C::RemoveEffects => a.sel.iter().any(|id| find(&a.clips, *id).is_some_and(|i| !a.clips[i].fx.is_empty() || a.clips[i].motion != Motion::default())),
        C::ApplyTransition | C::ApplyAudioTransition => !a.clips.is_empty(),
        C::SavePreset => fxpanel::target_clip(a).is_some_and(|c| !c.fx.is_empty() || c.motion != Motion::default() || c.remapped()),
        _ => true,
    }
}

pub(super) fn open_modal(a: &mut App, m: Modal) {
    if m == Modal::Start {
        a.recent_info = a.s.recent.iter().map(|p| store::recent_info(std::path::Path::new(p))).collect();
    }
    stop(a);
    close_tip(a);
    a.modal = Some(m);
    a.hover = None;
    sync_edit(a);
    invalidate(a);
}

fn set_ui_scale(a: &mut App, i: usize) {
    a.s.ui_scale = i.min(UI_SCALES.len() - 1);
    let dpi = get_dpi(a.hwnd);
    apply_scale(a, scale_for(dpi, a.s.ui_scale));
    a.s.save();
}

/// Commands that need no dialog: run with the app state.
pub(super) fn exec(a: &mut App, c: Command) {
    match c {
        C::Undo => undo(a),
        C::Redo => redo(a),
        C::Cut => {
            // (what goes with it comes back with it)
            let more = attached_to_sel(a, a.s.ripple);
            a.sel.extend(more);
            copy_sel(a);
            delete_sel(a, a.s.ripple);
        }
        C::Copy => copy_sel(a),
        C::Paste => paste(a),
        C::Delete => delete_sel(a, a.s.ripple),
        C::RippleDelete => delete_sel(a, true),
        C::SelectAll => {
            a.sel = a.clips.iter().map(|c| c.id).collect();
            sync_edit(a);
        }
        C::Deselect => {
            a.sel.clear();
            sync_edit(a);
        }
        C::Prefs => open_modal(a, Modal::Prefs),
        C::Export => open_modal(a, Modal::Export),
        C::Keys => open_modal(a, Modal::Keys),
        C::About => open_modal(a, Modal::About),
        C::CheckUpdate => {
            if !matches!(update::state(), update::State::Available(_)) {
                update::check(false);
            }
            open_modal(a, Modal::Update);
        }
        C::GetEffects => open_page(update::EFFECTS_PAGE),
        C::Split => split_at_playhead(a),
        C::AddTitle => add_text(a, None),
        C::Mute => toggle_check(a, W::Mute),
        C::Fill => toggle_check(a, W::Fill),
        C::ResetClip => reset_clip(a),
        C::PlayPause => toggle_play(a),
        C::GoStart => {
            stop(a);
            seek(a, 0);
        }
        C::GoEnd => {
            stop(a);
            let e = a.end();
            seek(a, e);
        }
        C::MarkIn => mark(a, true),
        C::MarkOut => mark(a, false),
        C::ClearInOut => {
            a.mark_in = None;
            a.mark_out = None;
        }
        C::TrimStart | C::TrimEnd => ripple_trim_cmd(a, c == C::TrimStart),
        C::Magnet => toggle_magnet(a),
        C::Attach => {
            a.s.attach = !a.s.attach;
            a.s.save();
        }
        C::Snap => {
            a.s.snap = !a.s.snap;
            a.s.save();
            say(a, if a.s.snap { "msg_snap_on" } else { "msg_snap_off" });
        }
        C::AddMarker => toggle_marker(a),
        C::NextEdit => jump_edit(a, true),
        C::PrevEdit => jump_edit(a, false),
        C::ClearMarkers => {
            checkpoint(a);
            a.markers.clear();
            changed(a);
        }
        C::ZoomIn => zoom_by(a, 1.5, None),
        C::ZoomOut => zoom_by(a, 1.0 / 1.5, None),
        C::ZoomFit => zoom_fit(a),
        C::ResFull | C::ResHalf | C::ResQuarter => {
            a.s.preview_res = match c {
                C::ResFull => 0,
                C::ResHalf => 2,
                _ => 4,
            };
            a.s.save();
            a.send_size();
        }
        C::ResetLayout => {
            a.s.left_w = DEFAULT_LEFT_W;
            a.s.right_w = DEFAULT_RIGHT_W;
            a.s.tl_h = DEFAULT_TL_H;
            a.relayout();
            a.send_size();
            a.s.save();
        }
        C::UiBigger => set_ui_scale(a, a.s.ui_scale + 1),
        C::UiSmaller => set_ui_scale(a, a.s.ui_scale.saturating_sub(1)),
        C::AddVTrack => add_track(a, TrackKind::Video),
        C::AddATrack => add_track(a, TrackKind::Audio),
        C::DeleteTrack => {
            if let Some(tr) = a.ctx_track.take() {
                checkpoint(a);
                if delete_track(a, tr) {
                    changed(a);
                } else {
                    a.undo.pop();
                }
            }
        }
        C::DeleteEmptyTracks => {
            checkpoint(a);
            let mut any = false;
            for tr in (0..a.tracks.len()).rev() {
                any |= delete_track(a, tr);
            }
            if any {
                changed(a);
            } else {
                a.undo.pop();
            }
        }
        C::Link => {
            if a.sel.len() >= 2 {
                checkpoint(a);
                let link = a.ids.next();
                for c in a.clips.iter_mut().filter(|c| a.sel.contains(&c.id)) {
                    c.link = link;
                }
                changed(a);
            }
        }
        C::Unlink => {
            checkpoint(a);
            for c in a.clips.iter_mut().filter(|c| a.sel.contains(&c.id)) {
                c.link = 0;
            }
            changed(a);
        }
        C::LinkedSel => {
            a.s.linked = !a.s.linked;
            a.s.save();
        }
        C::ApplyTransition => fxpanel::apply_default_transition(a, false),
        C::ApplyAudioTransition => fxpanel::apply_default_transition(a, true),
        C::AddAdjust => add_adjust(a),
        C::AddSolid => add_shape(a, 0, 0.0),
        C::AddRect => add_shape(a, 1, 0.0),
        C::AddEllipse => add_shape(a, 2, 0.0),
        C::AddBlurred => add_layer(a, GEN, Some(Gen::blur_area())),
        C::SavePreset => fxpanel::save_preset(a),
        C::DeletePreset => {}
        C::ToggleFav => {
            if let Some(n) = a.ctx_fav.take() {
                fxpanel::toggle_fav(a, &n);
            }
        }
        C::NewBin => bins::new_bin(a),
        C::SeqSettings => open_seq_dialog(a, Modal::SeqSettings),
        C::StartWindow => open_modal(a, Modal::Start),
        C::RemoveRecent => {
            if let Some(k) = a.ctx_recent.take().filter(|k| *k < a.s.recent.len()) {
                a.s.recent.remove(k);
                a.s.save();
                a.recent_info = a.s.recent.iter().map(|p| store::recent_info(std::path::Path::new(p))).collect();
            }
        }
        C::RenameBin => {
            if let Some(k) = a.ctx_bin.take() {
                bins::start_rename(a, k);
            }
        }
        C::DeleteBin => {
            if let Some(k) = a.ctx_bin.take() {
                bins::delete_bin(a, k);
            }
        }
        C::MoveToRoot => {
            if let Some(i) = a.ctx_media.take() {
                bins::set_bin(a, i, 0);
            }
        }
        C::RemoveEffects => fxpanel::remove_effects(a),
        C::KeyLinear | C::KeyHold | C::KeyEase | C::KeyBezier | C::KeyEaseIn | C::KeyEaseOut => {
            use crate::effects::Ease;
            let (e, preset) = match c {
                C::KeyLinear => (Ease::Linear, None),
                C::KeyHold => (Ease::Hold, None),
                C::KeyEase => (Ease::Ease, None),
                C::KeyEaseIn => (Ease::Bezier, Some(1)),
                C::KeyEaseOut => (Ease::Bezier, Some(2)),
                _ => (Ease::Bezier, None),
            };
            if !graph::set_ease(a, e, preset) && preset.is_none() {
                fxpanel::set_ease(a, e);
            }
        }
        C::ToggleGraph => graph::toggle(a),
        C::New | C::Open | C::Save | C::SaveAs | C::Import | C::Exit => {}
    }
    invalidate(a);
}

/// Run a command from a menu or shortcut (may show a dialog: never inside `with_app`).
pub(super) fn run_command(hwnd: WinHandle, c: Command) {
    match c {
        C::New => do_new(hwnd),
        C::Open => do_open(hwnd),
        C::Save => do_save(hwnd, false),
        C::SaveAs => do_save(hwnd, true),
        C::Import => do_import(hwnd),
        C::Exit => request_close(hwnd),
        C::DeletePreset => {
            let Some(p) = with_app(|a| a.ctx_preset.take().and_then(|n| a.presets.iter().find(|p| p.name == n).map(|p| (p.name.clone(), p.path.clone())))).flatten() else { return };
            if confirm(hwnd, &t("q_delete_preset").replace("{name}", &p.0)) {
                let _ = std::fs::remove_file(&p.1);
                with_app(|a| {
                    a.presets = crate::store::load_presets();
                    invalidate(a);
                });
            }
        }
        _ => {
            with_app(|a| exec(a, c));
        }
    }
}

fn reset_clip(a: &mut App) {
    checkpoint(a);
    let ids = a.sel.clone();
    for id in ids {
        if let Some(i) = find(&a.clips, id) {
            if !a.clips[i].is_generated() {
                a.clips[i].reset_look();
                set_speed(&mut a.clips, id, 1.0);
                a.rippled = true;
            }
        }
    }
    changed(a);
}

fn ripple_trim_cmd(a: &mut App, head: bool) {
    let tr = a.sel_clip().map(|c| c.track).or_else(|| main_track(&a.tracks)).unwrap_or(0);
    checkpoint(a);
    stop(a);
    match ripple_trim(&mut a.clips, tr, a.playhead, head) {
        Some(ph) => {
            a.msg = Some(t("msg_trimmed").into());
            a.rippled = true;
            changed(a);
            seek(a, ph);
        }
        None => {
            a.undo.pop();
        }
    }
}

// ------------------------------------------------------------------ clicks & keys

pub(super) enum Deferred {
    Cmd(Command),
    OpenMenu(usize),
    DoExport,
    /// A pop-up menu at a point.
    Popup(Vec<(&'static str, &'static str, Command)>, f32, f32),
    OpenPath(PathBuf),
    /// Create / apply in the New Project or Sequence Settings dialog.
    SeqOk,
    /// Choose the New Project folder.
    Browse,
    /// Start a project with a quick-start format.
    Template(usize),
    /// The colour picker for an Effect Controls swatch.
    PickColor(u16),
    /// Close, and start the version that was just installed.
    Restart,
}

pub(super) fn run_deferred(hwnd: WinHandle, d: Option<Deferred>) {
    match d {
        Some(Deferred::Cmd(c)) => run_command(hwnd, c),
        Some(Deferred::OpenMenu(m)) => {
            close_popup();
            open_menu(m);
        }
        Some(Deferred::DoExport) => do_export(hwnd),
        Some(Deferred::Popup(entries, x, y)) => {
            close_popup();
            open_context(entries, x, y);
        }
        Some(Deferred::SeqOk) => {
            let ask = with_app(|a| a.modal == Some(Modal::NewProject) && !a.clips.is_empty()).unwrap_or(false);
            if ask && !confirm(hwnd, t("confirm_new")) {
                return;
            }
            let import = with_app(apply_seq_dialog).unwrap_or(false);
            if import {
                do_import(hwnd);
            }
        }
        Some(Deferred::Browse) => {
            let start = with_app(|a| a.dlg_dir.clone()).unwrap_or_default();
            if let Some(dir) = pick_folder(hwnd, &start) {
                with_app(|a| {
                    a.dlg_dir = dir;
                    invalidate(a);
                });
            }
        }
        Some(Deferred::Template(k)) => {
            if with_app(|a| !a.clips.is_empty()).unwrap_or(false) && !confirm(hwnd, t("confirm_new")) {
                return;
            }
            with_app(|a| {
                let (_, w, h) = TEMPLATES[k.min(TEMPLATES.len() - 1)];
                reset_project(a);
                a.seq = Some(Seq { w, h, fps: 30 });
                a.modal = None;
                sync_edit(a);
                a.send_size();
                a.send_tl();
                invalidate(a);
            });
        }
        Some(Deferred::PickColor(i)) => {
            let Some(cur) = with_app(|a| fxpanel::color_value(a, i)).flatten() else { return };
            if let Some(col) = pick_color(hwnd, cur) {
                with_app(|a| fxpanel::set_color(a, i, col));
            }
        }
        Some(Deferred::Restart) => restart(hwnd),
        Some(Deferred::OpenPath(p)) => {
            if with_app(|a| !a.clips.is_empty()).unwrap_or(false) && !confirm(hwnd, t("confirm_new")) {
                return;
            }
            open_project_path(p);
        }
        None => {}
    }
}

/// Open a web page or folder in the OS default handler.
pub(super) fn open_page(url: &str) {
    #[cfg(windows)]
    unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(None, w!("open"), &HSTRING::from(url), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
    #[cfg(target_os = "macos")]
    {
        host::open_external(url);
    }
}

/// Save the project, then close and start the updated mCut with it.
fn restart(hwnd: WinHandle) {
    let unsaved = || with_app(|a| !a.clips.is_empty() && (a.project.is_none() || a.edits != a.saved_edits)).unwrap_or(false);
    if unsaved() {
        do_save(hwnd, false);
        if unsaved() && !confirm(hwnd, t("upd_unsaved")) {
            return;
        }
    }
    with_app(|a| {
        a.modal = None;
        a.restart = true;
    });
    request_close(hwnd);
}

/// The system colour picker. `cur` and the result are 0xRRGGBB.
fn pick_color(hwnd: WinHandle, cur: u32) -> Option<u32> {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Controls::Dialogs::{CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW, ChooseColorW};
        static CUSTOM: std::sync::Mutex<[u32; 16]> = std::sync::Mutex::new([0xFFFFFF; 16]);
        let mut custom = CUSTOM.lock().ok()?;
        let mut cc = CHOOSECOLORW {
            lStructSize: std::mem::size_of::<CHOOSECOLORW>() as u32,
            hwndOwner: HWND(hwnd as *mut _),
            rgbResult: ui::colorref(cur),
            lpCustColors: custom.as_mut_ptr() as *mut windows::Win32::Foundation::COLORREF,
            Flags: CC_RGBINIT | CC_FULLOPEN,
            ..Default::default()
        };
        if !unsafe { ChooseColorW(&mut cc) }.as_bool() {
            return None;
        }
        let v = cc.rgbResult.0;
        Some(((v & 0xFF) << 16) | (v & 0xFF00) | ((v >> 16) & 0xFF))
    }
    #[cfg(target_os = "macos")]
    {
        let _ = hwnd;
        host::pick_color(cur)
    }
}

pub(super) fn click(hwnd: WinHandle, w: W, kind: Kind) {
    if kind == Kind::Select {
        open_select(w);
        return;
    }
    let d = with_app(|a| -> Option<Deferred> {
        if let W::PColor(i) = w {
            return Some(Deferred::PickColor(i));
        }
        if fxpanel::click(a, w) {
            invalidate(a);
            return None;
        }
        match w {
            W::MonTab(_) => {}
            W::NewBin => bins::new_bin(a),
            W::GridBack => {
                a.grid_bin = None;
                a.media_scroll = 0;
            }
            W::ViewToggle => {
                a.s.grid = !a.s.grid;
                a.grid_bin = None;
                a.media_scroll = 0;
                a.s.save();
            }
            W::KeyRow(i) => a.key_capture = Some(i as usize),
            W::KeysReset => {
                a.keymap = keys::KeyMap::defaults();
                a.keymap.save();
                a.key_capture = None;
            }
            W::PlayT => toggle_play(a),
            W::Tool(tool) => a.tool = tool,
            W::Magnet => toggle_magnet(a),
            W::Snap => {
                a.s.snap = !a.s.snap;
                a.s.save();
            }
            W::Linked => exec(a, C::LinkedSel),
            W::NewItem => {
                let r = layout::items(a).into_iter().find(|i| i.w == W::NewItem).map(|i| i.r).unwrap_or_default();
                let entries = vec![
                    ("mi_import", "", C::Import),
                    ("", "", C::Split),
                    ("mi_new_text", "", C::AddTitle),
                    ("mi_new_solid", "", C::AddSolid),
                    ("mi_new_rect", "", C::AddRect),
                    ("mi_new_ellipse", "", C::AddEllipse),
                    ("mi_new_blurred", "", C::AddBlurred),
                    ("", "", C::Split),
                    ("mi_add_adjust", "", C::AddAdjust),
                ];
                return Some(Deferred::Popup(entries, r.x, r.y - 7.0 * 24.0 - 2.0 * 9.0 - 8.0));
            }
            W::Update => open_modal(a, Modal::Update),
            W::UpdPage => open_page(update::RELEASES_PAGE),
            W::UpdGo => match update::state() {
                update::State::Available(_) => update::install(),
                update::State::Ready(_) => return Some(Deferred::Restart),
                _ => update::check(false),
            },
            W::FxOnline => open_page(update::EFFECTS_PAGE),
            W::StartNew => open_seq_dialog(a, Modal::NewProject),
            W::StartOpen => {
                a.modal = None;
                return Some(Deferred::Cmd(C::Open));
            }
            W::StartSkip => a.modal = None,
            W::Recent(i) => {
                let Some(p) = a.s.recent.get(i).cloned() else { return None };
                let p = PathBuf::from(p);
                if !p.exists() {
                    a.s.recent.remove(i);
                    a.s.save();
                    say(a, "msg_recent_missing");
                    invalidate(a);
                    return None;
                }
                a.modal = None;
                return Some(Deferred::OpenPath(p));
            }
            W::SeqOk => return Some(Deferred::SeqOk),
            W::DlgBrowse => return Some(Deferred::Browse),
            W::StartTemplate(k) => return Some(Deferred::Template(k as usize)),
            W::Import => return Some(Deferred::Cmd(C::Import)),

            W::Reset => reset_clip(a),

            W::Export => return Some(Deferred::DoExport),
            W::Cancel => {
                if let Some(st) = &a.export {
                    st.cancel.store(true, Ordering::Relaxed);
                }
            }
            W::PrefTab(k) => a.pref_tab = k as usize,
            W::DlgClose => {
                a.modal = None;
                sync_edit(a);
            }
            W::GoStart => exec(a, C::GoStart),
            W::GoEnd => exec(a, C::GoEnd),
            W::StepBack => frame_step(a, -1),
            W::StepFwd => frame_step(a, 1),
            W::MarkIn => mark(a, true),
            W::MarkOut => mark(a, false),
            W::Undo => undo(a),
            W::Redo => redo(a),
            W::Fit => zoom_fit(a),
            _ if kind == Kind::Check => toggle_check(a, w),
            _ => {}
        }
        invalidate(a);
        None
    })
    .flatten();
    run_deferred(hwnd, d);
}

/// Keyboard shortcuts (the usual editor keys). Returns (handled, work to do outside `with_app`).
pub(super) fn on_key(a: &mut App, vk: u32, ctrl: bool, shift: bool, alt: bool) -> (bool, Option<Deferred>) {
    let key = |c: char| vk == c as u32;
    const VK_ESC_U32: u32 = 0x1B;
    const VK_RET_U32: u32 = 0x0D;
    const VK_F10_U32: u32 = 0x79;
    if a.modal.is_some() {
        if a.modal == Some(Modal::Keys) && a.key_capture.is_some() {
            keys::capture(a, vk, ctrl, shift, alt);
            return (true, None);
        }
        if vk == VK_ESC_U32 || (vk == VK_RET_U32 && a.modal != Some(Modal::Export)) {
            a.modal = None;
            sync_edit(a);
            invalidate(a);
            return (true, None);
        }
        return (true, None);
    }
    let chord = keys::Chord { vk: vk as u16, ctrl, shift, alt };
    if let Some(act) = a.keymap.find(chord) {
        return keys::run(a, act);
    }
    if alt && !ctrl {
        // Alt + first letter of the English menu name opens that menu.
        if let Some(m) = "FECSMVH".chars().position(|c| key(c)) {
            return (true, Some(Deferred::OpenMenu(m)));
        }
        return (false, None);
    }
    if vk == VK_F10_U32 {
        return (true, Some(Deferred::OpenMenu(0)));
    }
    (false, None)
}

/// Whether a widget can be used right now.
pub(super) fn enabled(a: &App, w: W) -> bool {
    match w {
        W::Undo => !a.undo.is_empty(),
        W::Redo => !a.redo.is_empty(),

        W::Export => !a.clips.is_empty(),
        _ => true,
    }
}

pub(super) fn hint_text(a: &App, w: W) -> Option<String> {
    if let W::LibRow(i) = w {
        if matches!(fxpanel::lib_row(a, i), Some(fxpanel::LibRow::Head { .. })) {
            return None;
        }
    }
    if let Some(k) = fxpanel::hint(w) {
        return Some(t(k).to_string());
    }
    match w {
        W::MediaRow(i) if a.media.get(i).is_some_and(|m| m.failed.get().is_none()) => return Some(t("h_row2").to_string()),
        _ => {}
    }
    let key = match w {
        W::PlayT => "h_play",
        W::Tool(Tool::Select) => "h_select",
        W::Tool(Tool::TrackSel) => "h_tracksel",
        W::Tool(Tool::Ripple) => "h_ripple_tool",
        W::Tool(Tool::Roll) => "h_roll",
        W::Tool(Tool::Rate) => "h_rate",
        W::Tool(Tool::Razor) => "h_razor",
        W::Tool(Tool::Slip) => "h_slip",
        W::Tool(Tool::Slide) => "h_slide",
        W::Tool(Tool::Hand) => "h_hand",
        W::Tool(Tool::Type) => "h_type",
        W::Linked => "h_linked",

        W::Magnet | W::MagnetCheck => "h_magnet",
        W::AttachCheck => "h_attach",
        W::Snap | W::SnapCheck => "h_snap",
        W::Import => "h_import",
        W::NewBin => "h_new_bin",
        W::ViewToggle => "h_view_toggle",
        W::GridBack => "h_grid_back",
        W::BinRow(_) => "h_bin",
        W::NewItem => "h_new_item",
        W::PaneTab(..) => "h_pane_tab",
        W::MediaRow(i) => {
            if let Some(e) = a.media.get(i).and_then(|m| m.failed.get()) {
                return Some(t("m_failed").replace("{err}", e));
            }
            "h_row"
        }
        W::Fill => "h_fill",
        W::Speed => "h_speed",
        W::Export => "h_export",
        W::Quality => "h_quality",

        W::Undo => "h_undo",
        W::Redo => "h_redo",
        W::Fit => "h_fit",
        W::Zoom => "h_zoom",
        W::MarkIn => "h_in",
        W::MarkOut => "h_out",
        W::RippleCheck => "h_ripple",
        W::GpuCheck => "h_gpu",
        W::ProxyMode | W::ProxyCheck => "h_proxy",
        W::AutoResCheck => "h_auto_res",
        W::UpdCheck => "h_upd_check",
        W::FxOnline => "h_fx_online",
        W::StepBack | W::StepFwd => "h_step",
        W::GoStart | W::GoEnd => "h_ends",
        W::PreviewRes => "h_res",
        _ => return None,
    };
    Some(t(key).to_string())
}

// ------------------------------------------------------------------ (from the first version)

pub(super) fn strs(keys: &[&str]) -> Vec<String> {
    keys.iter().map(|k| t(k).to_string()).collect()
}

pub(super) fn select_options(a: &App, w: W) -> (Vec<String>, usize) {
    if let Some(o) = fxpanel::select_options(a, w) {
        return o;
    }
    match w {
        W::Speed => {
            let sp = a.sel_media_clip().map(|c| c.speed).unwrap_or(1.0);
            let sel = SPEEDS.iter().enumerate().min_by(|x, y| (x.1 - sp).abs().total_cmp(&(y.1 - sp).abs())).map(|x| x.0).unwrap_or(3);
            (SPEEDS.iter().map(|s| format!("{s}x")).collect(), sel)
        }
        W::Res => {
            let s = a.seq();
            let mut o = vec![t("ex_res_seq").replace("{w}", &s.w.to_string()).replace("{h}", &s.h.to_string())];
            o.extend(["480p", "720p", "1080p", "1440p", "2160p (4K)"].iter().map(|x| x.to_string()));
            (o, a.s.exp_res)
        }
        W::Fps => {
            let mut o = vec![t("ex_fps_seq").replace("{fps}", &a.fps().to_string())];
            o.extend(FPS.iter().map(|f| f.to_string()));
            (o, a.s.exp_fps)
        }
        W::SeqPreset => {
            let mut o: Vec<String> = SEQ_PRESETS.iter().map(|(k, w, h)| if *w == 0 { t(k).to_string() } else { format!("{}  ({w} x {h})", t(k)) }).collect();
            o.push(t("seq_custom").to_string());
            (o, a.dlg_preset)
        }
        W::SeqFps => (FPS.iter().map(|f| format!("{f} fps")).collect(), a.dlg_fps),
        W::Quality => (strs(&["q_low", "q_std", "q_high", "q_max"]), a.s.quality),
        W::Range => (strs(&["r_all", "r_inout"]), a.range_inout() as usize),
        W::Theme => (strs(&ui::THEME_KEYS), a.s.theme),
        W::AutoSave => (strs(&["as_off", "as_1", "as_2", "as_5", "as_10"]), a.s.autosave),
        W::FitFill => (strs(&["ff_fit", "ff_fill"]), a.s.fill as usize),
        W::ProxyMode => (strs(&["px_off", "px_1080", "px_720", "px_all"]), a.s.proxy_mode),
        W::TransV | W::TransA => {
            let kind = if w == W::TransV { crate::effects::FxKind::Transition } else { crate::effects::FxKind::AudioTransition };
            let names: Vec<String> = crate::effects::library(kind).iter().map(|d| d.name.clone()).collect();
            let cur = if w == W::TransV { &a.s.trans_v } else { &a.s.trans_a };
            let k = names.iter().position(|n| n == cur).unwrap_or(0);
            (names, k)
        }
        W::Lang => (LANG_NAMES.iter().map(|s| s.to_string()).collect(), a.s.language),
        W::UiScale => (UI_SCALES.iter().map(|v| format!("{:.0}%", v * 100.0)).collect(), a.s.ui_scale),
        W::PreviewRes => (
            PREVIEW_RES.iter().enumerate().map(|(i, (_, l))| if i == 0 { t("res_full").to_string() } else { l.to_string() }).collect(),
            a.s.preview_res.min(PREVIEW_RES.len() - 1),
        ),
        _ => (Vec::new(), 0),
    }
}

pub(super) fn select_text(a: &App, w: W) -> String {
    let (o, s) = select_options(a, w);
    o.get(s).cloned().unwrap_or_default()
}



pub(super) fn apply_select(a: &mut App, w: W, i: usize) {
    if fxpanel::apply_select(a, w, i) {
        invalidate(a);
        return;
    }
    match w {
        W::Speed => {
            checkpoint(a);
            let ids: Vec<u32> = a.sel.clone();
            for id in ids {
                if find(&a.clips, id).is_some_and(|k| !a.clips[k].is_generated()) {
                    set_speed(&mut a.clips, id, SPEEDS[i.min(SPEEDS.len() - 1)]);
                    a.rippled = true;
                }
            }
            changed(a);
        }
        W::Res => a.s.exp_res = i,
        W::Fps => a.s.exp_fps = i,
        W::SeqPreset => {
            a.dlg_preset = i.min(SEQ_PRESETS.len());
            if let Some((_, w, h)) = SEQ_PRESETS.get(a.dlg_preset).filter(|p| p.1 > 0) {
                (a.dlg_w, a.dlg_h) = (*w, *h);
            }
        }
        W::SeqFps => a.dlg_fps = i.min(FPS.len() - 1),
        W::Quality => a.s.quality = i,
        W::Range => a.range_inout = i == 1,
        W::AutoSave => {
            a.s.autosave = i.min(store::AUTOSAVE_MIN.len() - 1);
            a.s.save();
        }
        W::FitFill => {
            a.s.fill = i == 1;
            a.s.save();
        }
        W::TransV | W::TransA => {
            let kind = if w == W::TransV { crate::effects::FxKind::Transition } else { crate::effects::FxKind::AudioTransition };
            if let Some(d) = crate::effects::library(kind).get(i) {
                if w == W::TransV { a.s.trans_v = d.name.clone() } else { a.s.trans_a = d.name.clone() }
                a.s.save();
            }
        }
        W::PrefTab(_) => {}
        W::Theme => {
            a.s.theme = i;
            ui::set_theme(i);
            remake_edit_brush(a);
            a.ic = make_icons(a.scale);
        }
        W::Lang => {
            a.s.language = i;
            i18n::set_lang(i);
            a.relayout();
            sync_mac_menu(a);
        }
        W::UiScale => set_ui_scale(a, i),
        W::PreviewRes => {
            a.s.preview_res = i.min(PREVIEW_RES.len() - 1);
            a.send_size();
        }
        W::ProxyMode => {
            a.s.proxy_mode = i.min(3);
            crate::proxy::set_mode(a.s.proxy_mode as u8);
            for m in &a.media {
                crate::proxy::request(m);
            }
        }
        _ => {}
    }
    a.s.save();
    invalidate(a);
}

pub(super) fn check_value(a: &App, w: W) -> bool {
    if let Some(v) = fxpanel::check_value(a, w) {
        return v;
    }
    match w {
        W::StartShow => return a.s.show_start,
        W::DlgMagnet => return a.dlg_magnet,
        W::DlgImport => return a.dlg_import,
        _ => {}
    }
    match w {
        W::Fill => a.sel_media_clip().is_some_and(|c| c.fill),
        W::Mute => a.sel_media_clip().is_some_and(|c| c.muted),
        W::MagnetCheck => a.s.magnetic,
        W::AttachCheck => a.s.attach,
        W::SnapCheck => a.s.snap,
        W::RippleCheck => a.s.ripple,
        W::GpuCheck => a.s.gpu,
        W::ProxyCheck => a.s.use_proxies,
        W::AutoResCheck => a.s.auto_res,
        W::UpdCheck => a.s.check_updates,
        W::LinkedCheck => a.s.linked,
        W::LoopCheck => a.s.loop_play,
        W::FollowCheck => a.s.follow,
        _ => false,
    }
}

pub(super) fn toggle_check(a: &mut App, w: W) {
    if fxpanel::toggle_check(a, w) {
        invalidate(a);
        return;
    }
    match w {
        W::StartShow => a.s.show_start = !a.s.show_start,
        W::DlgMagnet => a.dlg_magnet = !a.dlg_magnet,
        W::DlgImport => a.dlg_import = !a.dlg_import,
        W::Fill | W::Mute => {
            checkpoint(a);
            let v = !check_value(a, w);
            for c in a.clips.iter_mut().filter(|c| !c.is_generated() && a.sel.contains(&c.id)) {
                if w == W::Fill {
                    c.fill = v;
                } else {
                    c.muted = v;
                }
            }
            changed(a);
        }
        W::MagnetCheck => toggle_magnet(a),
        W::AttachCheck => a.s.attach = !a.s.attach,
        W::SnapCheck => a.s.snap = !a.s.snap,
        W::RippleCheck => a.s.ripple = !a.s.ripple,
        W::LinkedCheck => a.s.linked = !a.s.linked,
        W::LoopCheck => a.s.loop_play = !a.s.loop_play,
        W::FollowCheck => a.s.follow = !a.s.follow,
        W::UpdCheck => a.s.check_updates = !a.s.check_updates,
        W::ProxyCheck => {
            a.s.use_proxies = !a.s.use_proxies;
            crate::proxy::set_use(a.s.use_proxies);
            a.send_tl();
        }
        W::AutoResCheck => {
            a.s.auto_res = !a.s.auto_res;
            a.engine().send(Cmd::AutoRes(a.s.auto_res));
        }
        W::GpuCheck => {
            a.s.gpu = !a.s.gpu;
            media::set_gpu(a.s.gpu);
            // Rebuild the preview's readers with the new setting.
            a.engine().send(Cmd::Size(0, 0));
            a.send_size();
        }
        _ => {}
    }
    a.s.save();
    invalidate(a);
}

pub(super) fn toggle_magnet(a: &mut App) {
    a.s.magnetic = !a.s.magnetic;
    if a.s.magnetic {
        checkpoint(a);
        changed(a);
    }
    a.s.save();
}

const ZMIN: f32 = 0.2;
const ZMAX: f32 = 800.0;

pub(super) fn slider_value(a: &App, w: W) -> (f32, String) {
    if w == W::Zoom {
        return ((a.zoom / ZMIN).ln() / (ZMAX / ZMIN).ln(), String::new());
    }
    if let Some(v) = fxpanel::slider_value(a, w) {
        return v;
    }
    if let W::SeqW | W::SeqH = w {
        let v = if w == W::SeqW { a.dlg_w } else { a.dlg_h };
        return ((v as f32 - 16.0) / (7680.0 - 16.0), format!("{v} px"));
    }
    match w {
        W::StillLen => return ((a.s.still_secs - 0.5) / 29.5, format!("{:.1} s", a.s.still_secs)),
        W::TextLen => return ((a.s.text_secs - 0.5) / 29.5, format!("{:.1} s", a.s.text_secs)),
        W::TransLen => return ((a.s.trans_secs - 0.1) / 4.9, format!("{:.2} s", a.s.trans_secs)),
        _ => {}
    }
    let Some(c) = a.sel_media_clip() else { return (0.0, String::new()) };
    match w {
        W::FadeIn => (c.fade_in / 3.0, format!("{:.1} s", c.fade_in)),
        W::FadeOut => (c.fade_out / 3.0, format!("{:.1} s", c.fade_out)),
        _ => (0.0, String::new()),
    }
}

pub(super) fn set_slider(a: &mut App, w: W, f: f32) {
    let f = f.clamp(0.0, 1.0);
    if fxpanel::set_slider(a, w, f) {
        return;
    }
    match w {
        W::StillLen | W::TextLen => {
            let v = ((0.5 + f * 29.5) * 2.0).round() / 2.0;
            if w == W::StillLen { a.s.still_secs = v } else { a.s.text_secs = v }
            a.s.save();
            invalidate(a);
            return;
        }
        W::TransLen => {
            a.s.trans_secs = ((0.1 + f * 4.9) * 20.0).round() / 20.0;
            a.s.save();
            invalidate(a);
            return;
        }
        _ => {}
    }
    if let W::SeqW | W::SeqH = w {
        if a.dlg_preset == 0 {
            return; // Automatic: the first clip decides
        }
        let v = ((16.0 + f * (7680.0 - 16.0)) as u32).max(16) & !1;
        if w == W::SeqW { a.dlg_w = v } else { a.dlg_h = v }
        a.dlg_preset = SEQ_PRESETS.iter().position(|p| p.1 == a.dlg_w && p.2 == a.dlg_h).unwrap_or(SEQ_PRESETS.len());
        invalidate(a);
        return;
    }
    if w == W::Zoom {
        let z = ZMIN * (ZMAX / ZMIN).powf(f);
        let around = a.t_to_x(a.playhead).clamp(a.lay.lane_x, a.lay.lane_x + a.lay.lane_w);
        zoom_by(a, z / a.zoom, Some(around));
        return;
    }
    for c in a.clips.iter_mut().filter(|c| !c.is_generated() && a.sel.contains(&c.id)) {
        match w {
            W::FadeIn => c.fade_in = ((f * 3.0) * 10.0).round() / 10.0,
            W::FadeOut => c.fade_out = ((f * 3.0) * 10.0).round() / 10.0,
            _ => {}
        }
    }
    a.send_tl();
    invalidate(a);
}

// ------------------------------------------------------------------ edit helpers

pub(super) fn checkpoint(a: &mut App) {
    a.undo.push(Snapshot { clips: a.clips.clone(), markers: a.markers.clone(), tracks: a.tracks.clone() });
    if a.undo.len() > 200 {
        a.undo.remove(0);
    }
    a.redo.clear();
}

pub(super) fn restore(a: &mut App, s: Snapshot) {
    a.clips = s.clips;
    a.markers = s.markers;
    a.tracks = s.tracks;
    a.settled = (a.clips.clone(), main_track(&a.tracks));
    for c in &a.clips {
        a.ids.0 = a.ids.0.max(c.id).max(c.link);
    }
}

pub(super) fn undo(a: &mut App) {
    if let Some(s) = a.undo.pop() {
        a.redo.push(Snapshot { clips: a.clips.clone(), markers: a.markers.clone(), tracks: a.tracks.clone() });
        restore(a, s);
        a.msg = Some(t("msg_undo").into());
        changed(a);
    }
}

pub(super) fn redo(a: &mut App) {
    if let Some(s) = a.redo.pop() {
        a.undo.push(Snapshot { clips: a.clips.clone(), markers: a.markers.clone(), tracks: a.tracks.clone() });
        restore(a, s);
        a.msg = Some(t("msg_redo").into());
        changed(a);
    }
}

/// Put the clips on other tracks back on their moment of the main track, if they should be
/// and the main track isn't as it was after the last edit.
pub(super) fn follow(a: &mut App, rippled: bool) -> bool {
    match (main_track(&a.tracks), a.settled.1) {
        (Some(main), Some(was)) if main == was && a.s.attach && (a.s.magnetic || rippled) => follow_main(&a.settled.0, &mut a.clips, main, &a.tracks, rippled),
        _ => false,
    }
}

/// After every edit: keep the main track packed (its sound follows), drop stale
/// selection, keep the target tracks valid, update the preview.
pub(super) fn changed(a: &mut App) {
    a.edits += 1;
    if a.s.magnetic {
        if let Some(main) = main_track(&a.tracks) {
            let moves = compact(&mut a.clips, main);
            follow_links(&mut a.clips, &moves);
        }
    }
    let rippled = std::mem::take(&mut a.rippled);
    if follow(a, rippled) {
        if let Some(main) = main_track(&a.tracks) {
            untangle(&mut a.clips, main, &mut a.tracks);
        }
    }
    a.settled = (a.clips.clone(), main_track(&a.tracks));
    spare_tracks(a);
    let clips = &a.clips;
    a.sel.retain(|id| find(clips, *id).is_some());
    if a.sel_trans.is_some_and(|id| find(clips, id).is_none_or(|i| clips[i].tin.is_none())) {
        a.sel_trans = None;
    }
    fxpanel::clamp_scroll(a);
    let kind_ok = |t: usize, k: TrackKind, tr: &[TrackInfo]| tr.get(t).is_some_and(|x| x.kind == k);
    if !kind_ok(a.target_v, TrackKind::Video, &a.tracks) {
        a.target_v = tracks_of(&a.tracks, TrackKind::Video).first().copied().unwrap_or(0);
    }
    if !kind_ok(a.target_a, TrackKind::Audio, &a.tracks) {
        a.target_a = tracks_of(&a.tracks, TrackKind::Audio).first().copied().unwrap_or(0);
    }
    timeline::clamp_vscroll(a);
    a.send_tl();
    sync_edit(a);
    sync_mac_title(a);
    show_msg_timer(a);
    invalidate(a);
}

pub(super) fn show_msg_timer(a: &App) {
    if a.msg.is_some() {
        set_timer(a.hwnd, TIMER_MSG, 2500);
    }
}

pub(super) fn say(a: &mut App, key: &str) {
    a.msg = Some(t(key).to_string());
    show_msg_timer(a);
    invalidate(a);
}

/// Move the playhead to `tm`.
pub(super) fn seek(a: &mut App, tm: i64) {
    // On a whole frame (the nearest), so the playhead, the timecode and the picture agree.
    let fps = a.fps();
    let tm = timeline::frame_time(timeline::frame_of(tm + timeline::frame_time(1, fps) / 2, fps), fps);
    let tm = tm.clamp(0, a.end().max(0));
    a.playhead = tm;
    a.engine().send(Cmd::Seek(tm));
    timeline::keep_visible(a, tm);
    invalidate_frame(a);
}

pub(super) fn play(a: &mut App, rate: f32) {
    if rate > 0.0 && a.playhead >= a.end() {
        a.playhead = 0;
    }
    if a.clips.is_empty() {
        return;
    }
    a.playing = true;
    a.rate = rate;
    a.engine().send(Cmd::Play(a.playhead, rate));
    invalidate(a);
}

pub(super) fn stop(a: &mut App) {
    if a.playing {
        a.playing = false;
        a.engine().send(Cmd::Stop);
        a.playhead = a.engine().shared.pos.load(Ordering::Relaxed);
        invalidate(a);
    }
}

pub(super) fn toggle_play(a: &mut App) {
    if a.playing { stop(a) } else { play(a, 1.0) }
}

pub(super) fn frame_step(a: &mut App, n: i64) {
    stop(a);
    let fps = a.fps() as i64;
    let f = (a.playhead as i128 * fps as i128 / HNS as i128) as i64 + n;
    seek(a, (f.max(0) as i128 * HNS as i128 / fps as i128) as i64 + 1);
}

pub(super) fn jump_edit(a: &mut App, next: bool) {
    stop(a);
    let pts = edit_points(&a.clips, None);
    let ph = a.playhead;
    let target = if next { pts.into_iter().find(|&p| p > ph + 1) } else { pts.into_iter().rev().find(|&p| p < ph - 1) };
    if let Some(p) = target {
        seek(a, p);
    }
}

fn track_locked(a: &App, tr: usize) -> bool {
    a.tracks.get(tr).is_some_and(|t| t.locked)
}

/// Ctrl+K: split the selected clips under the playhead (none selected: every clip there).
pub(super) fn split_at_playhead(a: &mut App) {
    let ph = a.playhead;
    let usable = |c: &Clip| c.contains(ph) && !track_locked(a, c.track);
    let mut targets: Vec<u32> = a.clips.iter().filter(|c| a.sel.contains(&c.id) && usable(c)).map(|c| c.id).collect();
    if targets.is_empty() {
        targets = a.clips.iter().filter(|c| usable(c)).map(|c| c.id).collect();
    }
    if targets.is_empty() {
        return;
    }
    checkpoint(a);
    let mut done: Vec<(u32, u32)> = Vec::new();
    for id in targets {
        if done.iter().any(|d| d.0 == id) {
            continue;
        }
        done.extend(split_clip(a, id, ph, a.s.linked));
    }
    after_split(a, &done);
}

/// Split clip `id` at `at`, with what's linked to it if `linked`: (left, right) ids.
pub(super) fn split_clip(a: &mut App, id: u32, at: i64, linked: bool) -> Vec<(u32, u32)> {
    if linked { split_group(&mut a.clips, id, at, &mut a.ids) } else { split(&mut a.clips, id, at, &mut a.ids).map(|r| (id, r)).into_iter().collect() }
}

/// After a split (`checkpoint` was called before it): a clip that was selected leaves its
/// selection to the right-hand piece, the one at the playhead that's worked on next.
pub(super) fn after_split(a: &mut App, done: &[(u32, u32)]) {
    if done.is_empty() {
        a.undo.pop();
        return;
    }
    let right = |id: u32| done.iter().find(|d| d.0 == id).map_or(id, |d| d.1);
    for s in &mut a.sel {
        *s = right(*s);
    }
    a.graph_clip = a.graph_clip.map(right);
    a.msg = Some(t("msg_split").into());
    sync_edit(a);
    changed(a);
}

/// What's deleted along with the selection, see `attached`.
fn attached_to_sel(a: &App, ripple: bool) -> Vec<u32> {
    match main_track(&a.tracks) {
        Some(main) if a.s.attach && (a.s.magnetic || ripple) && !track_locked(a, main) => attached(&a.clips, &a.sel, main, &a.tracks),
        _ => Vec::new(),
    }
}

pub(super) fn delete_sel(a: &mut App, ripple: bool) {
    if graph::delete(a) {
        return;
    }
    if let Some(i) = a.sel_trans.and_then(|id| find(&a.clips, id)) {
        checkpoint(a);
        a.clips[i].tin = None;
        a.sel_trans = None;
        a.msg = Some(t("msg_deleted").into());
        changed(a);
        return;
    }
    let mut ids: Vec<u32> = a.sel.iter().copied().filter(|id| find(&a.clips, *id).is_some_and(|i| !track_locked(a, a.clips[i].track))).collect();
    let more = attached_to_sel(a, ripple);
    ids.extend(&more);
    if ids.is_empty() {
        return;
    }
    checkpoint(a);
    a.sel.clear();
    delete(&mut a.clips, &ids, ripple);
    a.rippled = ripple;
    a.msg = Some(if more.is_empty() { t("msg_deleted").into() } else { t("msg_deleted_with").replace("{n}", &more.len().to_string()) });
    changed(a);
}

pub(super) fn copy_sel(a: &mut App) {
    let mut v: Vec<Clip> = a.clips.iter().filter(|c| a.sel.contains(&c.id)).cloned().collect();
    v.sort_by_key(|c| c.start);
    if !v.is_empty() {
        a.clipboard = v;
        say(a, "msg_copied");
    }
}

/// Paste at the playhead on the clips' own tracks (links stay between the pasted copies).
pub(super) fn paste(a: &mut App) {
    if a.clipboard.is_empty() {
        return;
    }
    checkpoint(a);
    let base = a.clipboard.iter().map(|c| c.start).min().unwrap_or(0);
    let ph = a.playhead;
    let main = main_track(&a.tracks);
    let mut links: std::collections::HashMap<u32, u32> = Default::default();
    let mut new_sel = Vec::new();
    let mut moves = Vec::new();
    // The main track's clips with their new ids, and (clip, the one it's on, how far in).
    let mut put: Vec<(Clip, u32)> = Vec::new();
    let mut with: Vec<(u32, u32, i64)> = Vec::new();
    for c in a.clipboard.clone() {
        if (!c.is_generated() && c.media >= a.media.len()) || c.track >= a.tracks.len() || track_locked(a, c.track) {
            continue;
        }
        let mut n = c.clone();
        n.id = a.ids.next();
        if c.link != 0 {
            n.link = *links.entry(c.link).or_insert_with(|| a.ids.next());
        }
        n.start = ph + (c.start - base);
        let id = n.id;
        let on_main = |m: &&Clip| a.s.magnetic && Some(m.track) == main;
        if on_main(&&n) {
            put.push((c.clone(), id));
            let at = clip_at(&a.clips, n.track, ph).map(|i| a.clips[i].end()).unwrap_or(ph);
            moves.push((id, at - n.start));
            n.start = at;
            a.clips.push(n);
            let m = reorder(&mut a.clips, id, at);
            moves.extend(m);
        } else if c.link != 0 && a.clipboard.iter().filter(on_main).any(|m| m.link == c.link) {
            // (goes where its video goes)
            a.clips.push(n);
        } else if let Some(m) = a.clipboard.iter().filter(on_main).find(|m| a.s.attach && m.contains(c.start)) {
            with.push((id, m.id, c.start - m.start));
            a.clips.push(n);
        } else {
            clear_range(&mut a.clips, n.track, n.start, n.end(), &[], &mut a.ids);
            a.clips.push(n);
        }
        new_sel.push(id);
    }
    follow_links(&mut a.clips, &moves);
    // Sounds and titles that were copied with their video.
    for (id, on, by) in with {
        let video = put.iter().find(|p| p.0.id == on).and_then(|p| find(&a.clips, p.1));
        if let (Some(v), Some(i)) = (video, find(&a.clips, id)) {
            a.clips[i].start = a.clips[v].start + by;
        }
    }
    a.sel = new_sel;
    a.msg = Some(t("msg_pasted").into());
    changed(a);
}


fn kind_of_track(a: &App, tr: usize) -> TrackKind {
    a.tracks.get(tr).map_or(TrackKind::Video, |t| t.kind)
}

/// Put a media file on the timeline: video on the target (or pointed-at) video track,
/// its sound as a linked clip on the target audio track.
pub(super) fn add_media_on(a: &mut App, idx: usize, at: Option<i64>, over: Option<usize>) {
    let Some(m) = a.media.get(idx).cloned() else { return };
    if m.failed.get().is_some() {
        return;
    }
    let Some(info) = m.info.get().cloned() else {
        say(a, "msg_not_ready");
        return;
    };
    checkpoint(a);
    // A drop above the top video track / below the last audio track makes a new track.
    let over = match over {
        Some(o @ (timeline::NEW_VTRACK | timeline::NEW_ATRACK)) => {
            let kind = if o == timeline::NEW_VTRACK && info.kind != MediaKind::Audio { TrackKind::Video } else { TrackKind::Audio };
            a.tracks.push(TrackInfo::new(kind));
            Some(a.tracks.len() - 1)
        }
        o => o,
    };
    let (vt, at_) = timeline::drop_tracks(a, info.kind, info.has_audio, over);
    if vt.is_none() && at_.is_none() {
        a.undo.pop();
        return;
    }
    ensure_seq(a, idx);
    let len = if info.kind == MediaKind::Image { a.still_len() } else { info.duration };
    let main = main_track(&a.tracks);
    let link = if vt.is_some() && at_.is_some() { a.ids.next() } else { 0 };
    let anchor = vt.or(at_).unwrap_or(0);
    let start = at.unwrap_or_else(|| {
        if a.s.magnetic && Some(anchor) == main {
            // After the clip under the playhead, or at the end of the main track.
            clip_at(&a.clips, anchor, a.playhead)
                .map(|i| a.clips[i].end())
                .unwrap_or_else(|| a.clips.iter().filter(|c| c.track == anchor).map(|c| c.end()).max().unwrap_or(0))
        } else {
            a.playhead
        }
    });
    let mut new = Vec::new();
    for tr in [vt, at_].into_iter().flatten() {
        let mut c = Clip::new(a.ids.next(), tr, idx, start.max(0), 0, len);
        c.link = link;
        c.fill = a.s.fill;
        new.push(c);
    }
    let ids: Vec<u32> = new.iter().map(|c| c.id).collect();
    let video_on_main = a.s.magnetic && vt.is_some() && vt == main;
    let mut moves = Vec::new();
    for c in new {
        let (tr, s, e, id) = (c.track, c.start, c.end(), c.id);
        a.clips.push(c);
        if a.s.magnetic && Some(tr) == main {
            moves.extend(reorder(&mut a.clips, id, s));
        } else if !(video_on_main && kind_of_track(a, tr) == TrackKind::Audio) {
            clear_range(&mut a.clips, tr, s, e, &ids, &mut a.ids);
        }
    }
    follow_links(&mut a.clips, &moves);
    a.sel = ids;
    changed(a);
}

pub(super) fn add_text(a: &mut App, at: Option<i64>) {
    add_text_on(a, at, None);
}

/// Add a title: on `track` if given, else the highest video track above V1 that's free
/// there (a new track on top if none is).
/// A new adjustment layer at the playhead, on the highest free video track above V1.
pub(super) fn add_adjust(a: &mut App) {
    add_layer(a, ADJUST, None);
    a.msg = Some(t("msg_adjust_added").into());
    show_msg_timer(a);
}

/// A solid colour (0), rectangle (1) or ellipse (2), soft when `soft` > 0.
pub(super) fn add_shape(a: &mut App, shape: u8, soft: f32) {
    add_layer(a, GEN, Some(Gen::new(shape, soft)));
}

/// A generated clip (adjustment layer, solid, shape) at the playhead, 5 s long, on the
/// highest free video track above V1.
fn add_layer(a: &mut App, media: usize, drawn: Option<Gen>) {
    checkpoint(a);
    let start = a.playhead.max(0);
    let len = 5 * HNS;
    let free = |a: &App, tr: usize| !track_locked(a, tr) && !a.clips.iter().any(|c| c.track == tr && c.start < start + len && c.end() > start);
    let mut vids = tracks_of(&a.tracks, TrackKind::Video);
    vids.reverse();
    let main = main_track(&a.tracks);
    let tr = match vids.iter().copied().find(|t| free(a, *t) && Some(*t) != main) {
        Some(t) => t,
        None => {
            a.tracks.push(TrackInfo::new(TrackKind::Video));
            a.tracks.len() - 1
        }
    };
    let mut c = Clip::new(a.ids.next(), tr, media, start, 0, len);
    c.drawn = drawn;
    a.sel = vec![c.id];
    a.clips.push(c);
    changed(a);
}

pub(super) fn add_text_on(a: &mut App, at: Option<i64>, track: Option<usize>) {
    checkpoint(a);
    let start = at.unwrap_or(a.playhead).max(0);
    let end = start + (a.s.text_secs as f64 * HNS as f64) as i64;
    let free = |a: &App, tr: usize| !track_locked(a, tr) && !a.clips.iter().any(|c| c.track == tr && c.start < end && c.end() > start);
    let mut vids = tracks_of(&a.tracks, TrackKind::Video);
    vids.reverse();
    let main = main_track(&a.tracks);
    let tr = match track {
        Some(t) => t,
        None => match vids.iter().copied().find(|t| free(a, *t) && Some(*t) != main) {
            Some(t) => t,
            None => {
                a.tracks.push(TrackInfo::new(TrackKind::Video));
                a.tracks.len() - 1
            }
        },
    };
    let mut c = Clip::new(a.ids.next(), tr, TITLE, start, 0, end - start);
    c.text = t("default_text").to_string();
    clear_range(&mut a.clips, tr, c.start, c.end(), &[], &mut a.ids);
    a.sel = vec![c.id];
    a.clips.push(c);
    changed(a);
    focus_edit(a, a.edit_ml, true);
}

/// D: select the top visible clip under the playhead.
pub(super) fn select_at_playhead(a: &mut App) {
    let ph = a.playhead;
    for tr in display_order(&a.tracks) {
        if let Some(i) = clip_at(&a.clips, tr, ph) {
            let id = a.clips[i].id;
            a.sel = if a.s.linked { group(&a.clips, id) } else { vec![id] };
            sync_edit(a);
            invalidate(a);
            return;
        }
    }
}

pub(super) fn toggle_marker(a: &mut App) {
    checkpoint(a);
    let ph = a.playhead;
    let near = HNS / a.fps() as i64;
    if let Some(i) = a.markers.iter().position(|m| (m - ph).abs() < near) {
        a.markers.remove(i);
    } else {
        a.markers.push(ph);
        a.msg = Some(t("msg_marker").into());
    }
    changed(a);
}

pub(super) fn zoom_by(a: &mut App, f: f32, around_x: Option<f32>) {
    let x = around_x.unwrap_or_else(|| a.t_to_x(a.playhead).clamp(a.lay.lane_x, a.lay.lane_x + a.lay.lane_w));
    let tm = a.x_to_t(x);
    a.zoom = (a.zoom * f).clamp(ZMIN, ZMAX);
    a.scroll = (tm - ((x - a.lay.lane_x) / a.zoom * HNS as f32) as i64).max(0);
    invalidate(a);
}

pub(super) fn zoom_fit(a: &mut App) {
    let len = a.end().max(10 * HNS);
    a.zoom = (a.lay.lane_w * 0.96 / (len as f32 / HNS as f32)).clamp(ZMIN, ZMAX);
    a.scroll = 0;
    invalidate(a);
}

pub(super) fn reset_project(a: &mut App) {
    stop(a);
    a.clips.clear();
    a.media.clear();
    a.thumbs.clear();
    a.heads.clear();
    a.head_of.clear();
    a.sel.clear();
    a.markers.clear();
    a.tracks = default_tracks();
    a.target_v = 0;
    a.target_a = 2;
    a.vscroll = 0.0;
    a.mark_in = None;
    a.mark_out = None;
    a.undo.clear();
    a.redo.clear();
    a.media_sel = None;
    a.media_scroll = 0;
    a.bins.clear();
    a.media_bin.clear();
    a.grid_bin = None;
    a.seq = None;
    a.pending.clear();
    a.bin_edit = None;
    a.project = None;
    a.edits = 0;
    a.saved_edits = 0;
    a.playhead = 0;
    a.scroll = 0;
    sync_mac_title(a);
    a.engine().send(Cmd::Seek(0));
    changed(a);
}

/// Sequence > Add Video / Audio Track (new tracks go on the outside).
/// Keep a free track of each kind: when every video (or audio) track has a clip on it,
/// one more empty track is added (part of the same edit, so undo takes it away too).
pub(super) fn spare_tracks(a: &mut App) {
    for kind in [TrackKind::Video, TrackKind::Audio] {
        let all_used = tracks_of(&a.tracks, kind).iter().all(|tr| a.clips.iter().any(|c| c.track == *tr));
        if all_used {
            a.tracks.push(TrackInfo::new(kind));
        }
    }
}

pub(super) fn add_track(a: &mut App, kind: TrackKind) {
    checkpoint(a);
    a.tracks.push(TrackInfo::new(kind));
    changed(a);
}

/// Remove track `tr` if it's empty and not the last of its kind.
pub(super) fn delete_track(a: &mut App, tr: usize) -> bool {
    let Some(kind) = a.tracks.get(tr).map(|t| t.kind) else { return false };
    if a.clips.iter().any(|c| c.track == tr) || tracks_of(&a.tracks, kind).len() <= 1 {
        return false;
    }
    a.tracks.remove(tr);
    for c in a.clips.iter_mut() {
        if c.track > tr {
            c.track -= 1;
        }
    }
    for t in [&mut a.target_v, &mut a.target_a] {
        if *t > tr {
            *t -= 1;
        }
    }
    true
}

// ------------------------------------------------------------------ import

/// Import files (skipping ones already in the project). Returns each file's media index.
pub(super) fn start_import(a: &mut App, paths: Vec<PathBuf>) -> Vec<usize> {
    let mut jobs = Vec::new();
    let mut idx = Vec::new();
    for p in paths {
        if let Some(i) = a.media.iter().position(|m| m.path == p) {
            idx.push(i);
            continue;
        }
        let m = Arc::new(MediaShared::new(p));
        a.media.push(m.clone());
        idx.push(a.media.len() - 1);
        jobs.push((a.media.len() - 1, m));
    }
    if jobs.is_empty() {
        return idx;
    }
    if a.media_sel.is_none() {
        a.media_sel = Some(jobs[0].0);
    }
    a.loading += jobs.len();
    set_timer(a.hwnd, TIMER_LOAD, 100);
    spawn_loader(a, jobs);
    invalidate(a);
    idx
}

// ------------------------------------------------------------------ painting




#[cfg(windows)]
pub(super) fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Common open / save dialog. `filters`: (name, pattern) pairs.
pub(super) fn file_dialog(owner: WinHandle, save: bool, title: &str, filters: &[(&str, &str)], default_name: &str, def_ext: &str, multi: bool) -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        let mut filter: Vec<u16> = Vec::new();
        for (n, p) in filters {
            filter.extend(n.encode_utf16());
            filter.push(0);
            filter.extend(p.encode_utf16());
            filter.push(0);
        }
        filter.push(0);
        let mut buf = vec![0u16; 65536];
        let dn: Vec<u16> = default_name.encode_utf16().collect();
        buf[..dn.len().min(1000)].copy_from_slice(&dn[..dn.len().min(1000)]);
        let title_w = wide_z(title);
        let ext_w = wide_z(def_ext);
        let mut ofn = OPENFILENAMEW {
            lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: HWND(owner as *mut _),
            lpstrFilter: PCWSTR(filter.as_ptr()),
            nFilterIndex: 1,
            lpstrFile: PWSTR(buf.as_mut_ptr()),
            nMaxFile: buf.len() as u32,
            lpstrTitle: PCWSTR(title_w.as_ptr()),
            lpstrDefExt: if def_ext.is_empty() { PCWSTR::null() } else { PCWSTR(ext_w.as_ptr()) },
            Flags: if save {
                OFN_OVERWRITEPROMPT | OFN_EXPLORER | OFN_NOCHANGEDIR
            } else {
                OFN_FILEMUSTEXIST | OFN_EXPLORER | OFN_NOCHANGEDIR | if multi { OFN_ALLOWMULTISELECT } else { OPEN_FILENAME_FLAGS(0) }
            },
            ..Default::default()
        };
        let ok = unsafe { if save { GetSaveFileNameW(&mut ofn) } else { GetOpenFileNameW(&mut ofn) } };
        if !ok.as_bool() {
            return Vec::new();
        }
        let parts: Vec<String> = buf.split(|&c| c == 0).take_while(|s| !s.is_empty()).map(String::from_utf16_lossy).collect();
        match parts.len() {
            0 => Vec::new(),
            1 => vec![PathBuf::from(&parts[0])],
            _ => parts[1..].iter().map(|f| PathBuf::from(&parts[0]).join(f)).collect(),
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = (owner, filters);
        host::file_dialog(save, title, default_name, def_ext, multi)
    }
}

pub(super) fn do_import(hwnd: WinHandle) {
    let paths = file_dialog(hwnd, false, t("import_title"), &[(t("f_media"), MEDIA_FILTER), (t("f_all"), "*.*")], "", "", true);
    if !paths.is_empty() {
        with_app(|a| {
            a.dock.show(Pane::Project);
            a.relayout();
            start_import(a, paths);
        });
    }
}

pub(super) fn do_export(hwnd: WinHandle) {
    let Some((name, ok)) = with_app(|a| {
        stop(a);
        let name = a
            .project
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| a.media.first().and_then(|m| m.path.file_stem()).map(|s| format!("{} edit", s.to_string_lossy())).unwrap_or_else(|| "mCut video".into()));
        let ok = if a.clips.is_empty() {
            say(a, "ex_nothing");
            false
        } else if a.range_inout && a.export_range().is_none() {
            say(a, "ex_no_range");
            false
        } else {
            a.export.is_none()
        };
        (name, ok)
    }) else {
        return;
    };
    if !ok {
        return;
    }
    let Some(path) = file_dialog(hwnd, true, t("save_video"), &[(t("f_mp4"), "*.mp4")], &format!("{name}.mp4"), "mp4", false).into_iter().next() else { return };
    with_app(|a| {
        let (w, h) = a.export_size();
        let (start, end) = if a.range_inout() { a.export_range().unwrap_or((0, a.end())) } else { (0, a.end()) };
        let job = export::Job { path, w, h, fps: a.export_fps(), bitrate: a.export_bitrate(), start, end, tl: a.timeline() };
        let st = Arc::new(export::State::default());
        a.export = Some(st.clone());
        export::spawn(job, st, a.hwnd);
        invalidate(a);
    });
}

pub(super) fn do_save(hwnd: WinHandle, save_as: bool) {
    let Some((path, proj)) = with_app(|a| {
        let proj = store::Project {
            media: a.media.iter().map(|m| m.path.clone()).collect(),
            bins: a.bins.iter().map(|b| b.name.clone()).collect(),
            media_bin: (0..a.media.len()).map(|i| bins::bin_of(a, i)).collect(),
            clips: a.clips.clone(),
            markers: a.markers.clone(),
            seq: a.seq.map(|s| (s.w, s.h, s.fps)),
            tracks: a.tracks.clone(),
        };
        (if save_as { None } else { a.project.clone() }, proj)
    }) else {
        return;
    };
    let path = match path {
        Some(p) => p,
        None => match file_dialog(hwnd, true, t("save_proj"), &[(t("f_proj"), "*.mcut")], "My edit.mcut", "mcut", false).into_iter().next() {
            Some(p) => p,
            None => return,
        },
    };
    match store::save_project(&path, &proj) {
        Ok(()) => {
            with_app(|a| {
                add_recent(a, &path);
                a.project = Some(path);
                a.saved_edits = a.edits;
                a.last_save = std::time::Instant::now();
                sync_mac_title(a);
                say(a, "msg_saved");
            });
        }
        Err(e) => error_box(&format!("{} {e:#}", t("err_save"))),
    }
}

/// Auto-save: write the project to its file when it has one and has changed since
/// the last save (no dialogs; untitled projects are left alone).
pub(super) fn autosave(a: &mut App) {
    let mins = store::AUTOSAVE_MIN[a.s.autosave.min(store::AUTOSAVE_MIN.len() - 1)];
    let Some(path) = a.project.clone() else { return };
    if mins == 0 || a.edits == a.saved_edits || a.last_save.elapsed().as_secs() < mins * 60 {
        return;
    }
    let proj = store::Project {
        media: a.media.iter().map(|m| m.path.clone()).collect(),
        bins: a.bins.iter().map(|b| b.name.clone()).collect(),
        media_bin: (0..a.media.len()).map(|i| bins::bin_of(a, i)).collect(),
        clips: a.clips.clone(),
        markers: a.markers.clone(),
        seq: a.seq.map(|s| (s.w, s.h, s.fps)),
        tracks: a.tracks.clone(),
    };
    a.last_save = std::time::Instant::now();
    match store::save_project(&path, &proj) {
        Ok(()) => {
            a.saved_edits = a.edits;
            sync_mac_title(a);
            say(a, "msg_autosaved");
        }
        Err(_) => say(a, "msg_autosave_failed"),
    }
}

pub(super) fn open_project_path(path: PathBuf) {
    match store::load_project(&path) {
        Ok(p) => {
            with_app(|a| {
                reset_project(a);
                a.seq = p.seq.map(|(w, h, fps)| Seq { w, h, fps });
                add_recent(a, &path);
                let media = p.media.clone();
                // Same order as saved, so the clips' media indices still match.
                for m in &media {
                    a.media.push(Arc::new(MediaShared::new(m.clone())));
                }
                reimport_all(a);
                a.bins = p.bins.iter().map(|n| bins::Bin { name: n.clone(), open: true }).collect();
                a.media_bin = p.media_bin;
                a.tracks = p.tracks;
                a.clips = p.clips;
                a.settled = (a.clips.clone(), main_track(&a.tracks));
                for c in &a.clips {
                    a.ids.0 = a.ids.0.max(c.id).max(c.link);
                }
                a.markers = p.markers;
                a.project = Some(path);
                a.send_size();
                a.msg = Some(t("msg_opened").into());
                changed(a);
                a.saved_edits = a.edits;
                sync_mac_title(a);
                zoom_fit(a);
            });
        }
        Err(e) => error_box(&format!("{} {e:#}", t("err_open"))),
    }
}

/// Load every media entry already in the bin (after opening a project).
pub(super) fn reimport_all(a: &mut App) {
    let jobs: Vec<(usize, Arc<MediaShared>)> = a.media.iter().cloned().enumerate().collect();
    if jobs.is_empty() {
        return;
    }
    a.loading += jobs.len();
    set_timer(a.hwnd, TIMER_LOAD, 100);
    spawn_loader(a, jobs);
}

/// Probe, thumbnail and decode the sound of new media files on a background thread.
pub(super) fn spawn_loader(a: &App, jobs: Vec<(usize, Arc<MediaShared>)>) {
    let hw = a.hwnd;
    let _ = std::thread::Builder::new().name("import".into()).spawn(move || {
        init_thread_media();
        let post = |i: usize, what: isize| {
            post_app_msg(hw, WM_MEDIA_UPDATE, i, what);
        };
        // One kind of thing at a time for all files (a hard disk is slow at two): first
        // what's needed to edit, then the sound and the proxies.
        for (i, m) in &jobs {
            load_info(m, &|| post(*i, MEDIA_INFO));
        }
        // The proxies start now too: both begin with what's under the playhead, so that's
        // ready to edit soon, whatever the length of the files.
        for (_, m) in &jobs {
            crate::proxy::request(m);
        }
        // Quick ones first: a long recording mustn't hold up the sound effects.
        let mut jobs = jobs;
        jobs.sort_by_cached_key(|(_, m)| if crate::proxy::sound_path(&m.path).exists() { 0 } else { std::fs::metadata(&m.path).map_or(0, |f| f.len()) });
        for (i, m) in &jobs {
            load_sound(m, &|| post(*i, MEDIA_SOUND));
            crate::prof::event("sound loaded");
            post(*i, MEDIA_DONE);
        }
    });
}

fn load_info(m: &MediaShared, post: &dyn Fn()) {
    match media::probe(&m.path) {
        Ok(info) => {
            m.audio_due.store(info.has_audio, Ordering::Relaxed);
            let _ = m.info.set(info.clone());
            crate::proxy::use_existing(m);
            post();
            if info.kind == MediaKind::Image {
                if let Ok(img) = media::load_image(&m.path, 1920) {
                    let _ = m.image.set(img);
                }
            }
            if info.kind != MediaKind::Audio {
                if let Ok(th) = media::thumbnail(&m.path, &info, 192, 108) {
                    let _ = m.thumb.set(th);
                }
                post();
            }
        }
        Err(e) => {
            let _ = m.failed.set(format!("{e:#}"));
            post();
        }
    }
}

/// Decode a file's sound: what's there already can be heard and seen while the rest is read.
fn load_sound(m: &MediaShared, post: &dyn Fn()) {
    if !m.info.get().is_some_and(|i| i.has_audio) {
        return;
    }
    if let Ok(pcm) = media::PcmCache::create() {
        let pcm = m.pcm.get_or_init(|| pcm);
        let mut told: Option<std::time::Instant> = None;
        let _ = media::decode_audio_into(&m.path, pcm, &m.focus, &mut |k, w| {
            if let Ok(mut all) = m.wave.lock() {
                let at = k * w.len();
                if all.len() < at + w.len() {
                    all.resize(at + w.len(), 0);
                }
                all[at..at + w.len()].copy_from_slice(w);
            }
            if told.is_none() {
                crate::prof::event(&format!("first sound: second {k}"));
            }
            if told.is_none_or(|t| t.elapsed().as_millis() >= 400) {
                told = Some(std::time::Instant::now());
                post();
            }
        });
        post();
        pcm.finish();
    }
    m.audio_due.store(false, Ordering::Relaxed);
}

pub(super) fn do_open(hwnd: WinHandle) {
    if !with_app(|a| a.clips.is_empty()).unwrap_or(true) && !confirm(hwnd, t("confirm_new")) {
        return;
    }
    if let Some(p) = file_dialog(hwnd, false, t("open_proj"), &[(t("f_proj"), "*.mcut")], "", "", false).into_iter().next() {
        open_project_path(p);
    }
}

/// File > New Project: choose the format in a dialog; the project starts on Create.
pub(super) fn do_new(_hwnd: WinHandle) {
    with_app(|a| open_seq_dialog(a, Modal::NewProject));
}

pub(super) fn open_seq_dialog(a: &mut App, m: Modal) {
    let s = a.seq;
    if m == Modal::NewProject {
        a.dlg_preset = 1;
        (a.dlg_w, a.dlg_h) = (1920, 1080);
        a.dlg_fps = FPS.iter().position(|f| *f == 30).unwrap_or(2);
        a.dlg_magnet = a.s.magnetic;
        a.dlg_import = false;
        let dir = a.dlg_dir.clone();
        a.dlg_name = crate::store::free_project_path(&dir, &t("proj_untitled")).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    } else {
        let s = s.unwrap_or(a.seq());
        a.dlg_preset = SEQ_PRESETS.iter().position(|(_, w, h)| *w == s.w && *h == s.h).unwrap_or(SEQ_PRESETS.len());
        (a.dlg_w, a.dlg_h) = (s.w, s.h);
        a.dlg_fps = FPS.iter().position(|f| *f == s.fps).unwrap_or(2);
    }
    open_modal(a, m);
}

/// Create (New Project: saved straight away under its name) or apply (Sequence
/// Settings). Returns whether to open the import dialog next.
fn apply_seq_dialog(a: &mut App) -> bool {
    let m = a.modal;
    let fps = FPS[a.dlg_fps.min(FPS.len() - 1)];
    let seq = (a.dlg_preset != 0).then_some(Seq { w: a.dlg_w.max(16) & !1, h: a.dlg_h.max(16) & !1, fps });
    let mut import = false;
    if m == Some(Modal::NewProject) {
        reset_project(a);
        a.seq = seq;
        a.s.magnetic = a.dlg_magnet;
        let _ = std::fs::create_dir_all(&a.dlg_dir);
        let path = crate::store::free_project_path(&a.dlg_dir, &a.dlg_name);
        let proj = store::Project { media: Vec::new(), bins: Vec::new(), media_bin: Vec::new(), clips: Vec::new(), markers: Vec::new(), seq: seq.map(|s| (s.w, s.h, s.fps)), tracks: a.tracks.clone() };
        match store::save_project(&path, &proj) {
            Ok(()) => {
                add_recent(a, &path);
                a.msg = Some(t("msg_project_created").replace("{name}", &path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
                a.project = Some(path);
            }
            Err(e) => a.msg = Some(format!("{} {e:#}", t("err_save"))),
        }
        show_msg_timer(a);
        import = a.dlg_import;
        a.s.save();
    } else {
        a.seq = seq.or(a.seq);
    }
    a.modal = None;
    sync_edit(a);
    a.send_size();
    a.send_tl();
    invalidate(a);
    import
}

/// The folder picker (native OS dialog).
pub(super) fn pick_folder(owner: WinHandle, start: &std::path::Path) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::*;
        unsafe {
            let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let opts = dlg.GetOptions().ok()?;
            dlg.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
            if start.exists() {
                if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&windows::core::HSTRING::from(start.as_os_str()), None) {
                    let _ = dlg.SetFolder(&item);
                }
            }
            dlg.Show(Some(HWND(owner as *mut _))).ok()?;
            let item = dlg.GetResult().ok()?;
            let p = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as *const _));
            s.map(PathBuf::from)
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = owner;
        host::pick_folder(start)
    }
}

/// Without a chosen format, the first video or photo sets it (its size and rate).
pub(super) fn ensure_seq(a: &mut App, idx: usize) {
    if a.seq.is_some() {
        return;
    }
    let Some(info) = a.media.get(idx).and_then(|m| m.info.get()).cloned() else { return };
    if info.kind == MediaKind::Audio || info.width < 16 || info.height < 16 {
        return;
    }
    // Photos bigger than 4K are brought down to fit it.
    let k = (3840.0 / info.width.max(info.height) as f32).min(1.0);
    let (w, h) = (((info.width as f32 * k) as u32).max(16) & !1, ((info.height as f32 * k) as u32).max(16) & !1);
    let fps = if info.kind == MediaKind::Video && info.fps > 1.0 {
        *FPS.iter().min_by(|x, y| (**x as f32 - info.fps).abs().total_cmp(&(**y as f32 - info.fps).abs())).unwrap_or(&30)
    } else {
        30
    };
    a.seq = Some(Seq { w, h, fps });
    a.msg = Some(t("msg_seq_from_clip").replace("{w}", &w.to_string()).replace("{h}", &h.to_string()).replace("{fps}", &fps.to_string()));
    show_msg_timer(a);
    a.send_size();
}

/// Remember a project in the recent list (newest first).
pub(super) fn add_recent(a: &mut App, p: &std::path::Path) {
    let s = p.display().to_string();
    a.s.recent.retain(|r| !r.eq_ignore_ascii_case(&s));
    a.s.recent.insert(0, s);
    a.s.recent.truncate(10);
    a.s.save();
    sync_mac_menu(a);
}

pub(super) fn open_paths(paths: Vec<PathBuf>) {
    open_paths_at(paths, None);
}

/// Open dropped / given files: a project opens; media is imported, and with `at` (a
/// drop on the timeline: time, track) also placed there, one after another, as soon as
/// each file has loaded.
pub(super) fn open_paths_at(paths: Vec<PathBuf>, at: Option<(i64, Option<usize>)>) {
    if let Some(p) = paths.iter().find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mcut"))) {
        open_project_path(p.clone());
        return;
    }
    with_app(|a| {
        a.modal = None;
        a.dock.show(Pane::Project);
        a.relayout();
        let idx = start_import(a, paths);
        if let Some(at) = at {
            a.pending = idx;
            a.pending_at = at;
            place_pending(a);
        }
    });
}

/// Put the files dropped on the timeline in place, in order, once each has loaded.
pub(super) fn place_pending(a: &mut App) {
    while let Some(&i) = a.pending.first() {
        let Some(m) = a.media.get(i).cloned() else {
            a.pending.remove(0);
            continue;
        };
        if m.failed.get().is_some() {
            a.pending.remove(0);
            continue;
        }
        let Some(info) = m.info.get().cloned() else { break };
        a.pending.remove(0);
        let (at, tr) = a.pending_at;
        add_media_on(a, i, Some(at), tr);
        let len = if info.kind == MediaKind::Image { a.still_len() } else { info.duration };
        // The next file goes after this one (on the magnetic main track the clips pack anyway).
        let end = a.sel.iter().filter_map(|id| find(&a.clips, *id)).map(|k| a.clips[k].end()).max().unwrap_or(at + len);
        a.pending_at = (end, tr);
    }
}

// ------------------------------------------------------------------ clicks & keys



pub(super) fn mark(a: &mut App, is_in: bool) {
    let ph = a.playhead;
    if is_in {
        a.mark_in = Some(ph);
        if a.mark_out.is_some_and(|o| o <= ph) {
            a.mark_out = None;
        }
    } else {
        a.mark_out = Some(ph);
        if a.mark_in.is_some_and(|i| i >= ph) {
            a.mark_in = None;
        }
    }
    invalidate(a);
}
