//! Getting the next clips ready before playback reaches them.
//!
//! At a cut the decoder has to jump, and it can only start at a key frame: recordings
//! often have one every few seconds, so up to hundreds of frames are decoded before the
//! first one can be shown. A second thread does that while the clip before is still
//! playing; at the cut the compositor just takes over the waiting decoder.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

use crate::media::VideoReader;

/// One clip start: the file, the decoded size and the time in the file.
#[derive(Clone, PartialEq, Debug)]
pub struct Want {
    pub path: PathBuf,
    pub size: (u32, u32),
    pub at: i64,
}

#[derive(Default)]
struct State {
    queue: VecDeque<Want>,
    /// What the thread is working on.
    now: Option<Want>,
    ready: Vec<(Want, VideoReader)>,
    /// Decoders that finished their clip, to be used again (opening one is slow).
    spare: Vec<(Want, VideoReader)>,
    quit: bool,
}

pub struct Ahead {
    s: Arc<(Mutex<State>, Condvar)>,
}

const MAX_SPARE: usize = 2;

impl Ahead {
    /// `keep`: decoded frames stay on the graphics chip.
    pub fn start(keep: bool) -> Ahead {
        let s = Arc::new((Mutex::new(State::default()), Condvar::new()));
        let s2 = s.clone();
        let _ = std::thread::Builder::new().name("ahead".into()).spawn(move || work(&s2, keep));
        Ahead { s }
    }

    /// The clip starts coming up, nearest first (true), and those just reached (false: kept
    /// if they're ready, but not started any more). Anything else that was ready is dropped.
    pub fn want(&self, list: &[(Want, bool)]) {
        let mut st = self.s.0.lock().unwrap();
        let st = &mut *st;
        let (keep, old): (Vec<_>, Vec<_>) = std::mem::take(&mut st.ready).into_iter().partition(|r| list.iter().any(|w| w.0 == r.0));
        st.ready = keep;
        for o in old {
            retire(st, o);
        }
        st.queue.clear();
        for (w, _) in list.iter().filter(|w| w.1) {
            if st.now.as_ref() != Some(w) && !st.ready.iter().any(|r| &r.0 == w) {
                st.queue.push_back(w.clone());
            }
        }
        if !st.queue.is_empty() {
            self.s.1.notify_all();
        }
    }

    /// The decoder waiting at `at` (or just being brought there), if there is one.
    /// With `wait`, for as long as it takes to get there.
    pub fn take(&self, path: &PathBuf, size: (u32, u32), at: i64, wait: bool) -> Option<VideoReader> {
        let fits = |w: &Want| &w.path == path && w.size == size && (w.at - at).abs() < crate::model::HNS / 2;
        let until = Instant::now() + Duration::from_secs(3);
        let mut st = self.s.0.lock().unwrap();
        loop {
            if let Some(i) = st.ready.iter().position(|r| fits(&r.0)) {
                return Some(st.ready.remove(i).1);
            }
            let left = until.saturating_duration_since(Instant::now());
            if !wait && st.now.as_ref().is_some_and(fits) {
                return None;
            }
            if !st.now.as_ref().is_some_and(fits) || left.is_zero() {
                // Not started yet: the caller seeks by itself.
                st.queue.retain(|w| !fits(w));
                return None;
            }
            st = self.s.1.wait_timeout(st, left).unwrap().0;
        }
    }

    /// Give back a decoder that isn't needed right now.
    pub fn give(&self, path: PathBuf, size: (u32, u32), r: VideoReader) {
        retire(&mut self.s.0.lock().unwrap(), (Want { path, size, at: 0 }, r));
    }
}

fn retire(st: &mut State, r: (Want, VideoReader)) {
    if st.spare.len() >= MAX_SPARE {
        st.spare.remove(0);
    }
    st.spare.push(r);
}

impl Drop for Ahead {
    fn drop(&mut self) {
        if let Ok(mut st) = self.s.0.lock() {
            st.quit = true;
            st.queue.clear();
            st.ready.clear();
            st.spare.clear();
        }
        self.s.1.notify_all();
    }
}

fn work(s: &(Mutex<State>, Condvar), keep: bool) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    loop {
        let (w, spare) = {
            let mut st = s.0.lock().unwrap();
            loop {
                if st.quit {
                    return;
                }
                if let Some(w) = st.queue.pop_front() {
                    st.now = Some(w.clone());
                    let i = st.spare.iter().position(|x| x.0.path == w.path && x.0.size == w.size);
                    break (w, i.map(|i| st.spare.remove(i).1));
                }
                st = s.1.wait(st).unwrap();
            }
        };
        let r = match spare {
            Some(r) => Ok(r),
            None => VideoReader::open_opts(&w.path, Some(w.size), keep),
        };
        let r = r.and_then(|mut r| r.frame_at(w.at).map(|f| f.is_some()).map(|ok| (r, ok)));
        let mut st = s.0.lock().unwrap();
        st.now = None;
        if let Ok((r, true)) = r {
            if !st.quit {
                st.ready.push((w, r));
            }
        }
        s.1.notify_all();
    }
}
