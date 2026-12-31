//! Keyboard shortcuts: every action with its default keys (the usual editor keys),
//! the user's changes from `%APPDATA%\mCut\keys.ini`, and the look-up used by `on_key`.
//! The Keyboard Shortcuts dialog edits them: click an action, press the new key.

use super::*;
use crate::ui::{Align, Canvas, Font, rgba, solid};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Chord {
    pub vk: u16,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

const fn k(vk: u16) -> Chord {
    Chord { vk, ctrl: false, shift: false, alt: false }
}
const fn c(vk: u16) -> Chord {
    Chord { vk, ctrl: true, shift: false, alt: false }
}
const fn cs(vk: u16) -> Chord {
    Chord { vk, ctrl: true, shift: true, alt: false }
}
const fn s(vk: u16) -> Chord {
    Chord { vk, ctrl: false, shift: true, alt: false }
}
const fn al(vk: u16) -> Chord {
    Chord { vk, ctrl: false, shift: false, alt: true }
}
const fn ch(ch: char) -> u16 {
    ch as u16
}

const SPACE: u16 = 0x20;
const LEFT: u16 = 0x25;
const UP: u16 = 0x26;
const RIGHT: u16 = 0x27;
const DOWN: u16 = 0x28;
const HOME: u16 = 0x24;
const END: u16 = 0x23;
const DEL: u16 = 0x2E;
const BACK: u16 = 0x08;
const ESC: u16 = 0x1B;
const F1: u16 = 0x70;
const PLUS: u16 = 0xBB;
const MINUS: u16 = 0xBD;
const NUM_PLUS: u16 = 0x6B;
const NUM_MINUS: u16 = 0x6D;
const BACKSLASH: u16 = 0xDC;
const COMMA: u16 = 0xBC;
const PERIOD: u16 = 0xBE;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    Cmd(Command),
    Tool(Tool),
    ShuttleL,
    ShuttleK,
    ShuttleJ,
    Step(i64),
    SelectAtPlayhead,
}

/// (saved id, label key, action, default keys)
pub(super) struct Action(pub &'static str, pub &'static str, pub Act, pub &'static [Chord]);

use Command as C;

pub(super) const ACTIONS: &[Action] = &[
    Action("play", "mi_play", Act::Cmd(C::PlayPause), &[k(SPACE)]),
    Action("shuttle_l", "a_shuttle_l", Act::ShuttleL, &[k(ch('L'))]),
    Action("shuttle_k", "a_shuttle_k", Act::ShuttleK, &[k(ch('K'))]),
    Action("shuttle_j", "a_shuttle_j", Act::ShuttleJ, &[k(ch('J'))]),
    Action("step_back", "a_step_back", Act::Step(-1), &[k(LEFT)]),
    Action("step_fwd", "a_step_fwd", Act::Step(1), &[k(RIGHT)]),
    Action("step_back5", "a_step_back5", Act::Step(-5), &[s(LEFT)]),
    Action("step_fwd5", "a_step_fwd5", Act::Step(5), &[s(RIGHT)]),
    Action("prev_edit", "mi_prev_edit", Act::Cmd(C::PrevEdit), &[k(UP)]),
    Action("next_edit", "mi_next_edit", Act::Cmd(C::NextEdit), &[k(DOWN)]),
    Action("go_start", "mi_start", Act::Cmd(C::GoStart), &[k(HOME)]),
    Action("go_end", "mi_end", Act::Cmd(C::GoEnd), &[k(END)]),
    Action("mark_in", "mi_in", Act::Cmd(C::MarkIn), &[k(ch('I'))]),
    Action("mark_out", "mi_out", Act::Cmd(C::MarkOut), &[k(ch('O'))]),
    Action("clear_io", "mi_clear_io", Act::Cmd(C::ClearInOut), &[al(ch('X'))]),
    Action("tool_select", "t_select", Act::Tool(Tool::Select), &[k(ch('V'))]),
    Action("tool_razor", "t_razor", Act::Tool(Tool::Razor), &[k(ch('C'))]),
    Action("tool_hand", "t_hand", Act::Tool(Tool::Hand), &[k(ch('H'))]),
    Action("tool_type", "t_type", Act::Tool(Tool::Type), &[k(ch('T'))]),
    Action("split", "mi_split", Act::Cmd(C::Split), &[c(ch('K')), c(ch('B'))]),
    Action("delete", "mi_delete", Act::Cmd(C::Delete), &[k(DEL), k(BACK)]),
    Action("ripple_delete", "mi_ripple_delete", Act::Cmd(C::RippleDelete), &[s(DEL), s(BACK)]),
    Action("trim_start", "mi_trim_start", Act::Cmd(C::TrimStart), &[k(ch('Q'))]),
    Action("trim_end", "mi_trim_end", Act::Cmd(C::TrimEnd), &[k(ch('W'))]),
    Action("select_playhead", "a_select_ph", Act::SelectAtPlayhead, &[k(ch('D'))]),
    Action("marker", "mi_marker", Act::Cmd(C::AddMarker), &[k(ch('M'))]),
    Action("snap", "mi_snap", Act::Cmd(C::Snap), &[k(ch('S'))]),
    Action("zoom_in", "mi_zoom_in", Act::Cmd(C::ZoomIn), &[k(PLUS), k(NUM_PLUS)]),
    Action("zoom_out", "mi_zoom_out", Act::Cmd(C::ZoomOut), &[k(MINUS), k(NUM_MINUS)]),
    Action("zoom_fit", "mi_zoom_fit", Act::Cmd(C::ZoomFit), &[k(BACKSLASH)]),
    Action("graph", "mi_graph", Act::Cmd(C::ToggleGraph), &[al(ch('K')), k(ch('G'))]),
    Action("deselect", "mi_deselect", Act::Cmd(C::Deselect), &[k(ESC)]),
    Action("undo", "mi_undo", Act::Cmd(C::Undo), &[c(ch('Z'))]),
    Action("redo", "mi_redo", Act::Cmd(C::Redo), &[cs(ch('Z')), c(ch('Y'))]),
    Action("cut", "mi_cut", Act::Cmd(C::Cut), &[c(ch('X'))]),
    Action("copy", "mi_copy", Act::Cmd(C::Copy), &[c(ch('C'))]),
    Action("paste", "mi_paste", Act::Cmd(C::Paste), &[c(ch('V'))]),
    Action("select_all", "mi_select_all", Act::Cmd(C::SelectAll), &[c(ch('A'))]),
    Action("add_title", "mi_add_title", Act::Cmd(C::AddTitle), &[c(ch('T'))]),
    Action("link", "mi_link", Act::Cmd(C::Link), &[c(ch('L'))]),
    Action("unlink", "mi_unlink", Act::Cmd(C::Unlink), &[cs(ch('L'))]),
    Action("apply_transition", "mi_apply_trans", Act::Cmd(C::ApplyTransition), &[c(ch('D'))]),
    Action("apply_audio_transition", "mi_apply_atrans", Act::Cmd(C::ApplyAudioTransition), &[cs(ch('D'))]),
    Action("import", "mi_import", Act::Cmd(C::Import), &[c(ch('I'))]),
    Action("export", "mi_export", Act::Cmd(C::Export), &[c(ch('M')), c(ch('E'))]),
    Action("new", "mi_new", Act::Cmd(C::New), &[c(ch('N'))]),
    Action("open", "mi_open", Act::Cmd(C::Open), &[c(ch('O'))]),
    Action("save", "mi_save", Act::Cmd(C::Save), &[c(ch('S'))]),
    Action("save_as", "mi_save_as", Act::Cmd(C::SaveAs), &[cs(ch('S'))]),
    Action("prefs", "mi_prefs", Act::Cmd(C::Prefs), &[c(COMMA)]),
    Action("ui_bigger", "mi_ui_bigger", Act::Cmd(C::UiBigger), &[cs(PLUS), cs(NUM_PLUS)]),
    Action("ui_smaller", "mi_ui_smaller", Act::Cmd(C::UiSmaller), &[cs(MINUS), cs(NUM_MINUS)]),
    Action("keys", "mi_keys", Act::Cmd(C::Keys), &[k(F1)]),
];

/// The keys of every action (same order as `ACTIONS`).
pub(super) struct KeyMap {
    pub keys: Vec<Vec<Chord>>,
}

impl KeyMap {
    pub fn defaults() -> KeyMap {
        KeyMap { keys: ACTIONS.iter().map(|a| a.3.to_vec()).collect() }
    }

    /// Defaults with the user's changes.
    pub fn load() -> KeyMap {
        let mut m = KeyMap::defaults();
        for (id, val) in crate::store::load_keys() {
            if let Some(i) = ACTIONS.iter().position(|a| a.0 == id) {
                m.keys[i] = val.split(',').filter_map(|s| parse(s.trim())).collect();
            }
        }
        m
    }

    /// Save only what differs from the defaults.
    pub fn save(&self) {
        let lines: Vec<(String, String)> = ACTIONS
            .iter()
            .zip(&self.keys)
            .filter(|(a, k)| a.3 != k.as_slice())
            .map(|(a, k)| (a.0.to_string(), k.iter().map(|c| name(*c)).collect::<Vec<_>>().join(", ")))
            .collect();
        crate::store::save_keys(&lines);
    }

    pub fn find(&self, c: Chord) -> Option<Act> {
        self.keys.iter().position(|ks| ks.contains(&c)).map(|i| ACTIONS[i].2)
    }

    /// Give action `i` just this key, taking it away from any other action.
    pub fn assign(&mut self, i: usize, c: Chord) {
        for ks in &mut self.keys {
            ks.retain(|x| *x != c);
        }
        self.keys[i] = vec![c];
    }

    /// The first key of a menu command, as text ("" if it has none).
    pub fn text_of(&self, cmd: Command) -> String {
        ACTIONS.iter().position(|a| a.2 == Act::Cmd(cmd)).and_then(|i| self.keys[i].first()).map(|c| display_name(*c)).unwrap_or_default()
    }

    pub fn text(&self, i: usize) -> String {
        self.keys[i].iter().map(|c| display_name(*c)).collect::<Vec<_>>().join("   ")
    }
}

fn key_name(vk: u16) -> String {
    match vk {
        0x41..=0x5A | 0x30..=0x39 => char::from(vk as u8).to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x60..=0x69 => format!("Num{}", vk - 0x60),
        SPACE => "Space".into(),
        LEFT => "Left".into(),
        RIGHT => "Right".into(),
        UP => "Up".into(),
        DOWN => "Down".into(),
        HOME => "Home".into(),
        END => "End".into(),
        DEL => "Del".into(),
        BACK => "Backspace".into(),
        ESC => "Esc".into(),
        0x0D => "Enter".into(),
        0x09 => "Tab".into(),
        0x21 => "PageUp".into(),
        0x22 => "PageDown".into(),
        0x2D => "Insert".into(),
        PLUS => "=".into(),
        MINUS => "-".into(),
        NUM_PLUS => "Num+".into(),
        NUM_MINUS => "Num-".into(),
        0x6A => "Num*".into(),
        0x6F => "Num/".into(),
        BACKSLASH => "\\".into(),
        COMMA => ",".into(),
        PERIOD => ".".into(),
        0xBA => ";".into(),
        0xBF => "/".into(),
        0xC0 => "`".into(),
        0xDB => "[".into(),
        0xDD => "]".into(),
        0xDE => "'".into(),
        v => format!("#{v}"),
    }
}

pub(super) fn name(c: Chord) -> String {
    let mut s = String::new();
    if c.ctrl {
        s += "Ctrl+";
    }
    if c.shift {
        s += "Shift+";
    }
    if c.alt {
        s += "Alt+";
    }
    s + &key_name(c.vk)
}

#[cfg(target_os = "macos")]
pub(super) fn display_name(c: Chord) -> String {
    let mut s = String::new();
    if c.ctrl {
        s += "Cmd+";
    }
    if c.shift {
        s += "Shift+";
    }
    if c.alt {
        s += "Opt+";
    }
    s + &key_name(c.vk)
}

#[cfg(not(target_os = "macos"))]
pub(super) fn display_name(c: Chord) -> String {
    name(c)
}

pub(super) fn parse(text: &str) -> Option<Chord> {
    if text.is_empty() {
        return None;
    }
    let mut c = k(0);
    let mut rest = text;
    loop {
        if let Some(r) = rest.strip_prefix("Ctrl+").or_else(|| rest.strip_prefix("Cmd+")) {
            c.ctrl = true;
            rest = r;
        } else if let Some(r) = rest.strip_prefix("Shift+") {
            c.shift = true;
            rest = r;
        } else if let Some(r) = rest.strip_prefix("Alt+").or_else(|| rest.strip_prefix("Opt+")) {
            c.alt = true;
            rest = r;
        } else {
            break;
        }
    }
    c.vk = (1u16..255).find(|v| key_name(*v) == rest)?;
    Some(c)
}

/// Run an action from the keyboard. Returns (handled, work to do outside `with_app`).
pub(super) fn run(a: &mut App, act: Act) -> (bool, Option<Deferred>) {
    match act {
        Act::Cmd(cmd) => return (true, Some(Deferred::Cmd(cmd))),
        Act::Tool(tool) => a.tool = tool,
        Act::ShuttleK => stop(a),
        Act::ShuttleL => {
            let r = if a.playing && a.rate > 0.0 { (a.rate * 2.0).min(8.0) } else { 1.0 };
            play(a, r);
        }
        Act::ShuttleJ => {
            let r = if a.playing && a.rate < 0.0 { (a.rate * 2.0).max(-8.0) } else { -1.0 };
            play(a, r);
        }
        Act::Step(n) => frame_step(a, n),
        Act::SelectAtPlayhead => select_at_playhead(a),
    }
    invalidate(a);
    (true, None)
}

// ------------------------------------------------------------------ the dialog

pub(super) const ROW_H: f32 = 26.0;

fn grid(d: R) -> (f32, usize) {
    let col_w = (d.w - 36.0) / 2.0;
    let rows = ((d.h - 44.0 - 60.0) / ROW_H).floor().max(1.0) as usize;
    (col_w, rows)
}

/// The visible action rows: (action index, rect).
pub(super) fn rows(a: &App, d: R) -> Vec<(usize, R)> {
    let (col_w, per) = grid(d);
    let mut v = Vec::new();
    for slot in 0..per * 2 {
        let i = a.keys_scroll * 2 + slot;
        if i >= ACTIONS.len() {
            break;
        }
        // Row-major in two columns, so scrolling moves both together.
        let (row, col) = (slot / 2, slot % 2);
        v.push((i, R::new(d.x + 18.0 + col as f32 * col_w, d.y + 40.0 + row as f32 * ROW_H, col_w - 8.0, ROW_H - 2.0)));
    }
    v
}

pub(super) fn max_scroll(d: R) -> usize {
    let (_, per) = grid(d);
    ACTIONS.len().div_ceil(2).saturating_sub(per)
}

pub(super) fn draw_row(a: &App, cv: &mut Canvas, i: usize, r: R, hover: bool) {
    let th = th();
    let capturing = a.key_capture == Some(i);
    if capturing {
        cv.selection(r, true);
    } else if hover {
        cv.selection(r, false);
    }
    let lw = r.w * 0.55;
    cv.text(R::new(r.x + 6.0, r.y, lw - 6.0, r.h), t(ACTIONS[i].1), th.text, Font::Small, Align::Left, false);
    let (txt, col) = if capturing { (t("k_press").to_string(), th.warn) } else { (a.keymap.text(i), th.accent) };
    let txt = if txt.is_empty() { "-".to_string() } else { txt };
    cv.text(R::new(r.x + lw, r.y, r.w - lw - 6.0, r.h), txt, col, Font::Small, Align::Right, false);
}

pub(super) fn draw_footer(a: &App, cv: &mut Canvas, d: R) {
    let th = th();
    let hint = if a.key_capture.is_some() { t("k_capture_hint") } else { t("k_edit_hint") };
    cv.text_wrap(R::new(d.x + 18.0, d.y + d.h - 50.0, d.w - 36.0 - 150.0, 40.0), hint, th.dim, Font::Small);
    if max_scroll(d) > 0 {
        let (_, per) = grid(d);
        let total = ACTIONS.len().div_ceil(2) as f32;
        let h = per as f32 * ROW_H;
        let hh = h * per as f32 / total;
        let y = d.y + 40.0 + (h - hh) * a.keys_scroll as f32 / max_scroll(d) as f32;
        cv.fill(&ui::rrect(d.x + d.w - 10.0, y, 3.0, hh, 1.5), &solid(rgba(128, 160, 200, 160)));
    }
}

/// A key pressed while the dialog waits for a new shortcut.
pub(super) fn capture(a: &mut App, vk: u32, ctrl: bool, shift: bool, alt: bool) {
    let Some(i) = a.key_capture else { return };
    // Wait for the real key after the modifiers.
    if matches!(vk, 0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5) {
        return;
    }
    match (vk, ctrl || shift || alt) {
        (0x1B, false) => {}
        (0x08, false) => a.keymap.keys[i].clear(),
        _ => a.keymap.assign(i, Chord { vk: vk as u16, ctrl, shift, alt }),
    }
    a.key_capture = None;
    a.keymap.save();
    sync_mac_menu(a);
    invalidate(a);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_have_no_clashes_and_names_round_trip() {
        let m = KeyMap::defaults();
        let mut seen: Vec<Chord> = Vec::new();
        for (i, ks) in m.keys.iter().enumerate() {
            for c in ks {
                assert!(!seen.contains(c), "{} is used twice", name(*c));
                seen.push(*c);
                assert_eq!(parse(&name(*c)), Some(*c), "{}", ACTIONS[i].0);
            }
        }
        let ids: Vec<&str> = ACTIONS.iter().map(|a| a.0).collect();
        let mut d = ids.clone();
        d.sort();
        d.dedup();
        assert_eq!(ids.len(), d.len());
        let mut m = KeyMap::defaults();
        let space = parse("Space").unwrap();
        m.assign(1, space);
        assert_eq!(m.find(space), Some(Act::ShuttleL));
        assert!(m.keys[0].is_empty());
    }
}
