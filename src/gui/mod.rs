//! The mCut window: one custom-drawn, resizable window (see `ui.rs` / `icons.rs`).
//!
//! Layout (like common video editors): menu bar; the monitor (Source / Program)
//! with panels docked beside it (Project, Effects, Effect Controls: tabs that can be
//! dragged to either side of the monitor or of the timeline); the tools bar and the
//! timeline underneath; a status bar. The borders between areas can be dragged. Export, Preferences, Keyboard
//! Shortcuts and About open as dialogs over the window.
//!
//! Modules: `layout` (where everything goes, the widget list), `draw` (painting),
//! `timeline` (timeline drawing and mouse editing), `actions` (editing commands, menus,
//! files, import), `popup` (drop-down lists, menus, hover hints), `fxpanel` (Effect
//! Controls and the Effects library).
//!
//! Threads: the GUI thread owns the edit (`App`); the preview thread (`engine.rs`)
//! renders frames and plays back; import and export run on their own threads. The window
//! repaints only on changes; during playback only the picture and the playhead are drawn.

mod actions;
mod bins;
mod draw;
mod fxpanel;
mod gizmo;
mod graph;
mod host;
mod keys;
mod layout;
#[cfg(target_os = "macos")]
mod mac;
mod popup;
mod timeline;

#[cfg(target_os = "macos")]
pub use mac::run;

use anyhow::Result;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use tiny_skia::{IntSize, Pixmap};
#[cfg(windows)]
use windows::Win32::Foundation::*;
#[cfg(windows)]
use windows::Win32::Graphics::Gdi::*;
#[cfg(windows)]
use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_FULL, MFShutdown, MFStartup};
#[cfg(windows)]
use windows::Win32::System::Com::*;
#[cfg(windows)]
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
#[cfg(windows)]
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
#[cfg(windows)]
use windows::Win32::UI::HiDpi::*;
#[cfg(windows)]
use windows::Win32::UI::Input::KeyboardAndMouse::*;
#[cfg(windows)]
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::*;
#[cfg(windows)]
use windows::core::{HSTRING, PCWSTR, w};

use crate::engine::{Cmd, Engine, WM_ENGINE_FRAME, WM_ENGINE_STOPPED};
use crate::export::{self, WM_EXPORT_PROGRESS};
use crate::i18n::{self, t};
use crate::icons;
use crate::media;
use crate::model::*;
use crate::platform::{WinHandle, post_app_msg};
use crate::store::Settings;
use crate::ui::{self, Fonts, R, Surface, th};
use crate::update;

use actions::*;
use host::DevRect;
use layout::{Dock, Layout, Pane};
use popup::*;

pub const APP_NAME: &str = "mCut";

const TIMER_TIP: usize = 1;
const TIMER_MSG: usize = 2;
/// Checks the effects folder for changed files and shader errors.
const TIMER_FX: usize = 3;
/// Checks every 20 s whether it's time to auto-save.
const TIMER_AUTOSAVE: usize = 5;
/// Animates the status bar's loading stripe while media is read.
const TIMER_LOAD: usize = 4;
/// The import thread learned something about media `wparam`: `MEDIA_INFO` (or a picture),
/// `MEDIA_SOUND` (more of its sound), `MEDIA_DONE` (finished with it).
const WM_MEDIA_UPDATE: u32 = 0x8000 + 30;
const MEDIA_INFO: isize = 0;
const MEDIA_DONE: isize = 1;
const MEDIA_SOUND: isize = 2;
/// A proxy made progress or is ready.
const WM_PROXY_UPDATE: u32 = 0x8000 + 31;
/// The picture at the start of a timeline clip was read.
const WM_HEAD_READY: u32 = 0x8000 + 32;
/// Looking for / getting an update made progress.
const WM_UPDATE_STATE: u32 = 0x8000 + 33;
const ID_TEXT_EDIT: i32 = 101;
/// The multi-line box for a text clip's words.
const ID_TEXT_BOX: i32 = 102;
/// The Effects panel's search box.
const ID_SEARCH: i32 = 103;

/// Smallest window, in logical pixels.
const MIN_W: f32 = 980.0;
const MIN_H: f32 = 600.0;
pub(crate) const UI_SCALES: [f32; 6] = [0.8, 0.9, 1.0, 1.1, 1.25, 1.5];

const RES: [u32; 5] = [480, 720, 1080, 1440, 2160];
/// Playback resolutions of the monitor: (divisor, label). The picture is drawn at the
/// same size whatever the choice; lower ones are just rendered smaller and scaled up.
const PREVIEW_RES: [(f32, &str); 6] = [(1.0, "Full"), (4.0 / 3.0, "3/4"), (2.0, "1/2"), (3.0, "1/3"), (4.0, "1/4"), (8.0, "1/8")];
/// Sequence presets: (label key, width, height); 0 = automatic (from the first clip).
const SEQ_PRESETS: [(&str, u32, u32); 8] = [
    ("seq_auto", 0, 0),
    ("seq_1080", 1920, 1080),
    ("seq_4k", 3840, 2160),
    ("seq_1440", 2560, 1440),
    ("seq_720", 1280, 720),
    ("seq_vertical", 1080, 1920),
    ("seq_square", 1080, 1080),
    ("seq_portrait", 1080, 1350),
];

/// The sequence's frame size and rate.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Seq {
    w: u32,
    h: u32,
    fps: u32,
}
const FPS: [u32; 7] = [24, 25, 30, 48, 50, 60, 120];
/// Quick-start formats in the start window: (label key, width, height).
const TEMPLATES: [(&str, u32, u32); 4] = [("tpl_wide", 1920, 1080), ("tpl_vertical", 1080, 1920), ("tpl_square", 1080, 1080), ("tpl_4k", 3840, 2160)];
const QUALITY_MBPS: [f32; 4] = [4.0, 8.0, 14.0, 24.0];

// ------------------------------------------------------------------ widgets

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum W {
    Menu(usize),
    /// A panel's tab: (dock zone, position).
    PaneTab(u8, u8),
    Tool(Tool),
    Undo,
    Redo,
    Magnet,
    Snap,
    Linked,
    Zoom,
    Fit,
    Import,
    MediaRow(usize),
    /// The Project panel's + button (new title, adjustment layer, bin, import).
    NewItem,
    Speed,
    FadeIn,
    FadeOut,
    Fill,
    Mute,
    Reset,
    TextField,
    GoStart,
    StepBack,
    PlayT,
    StepFwd,
    GoEnd,
    MarkIn,
    MarkOut,
    PreviewRes,
    Timeline,
    HScroll,
    /// The splitter beside dock zone n.
    SplitZ(u8),
    SplitH,
    DlgClose,
    Res,
    Fps,
    Quality,
    Range,
    Export,
    Cancel,
    Theme,
    Lang,
    UiScale,
    MagnetCheck,
    AttachCheck,
    SnapCheck,
    RippleCheck,
    GpuCheck,
    ProxyMode,
    ProxyCheck,
    AutoResCheck,
    // Preferences: sections and the new settings
    PrefTab(u8),
    AutoSave,
    LinkedCheck,
    LoopCheck,
    FollowCheck,
    StillLen,
    TextLen,
    TransLen,
    TransV,
    TransA,
    FitFill,
    // Effect Controls (row index) and the Effects library
    PNum(u16),
    PWatch(u16),
    PPrev(u16),
    PKey(u16),
    PNext(u16),
    /// The same for a whole section (the row of its title).
    SecPrev(u16),
    SecKey(u16),
    SecNext(u16),
    PCheck(u16),
    /// Colour swatch of an Effect Controls row.
    PColor(u16),
    /// Bold / italic / underline (row, which).
    PToggle(u16, u8),
    PChoice(u16),
    FxOn(u16),
    FxUp(u16),
    FxDown(u16),
    FxDel(u16),
    Blend,
    Align,
    TransDel,
    LibRow(u16),
    FxFolder,
    /// The Effects panel's search box.
    FxSearch,
    /// More effects on the website.
    FxOnline,
    // updates: the button that says there's one, and what the dialog offers
    Update,
    UpdGo,
    UpdPage,
    UpdCheck,
    // start window and sequence settings
    StartNew,
    StartOpen,
    StartSkip,
    Recent(usize),
    StartTemplate(u8),
    StartShow,
    SeqPreset,
    SeqFps,
    SeqOk,
    SeqW,
    SeqH,
    DlgName,
    DlgBrowse,
    DlgMagnet,
    DlgImport,
    // Program monitor title
    MonTab(u8),
    // Keyboard Shortcuts dialog
    KeyRow(u16),
    KeysReset,
    // Project panel bins
    BinRow(usize),
    NewBin,
    /// Grid view: back out of a bin; the list / grid switch.
    GridBack,
    ViewToggle,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Button,
    Accent,
    Select,
    Check,
    Slider,
    /// Icon + label on/off toggle (Magnet, Snap).
    Toggle,
    /// Icon-only tool button.
    Tool,
    Row,
    Field,
    Area,
    Tab,
    Menu,
    Close,
    /// Small glyph button (keyframes, effect header buttons).
    Mini,
    /// A row of the Effects library.
    LibItem,
    /// A number changed by dragging left / right (scrubbable values).
    Scrub,
    /// An action in the Keyboard Shortcuts dialog.
    KeyItem,
    /// A bin in the Project panel.
    BinItem,
    /// A quick-start format in the start window.
    Tile,
    /// A file / bin / back tile in the Project panel's grid view.
    GridItem,
}

struct Item {
    w: W,
    r: R,
    kind: Kind,
    label: String,
}

fn it(w: W, r: R, kind: Kind, label: impl Into<String>) -> Item {
    Item { w, r, kind, label: label.into() }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
// The extra trim tools (track select, ripple, roll, rate stretch, slip, slide) are
// off the tools bar and have no keys; their code stays for now.
#[allow(dead_code)]
enum Tool {
    Select,
    TrackSel,
    Ripple,
    Roll,
    Rate,
    Razor,
    Slip,
    Slide,
    Hand,
    Type,
}

/// The tools-bar tools, in order, with their keys.
const TOOLS: [(Tool, char); 4] = [(Tool::Select, 'V'), (Tool::Razor, 'C'), (Tool::Hand, 'H'), (Tool::Type, 'T')];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TrimMode {
    Plain,
    Ripple,
    Roll,
    Rate,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cur {
    Arrow,
    Hand,
    SizeWE,
    SizeNS,
    Cross,
    Move,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Modal {
    Export,
    Prefs,
    Keys,
    About,
    Update,
    /// The start window (new / open / recent projects).
    Start,
    NewProject,
    SeqSettings,
}

enum Drag {
    Slider(W, R),
    /// Dragging a scrubbable number: the value (0..1 of its range) at the start, the
    /// pointer's travel so far, where the pointer is held (screen; it's hidden and put
    /// back there, so the drag never hits the screen edge) and its logical x there.
    Value { w: W, f0: f32, acc: f32, anchor: (i32, i32), x0: f32, moved: bool },
    Scrub,
    Move { id: u32, grab: i64, x0: f32, y0: f32, before: Vec<Clip>, moved: bool, moving: Vec<u32> },
    Trim { id: u32, head: bool, before: Vec<Clip>, moved: bool, mode: TrimMode, members: Vec<u32> },
    /// Slip (content moves inside the clip) or slide (clip moves between neighbours).
    Shift { id: u32, slide: bool, x0: f32, before: Vec<Clip>, moved: bool, members: Vec<u32> },
    TrackH { tr: usize, y0: f32, h0: f32 },
    VScroll { grab: f32 },
    /// Dragging a file from the bin: (time, track under the pointer) once over the timeline.
    Media { idx: usize, x0: f32, y0: f32, active: bool, over: Option<(i64, Option<usize>)>, at: (f32, f32) },
    HScroll { grab: f32 },
    /// Scrubbing the Source monitor's bar.
    /// Dragging an effect / transition from the library: the clip it would go on.
    Fx { name: String, transition: bool, audio: bool, preset: bool, x0: f32, y0: f32, active: bool, over: Option<u32> },
    /// Dragging the keyframes at timeline time `at` of clip `id` (on the timeline).
    Key { id: u32, at: i64, before: Vec<Clip>, moved: bool },
    /// Panning the timeline (middle button or Hand tool): sideways and up / down.
    Pan { x0: f32, scroll0: i64, y0: f32, v0: f32 },
    /// Dragging a panel's tab to another dock zone.
    Pane { pane: Pane, x0: f32, y0: f32, active: bool, over: Option<usize> },
    Split { which: W, grab: f32 },
    /// Moving / scaling / rotating a layer with the monitor's handles.
    Gizmo(gizmo::GDrag),
    /// Dragging a keyframe or a handle in the graph editor.
    Graph(graph::GDrag),
}

#[derive(Clone)]
struct Snapshot {
    clips: Vec<Clip>,
    markers: Vec<i64>,
    tracks: Vec<TrackInfo>,
}

struct Icons {
    play: Pixmap,
    film: Pixmap,
    sliders: Pixmap,
    folder: Pixmap,
    note: Pixmap,
    scissors: Pixmap,
    arrow: Pixmap,
    hand: Pixmap,
    type_t: Pixmap,
    magnet: Pixmap,
    snap: Pixmap,
    tr_film: Pixmap,
}

fn make_icons(scale: f32) -> Icons {
    let px = |v: f32| (v * scale).round().max(4.0) as u32;
    // The Modern themes get flat line icons; the glossy themes the glossy set.
    if ui::th().flat {
        use icons::modern as m;
        return Icons {
            play: m::play(px(16.0)),
            film: m::film(px(18.0)),
            sliders: m::sliders(px(18.0)),
            folder: m::folder(px(18.0)),
            note: m::note(px(20.0)),
            scissors: m::scissors(px(18.0)),
            arrow: m::arrow(px(18.0)),
            hand: m::hand(px(18.0)),
            type_t: m::text_t(px(16.0)),
            magnet: m::magnet(px(16.0)),
            snap: m::snap(px(16.0)),
            tr_film: m::film(px(16.0)),
        };
    }
    Icons {
        play: icons::play_ball(px(16.0), false),
        film: icons::film(px(18.0)),
        sliders: icons::sliders(px(18.0)),
        folder: icons::folder(px(18.0)),
        note: icons::note(px(20.0)),
        scissors: icons::scissors(px(18.0)),
        arrow: icons::arrow(px(18.0)),
        hand: icons::hand(px(18.0)),
        type_t: icons::text_t(px(16.0)),
        magnet: icons::magnet(px(16.0)),
        snap: icons::snap(px(16.0)),
        tr_film: icons::film(px(16.0)),
    }
}

struct App {
    hwnd: WinHandle,
    scale: f32,
    fonts: Fonts,
    surface: Option<Surface>,
    ic: Icons,
    s: Settings,
    engine: Option<Engine>,
    lay: Layout,
    /// Menu bar title positions (x, width), measured with the current font.
    menu_x: Vec<(f32, f32)>,
    // media bin
    media: Vec<Arc<MediaShared>>,
    /// A proxy progress message is waiting in the queue (the proxy thread posts at most one).
    proxy_posted: Arc<AtomicBool>,
    thumbs: HashMap<usize, Pixmap>,
    /// Pictures at the start of the timeline's clips: (media, source time) -> pixmap
    /// (None: can't be read).
    heads: HashMap<(usize, i64), Option<Pixmap>>,
    /// The picture each clip showed last (kept until its new one is there).
    head_of: HashMap<u32, (usize, i64)>,
    head_reader: crate::heads::Heads,
    media_sel: Option<usize>,
    media_scroll: usize,
    loading: usize,
    // the edit
    tracks: Vec<TrackInfo>,
    /// Where "Add to timeline" / drops go (track targeting).
    target_v: usize,
    target_a: usize,
    /// Track whose header was right-clicked.
    ctx_track: Option<usize>,
    /// Vertical scroll of the tracks (logical pixels).
    vscroll: f32,
    clips: Vec<Clip>,
    ids: Ids,
    sel: Vec<u32>,
    markers: Vec<i64>,
    mark_in: Option<i64>,
    mark_out: Option<i64>,
    range_inout: bool,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    clipboard: Vec<Clip>,
    project: Option<PathBuf>,
    // transport / view
    playhead: i64,
    playing: bool,
    rate: f32,
    zoom: f32,
    scroll: i64,
    tool: Tool,
    // interaction
    hover: Option<W>,
    pressed: Option<W>,
    drag: Option<Drag>,
    cursor: Cur,
    snap_line: Option<i64>,
    popup: Option<Popup>,
    popup_closed: Option<(PopKind, Instant)>,
    tip: Option<WinHandle>,
    tip_key: Option<W>,
    tip_pending: Option<W>,
    msg: Option<String>,
    modal: Option<Modal>,
    in_sizemove: bool,
    // effects
    /// Effect Controls scroll (logical pixels) and library scroll (rows).
    fx_scroll: f32,
    lib_scroll: usize,
    lib_sel: Option<String>,
    /// Selected transition (the id of the clip it starts).
    sel_trans: Option<u32>,
    /// Effect Controls row whose keyframe was right-clicked.
    ctx_key: Option<u16>,
    fx_err_seen: u64,
    presets: Vec<crate::store::Preset>,
    // shortcuts
    keymap: keys::KeyMap,
    /// Shortcuts dialog: the action waiting for its new key, and the list scroll.
    key_capture: Option<usize>,
    keys_scroll: usize,
    // Source monitor
    /// The monitor shows the Source (else the Program).
    // bins
    bins: Vec<bins::Bin>,
    /// Each media's bin (0 = none, k = `bins[k - 1]`).
    media_bin: Vec<usize>,
    /// The bin being renamed (in the text box).
    bin_edit: Option<usize>,
    /// Grid view: the bin being shown (None = the top level).
    grid_bin: Option<usize>,
    ctx_bin: Option<usize>,
    ctx_media: Option<usize>,
    /// Audio meters: shown level and held peak per channel (0..1), when the peak was set.
    meter: [f32; 2],
    meter_peak: [f32; 2],
    meter_peak_at: [Instant; 2],
    meter_at: Instant,
    // project format and docking
    /// None until set in New Project / Sequence Settings or taken from the first clip.
    seq: Option<Seq>,
    dock: Dock,
    /// Choices in the New Project / Sequence Settings dialog.
    dlg_preset: usize,
    dlg_fps: usize,
    /// New Project: frame size (custom or from the preset), name, folder, options.
    dlg_w: u32,
    dlg_h: u32,
    dlg_name: String,
    dlg_dir: PathBuf,
    dlg_magnet: bool,
    /// The clips after the last edit and which track was the main one, see `follow_main`.
    settled: (Vec<Clip>, Option<usize>),
    /// This edit moves everything after it, also when the main track isn't magnetic.
    rippled: bool,
    dlg_import: bool,
    /// The start window's recent projects (read when it opens).
    recent_info: Vec<crate::store::RecentInfo>,
    ctx_recent: Option<usize>,
    /// Files dropped on the timeline, waiting to be loaded before they're placed, and
    /// where the next one goes (time, track).
    pending: Vec<usize>,
    pending_at: (i64, Option<usize>),
    /// Preset row that was right-clicked.
    ctx_preset: Option<String>,
    /// The effect a library right-click menu is about (Add to / Remove from Favorites).
    ctx_fav: Option<String>,
    /// Start the new version when this one has closed.
    restart: bool,
    // export
    export: Option<Arc<export::State>>,
    // native text box for titles
    edit: WinHandle,
    /// Multi-line text box (text clips).
    edit_ml: WinHandle,
    /// Search box of the Effects panel, and what's typed in it.
    edit_search: WinHandle,
    fx_query: String,
    /// Razor tool: where a click would cut (timeline time, pointer y).
    razor_at: Option<(i64, f32)>,
    /// The keyframe panel on the selected clip: open?, the parameter whose curve is
    /// open, selected keys (parameter, key index), whether the open keyframe menu came
    /// from it, "all parameters", and closed sections.
    graph: bool,
    graph_param: Option<fxpanel::PRef>,
    graph_sel: Vec<(fxpanel::PRef, usize)>,
    graph_ctx: bool,
    graph_all: bool,
    graph_closed: Vec<String>,
    graph_scroll: f32,
    /// The clip the keyframe panel was opened on (it closes when you leave it).
    graph_clip: Option<u32>,
    /// A number being typed in (Effect Controls): the field, and whether the box was
    /// filled yet.
    num_edit: Option<(W, bool)>,
    /// Preferences section shown.
    pref_tab: usize,
    /// Edits made (counted by `changed`), and how many were in the last save.
    edits: u64,
    saved_edits: u64,
    last_save: std::time::Instant,
    #[cfg(windows)]
    edit_brush: HBRUSH,
    edit_for: Option<u32>,
    edit_ckpt: bool,
    // repaint bookkeeping
    dirty_full: bool,
    dirty_prev: bool,
    dirty_tl: bool,
    dirty_status: bool,
    /// Only the picture / playhead moved (playback, scrubbing).
    dirty_frame: bool,
    /// Only this docking zone (the one holding Effect Controls) needs redrawing: a value
    /// or the picture is being dragged. The monitor and timeline come from their caches.
    dirty_zone: Option<R>,
    prev_cache: Vec<u8>,
    tl_cache: Vec<u8>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Run `f` with the app state. Never create/destroy windows or show modal UI inside `f`.
fn with_app<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

pub fn error_box(msg: &str) {
    #[cfg(windows)]
    unsafe {
        MessageBoxW(None, &HSTRING::from(msg), &HSTRING::from(APP_NAME), MB_ICONERROR | MB_OK);
    }
    #[cfg(target_os = "macos")]
    {
        host::alert_error(APP_NAME, msg);
    }
}

fn confirm(hwnd: WinHandle, msg: &str) -> bool {
    #[cfg(windows)]
    unsafe {
        MessageBoxW(Some(HWND(hwnd as *mut _)), &HSTRING::from(msg), &HSTRING::from(APP_NAME), MB_ICONQUESTION | MB_YESNO) == IDYES
    }
    #[cfg(target_os = "macos")]
    {
        let _ = hwnd;
        host::alert_confirm(APP_NAME, msg)
    }
}

fn invalidate_win(win: WinHandle) {
    #[cfg(windows)]
    unsafe {
        let _ = InvalidateRect(Some(HWND(win as *mut _)), None, false);
    }
    #[cfg(target_os = "macos")]
    {
        host::invalidate(win);
    }
}

fn get_dpi(win: WinHandle) -> u32 {
    #[cfg(windows)]
    unsafe {
        GetDpiForWindow(HWND(win as *mut _))
    }
    #[cfg(target_os = "macos")]
    {
        host::dpi(win)
    }
}

fn set_timer(win: WinHandle, id: usize, ms: u32) {
    #[cfg(windows)]
    unsafe {
        SetTimer(Some(HWND(win as *mut _)), id, ms, None);
    }
    #[cfg(target_os = "macos")]
    {
        host::set_timer(win, id, ms);
    }
}

fn kill_timer(win: WinHandle, id: usize) {
    #[cfg(windows)]
    unsafe {
        let _ = KillTimer(Some(HWND(win as *mut _)), id);
    }
    #[cfg(target_os = "macos")]
    {
        host::kill_timer(win, id);
    }
}

fn show_cursor(show: bool) {
    #[cfg(windows)]
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::ShowCursor(show);
    }
    #[cfg(target_os = "macos")]
    {
        host::show_cursor(show);
    }
}

fn set_cursor_pos(x: i32, y: i32) {
    #[cfg(windows)]
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::SetCursorPos(x, y);
    }
    #[cfg(target_os = "macos")]
    {
        host::set_cursor_pos(x, y);
    }
}

fn focus_edit(a: &App, edit: WinHandle, select_all: bool) {
    #[cfg(windows)]
    unsafe {
        let _ = SetFocus(Some(HWND(edit as *mut _)));
        if select_all {
            SendMessageW(HWND(edit as *mut _), windows::Win32::UI::Controls::EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        }
    }
    #[cfg(target_os = "macos")]
    {
        host::edit_focus(a.hwnd, edit, select_all);
    }
}

fn any_edit_focused(a: &App) -> bool {
    #[cfg(windows)]
    unsafe {
        let f = GetFocus().0 as isize;
        f == a.edit || f == a.edit_ml || f == a.edit_search
    }
    #[cfg(target_os = "macos")]
    {
        host::edit_is_focused(a.hwnd, a.edit) || host::edit_is_focused(a.hwnd, a.edit_ml) || host::edit_is_focused(a.hwnd, a.edit_search)
    }
}

fn request_close(hwnd: WinHandle) {
    #[cfg(windows)]
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    #[cfg(target_os = "macos")]
    {
        mac::handle_close_mac(hwnd);
    }
}

fn invalidate(a: &mut App) {
    a.dirty_full = true;
    invalidate_win(a.hwnd);
}

/// Redraw only the status bar (progress while loading).
fn invalidate_status(a: &mut App) {
    if a.modal.is_some() {
        invalidate(a);
        return;
    }
    #[cfg(windows)]
    {
        let rc = a.dev_win(a.lay.status);
        unsafe {
            let _ = InvalidateRect(Some(HWND(a.hwnd as *mut _)), Some(&rc), false);
        }
    }
    #[cfg(target_os = "macos")]
    host::invalidate(a.hwnd);
    a.dirty_status = true;
}

/// Redraw only the program monitor and / or timeline panels.
fn invalidate_parts(a: &mut App, prev: bool, tl: bool) {
    if a.modal.is_some() {
        invalidate(a);
        return;
    }
    #[cfg(windows)]
    for (on, r) in [(prev, a.lay.center), (tl, a.lay.tl)] {
        if on {
            let rc = a.dev_win(r);
            unsafe {
                let _ = InvalidateRect(Some(HWND(a.hwnd as *mut _)), Some(&rc), false);
            }
        }
    }
    #[cfg(target_os = "macos")]
    if prev || tl {
        host::invalidate(a.hwnd);
    }
    a.dirty_prev |= prev;
    a.dirty_tl |= tl;
}

/// A value or the picture is being dragged: redraw the Effect Controls panel and the
/// monitor's overlay (and the graph editor, which shows values) instead of everything.
fn invalidate_live(a: &mut App) {
    let zone = a.lay.pane(Pane::Controls).and_then(|p| a.lay.zones.iter().copied().find(|z| z.w > 1.0 && z.contains(p.x + 1.0, p.y + 1.0)));
    let Some(z) = zone.filter(|_| a.modal.is_none() && !a.dirty_full) else {
        invalidate(a);
        return;
    };
    invalidate_parts(a, false, a.graph);
    #[cfg(windows)]
    {
        let rc = a.dev_win(z);
        let cr = a.dev_win(a.lay.center);
        unsafe {
            let _ = InvalidateRect(Some(HWND(a.hwnd as *mut _)), Some(&rc), false);
            let _ = InvalidateRect(Some(HWND(a.hwnd as *mut _)), Some(&cr), false);
        }
    }
    #[cfg(target_os = "macos")]
    host::invalidate(a.hwnd);
    a.dirty_zone = Some(z);
}

/// The playhead / picture moved: restore the cached panels and redraw just that.
fn invalidate_frame(a: &mut App) {
    if a.modal.is_some() {
        invalidate(a);
        return;
    }
    #[cfg(windows)]
    for r in [a.lay.center, a.lay.tl] {
        let rc = a.dev_win(r);
        unsafe {
            let _ = InvalidateRect(Some(HWND(a.hwnd as *mut _)), Some(&rc), false);
        }
    }
    #[cfg(target_os = "macos")]
    host::invalidate(a.hwnd);
    a.dirty_frame = true;
}

fn text_of(h: WinHandle) -> String {
    #[cfg(windows)]
    unsafe {
        let hw = HWND(h as *mut _);
        let n = GetWindowTextLengthW(hw).max(0) as usize;
        let mut buf = vec![0u16; n + 1];
        let got = GetWindowTextW(hw, &mut buf).max(0) as usize;
        String::from_utf16_lossy(&buf[..got])
    }
    #[cfg(target_os = "macos")]
    {
        host::edit_get_text(h)
    }
}

fn set_edit_text(h: WinHandle, s: &str) {
    #[cfg(windows)]
    unsafe {
        let _ = SetWindowTextW(HWND(h as *mut _), &HSTRING::from(s));
    }
    #[cfg(target_os = "macos")]
    {
        host::edit_set_text(h, s);
    }
}

/// Room for a timecode under the picture (its frame number has 3 digits above 100 fps).
fn tc_width(fps: u32) -> f32 {
    if fps > 100 { 114.0 } else { 104.0 }
}

fn tc(tm: i64, fps: u32) -> String {
    let fps = fps.max(1) as i64;
    let f = (tm.max(0) as i128 * fps as i128 / HNS as i128) as i64;
    let digits = if fps > 100 { 3 } else { 2 };
    format!("{:02}:{:02}:{:02}:{:0digits$}", f / (3600 * fps), f / (60 * fps) % 60, f / fps % 60, f % fps)
}

fn dur_str(tm: i64) -> String {
    let s = tm.max(0) / HNS;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

impl App {
    fn rtl(&self) -> bool {
        i18n::rtl()
    }

    fn dev(&self, r: R) -> DevRect {
        let r = if self.rtl() { r.mirror(self.lay.w) } else { r };
        let s = self.scale;
        DevRect { left: (r.x * s).floor() as i32, top: (r.y * s).floor() as i32, right: ((r.x + r.w) * s).ceil() as i32, bottom: ((r.y + r.h) * s).ceil() as i32 }
    }

    #[cfg(windows)]
    fn dev_win(&self, r: R) -> RECT {
        let d = self.dev(r);
        RECT { left: d.left, top: d.top, right: d.right, bottom: d.bottom }
    }

    /// The sequence format (1920x1080 at 30 until one is chosen or taken from a clip).
    fn seq(&self) -> Seq {
        self.seq.unwrap_or(Seq { w: 1920, h: 1080, fps: 30 })
    }

    fn fps(&self) -> u32 {
        self.seq().fps
    }

    fn aspect(&self) -> (u32, u32) {
        let s = self.seq();
        (s.w, s.h)
    }

    fn engine(&self) -> &Engine {
        self.engine.as_ref().expect("engine")
    }

    fn timeline(&self) -> Arc<Timeline> {
        Arc::new(Timeline { clips: self.clips.clone(), media: self.media.clone(), tracks: self.tracks.clone(), fps: self.fps() })
    }

    /// Give the preview what the monitor shows: the edit, or the Source file.
    fn send_tl(&self) {
        if let Some(e) = &self.engine {
            e.send(Cmd::Timeline(self.timeline()));
        }
    }

    /// Device size of the preview picture (at the chosen playback resolution).
    /// Device size of the preview picture: full quality when paused, the playback
    /// resolution when `playing`.
    fn preview_size(&self, playing: bool) -> (u32, u32) {
        let (aw, ah) = self.aspect();
        let div = if playing { PREVIEW_RES[self.s.preview_res.min(PREVIEW_RES.len() - 1)].0 } else { 1.0 };
        let v = self.lay.vid;
        media::fit(aw, ah, ((v.w * self.scale) / div).max(16.0) as u32, ((v.h * self.scale) / div).max(16.0) as u32)
    }

    fn send_size(&self) {
        let (w, h) = self.preview_size(false);
        self.engine().send(Cmd::Size(w, h));
        let (pw, ph) = self.preview_size(true);
        self.engine().send(Cmd::PlaySize(pw, ph));
    }

    fn end(&self) -> i64 {
        end_of(&self.clips)
    }

    fn sel_clip(&self) -> Option<&Clip> {
        self.sel.first().and_then(|id| find(&self.clips, *id)).map(|i| &self.clips[i])
    }

    /// The selected clip if it's a video / audio / photo clip.
    fn sel_media_clip(&self) -> Option<&Clip> {
        self.sel.iter().filter_map(|id| find(&self.clips, *id)).map(|i| &self.clips[i]).find(|c| !c.is_generated())
    }

    fn sel_text(&self) -> Option<&Clip> {
        self.sel.iter().filter_map(|id| find(&self.clips, *id)).map(|i| &self.clips[i]).find(|c| c.is_title())
    }

    /// Export size: the sequence's, or scaled so its short side is the chosen height.
    fn export_size(&self) -> (u32, u32) {
        let s = self.seq();
        if self.s.exp_res == 0 {
            return (s.w & !1, s.h & !1);
        }
        let r = RES[(self.s.exp_res - 1).min(RES.len() - 1)];
        let (w, h) = if s.w >= s.h { (r * s.w / s.h.max(1), r) } else { (r, r * s.h / s.w.max(1)) };
        (w.max(2) & !1, h.max(2) & !1)
    }

    fn export_fps(&self) -> u32 {
        if self.s.exp_fps == 0 { self.fps() } else { FPS[(self.s.exp_fps - 1).min(FPS.len() - 1)] }
    }

    fn export_bitrate(&self) -> u32 {
        let (w, h) = self.export_size();
        let px = (w * h) as f32 / (1920.0 * 1080.0);
        let mbps = QUALITY_MBPS[self.s.quality.min(3)] * px.powf(0.75) * (self.export_fps() as f32 / 30.0).sqrt();
        (mbps.clamp(1.0, 120.0) * 1_000_000.0) as u32
    }

    fn export_range(&self) -> Option<(i64, i64)> {
        match (self.mark_in, self.mark_out) {
            (Some(i), Some(o)) if o > i => Some((i, o)),
            _ => None,
        }
    }

    fn range_inout(&self) -> bool {
        self.range_inout && self.export_range().is_some()
    }

    fn thumb(&mut self, idx: usize) -> Option<&Pixmap> {
        if !self.thumbs.contains_key(&idx) {
            let f = self.media.get(idx)?.thumb.get()?;
            let pm = Pixmap::from_vec(f.data.clone(), IntSize::from_wh(f.w, f.h)?)?;
            self.thumbs.insert(idx, pm);
        }
        self.thumbs.get(&idx)
    }

    /// Take in the clip start pictures that were read.
    fn take_heads(&mut self) {
        for (w, f) in self.head_reader.take() {
            let Some(idx) = self.media.iter().position(|m| Arc::ptr_eq(m, &w.media)) else { continue };
            if self.heads.len() > 1000 {
                self.heads.clear();
            }
            let pm = f.and_then(|f| Pixmap::from_vec(f.data, IntSize::from_wh(f.w, f.h)?));
            self.heads.insert((idx, w.at), pm);
        }
    }

    /// The first frame of video clip `c`. Until it's read: what the clip showed before,
    /// or the file's thumbnail; it's then added to `missing`.
    fn head(&mut self, c: &Clip, missing: &mut Vec<crate::heads::Want>) -> Option<&Pixmap> {
        let m = self.media.get(c.media)?;
        if m.info.get()?.kind == media::MediaKind::Video {
            let key = (c.media, c.src_at(c.start).max(0));
            match self.heads.get(&key) {
                Some(Some(_)) => {
                    self.head_of.insert(c.id, key);
                }
                Some(None) => {}
                None => missing.push(crate::heads::Want { media: m.clone(), at: key.1 }),
            }
            let shown = self.head_of.get(&c.id).filter(|k| k.0 == c.media && self.heads.contains_key(k)).copied();
            if let Some(k) = shown {
                return self.heads.get(&k)?.as_ref();
            }
        }
        self.thumb(c.media)
    }

    /// Length of a new still picture on the timeline (Preferences).
    fn still_len(&self) -> i64 {
        ((self.s.still_secs.max(0.5) as f64) * HNS as f64) as i64
    }

    fn view_len(&self) -> i64 {
        (self.lay.lane_w / self.zoom * HNS as f32) as i64
    }

    fn t_to_x(&self, tm: i64) -> f32 {
        self.lay.lane_x + ((tm - self.scroll) as f64 / HNS as f64 * self.zoom as f64) as f32
    }

    fn x_to_t(&self, x: f32) -> i64 {
        self.scroll + (((x - self.lay.lane_x) / self.zoom) as f64 * HNS as f64) as i64
    }

    /// Recompute where everything goes (window size, panel sizes or scale changed).
    fn relayout(&mut self) {
        #[cfg(windows)]
        let (cw, ch) = {
            let mut rc = RECT::default();
            unsafe {
                let _ = GetClientRect(HWND(self.hwnd as *mut _), &mut rc);
            }
            (rc.right as f32, rc.bottom as f32)
        };
        #[cfg(target_os = "macos")]
        let (cw, ch) = {
            let (w, h) = host::client_size(self.hwnd);
            (w as f32, h as f32)
        };
        let (w, h) = ((cw / self.scale).max(1.0), (ch / self.scale).max(1.0));
        self.lay = Layout::compute(w, h, &mut self.s, &self.dock);
        self.menu_x = layout::measure_menus(self);
        sync_edit(self);
        self.dirty_full = true;
    }
}

// ------------------------------------------------------------------ window

#[cfg(windows)]
const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_OVERLAPPEDWINDOW.0 | WS_CLIPCHILDREN.0);

fn scale_for(dpi: u32, ui: usize) -> f32 {
    dpi.max(96) as f32 / 96.0 * UI_SCALES[ui.min(UI_SCALES.len() - 1)]
}

fn apply_scale(a: &mut App, scale: f32) {
    a.scale = scale;
    a.fonts = Fonts::new(scale);
    a.ic = make_icons(scale);
    a.thumbs.clear();
    a.surface = None;
    #[cfg(windows)]
    unsafe {
        SendMessageW(HWND(a.edit as *mut _), WM_SETFONT, Some(WPARAM(a.fonts.normal().0 as usize)), Some(LPARAM(1)));
        SendMessageW(HWND(a.edit_ml as *mut _), WM_SETFONT, Some(WPARAM(a.fonts.normal().0 as usize)), Some(LPARAM(1)));
        SendMessageW(HWND(a.edit_search as *mut _), WM_SETFONT, Some(WPARAM(a.fonts.normal().0 as usize)), Some(LPARAM(1)));
    }
    #[cfg(target_os = "macos")]
    remake_edit_brush(a);
    a.relayout();
    a.send_size();
    invalidate(a);
}

fn remake_edit_brush(a: &mut App) {
    #[cfg(windows)]
    unsafe {
        if !a.edit_brush.is_invalid() {
            let _ = DeleteObject(a.edit_brush.into());
        }
        a.edit_brush = CreateSolidBrush(ui::colorref(th().edit_bg));
        let _ = InvalidateRect(Some(HWND(a.edit as *mut _)), None, true);
        let _ = InvalidateRect(Some(HWND(a.edit_ml as *mut _)), None, true);
        let _ = InvalidateRect(Some(HWND(a.edit_search as *mut _)), None, true);
    }
    #[cfg(target_os = "macos")]
    {
        let th = th();
        host::set_window_appearance(a.hwnd, th.dark, th.bar_rgb());
        let pt = 12.5 * UI_SCALES[a.s.ui_scale.min(UI_SCALES.len() - 1)];
        for e in [a.edit, a.edit_ml, a.edit_search] {
            host::edit_set_style(e, th.edit_bg, th.edit_text, pt);
        }
    }
}

/// The grey hint in the empty search box ("Search effects").
fn set_cue(h: WinHandle) {
    #[cfg(windows)]
    {
        let txt: Vec<u16> = t("fx_search").encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            SendMessageW(HWND(h as *mut _), 0x1501, Some(WPARAM(1)), Some(LPARAM(txt.as_ptr() as isize)));
        }
    }
    #[cfg(target_os = "macos")]
    {
        host::edit_set_placeholder(h, t("fx_search"));
    }
}

fn position_edit(parent: WinHandle, edit: WinHandle, rc: DevRect) {
    #[cfg(windows)]
    unsafe {
        let _ = SetWindowPos(HWND(edit as *mut _), Some(HWND_TOP), rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
    #[cfg(target_os = "macos")]
    {
        host::edit_set_pos(parent, edit, rc, true);
    }
}

fn hide_edit(parent: WinHandle, edit: WinHandle) {
    #[cfg(windows)]
    unsafe {
        let _ = parent;
        let _ = ShowWindow(HWND(edit as *mut _), SW_HIDE);
    }
    #[cfg(target_os = "macos")]
    {
        host::edit_hide(parent, edit);
    }
}

/// Keep the search box over its field in the Effects panel (hidden when the panel is).
fn sync_search(a: &mut App) {
    let field = if a.modal.is_none() { layout::items(a).into_iter().find(|i| i.w == W::FxSearch).map(|i| i.r) } else { None };
    match field {
        Some(r) => {
            let inner = R::new(r.x + 7.0, r.y + 5.0, r.w - 14.0, r.h - 9.0);
            let rc = a.dev(inner);
            position_edit(a.hwnd, a.edit_search, rc);
        }
        None => {
            hide_edit(a.hwnd, a.edit_search);
        }
    }
}

/// Show the native text box over the Text field when a title is selected.
fn sync_edit(a: &mut App) {
    sync_search(a);
    // Typing a value: the one-line box over the number.
    if let Some((w, filled)) = a.num_edit {
        let field = layout::items(a).into_iter().find(|i| i.w == w).map(|i| i.r);
        match field {
            Some(r) if a.modal.is_none() => {
                hide_edit(a.hwnd, a.edit_ml);
                let inner = R::new(r.x + 2.0, r.y + 4.0, r.w - 4.0, r.h - 8.0);
                let rc = a.dev(inner);
                position_edit(a.hwnd, a.edit, rc);
                if !filled {
                    a.num_edit = Some((w, true));
                    a.edit_for = None;
                    let (_, txt) = slider_value(a, w);
                    set_edit_text(a.edit, &txt);
                    focus_edit(a, a.edit, true);
                }
            }
            _ => {
                a.num_edit = None;
                hide_edit(a.hwnd, a.edit);
            }
        }
        return;
    }
    let title_box = a.modal.is_none() && a.bin_edit.is_none() && a.sel_text().is_some();
    if !title_box {
        hide_edit(a.hwnd, a.edit_ml);
    }
    if a.modal == Some(Modal::NewProject) {
        let field = layout::items(a).into_iter().find(|i| i.w == W::DlgName).map(|i| i.r);
        if let Some(r) = field {
            let inner = R::new(r.x + 7.0, r.y + 5.0, r.w - 14.0, r.h - 9.0);
            let rc = a.dev(inner);
            position_edit(a.hwnd, a.edit, rc);
            a.edit_for = None;
            a.bin_edit = None;
            if text_of(a.edit) != a.dlg_name {
                set_edit_text(a.edit, &a.dlg_name);
            }
        }
        return;
    }
    if let (Some(k), None) = (a.bin_edit, a.modal) {
        let field = layout::items(a).into_iter().find(|i| i.w == W::BinRow(k)).map(|i| i.r);
        match field {
            Some(r) => {
                let inner = R::new(r.x + 44.0, r.y + 8.0, r.w - 92.0, r.h - 16.0);
                let rc = a.dev(inner);
                position_edit(a.hwnd, a.edit, rc);
                if a.edit_for.is_some() || text_of(a.edit) != a.bins[k].name {
                    a.edit_for = None;
                    set_edit_text(a.edit, &a.bins[k].name);
                }
            }
            None => {
                hide_edit(a.hwnd, a.edit);
            }
        }
        return;
    }
    let target = if a.modal.is_none() { a.sel_text().map(|c| (c.id, c.text.clone())) } else { None };
    let field = layout::items(a).into_iter().find(|i| i.w == W::TextField).map(|i| i.r);
    hide_edit(a.hwnd, a.edit);
    match (target, field) {
        (Some((id, text)), Some(r)) => {
            let inner = R::new(r.x + 6.0, r.y + 4.0, r.w - 10.0, r.h - 8.0);
            let rc = a.dev(inner);
            position_edit(a.hwnd, a.edit_ml, rc);
            if a.edit_for != Some(id) {
                a.edit_for = Some(id);
                #[cfg(windows)]
                set_edit_text(a.edit_ml, &text.replace('\n', "\r\n"));
                #[cfg(target_os = "macos")]
                set_edit_text(a.edit_ml, &text);
            }
        }
        _ => {
            a.edit_for = None;
            hide_edit(a.hwnd, a.edit_ml);
        }
    }
}

/// Finish typing a value: use it (`apply`) or not, and put the number back.
fn end_num_edit(a: &mut App, apply: bool) {
    let Some((w, _)) = a.num_edit.take() else { return };
    if apply {
        let text = text_of(a.edit);
        if !fxpanel::set_from_text(a, w, &text) {
            say(a, "msg_bad_number");
        }
    }
    hide_edit(a.hwnd, a.edit);
    #[cfg(windows)]
    unsafe {
        let _ = SetFocus(Some(HWND(a.hwnd as *mut _)));
    }
    #[cfg(target_os = "macos")]
    host::focus_main(a.hwnd);
    sync_edit(a);
    invalidate(a);
}

/// A click on a number without dragging: type the value instead.
fn begin_num_edit(a: &mut App, w: W) {
    a.num_edit = Some((w, false));
    sync_edit(a);
    invalidate(a);
}

fn on_edit_change(a: &mut App) {
    if a.num_edit.is_some() {
        return;
    }
    if a.modal == Some(Modal::NewProject) {
        a.dlg_name = text_of(a.edit);
        invalidate(a);
        return;
    }
    if let Some(k) = a.bin_edit {
        let text = text_of(a.edit);
        if let Some(b) = a.bins.get_mut(k) {
            if !text.trim().is_empty() {
                b.name = text;
            }
        }
        invalidate(a);
        return;
    }
    let Some(id) = a.edit_for else { return };
    let text = text_of(a.edit_ml).replace("\r\n", "\n");
    let Some(i) = find(&a.clips, id) else { return };
    if a.clips[i].text == text {
        return;
    }
    if !a.edit_ckpt {
        checkpoint(a);
        a.edit_ckpt = true;
    }
    a.clips[i].text = text;
    a.send_tl();
    invalidate_parts(a, false, true);
}

#[cfg(windows)]
pub fn run() -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
    }
    let s = Settings::load();
    i18n::set_lang(s.language);
    ui::set_theme(s.theme);
    media::set_gpu(s.gpu);
    crate::proxy::set_mode(s.proxy_mode as u8);
    crate::proxy::set_use(s.use_proxies);
    let hinst: HINSTANCE = unsafe { GetModuleHandleW(PCWSTR::null())?.into() };

    unsafe {
        let big = GetSystemMetrics(SM_CXICON) as u32;
        let small = GetSystemMetrics(SM_CXSMICON) as u32;
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: icons::to_hicon(&icons::play_ball(big, false)),
            hIconSm: icons::to_hicon(&icons::play_ball(small, false)),
            lpszClassName: w!("mcut_main"),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        register_popup_classes(hinst)?;

        let hwnd_raw = CreateWindowExW(WINDOW_EX_STYLE(0), w!("mcut_main"), &HSTRING::from(APP_NAME), STYLE, CW_USEDEFAULT, CW_USEDEFAULT, 800, 600, None, None, Some(hinst), None)?;
        let dpi = GetDpiForWindow(hwnd_raw);
        let scale = scale_for(dpi, s.ui_scale);
        // First run: 85% of the screen; later: the size it had.
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(hwnd_raw, MONITOR_DEFAULTTONEAREST), &mut mi);
        let wk = mi.rcWork;
        let (ww, wh) = (wk.right - wk.left, wk.bottom - wk.top);
        let (ow, oh) = if s.win_w > 200 && s.win_h > 200 { (s.win_w.min(ww), s.win_h.min(wh)) } else { (ww * 85 / 100, wh * 85 / 100) };
        let _ = SetWindowPos(hwnd_raw, None, wk.left + (ww - ow) / 2, wk.top + (wh - oh) / 2, ow, oh, SWP_NOZORDER | SWP_NOACTIVATE);

        let hwnd = hwnd_raw.0 as isize;
        let fonts = Fonts::new(scale);
        let edit = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            w!(""),
            WS_CHILD | WINDOW_STYLE(ES_AUTOHSCROLL as u32) | WS_TABSTOP,
            0,
            0,
            10,
            10,
            Some(hwnd_raw),
            Some(HMENU(ID_TEXT_EDIT as isize as _)),
            Some(hinst),
            None,
        )
        .unwrap_or_default();
        SendMessageW(edit, WM_SETFONT, Some(WPARAM(fonts.normal().0 as usize)), Some(LPARAM(1)));
        let edit_ml = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            w!(""),
            WS_CHILD | WS_VSCROLL | WINDOW_STYLE((ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL) as u32) | WS_TABSTOP,
            0,
            0,
            10,
            10,
            Some(hwnd_raw),
            Some(HMENU(ID_TEXT_BOX as isize as _)),
            Some(hinst),
            None,
        )
        .unwrap_or_default();
        SendMessageW(edit_ml, WM_SETFONT, Some(WPARAM(fonts.normal().0 as usize)), Some(LPARAM(1)));
        let edit_search = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            w!(""),
            WS_CHILD | WINDOW_STYLE(ES_AUTOHSCROLL as u32) | WS_TABSTOP,
            0,
            0,
            10,
            10,
            Some(hwnd_raw),
            Some(HMENU(ID_SEARCH as isize as _)),
            Some(hinst),
            None,
        )
        .unwrap_or_default();
        SendMessageW(edit_search, WM_SETFONT, Some(WPARAM(fonts.normal().0 as usize)), Some(LPARAM(1)));
        set_cue(edit_search.0 as isize);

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
            edit: edit.0 as isize,
            edit_brush: HBRUSH::default(),
            edit_for: None,
            edit_ml: edit_ml.0 as isize,
            edit_search: edit_search.0 as isize,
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
            let hw = hwnd;
            crate::proxy::set_notify(Box::new(move || {
                if !posted.swap(true, Ordering::AcqRel) {
                    post_app_msg(hw, WM_PROXY_UPDATE, 0, 0);
                }
            }));
        }
        {
            let hw = hwnd;
            crate::update::set_notify(Box::new(move || {
                post_app_msg(hw, WM_UPDATE_STATE, 0, 0);
            }));
            crate::update::clean_up();
            if app.s.check_updates {
                crate::update::check(true);
            }
        }
        APP.with(|a| *a.borrow_mut() = Some(app));

        DragAcceptFiles(hwnd_raw, true);
        SetTimer(Some(hwnd_raw), TIMER_FX, 1000, None);
        SetTimer(Some(hwnd_raw), TIMER_AUTOSAVE, 20_000, None);
        let _ = ShowWindow(hwnd_raw, if maximized { SW_SHOWMAXIMIZED } else { SW_SHOW });

        // Files given on the command line ("Open with", drag onto the exe).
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

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            // Esc in the effects search: clear it (and leave the box).
            if msg.message == WM_KEYDOWN && msg.wParam.0 == VK_ESCAPE.0 as usize {
                let done = with_app(|a| {
                    if msg.hwnd.0 as isize == a.edit_search {
                        let _ = SetWindowTextW(HWND(a.edit_search as *mut _), w!(""));
                        let _ = SetFocus(Some(HWND(a.hwnd as *mut _)));
                        true
                    } else {
                        false
                    }
                })
                .unwrap_or(false);
                if done {
                    continue;
                }
            }
            // Enter / Esc in a value being typed: use it / leave it.
            if msg.message == WM_KEYDOWN && (msg.wParam.0 == VK_RETURN.0 as usize || msg.wParam.0 == VK_ESCAPE.0 as usize) {
                let done = with_app(|a| {
                    if a.num_edit.is_some() && msg.hwnd.0 as isize == a.edit {
                        end_num_edit(a, msg.wParam.0 == VK_RETURN.0 as usize);
                        true
                    } else {
                        false
                    }
                })
                .unwrap_or(false);
                if done {
                    continue;
                }
            }
            // Ctrl+A in our text boxes selects everything (EDIT controls don't).
            if msg.message == WM_KEYDOWN && msg.wParam.0 == 'A' as usize && GetKeyState(VK_CONTROL.0 as i32) < 0 {
                let ours = with_app(|a| {
                    let mh = msg.hwnd.0 as isize;
                    mh == a.edit || mh == a.edit_ml || mh == a.edit_search
                })
                .unwrap_or(false);
                if ours {
                    SendMessageW(msg.hwnd, windows::Win32::UI::Controls::EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                    continue;
                }
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        // Stop the worker threads before Media Foundation shuts down.
        let app = APP.with(|a| a.borrow_mut().take());
        let again = app.as_ref().filter(|a| a.restart).map(|a| a.project.clone());
        drop(app);
        let _ = MFShutdown();
        if let Some(project) = again {
            crate::update::start_again(project);
        }
    }
    Ok(())
}

fn mouse_pos_xy(lp: isize, a: &App) -> (f32, f32) {
    let x = (lp & 0xFFFF) as i16 as f32 / a.scale;
    let y = ((lp >> 16) & 0xFFFF) as i16 as f32 / a.scale;
    (if a.rtl() { a.lay.w - x } else { x }, y)
}

fn keys() -> (bool, bool, bool) {
    #[cfg(windows)]
    unsafe {
        (GetKeyState(VK_CONTROL.0 as i32) < 0, GetKeyState(VK_SHIFT.0 as i32) < 0, GetKeyState(VK_MENU.0 as i32) < 0)
    }
    #[cfg(target_os = "macos")]
    {
        host::modifier_keys()
    }
}

fn hit(a: &App, x: f32, y: f32) -> Option<(W, Kind, R)> {
    let _t = crate::prof::time("ui.hit_test");
    let mut found = None;
    for i in layout::items(a) {
        let hr = if i.kind == Kind::Slider { R::new(i.r.x, i.r.y - 4.0, i.r.w, i.r.h + 8.0) } else { i.r };
        if hr.contains(x, y) && enabled(a, i.w) {
            found = Some((i.w, i.kind, i.r));
        }
    }
    found
}

fn on_mouse_down(hwnd: WinHandle, lp: isize, dbl: bool) {
    let (ctrl, _, _) = keys();
    let (capture, d) = with_app(|a| {
        schedule_tip(a, None);
        let (x, y) = mouse_pos_xy(lp, a);
        let h = hit(a, x, y);
        a.pressed = h.map(|(w, _, _)| w);
        let mut capture = false;
        let mut d = None;
        if h.is_none() && gizmo::down(a, x, y, dbl) {
            a.pressed = None;
            return (true, None);
        }
        match h {
            Some((w, Kind::Slider, r)) => {
                if w != W::Zoom {
                    checkpoint(a);
                }
                a.drag = Some(Drag::Slider(w, r));
                set_slider(a, w, (x - r.x - 8.0) / (r.w - 16.0));
                capture = true;
            }
            Some((w, Kind::Scrub, _)) => {
                checkpoint(a);
                #[cfg(windows)]
                let anchor = {
                    let mut pt = POINT::default();
                    unsafe {
                        let _ = GetCursorPos(&mut pt);
                    }
                    (pt.x, pt.y)
                };
                #[cfg(target_os = "macos")]
                let anchor = host::cursor_pos();
                a.drag = Some(Drag::Value { w, f0: slider_value(a, w).0, acc: 0.0, anchor, x0: x, moved: false });
                capture = true;
            }
            Some((W::Timeline, _, _)) => {
                a.pressed = None;
                if graph::down(a, x, y, dbl, ctrl) {
                    return (true, None);
                }
                if dbl {
                    if let Some((i, _)) = timeline::clip_hit(a, x, y) {
                        a.sel = vec![a.clips[i].id];
                        sync_edit(a);
                        invalidate(a);
                        return (false, None);
                    }
                }
                timeline::down(a, x, y, ctrl);
                capture = true;
            }
            Some((W::HScroll, _, r)) => {
                a.pressed = None;
                let (tx, tw) = timeline::scroll_thumb(a);
                let grab = if x >= tx && x <= tx + tw { x - tx } else { tw / 2.0 };
                let _ = r;
                a.drag = Some(Drag::HScroll { grab });
                timeline::drag_move(a, x, y);
                capture = true;
            }
            Some((W::PaneTab(z, i), _, _)) => {
                a.pressed = None;
                a.dock.active[z as usize] = i as usize;
                a.relayout();
                if let Some(p) = a.dock.zones[z as usize].get(i as usize).copied() {
                    a.drag = Some(Drag::Pane { pane: p, x0: x, y0: y, active: false, over: None });
                    capture = true;
                }
            }
            Some((w @ (W::SplitZ(_) | W::SplitH), _, r)) => {
                a.pressed = None;
                let grab = if w == W::SplitH { y - r.y } else { x - r.x };
                let _ = r;
                a.drag = Some(Drag::Split { which: w, grab });
                capture = true;
            }
            Some((W::LibRow(i), _, _)) if matches!(fxpanel::lib_row(a, i), Some(fxpanel::LibRow::Head { .. })) => {
                a.pressed = None;
                if let Some(fxpanel::LibRow::Head { key, .. }) = fxpanel::lib_row(a, i) {
                    fxpanel::toggle_folder(a, &key);
                }
            }
            Some((W::LibRow(i), _, _)) => {
                let row = fxpanel::lib_row(a, i);
                let entry = match row {
                    Some(fxpanel::LibRow::Item(d)) => Some((d.name.clone(), d.kind.is_transition(), d.kind.is_audio(), false)),
                    Some(fxpanel::LibRow::Preset(n)) => Some((n, false, false, true)),
                    _ => None,
                };
                if let Some((name, transition, audio, preset)) = entry {
                    a.lib_sel = Some(if preset { format!("preset:{name}") } else { name.clone() });
                    if dbl {
                        a.pressed = None;
                        if preset {
                            let ids = a.sel.clone();
                            fxpanel::apply_preset(a, &name, &ids);
                        } else if transition {
                            match fxpanel::sel_of_kind(a, audio) {
                                Some(id) => fxpanel::apply_transition(a, &name, id),
                                None => say(a, "msg_no_cut"),
                            }
                        } else {
                            let ids = a.sel.clone();
                            fxpanel::apply_effect(a, &name, &ids);
                        }
                    } else {
                        a.drag = Some(Drag::Fx { name, transition, audio, preset, x0: x, y0: y, active: false, over: None });
                        capture = true;
                    }
                }
            }
            Some((W::BinRow(k), _, _)) => {
                a.pressed = None;
                if dbl {
                    bins::start_rename(a, k);
                    return (false, None);
                }
                if a.s.grid {
                    // Grid view: a click opens the bin.
                    a.grid_bin = Some(k);
                    a.media_scroll = 0;
                } else if let Some(b) = a.bins.get_mut(k) {
                    b.open = !b.open;
                }
                a.bin_edit = None;
                sync_edit(a);
            }
            Some((W::MediaRow(i), _, _)) => {
                a.media_sel = Some(i);
                if !dbl {
                    a.drag = Some(Drag::Media { idx: i, x0: x, y0: y, active: false, over: None, at: (x, y) });
                    capture = true;
                }
            }
            Some((W::Menu(m), _, _)) => {
                a.pressed = None;
                d = Some(Deferred::OpenMenu(m));
            }
            _ => {}
        }
        invalidate(a);
        (capture, d)
    })
    .unwrap_or((false, None));
    #[cfg(windows)]
    unsafe {
        let _ = SetFocus(Some(HWND(hwnd as *mut _)));
        if capture {
            SetCapture(HWND(hwnd as *mut _));
        }
    }
    #[cfg(target_os = "macos")]
    let _ = capture;
    run_deferred(hwnd, d);
}

fn cursor_for(a: &App, h: Option<(W, Kind, R)>, x: f32, y: f32) -> Cur {
    match h {
        Some((W::Timeline, _, _)) => timeline::cursor(a, x, y),
        Some((W::SplitZ(_), _, _)) | Some((_, Kind::Scrub, _)) => Cur::SizeWE,
        Some((W::SplitH, _, _)) => Cur::SizeNS,
        None => gizmo::cursor(a, x, y).unwrap_or(Cur::Arrow),
        Some((_, Kind::Area, _)) => Cur::Arrow,
        Some(_) => Cur::Hand,
    }
}

fn handle_app_msg(msg: u32, wp: usize, lp: isize) {
    match msg {
        WM_ENGINE_FRAME => {
            with_app(|a| {
                let e = a.engine();
                e.shared.posted.store(false, Ordering::Release);
                if a.playing {
                    a.playhead = e.shared.pos.load(Ordering::Relaxed);
                    if a.s.follow {
                        timeline::keep_visible(a, a.playhead);
                    }
                }
                invalidate_frame(a);
            });
        }
        WM_ENGINE_STOPPED => {
            with_app(|a| {
                let ran_out = a.playing;
                a.playing = false;
                a.playhead = a.engine().shared.pos.load(Ordering::Relaxed);
                if ran_out && a.s.loop_play && !a.clips.is_empty() && a.playhead >= a.end() - HNS / 10 {
                    a.playhead = 0;
                    play(a, 1.0);
                }
                invalidate(a);
            });
        }
        WM_HEAD_READY => {
            with_app(|a| invalidate_parts(a, false, true));
        }
        WM_UPDATE_STATE => {
            with_app(invalidate);
        }
        WM_PROXY_UPDATE => {
            with_app(|a| {
                a.proxy_posted.store(false, Ordering::Release);
                invalidate_status(a);
            });
        }
        WM_MEDIA_UPDATE => {
            with_app(|a| {
                if lp == MEDIA_SOUND {
                    invalidate_parts(a, false, true);
                    return;
                }
                a.thumbs.remove(&wp);
                if lp == MEDIA_DONE {
                    a.loading = a.loading.saturating_sub(1);
                }
                if !a.pending.is_empty() {
                    place_pending(a);
                }
                a.send_tl();
                invalidate(a);
            });
        }
        WM_EXPORT_PROGRESS => {
            with_app(|a| {
                let done = a.export.as_ref().and_then(|st| st.done.lock().unwrap().take());
                if let Some(r) = done {
                    a.export = None;
                    #[cfg(target_os = "macos")]
                    {
                        host::prevent_sleep(false);
                        host::dock_set_progress(-1.0);
                        if r.is_ok() {
                            host::dock_bounce(false);
                        }
                    }
                    a.msg = Some(match r {
                        Ok(p) => t("st_exported").replace("{name}", &p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
                        Err(e) if e == "cancelled" => t("b_cancel").to_string(),
                        Err(e) => t("st_export_failed").replace("{err}", &e),
                    });
                    set_timer(a.hwnd, TIMER_MSG, 8000);
                } else {
                    #[cfg(target_os = "macos")]
                    if let Some(st) = &a.export {
                        host::prevent_sleep(true);
                        let pct = st.pct.load(Ordering::Relaxed);
                        host::dock_set_progress(pct as f32 / 100.0);
                    }
                }
                invalidate(a);
            });
        }
        _ => {}
    }
}

fn handle_timer(id: usize) {
    match id {
        TIMER_TIP => {
            with_app(fire_tip);
        }
        TIMER_AUTOSAVE => {
            with_app(autosave);
        }
        TIMER_FX => {
            with_app(|a| {
                let reloaded = crate::effects::rescan();
                let presets = crate::store::load_presets();
                if presets.iter().map(|p| &p.name).ne(a.presets.iter().map(|p| &p.name)) {
                    a.presets = presets;
                    invalidate(a);
                }
                let (n, err) = crate::effects::error_state();
                if reloaded {
                    a.msg = Some(t("msg_fx_reloaded").into());
                    show_msg_timer(a);
                    a.send_tl();
                    invalidate(a);
                }
                if n != a.fx_err_seen {
                    a.fx_err_seen = n;
                    if let Some(e) = err {
                        a.msg = Some(t("msg_fx_error").replace("{err}", e.lines().next().unwrap_or("")));
                        show_msg_timer(a);
                    }
                    invalidate(a);
                }
            });
        }
        TIMER_LOAD => {
            with_app(|a| {
                if a.loading == 0 {
                    kill_timer(a.hwnd, TIMER_LOAD);
                    invalidate(a);
                } else {
                    invalidate_status(a);
                }
            });
        }
        TIMER_MSG => {
            with_app(|a| {
                kill_timer(a.hwnd, TIMER_MSG);
                a.msg = None;
                invalidate(a);
            });
        }
        _ => {}
    }
}

fn handle_wheel_client(lp_client: isize, delta: f32) {
    let (ctrl, shift, alt) = keys();
    with_app(|a| {
        let (x, y) = mouse_pos_xy(lp_client, a);
        if a.modal == Some(Modal::Keys) {
            let d = layout::modal_rect(a, Modal::Keys);
            let max = keys::max_scroll(d);
            a.keys_scroll = if delta > 0.0 { a.keys_scroll.saturating_sub(2) } else { (a.keys_scroll + 2).min(max) };
            invalidate(a);
            return;
        }
        if a.modal.is_some() {
            return;
        }
        if a.lay.tl.contains(x, y) && !(ctrl || alt || shift) && graph::wheel(a, x, y, delta) {
            // scrolled the keyframe panel
        } else if a.lay.tl.contains(x, y) {
            if ctrl || alt {
                zoom_by(a, 1.25f32.powf(delta), Some(x.max(a.lay.lane_x)));
            } else if shift {
                let step = (90.0 / a.zoom * HNS as f32) as i64;
                a.scroll = (a.scroll - (delta * step as f32) as i64).max(0);
                invalidate_parts(a, false, true);
            } else {
                a.vscroll -= delta * 48.0;
                timeline::clamp_vscroll(a);
                invalidate_parts(a, false, true);
            }
        } else if a.lay.pane_at(x, y) == Some(Pane::Controls) {
            a.fx_scroll -= delta * 60.0;
            fxpanel::clamp_scroll(a);
            sync_edit(a);
            invalidate(a);
        } else if a.lay.pane_at(x, y) == Some(Pane::Effects) {
            let max = fxpanel::lib_rows(a).len().saturating_sub(fxpanel::lib_visible(a));
            a.lib_scroll = if delta > 0.0 { a.lib_scroll.saturating_sub(3) } else { (a.lib_scroll + 3).min(max) };
            invalidate(a);
        } else if a.lay.pane_at(x, y) == Some(Pane::Project) {
            let rows = bins::visible_lines(a);
            let n = bins::lines(a);
            if n > rows {
                let max = n - rows;
                a.media_scroll = if delta > 0.0 { a.media_scroll.saturating_sub(1) } else { (a.media_scroll + 1).min(max) };
                invalidate(a);
            }
        }
    });
}

fn handle_rbutton_up(lp: isize) {
    let menu = with_app(|a| {
        schedule_tip(a, None);
        let (x, y) = mouse_pos_xy(lp, a);
        if a.drag.is_some() || (a.modal.is_some() && a.modal != Some(Modal::Start)) {
            return None;
        }
        if let Some((w, _, _)) = hit(a, x, y) {
            if let Some(m) = fxpanel::key_context(a, w) {
                return Some((m, x, y));
            }
            match w {
                W::Recent(k) => {
                    a.ctx_recent = Some(k);
                    return Some((vec![("mi_recent_remove", "", Command::RemoveRecent)], x, y));
                }
                W::BinRow(k) => {
                    a.ctx_bin = Some(k);
                    return Some((vec![("mi_rename_bin", "", Command::RenameBin), ("mi_delete_bin", "", Command::DeleteBin)], x, y));
                }
                W::MediaRow(i) => {
                    a.ctx_media = Some(i);
                    a.media_sel = Some(i);
                    let mut m = vec![("mi_new_bin", "", Command::NewBin)];
                    if bins::bin_of(a, i) > 0 {
                        m.push(("mi_move_root", "", Command::MoveToRoot));
                    }
                    return Some((m, x, y));
                }
                _ if a.lay.pane_at(x, y) == Some(Pane::Project) => {
                    return Some((vec![("mi_new_bin", "", Command::NewBin)], x, y));
                }
                _ => {}
            }
            if let W::LibRow(i) = w {
                match fxpanel::lib_row(a, i) {
                    Some(fxpanel::LibRow::Preset(n)) => {
                        a.ctx_preset = Some(n);
                        return Some((vec![("mi_delete_preset", "", Command::DeletePreset)], x, y));
                    }
                    Some(fxpanel::LibRow::Item(d)) => {
                        let key = if fxpanel::is_fav(a, &d.name) { "mi_fav_remove" } else { "mi_fav_add" };
                        a.ctx_fav = Some(d.name.clone());
                        return Some((vec![(key, "", Command::ToggleFav)], x, y));
                    }
                    _ => {}
                }
            }
        }
        timeline::context(a, x, y).map(|m| (m, x, y))
    })
    .flatten();
    if let Some((entries, x, y)) = menu {
        close_popup();
        open_context(entries, x, y);
    }
}

fn handle_lbutton_up(hwnd: WinHandle, lp: isize) {
    let action = with_app(|a| {
        let (x, y) = mouse_pos_xy(lp, a);
        if a.drag.is_some() {
            timeline::drag_end(a);
            a.pressed = None;
            return None;
        }
        let h = hit(a, x, y);
        let pressed = a.pressed.take();
        invalidate(a);
        h.filter(|(w, _, _)| Some(*w) == pressed)
    })
    .flatten();
    #[cfg(windows)]
    unsafe {
        let _ = ReleaseCapture();
    }
    if let Some((w, kind, _)) = action {
        if !matches!(kind, Kind::Area | Kind::Row | Kind::LibItem | Kind::Slider | Kind::Field | Kind::Menu | Kind::Scrub) || matches!(w, W::Recent(_)) {
            click(hwnd, w, kind);
        }
        if kind == Kind::Field {
            with_app(|a| {
                let box_ = match w {
                    W::TextField => a.edit_ml,
                    W::FxSearch => a.edit_search,
                    _ => a.edit,
                };
                focus_edit(a, box_, false);
            });
        }
    }
}

#[cfg(target_os = "macos")]
fn sync_mac_menu(a: &App) {
    mac::sync_mac_menu(a);
}

#[cfg(not(target_os = "macos"))]
fn sync_mac_menu(_a: &App) {}

#[cfg(target_os = "macos")]
fn sync_mac_title(a: &App) {
    mac::sync_mac_title(a);
}

#[cfg(not(target_os = "macos"))]
fn sync_mac_title(_a: &App) {}

#[cfg(windows)]
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let hw = hwnd.0 as isize;
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            let rc = ps.rcPaint;
            with_app(|a| draw::paint_main(a, hdc, rc));
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEMOVE => {
            let d = with_app(|a| {
                let (x, y) = mouse_pos_xy(lp.0, a);
                if a.drag.is_some() {
                    timeline::drag_move(a, x, y);
                    return None;
                }
                let h = hit(a, x, y);
                let hw = h.map(|(w, _, _)| w);
                a.cursor = cursor_for(a, h, x, y);
                // Razor: show where it would cut.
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
                // Sliding across the menu bar while a menu is open switches menus.
                let mut d = None;
                if let (Some(W::Menu(m)), Some(p)) = (hw, a.popup.as_ref()) {
                    if matches!(p.kind, PopKind::Menu(cur) if cur != m) {
                        d = Some(Deferred::OpenMenu(m));
                    }
                }
                if a.popup.is_none() {
                    schedule_tip(a, hw.filter(|w| !matches!(w, W::Timeline | W::HScroll | W::Menu(_) | W::SplitZ(_) | W::SplitH)));
                }
                let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                unsafe {
                    let _ = TrackMouseEvent(&mut tme);
                }
                d
            })
            .flatten();
            if let Some(Deferred::OpenMenu(m)) = d {
                close_popup();
                open_menu(m);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with_app(|a| {
                if a.popup.is_none() {
                    schedule_tip(a, None);
                }
                if a.hover.is_some() {
                    a.hover = None;
                    invalidate(a);
                }
            });
            LRESULT(0)
        }
        WM_SETCURSOR if (lp.0 & 0xFFFF) as u32 == HTCLIENT => {
            let cur = with_app(|a| a.cursor).unwrap_or(Cur::Arrow);
            let id = match cur {
                Cur::Arrow => IDC_ARROW,
                Cur::Hand => IDC_HAND,
                Cur::SizeWE => IDC_SIZEWE,
                Cur::SizeNS => IDC_SIZENS,
                Cur::Cross => IDC_CROSS,
                Cur::Move => IDC_SIZEALL,
            };
            unsafe {
                SetCursor(LoadCursorW(None, id).ok());
            }
            LRESULT(1)
        }
        WM_LBUTTONDOWN => {
            on_mouse_down(hwnd, lp, false);
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let menu = with_app(|a| {
                schedule_tip(a, None);
                let (x, y) = mouse_pos(lp, a);
                if a.drag.is_some() || (a.modal.is_some() && a.modal != Some(Modal::Start)) {
                    return None;
                }
                if let Some((w, _, _)) = hit(a, x, y) {
                    if let Some(m) = fxpanel::key_context(a, w) {
                        return Some((m, x, y));
                    }
                    match w {
                        W::Recent(k) => {
                            a.ctx_recent = Some(k);
                            return Some((vec![("mi_recent_remove", "", Command::RemoveRecent)], x, y));
                        }
                        W::BinRow(k) => {
                            a.ctx_bin = Some(k);
                            return Some((vec![("mi_rename_bin", "", Command::RenameBin), ("mi_delete_bin", "", Command::DeleteBin)], x, y));
                        }
                        W::MediaRow(i) => {
                            a.ctx_media = Some(i);
                            a.media_sel = Some(i);
                            let mut m = vec![("mi_new_bin", "", Command::NewBin)];
                            if bins::bin_of(a, i) > 0 {
                                m.push(("mi_move_root", "", Command::MoveToRoot));
                            }
                            return Some((m, x, y));
                        }
                        _ if a.lay.pane_at(x, y) == Some(Pane::Project) => {
                            return Some((vec![("mi_new_bin", "", Command::NewBin)], x, y));
                        }
                        _ => {}
                    }
                    if let W::LibRow(i) = w {
                        match fxpanel::lib_row(a, i) {
                            Some(fxpanel::LibRow::Preset(n)) => {
                                a.ctx_preset = Some(n);
                                return Some((vec![("mi_delete_preset", "", Command::DeletePreset)], x, y));
                            }
                            Some(fxpanel::LibRow::Item(d)) => {
                                let key = if fxpanel::is_fav(a, &d.name) { "mi_fav_remove" } else { "mi_fav_add" };
                                a.ctx_fav = Some(d.name.clone());
                                return Some((vec![(key, "", Command::ToggleFav)], x, y));
                            }
                            _ => {}
                        }
                    }
                }
                timeline::context(a, x, y).map(|m| (m, x, y))
            })
            .flatten();
            if let Some((entries, x, y)) = menu {
                close_popup();
                open_context(entries, x, y);
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            on_mouse_down(hwnd, lp, true);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let action = with_app(|a| {
                let (x, y) = mouse_pos(lp, a);
                if a.drag.is_some() {
                    timeline::drag_end(a);
                    a.pressed = None;
                    return None;
                }
                let h = hit(a, x, y);
                let pressed = a.pressed.take();
                invalidate(a);
                h.filter(|(w, _, _)| Some(*w) == pressed)
            })
            .flatten();
            unsafe {
                let _ = ReleaseCapture();
            }
            if let Some((w, kind, _)) = action {
                // (Rows act on mouse down, except the start window's recent projects.)
                if !matches!(kind, Kind::Area | Kind::Row | Kind::LibItem | Kind::Slider | Kind::Field | Kind::Menu | Kind::Scrub) || matches!(w, W::Recent(_)) {
                    click(hwnd, w, kind);
                }
                if kind == Kind::Field {
                    with_app(|a| unsafe {
                        let box_ = match w {
                            W::TextField => a.edit_ml,
                            W::FxSearch => a.edit_search,
                            _ => a.edit,
                        };
                        let _ = SetFocus(Some(box_));
                    });
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as f32 / 120.0;
            let mut pt = POINT { x: (lp.0 & 0xFFFF) as i16 as i32, y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32 };
            unsafe {
                let _ = ScreenToClient(hwnd, &mut pt);
            }
            let (ctrl, shift, alt) = keys();
            with_app(|a| {
                let lp2 = LPARAM(((pt.y as u16 as isize) << 16) | pt.x as u16 as isize);
                let (x, y) = mouse_pos(lp2, a);
                if a.modal == Some(Modal::Keys) {
                    let d = layout::modal_rect(a, Modal::Keys);
                    let max = keys::max_scroll(d);
                    a.keys_scroll = if delta > 0.0 { a.keys_scroll.saturating_sub(2) } else { (a.keys_scroll + 2).min(max) };
                    invalidate(a);
                    return;
                }
                if a.modal.is_some() {
                    return;
                }
                if a.lay.tl.contains(x, y) && !(ctrl || alt || shift) && graph::wheel(a, x, y, delta) {
                    // scrolled the keyframe panel
                } else if a.lay.tl.contains(x, y) {
                    if ctrl || alt {
                        zoom_by(a, 1.25f32.powf(delta), Some(x.max(a.lay.lane_x)));
                    } else if shift {
                        let step = (90.0 / a.zoom * HNS as f32) as i64;
                        a.scroll = (a.scroll - (delta * step as f32) as i64).max(0);
                        invalidate_parts(a, false, true);
                    } else {
                        // Plain wheel scrolls the tracks; hold the middle button to pan.
                        a.vscroll -= delta * 48.0;
                        timeline::clamp_vscroll(a);
                        invalidate_parts(a, false, true);
                    }
                } else if a.lay.pane_at(x, y) == Some(Pane::Controls) {
                    a.fx_scroll -= delta * 60.0;
                    fxpanel::clamp_scroll(a);
                    sync_edit(a);
                    invalidate(a);
                } else if a.lay.pane_at(x, y) == Some(Pane::Effects) {
                    let max = fxpanel::lib_rows(a).len().saturating_sub(fxpanel::lib_visible(a));
                    a.lib_scroll = if delta > 0.0 { a.lib_scroll.saturating_sub(3) } else { (a.lib_scroll + 3).min(max) };
                    invalidate(a);
                } else if a.lay.pane_at(x, y) == Some(Pane::Project) {
                    let rows = bins::visible_lines(a);
                    let n = bins::lines(a);
                    if n > rows {
                        let max = n - rows;
                        a.media_scroll = if delta > 0.0 { a.media_scroll.saturating_sub(1) } else { (a.media_scroll + 1).min(max) };
                        invalidate(a);
                    }
                }
            });
            LRESULT(0)
        }
        // Shift / Ctrl / Alt pressed or released while dragging a handle: the drag
        // follows at once (not only on the next mouse move).
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP
            if matches!(VIRTUAL_KEY(wp.0 as u16), VK_SHIFT | VK_CONTROL | VK_MENU) && with_app(|a| matches!(a.drag, Some(Drag::Gizmo(_)))).unwrap_or(false) =>
        {
            with_app(|a| gizmo::rekey(a));
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let (ctrl, shift, alt) = keys();
            let r = with_app(|a| on_key(a, wp.0 as u32, ctrl, shift, alt));
            match r {
                Some((true, d)) => {
                    run_deferred(hwnd, d);
                    LRESULT(0)
                }
                _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
            }
        }
        // Alt alone would enter the (non-existent) native menu loop and eat the next key.
        WM_SYSCOMMAND if (wp.0 & 0xFFF0) as u32 == SC_KEYMENU => LRESULT(0),
        WM_COMMAND => {
            let id = (wp.0 & 0xFFFF) as i32;
            let code = ((wp.0 >> 16) & 0xFFFF) as u32;
            if id == ID_SEARCH && code == EN_CHANGE {
                with_app(|a| {
                    a.fx_query = text_of(a.edit_search);
                    a.lib_scroll = 0;
                    invalidate(a);
                });
            }
            if id == ID_TEXT_EDIT || id == ID_TEXT_BOX {
                match code {
                    EN_CHANGE => {
                        with_app(on_edit_change);
                    }
                    EN_SETFOCUS => {
                        with_app(|a| {
                            a.edit_ckpt = false;
                            invalidate(a);
                        });
                    }
                    EN_KILLFOCUS => {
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
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wp.0 as _);
            let th = th();
            unsafe {
                SetTextColor(hdc, ui::colorref(th.edit_text));
                SetBkColor(hdc, ui::colorref(th.edit_bg));
            }
            LRESULT(with_app(|a| a.edit_brush.0 as isize).unwrap_or(0))
        }
        WM_DROPFILES => {
            let hdrop = HDROP(wp.0 as _);
            let mut paths = Vec::new();
            let mut pt = POINT::default();
            unsafe {
                let _ = windows::Win32::UI::Shell::DragQueryPoint(hdrop, &mut pt);
                let n = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
                for i in 0..n {
                    let len = DragQueryFileW(hdrop, i, None) as usize;
                    let mut buf = vec![0u16; len + 1];
                    DragQueryFileW(hdrop, i, Some(&mut buf));
                    paths.push(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
                }
                DragFinish(hdrop);
            }
            let lp2 = LPARAM(((pt.y as u16 as isize) << 16) | pt.x as u16 as isize);
            let target = with_app(|a| {
                let (x, y) = mouse_pos(lp2, a);
                timeline::drop_target(a, x, y)
            })
            .flatten();
            open_paths_at(paths, target);
            LRESULT(0)
        }
        WM_MBUTTONDOWN => {
            let cap = with_app(|a| {
                let (x, y) = mouse_pos(lp, a);
                if a.modal.is_none() && a.drag.is_none() && a.lay.tl.contains(x, y) {
                    a.drag = Some(Drag::Pan { x0: x, scroll0: a.scroll, y0: y, v0: a.vscroll });
                    a.cursor = Cur::Move;
                    return true;
                }
                false
            })
            .unwrap_or(false);
            if cap {
                unsafe {
                    SetCapture(hwnd);
                    SetCursor(LoadCursorW(None, IDC_SIZEALL).ok());
                }
            }
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            with_app(|a| {
                if matches!(a.drag, Some(Drag::Pan { .. })) {
                    timeline::drag_end(a);
                }
            });
            unsafe {
                let _ = ReleaseCapture();
            }
            LRESULT(0)
        }
        WM_ENGINE_FRAME => {
            with_app(|a| {
                let e = a.engine();
                e.shared.posted.store(false, Ordering::Release);
                if a.playing {
                    a.playhead = e.shared.pos.load(Ordering::Relaxed);
                    if a.s.follow {
                        timeline::keep_visible(a, a.playhead);
                    }
                }
                invalidate_frame(a);
            });
            LRESULT(0)
        }
        WM_ENGINE_STOPPED => {
            with_app(|a| {
                // Reached the end by itself (not stopped by the user): loop if asked.
                let ran_out = a.playing;
                a.playing = false;
                a.playhead = a.engine().shared.pos.load(Ordering::Relaxed);
                if ran_out && a.s.loop_play && !a.clips.is_empty() && a.playhead >= a.end() - HNS / 10 {
                    a.playhead = 0;
                    play(a, 1.0);
                }
                invalidate(a);
            });
            LRESULT(0)
        }
        WM_HEAD_READY => {
            with_app(|a| invalidate_parts(a, false, true));
            LRESULT(0)
        }
        WM_UPDATE_STATE => {
            with_app(invalidate);
            LRESULT(0)
        }
        WM_PROXY_UPDATE => {
            with_app(|a| {
                a.proxy_posted.store(false, Ordering::Release);
                // (the preview uses finished parts when it gets to them)
                invalidate_status(a);
            });
            LRESULT(0)
        }
        WM_MEDIA_UPDATE => {
            with_app(|a| {
                if lp.0 == MEDIA_SOUND {
                    // Only the waveform grew.
                    invalidate_parts(a, false, true);
                    return;
                }
                a.thumbs.remove(&wp.0);
                if lp.0 == MEDIA_DONE {
                    a.loading = a.loading.saturating_sub(1);
                }
                if !a.pending.is_empty() {
                    place_pending(a);
                }
                a.send_tl();
                invalidate(a);
            });
            LRESULT(0)
        }
        WM_EXPORT_PROGRESS => {
            with_app(|a| {
                let done = a.export.as_ref().and_then(|st| st.done.lock().unwrap().take());
                if let Some(r) = done {
                    a.export = None;
                    a.msg = Some(match r {
                        Ok(p) => t("st_exported").replace("{name}", &p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()),
                        Err(e) if e == "cancelled" => t("b_cancel").to_string(),
                        Err(e) => t("st_export_failed").replace("{err}", &e),
                    });
                    unsafe {
                        SetTimer(Some(a.hwnd), TIMER_MSG, 8000, None);
                    }
                }
                invalidate(a);
            });
            LRESULT(0)
        }
        WM_TIMER => {
            match wp.0 {
                TIMER_TIP => {
                    with_app(fire_tip);
                }
                TIMER_AUTOSAVE => {
                    with_app(autosave);
                }
                TIMER_FX => {
                    with_app(|a| {
                        let reloaded = crate::effects::rescan();
                        let presets = crate::store::load_presets();
                        if presets.iter().map(|p| &p.name).ne(a.presets.iter().map(|p| &p.name)) {
                            a.presets = presets;
                            invalidate(a);
                        }
                        let (n, err) = crate::effects::error_state();
                        if reloaded {
                            a.msg = Some(t("msg_fx_reloaded").into());
                            show_msg_timer(a);
                            a.send_tl();
                            invalidate(a);
                        }
                        if n != a.fx_err_seen {
                            a.fx_err_seen = n;
                            if let Some(e) = err {
                                a.msg = Some(t("msg_fx_error").replace("{err}", e.lines().next().unwrap_or("")));
                                show_msg_timer(a);
                            }
                            invalidate(a);
                        }
                    });
                }
                TIMER_LOAD => {
                    with_app(|a| {
                        if a.loading == 0 {
                            unsafe {
                                let _ = KillTimer(Some(a.hwnd), TIMER_LOAD);
                            }
                            invalidate(a);
                        } else {
                            invalidate_status(a);
                        }
                    });
                }
                TIMER_MSG => {
                    with_app(|a| {
                        unsafe {
                            let _ = KillTimer(Some(a.hwnd), TIMER_MSG);
                        }
                        a.msg = None;
                        invalidate(a);
                    });
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_SIZE => {
            with_app(|a| {
                a.relayout();
                if !a.in_sizemove {
                    a.send_size();
                }
                invalidate(a);
            });
            LRESULT(0)
        }
        WM_ENTERSIZEMOVE => {
            with_app(|a| a.in_sizemove = true);
            LRESULT(0)
        }
        WM_EXITSIZEMOVE => {
            with_app(|a| {
                a.in_sizemove = false;
                a.send_size();
            });
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let scale = with_app(|a| a.scale).unwrap_or(1.0);
            let dpi = unsafe { GetDpiForWindow(hwnd) };
            let mut r = RECT { left: 0, top: 0, right: (MIN_W * scale) as i32, bottom: (MIN_H * scale) as i32 };
            unsafe {
                let _ = AdjustWindowRectExForDpi(&mut r, STYLE, false, WINDOW_EX_STYLE(0), dpi.max(96));
                let mmi = &mut *(lp.0 as *mut MINMAXINFO);
                mmi.ptMinTrackSize = POINT { x: r.right - r.left, y: r.bottom - r.top };
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let dpi = (wp.0 & 0xFFFF) as u32;
            let sug = unsafe { *(lp.0 as *const RECT) };
            let ui = with_app(|a| a.s.ui_scale).unwrap_or(1);
            with_app(|a| apply_scale(a, scale_for(dpi, ui)));
            unsafe {
                let _ = SetWindowPos(hwnd, None, sug.left, sug.top, sug.right - sug.left, sug.bottom - sug.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let exporting = with_app(|a| a.export.is_some()).unwrap_or(false);
            if exporting && !confirm(hwnd, t("confirm_quit")) {
                with_app(|a| a.restart = false);
                return LRESULT(0);
            }
            with_app(|a| {
                if let Some(st) = &a.export {
                    st.cancel.store(true, Ordering::Relaxed);
                }
                // Remember the window for next time.
                let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
                unsafe {
                    if GetWindowPlacement(hwnd, &mut wp).is_ok() {
                        let r = wp.rcNormalPosition;
                        a.s.win_w = r.right - r.left;
                        a.s.win_h = r.bottom - r.top;
                    }
                    a.s.maximized = IsZoomed(hwnd).as_bool();
                }
                a.s.save();
            });
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            with_app(|a| {
                if let Some(e) = &a.engine {
                    e.send(Cmd::Stop);
                }
            });
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}
