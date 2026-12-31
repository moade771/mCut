//! Settings (`%APPDATA%\mCut\settings.ini`) and project files (`.mcut`, plain text).

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

use crate::effects::Param;
use crate::model::{Clip, FxInst, Motion, TrackInfo, TrackKind, Trans, default_tracks};

#[derive(Clone, Debug)]
pub struct Settings {
    pub theme: usize,
    pub language: usize,
    pub magnetic: bool,
    /// Clips on other tracks move with the main track (`model::follow_main`).
    pub attach: bool,
    pub snap: bool,
    pub ripple: bool,
    /// Clicking a clip also selects the clips linked to it.
    pub linked: bool,
    /// Export size and frame rate: 0 = the sequence's, else a choice from the list.
    pub exp_res: usize,
    pub exp_fps: usize,
    pub quality: usize,
    pub gpu: bool,
    /// Index into the UI scale choices (80% .. 150%).
    pub ui_scale: usize,
    /// Panel sizes in logical pixels: the four dock zones (top left, top right, left of
    /// the timeline, right of the timeline) and the timeline height.
    pub left_w: f32,
    pub right_w: f32,
    pub bl_w: f32,
    pub br_w: f32,
    pub tl_h: f32,
    /// Which panels are in which dock zone (see `gui::layout::Dock`).
    pub dock: String,
    /// Recently opened / saved projects, newest first.
    pub recent: Vec<String>,
    /// Show the start window when mCut opens without a file.
    pub show_start: bool,
    /// Project panel as a grid of thumbnails (else a list).
    pub grid: bool,
    /// Playback resolution of the program monitor: 0 full, 1 half, 2 quarter.
    pub preview_res: usize,
    /// Normal (restored) window size in device pixels, and whether it was maximized.
    pub win_w: i32,
    pub win_h: i32,
    pub maximized: bool,
    /// Auto-save: 0 off, 1 / 2 / 5 / 10 minutes (index into `AUTOSAVE_MIN`).
    pub autosave: usize,
    /// Playback starts over at the end.
    pub loop_play: bool,
    /// The timeline scrolls to keep the playhead in view while playing.
    pub follow: bool,
    /// Length of new still pictures, text and transitions (seconds).
    pub still_secs: f32,
    pub text_secs: f32,
    pub trans_secs: f32,
    /// Default transitions (Ctrl+D / Ctrl+Shift+D).
    pub trans_v: String,
    pub trans_a: String,
    /// New clips fill the frame (crop) instead of fitting it (letterbox).
    pub fill: bool,
    /// Which videos get a proxy: 0 none, 1 above 1080p, 2 above 720p, 3 all.
    pub proxy_mode: usize,
    /// The preview plays proxies when they're ready.
    pub use_proxies: bool,
    /// Lower the playback resolution by itself when the PC can't keep up.
    pub auto_res: bool,
    /// Ask GitHub for a newer mCut when it starts.
    pub check_updates: bool,
    /// Favourite effects and transitions (names), in the order they were added.
    pub fav: Vec<String>,
    /// Effects-panel folders opened or closed by hand (the rest show their default:
    /// the main groups open, the categories inside them closed).
    pub lib_fold: Vec<String>,
}

/// Auto-save intervals offered (minutes; 0 = off).
pub const AUTOSAVE_MIN: [u64; 5] = [0, 1, 2, 5, 10];

pub const DEFAULT_LEFT_W: f32 = 290.0;
pub const DEFAULT_RIGHT_W: f32 = 340.0;
pub const DEFAULT_TL_H: f32 = 330.0;

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: 0,
            language: crate::i18n::system_lang(),
            magnetic: true,
            attach: true,
            snap: true,
            ripple: false,
            linked: true,
            exp_res: 0,
            exp_fps: 0,
            quality: 1,
            gpu: true,
            ui_scale: 1,
            left_w: DEFAULT_LEFT_W,
            right_w: DEFAULT_RIGHT_W,
            bl_w: DEFAULT_LEFT_W,
            br_w: DEFAULT_LEFT_W,
            tl_h: DEFAULT_TL_H,
            dock: String::new(),
            recent: Vec::new(),
            show_start: true,
            grid: true,
            preview_res: 0,
            win_w: 0,
            win_h: 0,
            maximized: false,
            autosave: 3,
            loop_play: false,
            follow: true,
            still_secs: 5.0,
            text_secs: 3.0,
            trans_secs: 1.0,
            trans_v: crate::effects::DEFAULT_TRANSITION.into(),
            trans_a: crate::effects::DEFAULT_AUDIO_TRANSITION.into(),
            fill: false,
            proxy_mode: 1,
            use_proxies: true,
            auto_res: true,
            check_updates: true,
            fav: Vec::new(),
            lib_fold: Vec::new(),
        }
    }
}

fn settings_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("mCut").join("settings.ini"))
}

impl Settings {
    pub fn load() -> Self {
        let mut s = Settings::default();
        let Some(text) = settings_path().and_then(|p| std::fs::read_to_string(p).ok()) else { return s };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let v = v.trim();
            let n = v.parse::<usize>().unwrap_or(0);
            let f = v.parse::<f32>().unwrap_or(0.0);
            let i = v.parse::<i32>().unwrap_or(0);
            let b = v == "1";
            match k.trim() {
                "theme" => s.theme = n,
                "language" => s.language = n,
                "magnetic" => s.magnetic = b,
                "attach" => s.attach = b,
                "snap" => s.snap = b,
                "ripple" => s.ripple = b,
                "linked" => s.linked = b,
                "exp_res" => s.exp_res = n,
                "exp_fps" => s.exp_fps = n,
                "quality" => s.quality = n,
                "gpu" => s.gpu = b,
                "ui_scale" => s.ui_scale = n,
                "left_w" if f > 0.0 => s.left_w = f,
                "right_w" if f > 0.0 => s.right_w = f,
                "tl_h" if f > 0.0 => s.tl_h = f,
                "bl_w" if f > 0.0 => s.bl_w = f,
                "br_w" if f > 0.0 => s.br_w = f,
                "dock" => s.dock = v.to_string(),
                "show_start" => s.show_start = b,
                "grid" => s.grid = b,
                "recent" if !v.is_empty() && s.recent.len() < 10 => s.recent.push(v.to_string()),
                "preview_res" => s.preview_res = n.min(5),
                "win_w" => s.win_w = i,
                "win_h" => s.win_h = i,
                "maximized" => s.maximized = b,
                "autosave" => s.autosave = n.min(AUTOSAVE_MIN.len() - 1),
                "loop" => s.loop_play = b,
                "follow" => s.follow = b,
                "still_secs" if f > 0.0 => s.still_secs = f.clamp(0.5, 60.0),
                "text_secs" if f > 0.0 => s.text_secs = f.clamp(0.5, 60.0),
                "trans_secs" if f > 0.0 => s.trans_secs = f.clamp(0.1, 10.0),
                "trans_v" if !v.is_empty() => s.trans_v = v.to_string(),
                "trans_a" if !v.is_empty() => s.trans_a = v.to_string(),
                "fill" => s.fill = b,
                "proxy_mode" => s.proxy_mode = n.min(3),
                "use_proxies" => s.use_proxies = b,
                "auto_res" => s.auto_res = b,
                "check_updates" => s.check_updates = b,
                "fav" if !v.is_empty() && !s.fav.iter().any(|f| f == v) => s.fav.push(v.to_string()),
                "fold" if !v.is_empty() && !s.lib_fold.iter().any(|f| f == v) => s.lib_fold.push(v.to_string()),
                _ => {}
            }
        }
        s
    }

    pub fn save(&self) {
        let Some(p) = settings_path() else { return };
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let b = |x: bool| if x { "1" } else { "0" };
        let lines = [
            ("theme", self.theme.to_string()),
            ("language", self.language.to_string()),
            ("magnetic", b(self.magnetic).into()),
            ("attach", b(self.attach).into()),
            ("snap", b(self.snap).into()),
            ("ripple", b(self.ripple).into()),
            ("linked", b(self.linked).into()),
            ("exp_res", self.exp_res.to_string()),
            ("exp_fps", self.exp_fps.to_string()),
            ("quality", self.quality.to_string()),
            ("gpu", b(self.gpu).into()),
            ("ui_scale", self.ui_scale.to_string()),
            ("left_w", format!("{:.0}", self.left_w)),
            ("right_w", format!("{:.0}", self.right_w)),
            ("tl_h", format!("{:.0}", self.tl_h)),
            ("bl_w", format!("{:.0}", self.bl_w)),
            ("br_w", format!("{:.0}", self.br_w)),
            ("dock", self.dock.clone()),
            ("show_start", b(self.show_start).into()),
            ("grid", b(self.grid).into()),
            ("preview_res", self.preview_res.to_string()),
            ("win_w", self.win_w.to_string()),
            ("win_h", self.win_h.to_string()),
            ("maximized", b(self.maximized).into()),
            ("autosave", self.autosave.to_string()),
            ("loop", b(self.loop_play).into()),
            ("follow", b(self.follow).into()),
            ("still_secs", format!("{}", self.still_secs)),
            ("text_secs", format!("{}", self.text_secs)),
            ("trans_secs", format!("{}", self.trans_secs)),
            ("trans_v", self.trans_v.clone()),
            ("trans_a", self.trans_a.clone()),
            ("fill", b(self.fill).into()),
            ("proxy_mode", self.proxy_mode.to_string()),
            ("use_proxies", b(self.use_proxies).into()),
            ("auto_res", b(self.auto_res).into()),
            ("check_updates", b(self.check_updates).into()),
        ];
        let mut text: String = lines.iter().map(|(k, v)| format!("{k}={v}\r\n")).collect();
        for r in &self.recent {
            text += &format!("recent={r}\r\n");
        }
        for f in &self.fav {
            text += &format!("fav={f}\r\n");
        }
        for f in &self.lib_fold {
            text += &format!("fold={f}\r\n");
        }
        let _ = std::fs::write(p, text);
    }
}

pub struct Project {
    pub media: Vec<PathBuf>,
    /// Bin names, and each media's bin (0 = none, k = `bins[k - 1]`).
    pub bins: Vec<String>,
    pub media_bin: Vec<usize>,
    pub clips: Vec<Clip>,
    pub markers: Vec<i64>,
    /// Sequence size and frame rate; None = taken from the first clip added.
    pub seq: Option<(u32, u32, u32)>,
    pub tracks: Vec<TrackInfo>,
}

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('|', "\\p").replace('\n', "\\n").replace('\r', "")
}

fn unesc(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('p') => out.push('|'),
                Some('n') => out.push('\n'),
                Some(o) => out.push(o),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn save_project(path: &Path, p: &Project) -> Result<()> {
    let mut s = String::from("mcut 4\r\n");
    if let Some((w, h, fps)) = p.seq {
        s += &format!("seq={w}|{h}|{fps}\r\n");
    }
    for t in &p.tracks {
        s += &format!("track={}|{}|{}|{}|{}\r\n", (t.kind == TrackKind::Audio) as u8, t.off as u8, t.locked as u8, t.solo as u8, t.height);
    }
    for m in &p.media {
        s += &format!("media={}\r\n", m.display());
    }
    for b in &p.bins {
        s += &format!("bin={}\r\n", esc(b));
    }
    for (i, b) in p.media_bin.iter().enumerate().filter(|(_, b)| **b > 0) {
        s += &format!("mediabin={i}|{b}\r\n");
    }
    for c in &p.clips {
        s += &format!(
            "clip={}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}\r\n",
            c.track,
            c.media,
            c.start,
            c.src_in,
            c.src_out,
            c.speed,
            c.volume.v,
            c.fade_in,
            c.fade_out,
            c.bright.v,
            c.contrast.v,
            c.sat.v,
            c.muted as u8,
            c.fill as u8,
            1,
            0,
            c.text_pos,
            c.link,
            esc(&c.text)
        );
        // Version 3: Motion / Opacity, effects, time remapping and the transition follow
        // their clip.
        s += &effect_lines(c, true);
    }
    for m in &p.markers {
        s += &format!("marker={m}\r\n");
    }
    std::fs::write(path, s).with_context(|| format!("write {}", path.display()))
}

pub fn load_project(path: &Path) -> Result<Project> {
    let text = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let Some(ver) = text.strip_prefix("mcut ").and_then(|r| r.lines().next()).and_then(|v| v.trim().parse::<u32>().ok()) else {
        bail!("not an mCut project");
    };
    let mut p = Project { media: Vec::new(), bins: Vec::new(), media_bin: Vec::new(), clips: Vec::new(), markers: Vec::new(), seq: None, tracks: Vec::new() };
    let mut id = 0;
    let mut max_link = 0;
    // Whether the last clip line was kept (its motion / fx / trans lines follow it).
    let mut last_ok = false;
    for line in text.lines().skip(1) {
        let Some((k, v)) = line.split_once('=') else { continue };
        match k {
            // Before version 4: one of four shapes, always 30 fps.
            "aspect" if p.seq.is_none() => {
                p.seq = Some(match v.trim().parse::<usize>().unwrap_or(0) {
                    1 => (1080, 1920, 30),
                    2 => (1080, 1080, 30),
                    3 => (1080, 1350, 30),
                    _ => (1920, 1080, 30),
                })
            }
            "seq" => {
                let f: Vec<u32> = v.split('|').filter_map(|x| x.trim().parse().ok()).collect();
                if f.len() == 3 && f[0] >= 16 && f[1] >= 16 && f[2] > 0 {
                    p.seq = Some((f[0].min(8192) & !1, f[1].min(8192) & !1, f[2].min(240)));
                }
            }
            "media" => p.media.push(PathBuf::from(v)),
            "bin" => p.bins.push(unesc(v)),
            "mediabin" => {
                if let Some((i, b)) = v.split_once('|').and_then(|(i, b)| Some((i.trim().parse::<usize>().ok()?, b.trim().parse::<usize>().ok()?))) {
                    if i < 100_000 {
                        if p.media_bin.len() <= i {
                            p.media_bin.resize(i + 1, 0);
                        }
                        p.media_bin[i] = b;
                    }
                }
            }
            "marker" => p.markers.extend(v.trim().parse::<i64>().ok()),
            "track" => {
                let f: Vec<f32> = v.split('|').map(|x| x.trim().parse().unwrap_or(0.0)).collect();
                if f.len() >= 5 {
                    let mut t = TrackInfo::new(if f[0] != 0.0 { TrackKind::Audio } else { TrackKind::Video });
                    t.off = f[1] != 0.0;
                    t.locked = f[2] != 0.0;
                    t.solo = f[3] != 0.0;
                    t.height = f[4].clamp(24.0, 400.0);
                    p.tracks.push(t);
                }
            }
            "clip" => {
                let fields = if ver >= 2 { 19 } else { 18 };
                let f: Vec<&str> = v.splitn(fields, '|').collect();
                if f.len() < fields {
                    continue;
                }
                let n = |i: usize| f[i].parse::<f64>().unwrap_or(0.0);
                id += 1;
                let mut c = Clip::new(id, n(0) as usize, n(1) as usize, n(2) as i64, n(3) as i64, n(4) as i64);
                c.speed = (n(5) as f32).clamp(0.1, 10.0);
                c.volume = Param::new(n(6) as f32);
                c.fade_in = n(7) as f32;
                c.fade_out = n(8) as f32;
                c.bright = Param::new(n(9) as f32);
                c.contrast = Param::new(n(10) as f32);
                c.sat = Param::new(n(11) as f32);
                c.muted = n(12) != 0.0;
                c.fill = n(13) != 0.0;
                // Old size / colour presets; a style line (version 4) replaces them.
                c.style = crate::model::TextStyle::legacy(n(14) as u8, n(15) as u8);
                c.text_pos = n(16) as u8;
                if ver >= 2 {
                    c.link = n(17) as u32;
                    c.text = unesc(f[18]);
                } else {
                    c.text = unesc(f[17]);
                }
                max_link = max_link.max(c.link);
                if c.media == crate::model::GEN {
                    c.drawn = Some(crate::model::Gen::new(0, 0.0));
                }
                last_ok = c.src_out > c.src_in;
                if last_ok {
                    p.clips.push(c);
                }
            }
            "motion" | "fx" | "trans" | "remap" | "look" | "gen" | "style" if last_ok => {
                let Some(c) = p.clips.last_mut() else { continue };
                effect_line(c, k, v);
            }
            _ => {}
        }
    }
    finish_load(p, ver, id, max_link)
}

/// The Motion / effects / remap (and with `trans`, transition) lines of a clip.
fn effect_lines(c: &Clip, trans: bool) -> String {
    let mut s = String::new();
    let m = &c.motion;
    if *m != Motion::default() {
        s += &format!("motion={}|{}|{}|{}|{}|{}|{}|{}\r\n", m.blend, m.x.encode(), m.y.encode(), m.scale.encode(), m.rot.encode(), m.opacity.encode(), m.sw.encode(), m.sh.encode());
    }
    for f in &c.fx {
        let ps: Vec<String> = f.params.iter().map(|p| p.encode()).collect();
        s += &format!("fx={}|{}|{}\r\n", esc(&f.name), f.on as u8, ps.join("|"));
    }
    if c.remapped() {
        s += &format!("remap={}\r\n", c.remap.encode());
    }
    if c.is_title() {
        let st = &c.style;
        let b = |x: bool| x as u8;
        s += &format!(
            "style={}|{}|{}|{}|{}|{}|{:06X}|{}|{}|{}|{}|{:06X}|{}|{:06X}|{}|{}|{}|{}|{}|{:06X}|{}|{}|{}\r\n",
            esc(&st.font),
            st.size.encode(),
            b(st.bold),
            b(st.italic),
            b(st.underline),
            st.align,
            st.color,
            st.tracking.encode(),
            st.leading.encode(),
            b(st.outline),
            st.outline_w.encode(),
            st.outline_color,
            b(st.shadow),
            st.shadow_color,
            st.shadow_opacity.encode(),
            st.shadow_dist.encode(),
            st.shadow_angle.encode(),
            st.shadow_blur.encode(),
            b(st.bg),
            st.bg_color,
            st.bg_opacity.encode(),
            st.bg_pad.encode(),
            st.bg_round.encode()
        );
    }
    if let Some(g) = &c.drawn {
        s += &format!("gen={}|#{:06X}|{}|{}|{}|{}|{}|{}\r\n", g.shape, g.color, g.w.encode(), g.h.encode(), g.soft.encode(), g.round.encode(), g.mode, g.blur.encode());
    }
    // Keyframes of volume, brightness, contrast, saturation (the plain values are on the clip line).
    if [&c.volume, &c.bright, &c.contrast, &c.sat].iter().any(|p| p.animated()) {
        s += &format!("look={}|{}|{}|{}\r\n", c.volume.encode(), c.bright.encode(), c.contrast.encode(), c.sat.encode());
    }
    if let (true, Some(t)) = (trans, &c.tin) {
        let ps: Vec<String> = t.params.iter().map(|v| v.to_string()).collect();
        s += &format!("trans={}|{}|{}|{}\r\n", esc(&t.name), t.dur, t.align, ps.join("|"));
    }
    s
}

/// Read one Motion / effect / remap / transition line into a clip.
fn effect_line(c: &mut Clip, k: &str, v: &str) {
    let f: Vec<&str> = v.split('|').collect();
    match k {
        "motion" if f.len() >= 6 => {
            c.motion = Motion {
                blend: f[0].trim().parse::<u8>().unwrap_or(0).min(4),
                x: Param::decode(f[1]),
                y: Param::decode(f[2]),
                scale: Param::decode(f[3]),
                rot: Param::decode(f[4]),
                opacity: Param::decode(f[5]),
                // (Older projects have no stretch.)
                sw: f.get(6).map_or(Param::new(100.0), |v| Param::decode(v)),
                sh: f.get(7).map_or(Param::new(100.0), |v| Param::decode(v)),
            };
        }
        "fx" if f.len() >= 2 => {
            c.fx.push(FxInst { name: unesc(f[0]), on: f[1].trim() != "0", params: f[2..].iter().filter(|x| !x.is_empty()).map(|x| Param::decode(x)).collect() });
        }
        "trans" if f.len() >= 3 => {
            c.tin = Some(Trans {
                name: unesc(f[0]),
                dur: f[1].trim().parse().unwrap_or(crate::model::HNS),
                align: f[2].trim().parse::<u8>().unwrap_or(0).min(2),
                params: f[3..].iter().filter_map(|x| x.trim().parse().ok()).collect(),
            });
        }
        "remap" => c.remap = Param::decode(v),
        "style" if f.len() >= 23 => {
            let hex = |x: &str| u32::from_str_radix(x.trim(), 16).unwrap_or(0) & 0xFFFFFF;
            let on = |x: &str| x.trim() == "1";
            c.style = crate::model::TextStyle {
                font: unesc(f[0]),
                size: Param::decode(f[1]),
                bold: on(f[2]),
                italic: on(f[3]),
                underline: on(f[4]),
                align: f[5].trim().parse::<u8>().unwrap_or(1).min(2),
                color: hex(f[6]),
                tracking: Param::decode(f[7]),
                leading: Param::decode(f[8]),
                outline: on(f[9]),
                outline_w: Param::decode(f[10]),
                outline_color: hex(f[11]),
                shadow: on(f[12]),
                shadow_color: hex(f[13]),
                shadow_opacity: Param::decode(f[14]),
                shadow_dist: Param::decode(f[15]),
                shadow_angle: Param::decode(f[16]),
                shadow_blur: Param::decode(f[17]),
                bg: on(f[18]),
                bg_color: hex(f[19]),
                bg_opacity: Param::decode(f[20]),
                bg_pad: Param::decode(f[21]),
                bg_round: Param::decode(f[22]),
            };
        }
        "gen" if f.len() >= 6 => {
            c.drawn = Some(crate::model::Gen {
                shape: f[0].trim().parse::<u8>().unwrap_or(0).min(2),
                color: match f[1].trim().strip_prefix('#') {
                    Some(h) => u32::from_str_radix(h, 16).unwrap_or(0) & 0xFFFFFF,
                    // Old projects: an index into the colour list.
                    None => crate::model::GEN_COLORS[f[1].trim().parse::<usize>().unwrap_or(0) % crate::model::GEN_COLORS.len()],
                },
                w: Param::decode(f[2]),
                h: Param::decode(f[3]),
                soft: Param::decode(f[4]),
                round: Param::decode(f[5]),
                mode: f.get(6).and_then(|x| x.trim().parse::<u8>().ok()).unwrap_or(0).min(1),
                blur: f.get(7).map_or(Param::new(30.0), |x| Param::decode(x)),
            })
        }
        "look" if f.len() == 4 => {
            c.volume = Param::decode(f[0]);
            c.bright = Param::decode(f[1]);
            c.contrast = Param::decode(f[2]);
            c.sat = Param::decode(f[3]);
        }
        _ => {}
    }
}

fn finish_load(mut p: Project, ver: u32, mut id: u32, mut max_link: u32) -> Result<Project> {
    let nb = p.bins.len();
    for b in p.media_bin.iter_mut() {
        if *b > nb {
            *b = 0;
        }
    }
    if p.tracks.is_empty() {
        p.tracks = default_tracks();
    }
    if ver < 2 {
        // Version 1 had a Text, a Video and an Audio track, and video clips played their
        // own sound: map to V2 / V1 / A1 and give each video clip a linked sound clip.
        let mut extra = Vec::new();
        for c in p.clips.iter_mut() {
            let old = c.track;
            c.track = match old {
                0 => 1,
                1 => 0,
                _ => 2,
            };
            if old == 1 && !c.is_title() {
                id += 1;
                max_link += 1;
                c.link = max_link;
                let mut a = c.clone();
                a.id = id;
                a.track = 2;
                extra.push(a);
            }
        }
        p.clips.extend(extra);
    }
    let n = p.tracks.len();
    p.clips.retain(|c| c.track < n);
    Ok(p)
}

// ------------------------------------------------------------------ recent projects

/// What the start window shows about a recent project.
pub struct RecentInfo {
    pub path: PathBuf,
    pub exists: bool,
    pub modified: Option<std::time::SystemTime>,
    /// Sequence format (w, h, fps), if set.
    pub seq: Option<(u32, u32, u32)>,
    pub clips: usize,
}

/// A quick look at a project file (no media loaded).
pub fn recent_info(path: &Path) -> RecentInfo {
    let meta = std::fs::metadata(path).ok();
    let mut info = RecentInfo { path: path.to_path_buf(), exists: meta.is_some(), modified: meta.and_then(|m| m.modified().ok()), seq: None, clips: 0 };
    if let Ok(text) = std::fs::read_to_string(path) {
        for line in text.lines() {
            if line.starts_with("clip=") {
                info.clips += 1;
            } else if let Some(v) = line.strip_prefix("seq=") {
                let f: Vec<u32> = v.split('|').filter_map(|x| x.trim().parse().ok()).collect();
                if f.len() == 3 {
                    info.seq = Some((f[0], f[1], f[2]));
                }
            }
        }
    }
    info
}

/// `Documents\mCut Projects`, where new projects go unless another folder is chosen.
pub fn default_project_dir() -> PathBuf {
    std::env::var_os("USERPROFILE").map(|u| PathBuf::from(u).join("Documents").join("mCut Projects")).unwrap_or_else(|| PathBuf::from("."))
}

/// A file name in `dir` for project `name` that isn't taken yet.
pub fn free_project_path(dir: &Path, name: &str) -> PathBuf {
    let clean: String = name.chars().map(|c| if r#"\/:*?"<>|"#.contains(c) { '-' } else { c }).collect();
    let clean = if clean.trim().is_empty() { "Untitled".to_string() } else { clean.trim().to_string() };
    let mut p = dir.join(format!("{clean}.mcut"));
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{clean} {n}.mcut"));
        n += 1;
    }
    p
}

// ------------------------------------------------------------------ shortcuts

fn keys_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("mCut").join("keys.ini"))
}

/// Changed keyboard shortcuts: (action id, keys like "Ctrl+K, Ctrl+B"; empty = none).
pub fn load_keys() -> Vec<(String, String)> {
    let Some(text) = keys_path().and_then(|p| std::fs::read_to_string(p).ok()) else { return Vec::new() };
    text.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect()
}

pub fn save_keys(lines: &[(String, String)]) {
    let Some(p) = keys_path() else { return };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut s = String::from("; mCut keyboard shortcuts (only the ones changed from the defaults)\r\n");
    for (k, v) in lines {
        s += &format!("{k}={v}\r\n");
    }
    let _ = std::fs::write(p, s);
}

// ------------------------------------------------------------------ presets

/// `%APPDATA%\mCut\presets`: one `.txt` file per preset (Motion and effects of a clip,
/// in the project file's format), named after the file.
pub fn presets_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("mCut").join("presets"))
}

pub struct Preset {
    pub name: String,
    pub path: PathBuf,
    /// A clip carrying the preset's Motion, effects and time remapping.
    pub clip: Clip,
}

/// Save a clip's Motion, effects and time remapping as a preset; returns its name.
pub fn save_preset(c: &Clip, name: &str) -> Result<String> {
    let dir = presets_dir().context("no APPDATA folder")?;
    std::fs::create_dir_all(&dir)?;
    let clean: String = name.chars().map(|ch| if r#"\/:*?"<>|"#.contains(ch) { '-' } else { ch }).collect();
    let mut stem = clean.trim().to_string();
    let mut n = 2;
    while dir.join(format!("{stem}.txt")).exists() {
        stem = format!("{} {n}", clean.trim());
        n += 1;
    }
    let path = dir.join(format!("{stem}.txt"));
    std::fs::write(&path, format!("mcut preset 1\r\n{}", effect_lines(c, false))).with_context(|| format!("write {}", path.display()))?;
    Ok(stem)
}

pub fn load_presets() -> Vec<Preset> {
    let Some(dir) = presets_dir() else { return Vec::new() };
    let mut v: Vec<Preset> = std::fs::read_dir(&dir)
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("txt"))).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|path| {
            let text = std::fs::read_to_string(&path).ok()?;
            if !text.starts_with("mcut preset") {
                return None;
            }
            let mut clip = Clip::new(0, 0, 0, 0, 0, 1);
            for line in text.lines().skip(1) {
                if let Some((k, val)) = line.split_once('=') {
                    effect_line(&mut clip, k, val);
                }
            }
            let name = path.file_stem()?.to_string_lossy().into_owned();
            Some(Preset { name, path, clip })
        })
        .collect();
    v.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_round_trip() {
        let mut c = Clip::new(1, 1, crate::model::TITLE, 5, 0, 30_000_000);
        c.text = "Hi | there\nline 2 \\ end".into();
        c.style.font = "Comic | Sans".into();
        c.style.italic = true;
        c.style.shadow = true;
        c.style.bg_color = 0x12AB34;
        c.style.size = Param::decode("80~0:40:2~10000000:120:0");
        let mut v = Clip::new(2, 0, 0, 0, 0, 10);
        v.link = 3;
        let mut tracks = default_tracks();
        tracks[3].solo = true;
        tracks[0].height = 90.0;
        let p = Project { media: vec![PathBuf::from("C:\\a b\\c.mp4")], bins: vec!["B-roll | 1".into()], media_bin: vec![1], clips: vec![c.clone(), v], markers: vec![42], seq: Some((1080, 1920, 25)), tracks: tracks.clone() };
        let path = std::env::temp_dir().join("mcut-test.mcut");
        save_project(&path, &p).unwrap();
        let q = load_project(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(q.media, p.media);
        assert_eq!(q.bins, p.bins);
        assert_eq!(q.media_bin, vec![1]);
        assert_eq!(q.markers, vec![42]);
        assert_eq!(q.seq, Some((1080, 1920, 25)));
        assert_eq!(q.tracks, tracks);
        assert_eq!(q.clips[0].text, c.text);
        assert_eq!(q.clips[0].style, c.style);
        assert_eq!(q.clips[0].src_out, c.src_out);
        assert_eq!(q.clips[1].link, 3);
    }

    #[test]
    fn project_keeps_effects_and_keyframes() {
        use crate::effects::{Ease, Key};
        let mut c = Clip::new(1, 0, 0, 0, 0, 50_000_000);
        c.motion.blend = 3;
        let mut k0 = Key::new(0, 50.0, Ease::Bezier);
        k0.out_h = [0.25, 30.0];
        let mut k1 = Key::new(20_000_000, 120.0, Ease::Hold);
        k1.in_h = [0.5, -12.5];
        c.motion.scale = Param { v: 100.0, keys: vec![k0, k1, Key::new(30_000_000, 80.0, Ease::Ease)] };
        c.motion.x.v = -0.25;
        c.motion.sw.v = 140.0;
        c.fx.push(FxInst { name: "Gaussian | Blur".into(), on: false, params: vec![Param::new(12.5), Param::decode("1~5:2:0")] });
        c.tin = Some(Trans { name: "Wipe".into(), dur: 7_000_000, align: 2, params: vec![1.0, 30.0] });
        let p = Project { media: vec![PathBuf::from("C:\\v.mp4")], bins: vec![], media_bin: vec![], clips: vec![c.clone()], markers: vec![], seq: None, tracks: default_tracks() };
        let path = std::env::temp_dir().join("mcut-test-fx.mcut");
        save_project(&path, &p).unwrap();
        let q = load_project(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(q.clips[0].motion, c.motion);
        assert_eq!(q.clips[0].fx, c.fx);
        assert_eq!(q.clips[0].tin, c.tin);
    }

    #[test]
    fn remap_round_trip() {
        let mut c = Clip::new(1, 0, 0, 0, 0, 50_000_000);
        c.remap = Param::decode("100~0:100:2~10000000:250:0");
        c.volume = Param::decode("1~0:0:0~20000000:1.5:2");
        c.sat.v = 0.5;
        c.media = crate::model::GEN;
        c.drawn = Some(crate::model::Gen { shape: 2, color: 0x12AB34, w: Param::decode("40~0:20:2~5000:60:0"), h: Param::new(30.0), soft: Param::new(12.0), round: Param::new(0.0), mode: 1, blur: Param::decode("25~0:10:0") });
        let p = Project { media: vec![PathBuf::from("C:\\v.mp4")], bins: vec![], media_bin: vec![], clips: vec![c.clone()], markers: vec![], seq: None, tracks: default_tracks() };
        let path = std::env::temp_dir().join("mcut-test-remap.mcut");
        save_project(&path, &p).unwrap();
        let q = load_project(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(q.clips[0].remap, c.remap);
        assert_eq!(q.clips[0].volume, c.volume);
        assert_eq!(q.clips[0].sat, c.sat);
        assert_eq!(q.clips[0].drawn, c.drawn);
    }

    #[test]
    fn opens_version_1_projects() {
        let path = std::env::temp_dir().join("mcut-test-v1.mcut");
        let v1 = "mcut 1\r\nmedia=C:\\x.mp4\r\nclip=1|0|0|0|50000000|1|1|0|0|0|1|1|0|0|1|0|2|\r\nclip=0|18446744073709551615|0|0|30000000|1|1|0|0|0|1|1|0|0|1|0|2|Hi\r\n";
        std::fs::write(&path, v1).unwrap();
        let q = load_project(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(q.clips.len(), 3);
        let video = q.clips.iter().find(|c| c.track == 0).unwrap();
        let sound = q.clips.iter().find(|c| c.track == 2).unwrap();
        assert!(video.link != 0 && video.link == sound.link);
        assert!(q.clips.iter().any(|c| c.track == 1 && c.is_title() && c.text == "Hi"));
    }
}
