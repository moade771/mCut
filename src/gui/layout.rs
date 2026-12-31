//! Where everything goes. The layout is recomputed from the window size, the saved
//! panel sizes and the dock whenever one changes; `items()` lists the widgets for hit
//! testing, hover, hints and drawing.
//!
//! Docking: the Project, Effects and Effect Controls panels live as tabs in four zones:
//! left and right of the monitor, left and right of the timeline. Drag a tab to another
//! zone to move it; a zone with no panels disappears.

use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::*;

use super::*;
use crate::store::Settings;
use crate::ui::Font;

pub(super) const MENU_H: f32 = 24.0;
pub(super) const STATUS_H: f32 = 22.0;
pub(super) const GAP: f32 = 4.0;
pub(super) const TOOLS_H: f32 = 32.0;
pub(super) const ROW_H: f32 = 44.0;
const MIN_SIDE: f32 = 220.0;
const MIN_CENTER: f32 = 400.0;
const MIN_TOP: f32 = 250.0;
const MIN_TL: f32 = 280.0;
const MIN_TIMELINE: f32 = 520.0;
const HEAD_W: f32 = 112.0;

// ------------------------------------------------------------------ dock

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Pane {
    Project = 0,
    Effects = 1,
    Controls = 2,
}

pub(super) const PANES: [Pane; 3] = [Pane::Project, Pane::Effects, Pane::Controls];

impl Pane {
    pub fn key(self) -> &'static str {
        match self {
            Pane::Project => "tab_project",
            Pane::Effects => "tab_effects",
            Pane::Controls => "p_fx_controls",
        }
    }
    fn id(self) -> &'static str {
        match self {
            Pane::Project => "project",
            Pane::Effects => "effects",
            Pane::Controls => "controls",
        }
    }
}

/// Zones: 0 = left of the monitor, 1 = right of it, 2 = left of the timeline, 3 = right.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Dock {
    pub zones: [Vec<Pane>; 4],
    pub active: [usize; 4],
}

impl Default for Dock {
    fn default() -> Self {
        Dock { zones: [vec![Pane::Project, Pane::Effects], vec![Pane::Controls], Vec::new(), Vec::new()], active: [0; 4] }
    }
}

impl Dock {
    /// "project,effects:0;controls:0;;" (zones in order, each with its open tab).
    pub fn parse(s: &str) -> Dock {
        let mut d = Dock { zones: Default::default(), active: [0; 4] };
        let parts: Vec<&str> = s.split(';').collect();
        if parts.len() != 4 {
            return Dock::default();
        }
        for (z, part) in parts.iter().enumerate() {
            let (list, act) = part.split_once(':').unwrap_or((part, "0"));
            for id in list.split(',').filter(|x| !x.is_empty()) {
                match PANES.iter().find(|p| p.id() == id) {
                    Some(p) if !d.zones.iter().any(|zz| zz.contains(p)) => d.zones[z].push(*p),
                    _ => return Dock::default(),
                }
            }
            d.active[z] = act.parse::<usize>().unwrap_or(0).min(d.zones[z].len().saturating_sub(1));
        }
        if PANES.iter().all(|p| d.zones.iter().any(|z| z.contains(p))) { d } else { Dock::default() }
    }

    pub fn to_text(&self) -> String {
        self.zones.iter().zip(self.active).map(|(z, a)| format!("{}:{a}", z.iter().map(|p| p.id()).collect::<Vec<_>>().join(","))).collect::<Vec<_>>().join(";")
    }

    pub fn zone_of(&self, p: Pane) -> Option<(usize, usize)> {
        self.zones.iter().enumerate().find_map(|(z, v)| v.iter().position(|x| *x == p).map(|i| (z, i)))
    }

    /// Bring a panel's tab to the front.
    pub fn show(&mut self, p: Pane) {
        if let Some((z, i)) = self.zone_of(p) {
            self.active[z] = i;
        }
    }

    /// Move a panel to zone `to` (as its open tab).
    pub fn move_to(&mut self, p: Pane, to: usize) {
        let Some((z, i)) = self.zone_of(p) else { return };
        self.zones[z].remove(i);
        self.active[z] = self.active[z].min(self.zones[z].len().saturating_sub(1));
        self.zones[to].push(p);
        self.active[to] = self.zones[to].len() - 1;
    }

    pub fn occupied(&self) -> [bool; 4] {
        [!self.zones[0].is_empty(), !self.zones[1].is_empty(), !self.zones[2].is_empty(), !self.zones[3].is_empty()]
    }
}

// ------------------------------------------------------------------ layout

#[derive(Clone, Copy, Default, Debug)]
pub(super) struct Layout {
    pub w: f32,
    pub h: f32,
    pub menu: R,
    pub status: R,
    /// The four dock zones (zero width when empty) and their splitters.
    pub zones: [R; 4],
    pub split: [R; 4],
    /// Where each panel is drawn (zero size when its tab isn't the open one).
    pub pane: [R; 3],
    pub center: R,
    pub tools: R,
    pub tl: R,
    pub split_h: R,
    /// Program monitor picture area and the transport row under it.
    pub vid: R,
    pub transport_y: f32,
    /// Timeline geometry.
    pub lane_x: f32,
    pub lane_w: f32,
    pub head: R,
    pub ruler: R,
    pub tl_area: R,
    pub hscroll: R,
    /// Where the tracks scroll, and the vertical scroll bar beside it.
    pub lanes: R,
    pub vbar: R,
    /// Audio meters, right of the tracks.
    pub meter: R,
}

impl Layout {
    /// Lay out a `w` x `h` (logical) window; clamps the saved panel sizes to fit.
    pub fn compute(w: f32, h: f32, s: &mut Settings, dock: &Dock) -> Layout {
        let occ = dock.occupied();
        let top_y = MENU_H + GAP;
        let avail_h = h - MENU_H - STATUS_H - 3.0 * GAP;
        s.tl_h = s.tl_h.clamp(MIN_TL, (avail_h - MIN_TOP).max(MIN_TL));
        let top_h = (avail_h - s.tl_h).max(80.0);
        let side = |v: &mut f32, other: f32, min_mid: f32| *v = v.clamp(MIN_SIDE, (w - min_mid - other - 4.0 * GAP).max(MIN_SIDE));
        let (mut lw, mut rw, mut blw, mut brw) = (s.left_w, s.right_w, s.bl_w, s.br_w);
        side(&mut lw, if occ[1] { rw } else { 0.0 }, MIN_CENTER);
        side(&mut rw, if occ[0] { lw } else { 0.0 }, MIN_CENTER);
        side(&mut blw, if occ[3] { brw } else { 0.0 }, MIN_TIMELINE);
        side(&mut brw, if occ[2] { blw } else { 0.0 }, MIN_TIMELINE);
        (s.left_w, s.right_w, s.bl_w, s.br_w) = (lw, rw, blw, brw);
        let wid = |z: usize, v: f32| if occ[z] { v } else { 0.0 };
        let by = top_y + top_h + GAP;
        let zones = [
            R::new(GAP, top_y, wid(0, lw), top_h),
            R::new(w - GAP - wid(1, rw), top_y, wid(1, rw), top_h),
            R::new(GAP, by, wid(2, blw), s.tl_h),
            R::new(w - GAP - wid(3, brw), by, wid(3, brw), s.tl_h),
        ];
        let x0 = |z: usize| if occ[z] { zones[z].x + zones[z].w + GAP } else { GAP };
        let x1 = |z: usize| if occ[z] { zones[z].x - GAP } else { w - GAP };
        let center = R::new(x0(0), top_y, (x1(1) - x0(0)).max(50.0), top_h);
        let tools = R::new(x0(2), by, (x1(3) - x0(2)).max(50.0), TOOLS_H);
        let tl = R::new(tools.x, tools.y + TOOLS_H + 2.0, tools.w, (s.tl_h - TOOLS_H - 2.0).max(60.0));
        let sp = |x: f32, y: f32, hh: f32| R::new(x - 3.0, y, GAP + 6.0, hh);
        let none = R::default();
        let split = [
            if occ[0] { sp(zones[0].x + zones[0].w, top_y, top_h) } else { none },
            if occ[1] { sp(zones[1].x - GAP, top_y, top_h) } else { none },
            if occ[2] { sp(zones[2].x + zones[2].w, by, s.tl_h) } else { none },
            if occ[3] { sp(zones[3].x - GAP, by, s.tl_h) } else { none },
        ];
        let mut pane = [R::default(); 3];
        for z in 0..4 {
            if let Some(p) = dock.zones[z].get(dock.active[z]) {
                pane[*p as usize] = zones[z];
            }
        }

        let vid = R::new(center.x + 6.0, center.y + 31.0, center.w - 12.0, (center.h - 31.0 - 40.0).max(20.0));
        let lane_x = tl.x + 6.0 + HEAD_W + 4.0;
        let lane_w = (tl.x + tl.w - 8.0 - 14.0 - 34.0 - lane_x).max(50.0);
        let ruler = R::new(lane_x, tl.y + 30.0, lane_w, 24.0);
        let hscroll = R::new(lane_x, tl.y + tl.h - 15.0, lane_w, 10.0);
        let y0 = ruler.y + ruler.h + 2.0;
        let lanes = R::new(lane_x, y0, lane_w, (hscroll.y - 4.0 - y0).max(40.0));
        let vbar = R::new(lane_x + lane_w + 4.0, y0, 8.0, lanes.h);
        Layout {
            w,
            h,
            menu: R::new(0.0, 0.0, w, MENU_H),
            status: R::new(0.0, h - STATUS_H, w, STATUS_H),
            zones,
            split,
            pane,
            center,
            tools,
            tl,
            split_h: R::new(GAP, top_y + top_h - 3.0, w - 2.0 * GAP, GAP + 6.0),
            vid,
            transport_y: vid.y + vid.h + 7.0,
            lane_x,
            lane_w,
            head: R::new(tl.x + 6.0, ruler.y, HEAD_W, hscroll.y - ruler.y),
            ruler,
            tl_area: R::new(tl.x + 6.0, ruler.y, tl.w - 12.0, hscroll.y - ruler.y),
            hscroll,
            lanes,
            vbar,
            meter: R::new(vbar.x + vbar.w + 8.0, ruler.y, 26.0, hscroll.y + hscroll.h - ruler.y),
        }
    }

    pub fn pane(&self, p: Pane) -> Option<R> {
        let r = self.pane[p as usize];
        (r.w > 1.0).then_some(r)
    }

    /// The panel under a point, if any.
    pub fn pane_at(&self, x: f32, y: f32) -> Option<Pane> {
        PANES.into_iter().find(|p| self.pane(*p).is_some_and(|r| r.contains(x, y)))
    }
}

/// Where a dragged panel tab would land: a zone's rect, or for an empty zone a strip
/// along that edge. Returns (zone, highlight rect).
pub(super) fn drop_zones(a: &App) -> Vec<(usize, R)> {
    let l = &a.lay;
    let top = R::new(GAP, MENU_H + GAP, l.w - 2.0 * GAP, l.center.h);
    let bottom = R::new(GAP, l.tools.y, l.w - 2.0 * GAP, l.tools.h + l.tl.h + 2.0);
    let strip = 120.0;
    (0..4)
        .map(|z| {
            let r = if l.zones[z].w > 1.0 {
                l.zones[z]
            } else {
                match z {
                    0 => R::new(top.x, top.y, strip, top.h),
                    1 => R::new(top.x + top.w - strip, top.y, strip, top.h),
                    2 => R::new(bottom.x, bottom.y, strip, bottom.h),
                    _ => R::new(bottom.x + bottom.w - strip, bottom.y, strip, bottom.h),
                }
            };
            (z, r)
        })
        .collect()
}

/// Menu bar title positions, measured with the current font.
pub(super) fn measure_menus(a: &App) -> Vec<(f32, f32)> {
    let mut v = Vec::new();
    let mut x = 6.0;
    unsafe {
        let dc = CreateCompatibleDC(None);
        let old = SelectObject(dc, a.fonts.get(Font::Normal).into());
        for (key, _) in MENUS.iter() {
            let w: Vec<u16> = t(key).encode_utf16().collect();
            let mut sz = SIZE::default();
            let _ = GetTextExtentPoint32W(dc, &w, &mut sz);
            let tw = sz.cx as f32 / a.scale + 20.0;
            v.push((x, tw));
            x += tw;
        }
        SelectObject(dc, old);
        let _ = DeleteDC(dc);
    }
    v
}

/// The Project panel (zero if hidden).
pub(super) fn project_rect(a: &App) -> R {
    a.lay.pane[Pane::Project as usize]
}

/// How many media rows fit in the Project panel (above its bottom buttons).
pub(super) fn media_rows(a: &App) -> usize {
    let l = project_rect(a);
    (((l.y + l.h - 40.0) - (l.y + 64.0)) / ROW_H).floor().max(1.0) as usize
}

pub(super) fn modal_rect(a: &App, m: Modal) -> R {
    let (w, h) = match m {
        Modal::Export => (480.0, 324.0),
        Modal::Prefs => (600.0, 514.0),
        Modal::Keys => (660.0, 600.0f32.min(a.lay.h - 40.0)),
        Modal::About => (420.0, 210.0),
        Modal::Update => (460.0, 290.0),
        Modal::Start => (780.0, 500.0f32.min(a.lay.h - 40.0)),
        Modal::NewProject => (580.0, 470.0),
        Modal::SeqSettings => (580.0, 270.0),
    };
    R::new(((a.lay.w - w) / 2.0).round(), ((a.lay.h - h) / 2.0).round(), w, h)
}

/// Rows inside a dialog: (label x, control rect at row i).
/// The settings of the Preferences section shown: (label, widget, kind).
pub(super) fn pref_rows(a: &App) -> Vec<(&'static str, W, Kind)> {
    match a.pref_tab {
        1 => vec![
            ("c_magnet", W::MagnetCheck, Kind::Check),
            ("c_attach", W::AttachCheck, Kind::Check),
            ("c_snap", W::SnapCheck, Kind::Check),
            ("c_ripple", W::RippleCheck, Kind::Check),
            ("c_linked_sel", W::LinkedCheck, Kind::Check),
            ("l_still_len", W::StillLen, Kind::Slider),
            ("l_text_len", W::TextLen, Kind::Slider),
            ("l_trans_len", W::TransLen, Kind::Slider),
            ("l_trans_v", W::TransV, Kind::Select),
            ("l_trans_a", W::TransA, Kind::Select),
            ("l_fit_fill", W::FitFill, Kind::Select),
        ],
        2 => vec![
            ("l_preview_res", W::PreviewRes, Kind::Select),
            ("c_loop", W::LoopCheck, Kind::Check),
            ("c_follow", W::FollowCheck, Kind::Check),
            ("c_gpu", W::GpuCheck, Kind::Check),
            ("l_proxy_mode", W::ProxyMode, Kind::Select),
            ("c_proxies", W::ProxyCheck, Kind::Check),
            ("c_auto_res", W::AutoResCheck, Kind::Check),
        ],
        _ => vec![
            ("l_theme", W::Theme, Kind::Select),
            ("l_lang", W::Lang, Kind::Select),
            ("l_ui_scale", W::UiScale, Kind::Select),
            ("l_autosave", W::AutoSave, Kind::Select),
            ("c_show_start_pref", W::StartShow, Kind::Check),
            ("c_upd_check", W::UpdCheck, Kind::Check),
        ],
    }
}

/// Row `i` of a Preferences section: the control's place (labels go left of it).
pub(super) fn pref_row(d: R, i: usize) -> R {
    R::new(d.x + 230.0, d.y + 86.0 + i as f32 * 34.0, d.w - 248.0, 26.0)
}

pub(super) fn dlg_row(d: R, i: usize) -> (f32, R) {
    (d.x + 18.0, R::new(d.x + 160.0, d.y + 44.0 + i as f32 * 32.0, d.w - 178.0, 26.0))
}

/// The widgets under the mouse: a dialog's when one is open, else the main window's.
pub(super) fn items(a: &App) -> Vec<Item> {
    match a.modal {
        Some(m) => modal_items(a, m),
        None => main_items(a),
    }
}

/// Recent projects listed in the start window: (index in the list, rect).
pub(super) fn recent_rows(a: &App) -> Vec<(usize, R)> {
    let d = modal_rect(a, Modal::Start);
    let (x, y0) = (d.x + 290.0, d.y + 72.0);
    let n = (((d.y + d.h - 18.0) - y0) / 50.0).floor().max(0.0) as usize;
    a.s.recent.iter().take(n).enumerate().map(|(i, _)| (i, R::new(x, y0 + i as f32 * 50.0, d.x + d.w - 18.0 - x, 48.0))).collect()
}

/// The New Project / Sequence Settings rows: (label key, widget).
pub(super) fn seq_rows(m: Modal) -> Vec<(&'static str, W)> {
    let mut v = Vec::new();
    if m == Modal::NewProject {
        v.push(("l_proj_name", W::DlgName));
        v.push(("l_proj_dir", W::DlgBrowse));
    }
    v.push(("l_seq_size", W::SeqPreset));
    v.push(("l_seq_wh", W::SeqW));
    v.push(("l_seq_fps", W::SeqFps));
    v
}

pub(super) fn modal_items(a: &App, m: Modal) -> Vec<Item> {
    let mut v = Vec::new();
    let d = modal_rect(a, m);
    v.push(it(W::DlgClose, R::new(d.x + d.w - 32.0, d.y + 3.0, 26.0, 22.0), Kind::Close, ""));
    match m {
        Modal::Export => {
            for (i, w) in [W::Res, W::Fps, W::Quality, W::Range].into_iter().enumerate() {
                v.push(it(w, dlg_row(d, i).1, Kind::Select, ""));
            }
            let by = d.y + d.h - 52.0;
            if a.export.is_some() {
                v.push(it(W::Cancel, R::new(d.x + d.w - 18.0 - 110.0, by, 110.0, 34.0), Kind::Button, t("b_cancel")));
            } else {
                v.push(it(W::Export, R::new(d.x + 18.0, by, d.w - 36.0, 34.0), Kind::Accent, t("b_export")));
            }
        }
        Modal::Keys => {
            for (i, r) in keys::rows(a, d) {
                v.push(it(W::KeyRow(i as u16), r, Kind::KeyItem, ""));
            }
            v.push(it(W::KeysReset, R::new(d.x + d.w - 18.0 - 140.0, d.y + d.h - 46.0, 140.0, 30.0), Kind::Button, t("b_keys_reset")));
        }
        Modal::Prefs => {
            for (k, key) in ["pt_general", "pt_editing", "pt_playback"].iter().enumerate() {
                v.push(it(W::PrefTab(k as u8), R::new(d.x + 18.0 + k as f32 * 124.0, d.y + 40.0, 120.0, 28.0), Kind::Toggle, t(key)));
            }
            for (i, (key, w, kind)) in pref_rows(a).into_iter().enumerate() {
                let r = pref_row(d, i);
                match kind {
                    Kind::Check => v.push(it(w, R::new(d.x + 18.0, r.y, d.w - 36.0, 26.0), Kind::Check, t(key))),
                    Kind::Slider => v.push(it(w, R::new(r.x, r.y, r.w - 60.0, r.h), Kind::Slider, "")),
                    _ => v.push(it(w, r, kind, "")),
                }
            }
        }
        Modal::Start => {
            v.push(it(W::StartNew, R::new(d.x + 20.0, d.y + 72.0, 246.0, 42.0), Kind::Accent, t("b_new_project")));
            if let Some(s) = update_label() {
                v.push(it(W::Update, R::new(d.x + 142.0, d.y + 36.0, 124.0, 26.0), Kind::Accent, s));
            }
            v.push(it(W::StartOpen, R::new(d.x + 20.0, d.y + 120.0, 246.0, 34.0), Kind::Button, t("b_open_project")));
            for (k, _) in TEMPLATES.iter().enumerate() {
                let (col, row) = ((k % 2) as f32, (k / 2) as f32);
                v.push(it(W::StartTemplate(k as u8), R::new(d.x + 20.0 + col * 125.0, d.y + 192.0 + row * 70.0, 121.0, 64.0), Kind::Tile, ""));
            }
            v.push(it(W::StartShow, R::new(d.x + 20.0, d.y + d.h - 86.0, 246.0, 26.0), Kind::Check, t("c_show_start")));
            v.push(it(W::StartSkip, R::new(d.x + 20.0, d.y + d.h - 52.0, 246.0, 32.0), Kind::Button, t("b_start_skip")));
            for (i, r) in recent_rows(a) {
                v.push(it(W::Recent(i), r, Kind::Row, ""));
            }
        }
        Modal::NewProject | Modal::SeqSettings => {
            for (i, (_, w)) in seq_rows(m).into_iter().enumerate() {
                let r = dlg_row(d, i).1;
                match w {
                    W::DlgName => v.push(it(w, r, Kind::Field, "")),
                    W::DlgBrowse => v.push(it(w, R::new(r.x + r.w - 96.0, r.y, 96.0, 26.0), Kind::Button, t("b_browse"))),
                    W::SeqW => {
                        let half = (r.w - 30.0) / 2.0;
                        v.push(it(W::SeqW, R::new(r.x, r.y, half, 26.0), Kind::Scrub, ""));
                        v.push(it(W::SeqH, R::new(r.x + half + 30.0, r.y, half, 26.0), Kind::Scrub, ""));
                    }
                    _ => v.push(it(w, r, Kind::Select, "")),
                }
            }
            if m == Modal::NewProject {
                let n = seq_rows(m).len();
                for (k, (w, key)) in [(W::DlgMagnet, "c_magnet"), (W::DlgImport, "c_import_after")].into_iter().enumerate() {
                    let (lx, r) = dlg_row(d, n + k);
                    v.push(it(w, R::new(lx, r.y + 6.0, d.w - 36.0, 26.0), Kind::Check, t(key)));
                }
            }
            let key = if m == Modal::NewProject { "b_create" } else { "b_apply" };
            v.push(it(W::SeqOk, R::new(d.x + d.w - 18.0 - 150.0, d.y + d.h - 50.0, 150.0, 34.0), Kind::Accent, t(key)));
        }
        Modal::About => {}
        Modal::Update => {
            use crate::update::State;
            let by = d.y + d.h - 52.0;
            let half = (d.w - 36.0 - 10.0) / 2.0;
            let (left, right) = (R::new(d.x + 18.0, by, half, 34.0), R::new(d.x + 28.0 + half, by, half, 34.0));
            match crate::update::state() {
                State::Available(_) => {
                    v.push(it(W::UpdGo, left, Kind::Accent, t("b_upd_now")));
                    v.push(it(W::UpdPage, right, Kind::Button, t("b_upd_page")));
                }
                State::Ready(_) => {
                    v.push(it(W::UpdGo, left, Kind::Accent, t("b_upd_restart")));
                    v.push(it(W::DlgClose, right, Kind::Button, t("b_upd_later")));
                }
                State::Failed(_) => {
                    v.push(it(W::UpdGo, left, Kind::Accent, t("b_upd_again")));
                    v.push(it(W::UpdPage, right, Kind::Button, t("b_upd_page")));
                }
                _ => {}
            }
        }
    }
    v
}

/// What the update button says; None while there's nothing to say.
fn update_label() -> Option<String> {
    use crate::update::State;
    match crate::update::state() {
        State::Available(r) => Some(t("upd_button").replace("{v}", &r.version)),
        State::Downloading(_, pct) => Some(t("upd_getting").replace("{pct}", &pct.to_string())),
        State::Ready(_) => Some(t("b_upd_restart").to_string()),
        _ => None,
    }
}

pub(super) fn main_items(a: &App) -> Vec<Item> {
    let mut v = Vec::new();
    let l = &a.lay;
    for (i, (x, w)) in a.menu_x.iter().enumerate() {
        v.push(it(W::Menu(i), R::new(*x, 0.0, *w, MENU_H), Kind::Menu, t(MENUS[i].0)));
    }
    if let Some(s) = update_label() {
        v.push(it(W::Update, R::new(l.w - 158.0, 3.0, 150.0, MENU_H - 6.0), Kind::Accent, s));
    }
    // dock zones: a tab per panel
    for z in 0..4 {
        let zr = l.zones[z];
        let n = a.dock.zones[z].len();
        if n == 0 || zr.w < 2.0 {
            continue;
        }
        let tw = ((zr.w - 8.0) / n as f32).min(126.0);
        for (i, p) in a.dock.zones[z].iter().enumerate() {
            v.push(it(W::PaneTab(z as u8, i as u8), R::new(zr.x + 4.0 + i as f32 * (tw + 2.0), zr.y + 2.0, tw, 24.0), Kind::Tab, t(p.key())));
        }
    }
    // Project panel
    if let Some(p) = l.pane(Pane::Project) {
        v.push(it(W::Import, R::new(p.x + 8.0, p.y + 32.0, (p.w - 16.0).min(200.0), 26.0), Kind::Button, t("b_import")));
        let list_y = p.y + 64.0;
        let rows = bins::rows(a);
        if a.s.grid {
            bins::grid_items(a, p, &mut v);
        }
        for k in 0..if a.s.grid { 0 } else { media_rows(a) } {
            let Some(row) = rows.get(a.media_scroll + k) else { break };
            let y = list_y + k as f32 * ROW_H;
            match *row {
                bins::PRow::Bin(b) => v.push(it(W::BinRow(b), R::new(p.x + 4.0, y, p.w - 14.0, ROW_H - 2.0), Kind::BinItem, "")),
                bins::PRow::Media(i, inside) => {
                    let ind = if inside { 16.0 } else { 0.0 };
                    v.push(it(W::MediaRow(i), R::new(p.x + 4.0 + ind, y, p.w - 14.0 - ind, ROW_H - 2.0), Kind::Row, ""));
                }
            }
        }
        // bottom right: new bin, new item (+)
        let by = p.y + p.h - 34.0;
        v.push(it(W::ViewToggle, R::new(p.x + p.w - 116.0, by, 34.0, 28.0), Kind::Button, ""));
        v.push(it(W::NewBin, R::new(p.x + p.w - 78.0, by, 34.0, 28.0), Kind::Button, ""));
        v.push(it(W::NewItem, R::new(p.x + p.w - 40.0, by, 34.0, 28.0), Kind::Button, ""));
    }
    if l.pane(Pane::Effects).is_some() {
        fxpanel::lib_items(a, &mut v);
    }
    if l.pane(Pane::Controls).is_some() {
        fxpanel::items(a, &mut v);
    }
    // monitor: tabs and transport
    // [timecode] ... [|< <| > |> >|] ... [In][Out][Full v]; the buttons centre in the gap.
    let ty = l.transport_y;
    v.push(it(W::MonTab(1), R::new(l.center.x + 4.0, l.center.y + 2.0, 104.0, 24.0), Kind::Tab, t("tab_program")));
    let rx = l.center.x + l.center.w - 8.0 - 70.0;
    v.push(it(W::PreviewRes, R::new(rx, ty, 70.0, 26.0), Kind::Select, ""));
    v.push(it(W::MarkOut, R::new(rx - 46.0, ty, 42.0, 26.0), Kind::Button, t("b_out")));
    v.push(it(W::MarkIn, R::new(rx - 90.0, ty, 42.0, 26.0), Kind::Button, t("b_in")));
    let gap_r = rx - 96.0;
    let gap_l = l.vid.x + tc_width(a.fps());
    let mid = (l.center.x + l.center.w / 2.0).clamp(gap_l + 90.0, (gap_r - 90.0).max(gap_l + 90.0));
    let mut x = mid - 90.0;
    for (w, bw) in [(W::GoStart, 32.0), (W::StepBack, 32.0), (W::PlayT, 44.0), (W::StepFwd, 32.0), (W::GoEnd, 32.0)] {
        v.push(it(w, R::new(x, ty, bw, 26.0), if w == W::PlayT { Kind::Accent } else { Kind::Button }, ""));
        x += bw + 2.0;
    }
    // tools bar
    let tb = l.tools;
    let by = tb.y + 3.0;
    let mut x = tb.x + 6.0;
    for (tool, _) in TOOLS {
        v.push(it(W::Tool(tool), R::new(x, by, 30.0, 26.0), Kind::Tool, ""));
        x += 32.0;
    }
    x += 10.0;
    for (w, key, bw) in [(W::Undo, "b_undo", 64.0), (W::Redo, "b_redo", 64.0)] {
        v.push(it(w, R::new(x, by, bw, 26.0), Kind::Button, t(key)));
        x += bw + 2.0;
    }

    let mut x = tb.x + tb.w - 6.0;
    x -= 50.0;
    v.push(it(W::Fit, R::new(x, by, 50.0, 26.0), Kind::Button, t("b_fit")));
    x -= 120.0;
    v.push(it(W::Zoom, R::new(x, by, 114.0, 26.0), Kind::Slider, ""));
    for w in [W::Snap, W::Magnet, W::Linked] {
        x -= 34.0;
        v.push(it(w, R::new(x, by, 30.0, 26.0), Kind::Toggle, ""));
    }
    // timeline + splitters
    v.push(it(W::Timeline, l.tl_area, Kind::Area, ""));
    v.push(it(W::HScroll, R::new(l.hscroll.x, l.hscroll.y - 3.0, l.hscroll.w, l.hscroll.h + 6.0), Kind::Area, ""));
    for z in 0..4 {
        if l.split[z].w > 0.0 {
            v.push(it(W::SplitZ(z as u8), l.split[z], Kind::Area, ""));
        }
    }
    v.push(it(W::SplitH, l.split_h, Kind::Area, ""));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_fits_small_and_large_windows() {
        let docks = [Dock::default(), Dock::parse("project:0;controls:0;effects:0;"), Dock::parse(";;project,effects:1;controls:0")];
        for dock in &docks {
            for (w, h) in [(980.0, 600.0), (1366.0, 700.0), (1920.0, 1040.0), (3840.0, 2100.0)] {
                let mut s = Settings::default();
                let l = Layout::compute(w, h, &mut s, dock);
                assert!(l.center.w >= 300.0, "{w}x{h}: center {}", l.center.w);
                assert!(l.tl.y + l.tl.h <= l.status.y, "{w}x{h}: timeline overlaps status bar");
                assert!(l.lanes.y + l.lanes.h <= l.hscroll.y, "{w}x{h}: tracks overlap the scroll bar");
                assert!(l.lanes.h >= 100.0, "{w}x{h}: lanes {}", l.lanes.h);
                assert!(l.vid.h > 100.0, "{w}x{h}: viewer {}", l.vid.h);
                for p in PANES {
                    assert!(l.pane(p).is_some() || dock.zone_of(p).is_some_and(|(z, i)| dock.active[z] != i), "{p:?} has no place");
                }
            }
        }
    }

    #[test]
    fn dock_round_trip_and_moves() {
        let mut d = Dock::default();
        assert_eq!(Dock::parse(&d.to_text()), d);
        d.move_to(Pane::Project, 2);
        assert_eq!(d.zone_of(Pane::Project), Some((2, 0)));
        assert_eq!(d.zones[0], vec![Pane::Effects]);
        assert_eq!(Dock::parse(&d.to_text()), d);
        // Broken text falls back to the default.
        assert_eq!(Dock::parse("project;project;;"), Dock::default());
        assert_eq!(Dock::parse("nonsense"), Dock::default());
    }
}
