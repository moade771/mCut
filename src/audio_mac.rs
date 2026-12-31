//! Sound during playback on macOS: CoreAudio `AudioQueue` (48 kHz stereo 16-bit PCM)
//! fed by `render::mix` with hardware sample-clock synchronization and stereo peak meters.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::media::RATE;
use crate::model::{HNS, Timeline};

static METER: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];

pub fn take_peaks() -> [f32; 2] {
    [METER[0].swap(0, Ordering::Relaxed) as f32 / 32768.0, METER[1].swap(0, Ordering::Relaxed) as f32 / 32768.0]
}

unsafe extern "C" {
    fn mcut_audio_open(cb: extern "C" fn(*mut c_void, *mut i16, u32), user_ctx: *mut c_void) -> *mut c_void;
    fn mcut_audio_start(ptr: *mut c_void) -> i32;
    fn mcut_audio_stop(ptr: *mut c_void);
    fn mcut_audio_played_frames(ptr: *mut c_void) -> i64;
    fn mcut_audio_close(ptr: *mut c_void);
}

#[derive(Default)]
struct State {
    tl: Option<Arc<Timeline>>,
    play: Option<i64>,
    turn: u64,
    heard: Option<(i64, Instant)>,
    failed: bool,
    quit: bool,
}

struct FillCtx {
    tl: Mutex<Option<Arc<Timeline>>>,
    pos: Mutex<i64>,
    tmp: Mutex<Vec<i16>>,
}

extern "C" fn audio_fill_cb(user_ctx: *mut c_void, out_pcm: *mut i16, frame_count: u32) {
    if user_ctx.is_null() || out_pcm.is_null() || frame_count == 0 {
        return;
    }
    let ctx = unsafe { &*(user_ctx as *const FillCtx) };
    let out = unsafe { std::slice::from_raw_parts_mut(out_pcm, frame_count as usize * 2) };
    let tl = ctx.tl.lock().unwrap().clone();
    if let Some(tl) = tl {
        let mut pos = ctx.pos.lock().unwrap();
        let mut tmp = ctx.tmp.lock().unwrap();
        crate::render::mix(&tl, *pos, out, &mut tmp);
        *pos += frame_count as i64;
        for ch in 0..2 {
            let peak = out.iter().skip(ch).step_by(2).map(|v| v.unsigned_abs() as u32).max().unwrap_or(0);
            METER[ch].fetch_max(peak, Ordering::Relaxed);
        }
    } else {
        out.fill(0);
    }
}

pub struct AudioOut {
    s: Arc<(Mutex<State>, Condvar)>,
}

impl AudioOut {
    pub fn open() -> AudioOut {
        let s = Arc::new((Mutex::new(State::default()), Condvar::new()));
        let s2 = s.clone();
        let _ = std::thread::Builder::new().name("audio-out".into()).spawn(move || run(&s2));
        AudioOut { s }
    }

    pub fn play(&self, tl: Arc<Timeline>, t: i64) {
        self.set(|st| (st.tl, st.play) = (Some(tl), Some(t)));
    }

    pub fn stop(&self) {
        self.set(|st| (st.tl, st.play) = (None, None));
    }

    fn set(&self, f: impl FnOnce(&mut State)) {
        let mut st = self.s.0.lock().unwrap();
        f(&mut st);
        st.turn += 1;
        (st.heard, st.failed) = (None, false);
        drop(st);
        self.s.1.notify_all();
    }

    pub fn set_timeline(&self, tl: Arc<Timeline>) {
        let mut st = self.s.0.lock().unwrap();
        if st.play.is_some() {
            st.tl = Some(tl);
        }
    }

    pub fn clock(&self) -> Option<i64> {
        let st = self.s.0.lock().unwrap();
        st.heard.map(|(t, at)| t + (at.elapsed().as_nanos() / 100).min(HNS as u128) as i64)
    }

    pub fn wait(&self) -> bool {
        let until = Instant::now() + Duration::from_millis(600);
        let mut st = self.s.0.lock().unwrap();
        while st.heard.is_none() && !st.failed {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            st = self.s.1.wait_timeout(st, left).unwrap().0;
        }
        st.heard.is_some()
    }
}

impl Drop for AudioOut {
    fn drop(&mut self) {
        self.set(|st| (st.tl, st.play, st.quit) = (None, None, true));
    }
}

fn run(s: &(Mutex<State>, Condvar)) {
    let fill = Box::new(FillCtx {
        tl: Mutex::new(None),
        pos: Mutex::new(0),
        tmp: Mutex::new(Vec::new()),
    });
    let fill_ptr = &*fill as *const FillCtx as *mut c_void;
    let mut aq = unsafe { mcut_audio_open(audio_fill_cb, fill_ptr) };
    let mut seen = 0;

    loop {
        let (turn, from, tl) = {
            let mut st = s.0.lock().unwrap();
            loop {
                if st.quit {
                    if !aq.is_null() {
                        unsafe { mcut_audio_close(aq) };
                    }
                    return;
                }
                if st.turn != seen {
                    seen = st.turn;
                    if let (Some(t), Some(tl)) = (st.play, st.tl.clone()) {
                        break (seen, t, tl);
                    }
                }
                st = s.1.wait(st).unwrap();
            }
        };

        if aq.is_null() {
            aq = unsafe { mcut_audio_open(audio_fill_cb, fill_ptr) };
        }
        if aq.is_null() {
            let mut st = s.0.lock().unwrap();
            if st.turn == turn {
                (st.heard, st.failed) = (None, true);
            }
            drop(st);
            s.1.notify_all();
            continue;
        }

        let start_frame = (from as i128 * RATE as i128 / HNS as i128) as i64;
        *fill.pos.lock().unwrap() = start_frame;
        *fill.tl.lock().unwrap() = Some(tl);

        if unsafe { mcut_audio_start(aq) } != 0 {
            unsafe { mcut_audio_close(aq) };
            aq = std::ptr::null_mut();
            let mut st = s.0.lock().unwrap();
            if st.turn == turn {
                (st.heard, st.failed) = (None, true);
            }
            drop(st);
            s.1.notify_all();
            continue;
        }

        loop {
            let cur_tl = {
                let st = s.0.lock().unwrap();
                st.tl.clone().filter(|_| st.turn == turn)
            };
            let Some(tl) = cur_tl else { break };
            *fill.tl.lock().unwrap() = Some(tl);

            let frames = unsafe { mcut_audio_played_frames(aq) };
            if frames > 0 {
                let played_hns = (frames as i128 * HNS as i128 / RATE as i128) as i64;
                let mut st = s.0.lock().unwrap();
                if st.turn == turn {
                    let first = st.heard.is_none();
                    st.heard = Some((from + played_hns, Instant::now()));
                    if first {
                        s.1.notify_all();
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(if frames > 0 { 10 } else { 2 }));
        }

        unsafe { mcut_audio_stop(aq) };
        *fill.tl.lock().unwrap() = None;
    }
}
