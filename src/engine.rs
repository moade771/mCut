//! The preview thread: renders the frame under the playhead (when scrubbing, only the
//! latest position is rendered) and plays the timeline back in real time, with sound
//! at normal speed. It posts `WM_ENGINE_FRAME` to the window when a new frame is ready
//! (at most one message waiting at a time) and `WM_ENGINE_STOPPED` at the end.

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
use windows::core::PCWSTR;

use crate::audio_out::AudioOut;
use crate::model::{HNS, Timeline};
use crate::render::{Compositor, Decoders};

pub const WM_ENGINE_FRAME: u32 = WM_APP + 10;
pub const WM_ENGINE_STOPPED: u32 = WM_APP + 11;

pub enum Cmd {
    Timeline(Arc<Timeline>),
    /// Device-pixel size of the preview picture when paused (full quality).
    Size(u32, u32),
    /// Size while playing (the playback resolution; scaled up on screen).
    PlaySize(u32, u32),
    Seek(i64),
    /// Lower the playback resolution by itself when frames take too long.
    AutoRes(bool),
    /// Play from a time at a rate (negative = backwards).
    Play(i64, f32),
    Stop,
    Quit,
}

#[derive(Default)]
pub struct OutFrame {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

#[derive(Default)]
pub struct Shared {
    pub frame: Mutex<OutFrame>,
    pub pos: AtomicI64,
    pub playing: AtomicBool,
    /// A frame message is waiting in the window's queue.
    pub posted: AtomicBool,
    /// The preview is composited on the GPU.
    pub gpu: AtomicBool,
}

pub struct Engine {
    tx: Sender<Cmd>,
    pub shared: Arc<Shared>,
    th: Option<JoinHandle<()>>,
}

impl Engine {
    pub fn start(hwnd: HWND) -> Engine {
        let (tx, rx) = channel();
        let shared = Arc::new(Shared::default());
        let sh = shared.clone();
        let hw = hwnd.0 as isize;
        let th = std::thread::Builder::new().name("preview".into()).spawn(move || run(rx, sh, hw)).ok();
        Engine { tx, shared, th }
    }

    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Quit);
        if let Some(t) = self.th.take() {
            let _ = t.join();
        }
    }
}

struct Play {
    from: i64,
    /// When the clock started: None until the first frame is ready (pre-roll), so a
    /// slow start (opening a decoder, seeking) doesn't make the picture jump or the
    /// sound run ahead.
    at: Option<Instant>,
    rate: f32,
    /// Every how many frames one is shown, see `every`.
    every: u32,
}

/// Every how many frames of a `fps` timeline one is shown on a screen with `hz` pictures a
/// second: 120 a second on a 60 Hz screen would be twice the work for nothing to see.
/// (Up to 60 all are, an uneven rhythm would show more than what's saved.)
fn every(fps: u32, hz: u32) -> u32 {
    if fps <= 60 { 1 } else { fps.div_ceil(hz.max(60) + 1) }
}

/// How many pictures a second the screen with the window shows (60 if unknown).
fn refresh_rate(hwnd: HWND) -> u32 {
    unsafe {
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        let mut dm = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
        let ok = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi.monitorInfo).as_bool()
            && EnumDisplaySettingsW(PCWSTR(mi.szDevice.as_ptr()), ENUM_CURRENT_SETTINGS, &mut dm).as_bool();
        // (0 and 1 mean "the default")
        if ok && dm.dmDisplayFrequency > 1 { dm.dmDisplayFrequency } else { 60 }
    }
}

fn run(rx: Receiver<Cmd>, sh: Arc<Shared>, hwnd: isize) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let post = |msg: u32| unsafe {
        let _ = PostMessageW(Some(HWND(hwnd as *mut _)), msg, WPARAM(0), LPARAM(0));
    };
    let mut tl: Option<Arc<Timeline>> = None;
    let mut size = (0u32, 0u32);
    let mut play_size = (0u32, 0u32);
    let mut comp: Option<Compositor> = None;
    // A second renderer at the playback resolution, kept so starting playback is instant,
    // and the ones for other playback resolutions used lately (switching back to one
    // keeps its decoders).
    let mut comp_play: Option<Compositor> = None;
    let mut spare: Vec<Compositor> = Vec::new();
    let mut play: Option<Play> = None;
    let audio = AudioOut::open();
    // The sound is on (else the picture keeps its own time).
    let mut sounding = false;
    // The videos' decoders, shared by all the renderers.
    let mut dec = Decoders::default();
    let mut told = Instant::now();
    let mut want: Option<i64> = None;
    // A new still frame was shown: get ready for a step back once nothing happens.
    let mut rested = false;
    // Automatic playback resolution: each level is 1/1.4 the size of the one before.
    let mut auto = true;
    let mut fit = Fit::default();

    loop {
        let mut cmds = Vec::new();
        if play.is_some() || want.is_some() {
            while let Ok(c) = rx.try_recv() {
                cmds.push(c);
            }
        } else {
            let got = if rested { rx.recv_timeout(Duration::from_millis(250)) } else { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) };
            match got {
                Ok(c) => cmds.push(c),
                Err(RecvTimeoutError::Timeout) => {
                    rested = false;
                    if let (Some(c), Some(tl)) = (&mut comp, &tl) {
                        // The cuts coming up, for when it's played from here, then the
                        // frames before, for a step back.
                        c.swap(&mut dec);
                        c.prepare(tl, sh.pos.load(Ordering::Relaxed), 1.0);
                        c.idle();
                        c.swap(&mut dec);
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
            while let Ok(c) = rx.try_recv() {
                cmds.push(c);
            }
        }
        for c in cmds {
            match c {
                Cmd::Timeline(t) => {
                    audio.set_timeline(t.clone());
                    crate::focus::edited(&t);
                    crate::effects::prepare(&t);
                    tl = Some(t);
                    if play.is_none() {
                        want = Some(sh.pos.load(Ordering::Relaxed));
                    }
                }
                Cmd::Size(w, h) => {
                    if w == 0 {
                        dec = Decoders::default();
                    }
                    if (w, h) != size {
                        size = (w, h);
                        comp = None;
                        // (also rebuilt, e.g. after the GPU setting changed)
                        comp_play = None;
                        spare.clear();
                        want = Some(sh.pos.load(Ordering::Relaxed));
                    }
                }
                Cmd::PlaySize(w, h) => {
                    if (w, h) != play_size {
                        play_size = (w, h);
                        comp_play = None;
                        spare.clear();
                        fit = Fit::default();
                    }
                }
                Cmd::AutoRes(on) => {
                    auto = on;
                    fit = Fit::default();
                }
                Cmd::Seek(t) => {
                    sh.pos.store(t, Ordering::Relaxed);
                    if let Some(p) = &play {
                        let rate = p.rate;
                        audio.stop();
                        sounding = false;
                        play = Some(Play { from: t, at: None, rate, every: 1 });
                        fit.restart();
                    } else {
                        want = Some(t);
                        if let Some(c) = &mut comp {
                            c.swap(&mut dec);
                            c.hold();
                            c.swap(&mut dec);
                        }
                    }
                }
                Cmd::Play(t, rate) => {
                    crate::prof::event("play");
                    audio.stop();
                    sounding = false;
                    if let Some(c) = &mut comp {
                        c.swap(&mut dec);
                        c.hold();
                        c.swap(&mut dec);
                    }
                    play = Some(Play { from: t, at: None, rate, every: 1 });
                    fit.restart();
                    sh.playing.store(true, Ordering::Relaxed);
                    crate::proxy::set_paused(true);
                }
                Cmd::Stop => {
                    crate::prof::event("stop");
                    fit.settle();
                    play = None;
                    audio.stop();
                    sounding = false;
                    sh.playing.store(false, Ordering::Relaxed);
                    crate::proxy::set_paused(false);
                    // Back to the full-quality picture.
                    want = Some(sh.pos.load(Ordering::Relaxed));
                }
                Cmd::Quit => return,
            }
        }
        let Some(tlr) = tl.clone() else {
            want = None;
            continue;
        };
        if size.0 < 2 || size.1 < 2 {
            want = None;
            continue;
        }
        if comp.is_none() {
            crate::prof::event(&format!("new compositor {}x{}", size.0, size.1));
            comp = Compositor::new(size.0, size.1).map(|mut c| {
                c.preview = true;
                c
            });
            sh.gpu.store(comp.as_ref().is_some_and(|c| c.is_gpu()), Ordering::Relaxed);
        }
        let base = if play_size.0 >= 2 && play_size.1 >= 2 { play_size } else { size };
        let eff = if auto { fit.size(base) } else { base };
        let reduced = eff != size;
        if comp_play.as_ref().is_some_and(|c| (c.w, c.h) != eff) {
            spare.extend(comp_play.take());
            if spare.len() > 2 {
                spare.remove(0);
            }
        }
        if play.is_some() && reduced && comp_play.is_none() {
            comp_play = match spare.iter().position(|c| (c.w, c.h) == eff) {
                Some(i) => Some(spare.remove(i)),
                None => {
                    crate::prof::event(&format!("new play compositor {}x{}", eff.0, eff.1));
                    Compositor::new(eff.0, eff.1).map(|mut c| {
                        c.preview = true;
                        c
                    })
                }
            };
        }
        let cp = if play.is_some() && reduced { comp_play.as_mut() } else { comp.as_mut() };
        let Some(cp) = cp else {
            want = None;
            continue;
        };
        cp.base = size;
        if told.elapsed().as_millis() > 500 || want.is_some() {
            told = Instant::now();
            crate::focus::moved(&tlr, want.unwrap_or(sh.pos.load(Ordering::Relaxed)));
        }
        let publish = |cp: &mut Compositor, dec: &mut Decoders, t: i64| {
            let _t = crate::prof::time("engine.frame");
            let t0 = Instant::now();
            let (w, h) = (cp.w, cp.h);
            // At the very end show the last frame, not black.
            cp.swap(dec);
            cp.render(&tlr, t.min(tlr.end() - 1).max(0));
            cp.swap(dec);
            let px = cp.picture();
            {
                let mut f = sh.frame.lock().unwrap();
                f.w = w;
                f.h = h;
                f.data.clear();
                f.data.extend_from_slice(px);
            }
            if !sh.posted.swap(true, Ordering::AcqRel) {
                post(WM_ENGINE_FRAME);
            }
            crate::prof::event(&format!("frame t={:.3} {}x{} {:.1} ms", t as f64 / HNS as f64, w, h, t0.elapsed().as_secs_f64() * 1000.0));
        };
        if let Some(p) = &mut play {
            let Some(at) = p.at else {
                // Pre-roll: the first frame first, then start the clock and the sound.
                sh.pos.store(p.from, Ordering::Relaxed);
                p.every = every(tlr.fps, refresh_rate(HWND(hwnd as *mut _)));
                crate::proxy::set_seeking(true);
                publish(cp, &mut dec, p.from);
                crate::proxy::set_seeking(false);
                sounding = p.rate == 1.0 && crate::render::has_sound(&tlr);
                if sounding {
                    audio.play(tlr.clone(), p.from);
                    sounding = audio.wait();
                }
                // (the first sound was heard a moment ago)
                let late = audio.clock().filter(|_| sounding).map_or(0, |t| (t - p.from).max(0));
                p.at = Some(Instant::now() - Duration::from_nanos(late as u64 * 100));
                continue;
            };
            let began = Instant::now();
            // The frame that's due now, on the timeline's own frame times: an even rhythm,
            // however long the frame before took.
            let fps = tlr.fps.max(1) as f64 / p.every as f64;
            // The sound sets the time: it can't be sped up or slowed down without being
            // noticed, and its clock isn't exactly the PC's.
            let mut at = at;
            if let Some(heard) = audio.clock().filter(|_| sounding) {
                let ahead = p.from + (at.elapsed().as_nanos() / 100) as i64 - heard;
                let by = if ahead.abs() > HNS / 12 { ahead } else { ahead / 16 };
                crate::prof::event(&format!("picture ahead of sound by {:.1} ms", ahead as f64 / 10_000.0));
                let by100 = Duration::from_nanos(by.unsigned_abs() * 100);
                at = if by > 0 { at + by100 } else { at.checked_sub(by100).unwrap_or(at) };
                p.at = Some(at);
            }
            let due = (at.elapsed().as_secs_f64() * fps).floor();
            let t = p.from + (due / fps * p.rate as f64 * HNS as f64).round() as i64;
            let end = tlr.end();
            if (p.rate > 0.0 && t >= end) || (p.rate < 0.0 && t <= 0) {
                let t = t.clamp(0, end);
                play = None;
                audio.stop();
                sounding = false;
                sh.playing.store(false, Ordering::Relaxed);
                crate::proxy::set_paused(false);
                sh.pos.store(t, Ordering::Relaxed);
                publish(cp, &mut dec, t);
                post(WM_ENGINE_STOPPED);
                // Redraw the last frame at full quality.
                want = Some(t);
                continue;
            }
            sh.pos.store(t, Ordering::Relaxed);
            // (a hair later, so rounding never shows the frame before)
            publish(cp, &mut dec, t + HNS / 10_000);
            // Just started: let it get going before other places in the file are read,
            // unless the next cut is close.
            let lead = if at.elapsed().as_millis() < 700 { 0.3 } else { 1.0 };
            cp.swap(&mut dec);
            cp.prepare(&tlr, t, p.rate * lead);
            cp.swap(&mut dec);
            let frame = Duration::from_secs_f64(1.0 / fps);
            let spent = began.elapsed();
            crate::proxy::set_busy(spent.as_secs_f32(), frame.as_secs_f32());
            if auto && !cp.jumped {
                fit.measure(spent.as_secs_f32(), frame.as_secs_f32(), eff);
            }
            let next = at + Duration::from_secs_f64((due + 1.0) / fps);
            std::thread::sleep(next.saturating_duration_since(Instant::now()).max(Duration::from_millis(1)));
        } else if let Some(t) = want.take() {
            crate::proxy::set_seeking(true);
            publish(cp, &mut dec, t);
            crate::proxy::set_seeking(false);
            rested = true;
        }
    }
}

/// Picks the playback resolution from how long frames take: a step smaller once frames
/// have taken longer than they last for a second, a step bigger after a few seconds with
/// plenty of time left. A step that doesn't make frames faster (the decoder is the slow
/// part) is taken back, and a size that was too slow isn't tried again unless frames get
/// much faster. The level is kept between plays; the first frames of each play (opening
/// decoders, seeking) don't count.
#[derive(Default)]
struct Fit {
    level: u32,
    /// Frames measured since the last change / play, and their average time (s).
    n: u32,
    avg: f32,
    /// The average before the last step down (to see whether it helped).
    before: Option<f32>,
    /// Smaller doesn't help: stay at this level until the sizes change.
    stuck: bool,
    /// The level that was left for being too slow.
    slow: Option<u32>,
}

impl Fit {
    const STEP: f32 = 1.4;
    /// Frames ignored after a change or the start of a play.
    const WARM: u32 = 8;

    fn size(&self, base: (u32, u32)) -> (u32, u32) {
        if self.level == 0 {
            return base;
        }
        let k = Self::STEP.powi(self.level as i32);
        (((base.0 as f32 / k) as u32).max(2) & !1, ((base.1 as f32 / k) as u32).max(2) & !1)
    }

    fn change(&mut self, level: u32) {
        crate::prof::event(&format!("auto resolution level {} -> {level}", self.level));
        self.level = level;
        self.restart();
    }

    /// A new play (or seek while playing): measure afresh, keep the level.
    fn restart(&mut self) {
        self.n = 0;
        self.avg = 0.0;
    }

    /// Paused: keep the level for next time, but measure afresh.
    fn settle(&mut self) {
        self.restart();
        self.before = None;
    }

    fn measure(&mut self, spent: f32, frame: f32, cur: (u32, u32)) {
        self.n += 1;
        if self.n <= Self::WARM {
            return;
        }
        // One very slow frame (the PC busy with something else) counts as three.
        let spent = spent.min(frame * 3.0);
        self.avg = if self.n == Self::WARM + 1 { spent } else { self.avg * 0.95 + spent * 0.05 };
        let n = self.n - Self::WARM;
        if let Some(b) = self.before {
            if n < 30 {
                return;
            }
            self.before = None;
            if self.avg > b * 0.85 {
                // Smaller didn't help.
                self.stuck = true;
                self.slow = None;
                let l = self.level.saturating_sub(1);
                self.change(l);
                return;
            }
        }
        if n >= 30 && self.avg > frame * 0.9 && !self.stuck && cur.0 > 320 {
            self.before = Some(self.avg);
            self.slow = Some(self.level);
            let l = self.level + 1;
            self.change(l);
        } else if n >= 90 && self.level > 0 {
            let limit = if self.slow == Some(self.level - 1) { 0.15 } else { 0.3 };
            if self.avg < frame * limit {
                let l = self.level - 1;
                self.change(l);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Fit, every};

    #[test]
    fn shows_what_the_screen_can() {
        for (fps, hz, n) in [(120, 60, 2), (120, 59, 2), (120, 75, 2), (120, 119, 1), (120, 144, 1), (60, 60, 1), (60, 30, 1), (240, 60, 4), (30, 144, 1)] {
            assert_eq!(every(fps, hz), n, "{fps} fps at {hz} Hz");
        }
    }

    fn run(f: &mut Fit, frames: u32, cost: impl Fn((u32, u32)) -> f32) {
        for _ in 0..frames {
            let cur = f.size((1280, 720));
            f.measure(cost(cur), 1.0 / 30.0, cur);
        }
    }

    #[test]
    fn auto_resolution_steps_down_only_when_it_helps() {
        // Cost proportional to the picture's area: steps down until frames fit.
        let mut f = Fit::default();
        run(&mut f, 200, |(w, h)| (w * h) as f32 / (1280.0 * 720.0) * 0.08);
        let (w, _) = f.size((1280, 720));
        assert!(w < 1280 && f.level >= 2, "level {}", f.level);
        let area = |l: u32| 0.08 / 1.4f32.powi(2 * l as i32);
        assert!(area(f.level) <= 1.0 / 30.0 * 0.9 + 1e-3);
        // Plenty of time: back to full size.
        run(&mut f, 400, |_| 0.002);
        assert_eq!(f.level, 0);
        // Decoder-bound (the same cost at any size): one try, then it stays at full size.
        let mut f = Fit::default();
        run(&mut f, 300, |_| 0.06);
        assert_eq!(f.level, 0);
        assert!(f.stuck);
    }
}
