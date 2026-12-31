//! Stepping and playing backwards smoothly.
//!
//! Video can only be decoded forwards, from a key frame on, so showing the frame before
//! the current one means decoding everything since the last key frame again: easily 200
//! frames of a recording, for every single step. Here a second decoder does that once
//! and keeps the pictures it passes: the steps after that only pick one. It carries on
//! further back while there's time, so the pictures are there before they're needed.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::gpu::{Tex, copy_slice};
use crate::media::{Frame, VideoReader};
use crate::model::HNS;

/// Memory for kept pictures (shared by the videos on screen).
const BUDGET: usize = 256 << 20;
/// Videos kept at once.
const MOST: usize = 3;
/// Pictures made ready behind the playhead before anyone steps back.
const IDLE: usize = 30;
/// Going back at most this far from the frame before counts as stepping.
pub const STEP: i64 = HNS / 2;

/// A decoded picture: on the graphics chip or in memory.
#[derive(Clone)]
pub enum Kept {
    Tex(Arc<Tex>),
    Mem(Arc<Frame>),
}

/// It's the picture for source times `from..end`.
struct Shot {
    from: i64,
    end: i64,
    pic: Kept,
}

/// The kept pictures of one file at one size, by time.
struct Strip {
    path: PathBuf,
    size: (u32, u32),
    shots: Vec<Shot>,
    /// Where the playhead is, and how many pictures it wants behind it.
    at: i64,
    count: usize,
    /// Being filled, or waiting for it.
    due: bool,
}

impl Strip {
    fn find(&self, t: i64) -> Option<usize> {
        let i = self.shots.partition_point(|s| s.end <= t);
        self.shots.get(i).filter(|s| s.from <= t).map(|_| i)
    }

    /// How many pictures there are without a hole up to `t`, and where the first one starts.
    fn behind(&self, t: i64) -> Option<(usize, i64)> {
        let i = self.find(t)?;
        let mut k = i;
        // (time stamps are rounded: a tiny hole isn't one)
        while k > 0 && self.shots[k].from - self.shots[k - 1].end < HNS / 2000 {
            k -= 1;
        }
        Some((i - k, self.shots[k].from))
    }

    /// The next time to decode up to, if there aren't enough pictures yet.
    fn target(&self) -> Option<i64> {
        match self.behind(self.at) {
            None => Some(self.at),
            Some((n, from)) if n < self.count && from > 0 => Some(from - 1),
            _ => None,
        }
    }

    fn add(&mut self, s: Shot, cap: usize) {
        let i = self.shots.partition_point(|x| x.from < s.from);
        if self.shots.get(i).is_some_and(|x| x.from < s.end) || (i > 0 && self.shots[i - 1].end > s.from + HNS / 2000) {
            return; // there already
        }
        self.shots.insert(i, s);
        while self.shots.len() > cap {
            let after = self.shots.len() - self.shots.partition_point(|x| x.from <= self.at);
            if after > cap / 4 {
                self.shots.pop();
            } else {
                self.shots.remove(0);
            }
        }
    }
}

/// How many pictures of a size are kept.
fn cap(size: (u32, u32)) -> usize {
    (BUDGET / (size.0 as usize * size.1 as usize * 4).max(1)).clamp(24, 240)
}

#[derive(Default)]
struct State {
    strips: Vec<Strip>,
    quit: bool,
}

impl State {
    fn strip(&mut self, path: &Path, size: (u32, u32)) -> Option<&mut Strip> {
        self.strips.iter_mut().find(|s| s.size == size && s.path == path)
    }

    fn ask(&mut self, path: &Path, size: (u32, u32), at: i64, count: usize) {
        if self.strip(path, size).is_none() {
            if self.strips.len() >= MOST {
                self.strips.remove(0);
            }
            self.strips.push(Strip { path: path.to_path_buf(), size, shots: Vec::new(), at, count: 0, due: false });
        }
        let s = self.strip(path, size).unwrap();
        (s.at, s.count) = (at, count);
        s.due = s.target().is_some();
    }
}

pub struct Back {
    s: Arc<(Mutex<State>, Condvar)>,
}

impl Back {
    /// `keep`: pictures stay on the graphics chip.
    pub fn start(keep: bool) -> Back {
        let s = Arc::new((Mutex::new(State::default()), Condvar::new()));
        let s2 = s.clone();
        let _ = std::thread::Builder::new().name("back".into()).spawn(move || work(&s2, keep));
        Back { s }
    }

    /// The kept picture at `t`, if there is one.
    pub fn get(&self, path: &Path, size: (u32, u32), t: i64) -> Option<Kept> {
        let mut st = self.s.0.lock().unwrap();
        let s = st.strip(path, size)?;
        s.find(t).map(|i| s.shots[i].pic.clone())
    }

    /// The playhead stepped back to `t`: get more pictures before they run out.
    pub fn stepped(&self, path: &Path, size: (u32, u32), t: i64) {
        let full = cap(size) * 3 / 4;
        let mut st = self.s.0.lock().unwrap();
        // (not one at a time: each time costs a run from a key frame)
        let low = match st.strip(path, size).and_then(|s| s.behind(t)) {
            Some((n, from)) => n < full / 2 && from > 0,
            None => true,
        };
        if low {
            st.ask(path, size, t, full);
            self.s.1.notify_all();
        } else if let Some(s) = st.strip(path, size) {
            s.at = t;
        }
    }

    /// Wait for the picture at `t` (after `stepped`). None: it can't be had.
    pub fn wait(&self, path: &Path, size: (u32, u32), t: i64) -> Option<Kept> {
        let until = Instant::now() + Duration::from_secs(4);
        let mut st = self.s.0.lock().unwrap();
        loop {
            let s = st.strip(path, size)?;
            if let Some(i) = s.find(t) {
                return Some(s.shots[i].pic.clone());
            }
            let left = until.saturating_duration_since(Instant::now());
            if !s.due || left.is_zero() {
                return None;
            }
            st = self.s.1.wait_timeout(st, left).unwrap().0;
        }
    }

    /// The preview rests at `t`: have the last few pictures ready for a first step back.
    pub fn idle(&self, path: &Path, size: (u32, u32), t: i64) {
        self.s.0.lock().unwrap().ask(path, size, t, IDLE.min(cap(size) * 3 / 4));
        self.s.1.notify_all();
    }

    /// Something else needs the decoder now.
    pub fn hold(&self) {
        self.s.0.lock().unwrap().strips.iter_mut().for_each(|s| s.due = false);
    }
}

impl Drop for Back {
    fn drop(&mut self) {
        if let Ok(mut st) = self.s.0.lock() {
            st.quit = true;
            st.strips.clear();
        }
        self.s.1.notify_all();
    }
}

fn work(s: &(Mutex<State>, Condvar), keep: bool) {
    crate::platform::init_thread_media();
    let mut readers: Vec<(PathBuf, (u32, u32), VideoReader)> = Vec::new();
    loop {
        let (path, size, target) = {
            let mut st = s.0.lock().unwrap();
            loop {
                if st.quit {
                    return;
                }
                if let Some(x) = st.strips.iter().filter(|x| x.due).find_map(|x| Some((x.path.clone(), x.size, x.target()?))) {
                    break x;
                }
                st = s.1.wait(st).unwrap();
            }
        };
        let ok = fill(s, &mut readers, &path, size, target, keep);
        let mut st = s.0.lock().unwrap();
        if let Some(x) = st.strip(&path, size) {
            // Nothing new behind there: that's all there is.
            x.due &= ok && x.target().is_some_and(|t| t != target);
        }
        drop(st);
        s.1.notify_all();
    }
}

/// Decode from the key frame before `target` up to it, keeping the last pictures.
fn fill(s: &(Mutex<State>, Condvar), readers: &mut Vec<(PathBuf, (u32, u32), VideoReader)>, path: &Path, size: (u32, u32), target: i64, keep: bool) -> bool {
    let _t = crate::prof::time("back.fill");
    let i = match readers.iter().position(|r| r.1 == size && r.0 == path) {
        Some(i) => i,
        None => {
            let Ok(r) = VideoReader::open_opts(path, Some(size), keep) else { return false };
            if readers.len() >= MOST {
                readers.remove(0);
            }
            readers.push((path.to_path_buf(), size, r));
            readers.len() - 1
        }
    };
    let r = &mut readers[i].2;
    let cap = cap((r.w, r.h));
    let most = cap as i64 * 3 / 4;
    if r.start_at(target).is_err() {
        return false;
    }
    let mut before: Option<i64> = None; // where the picture before ended
    let mut last: Option<Shot> = None; // held back until it's known whether it's the last
    loop {
        // (those further back wouldn't be kept)
        let Ok(got) = r.advance(&|ts, d| ts + d * most > target) else { return false };
        let done = match got {
            Some((ts, d, shown)) => {
                let from = before.unwrap_or(ts.min(target)).min(ts);
                before = Some(ts + d);
                if let Some(x) = last.take() {
                    put(s, path, size, x, cap);
                }
                if shown {
                    let Some(pic) = picture(r) else { return false };
                    last = Some(Shot { from, end: ts + d, pic });
                }
                ts + d > target
            }
            None => {
                // Past the last frame: it stays.
                if let Some(x) = &mut last {
                    x.end = x.end.max(target + 1);
                }
                true
            }
        };
        if done {
            return last.take().is_some_and(|x| {
                put(s, path, size, x, cap);
                true
            });
        }
        let mut st = s.0.lock().unwrap();
        // Not wanted any more, or the playhead is somewhere else by now.
        if st.quit || !st.strip(path, size).is_some_and(|x| x.due && (x.target() == Some(target) || x.find(x.at).is_some())) {
            return true;
        }
    }
}

fn put(s: &(Mutex<State>, Condvar), path: &Path, size: (u32, u32), x: Shot, cap: usize) {
    let mut st = s.0.lock().unwrap();
    if let Some(strip) = st.strip(path, size) {
        strip.add(x, cap);
    }
    drop(st);
    s.1.notify_all();
}

/// A copy of the reader's current picture (the decoder uses its own again).
fn picture(r: &VideoReader) -> Option<Kept> {
    if let Some((tex, sub)) = r.gpu_texture() {
        let mut slot = None;
        #[cfg(windows)]
        unsafe {
            let dev = tex.GetDevice().ok()?;
            copy_slice(&dev, &dev.GetImmediateContext().ok()?, &mut slot, &tex, sub).ok()?;
        }
        #[cfg(target_os = "macos")]
        {
            let dev = crate::gpu::default_device()?;
            copy_slice(&dev, &mut slot, &tex, sub).ok()?;
        }
        return slot.map(|t| Kept::Tex(Arc::new(t)));
    }
    r.current().map(|f| Kept::Mem(Arc::new(f.clone())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot(k: i64) -> Shot {
        Shot { from: k * 100, end: k * 100 + 100, pic: Kept::Mem(Arc::new(Frame::default())) }
    }

    #[test]
    fn keeps_what_is_behind_the_playhead() {
        let mut s = Strip { path: PathBuf::new(), size: (2, 2), shots: Vec::new(), at: 5050, count: 6, due: true };
        assert_eq!(s.target(), Some(5050));
        for k in 45..60 {
            s.add(shot(k), 8);
        }
        // Two after the playhead at most, the rest before it.
        assert_eq!(s.shots.len(), 8);
        assert!(s.find(5050).is_some() && s.shots.iter().filter(|x| x.from > 5050).count() <= 2);
        assert_eq!(s.behind(5050).unwrap().1, s.shots[0].from);
        let (n, from) = s.behind(5050).unwrap();
        assert_eq!(s.target(), if n < 6 { Some(from - 1) } else { None });
        // The same picture again changes nothing.
        s.add(shot(50), 8);
        assert_eq!(s.shots.len(), 8);
        // Nothing before the start.
        let mut s = Strip { path: PathBuf::new(), size: (2, 2), shots: Vec::new(), at: 150, count: 6, due: true };
        s.add(shot(0), 8);
        s.add(shot(1), 8);
        assert_eq!(s.target(), None);
    }
}
