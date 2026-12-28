//! The little picture at the start of each video clip on the timeline: the clip's own
//! first frame. Only clips whose start is in view are asked for; one low-priority thread
//! reads them, one frame per clip, and waits while the preview plays.

use std::sync::{Arc, Condvar, Mutex};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};

use crate::media::{Frame, VideoReader, fit};
use crate::model::MediaShared;

const MAX_W: u32 = 128;
const MAX_H: u32 = 72;

/// A picture of a file at a source time.
#[derive(Clone)]
pub struct Want {
    pub media: Arc<MediaShared>,
    pub at: i64,
}

impl Want {
    fn is(&self, o: &Want) -> bool {
        self.at == o.at && Arc::ptr_eq(&self.media, &o.media)
    }
}

#[derive(Default)]
struct State {
    queue: Vec<Want>,
    now: Option<Want>,
    /// Finished ones; None: the frame couldn't be read.
    done: Vec<(Want, Option<Frame>)>,
}

pub struct Heads {
    s: Arc<(Mutex<State>, Condvar)>,
}

impl Heads {
    /// `ready` is called (on the reading thread) after each picture.
    pub fn start(ready: impl Fn() + Send + 'static) -> Heads {
        let s = Arc::new((Mutex::new(State::default()), Condvar::new()));
        let s2 = s.clone();
        let _ = std::thread::Builder::new().name("heads".into()).spawn(move || work(&s2, &ready));
        Heads { s }
    }

    /// What's missing now, in order; replaces what was asked for before.
    pub fn want(&self, list: Vec<Want>) {
        let mut st = self.s.0.lock().unwrap();
        let st = &mut *st;
        st.queue = list;
        st.queue.retain(|w| !st.now.as_ref().is_some_and(|n| n.is(w)) && !st.done.iter().any(|d| d.0.is(w)));
        if !st.queue.is_empty() {
            self.s.1.notify_one();
        }
    }

    pub fn take(&self) -> Vec<(Want, Option<Frame>)> {
        std::mem::take(&mut self.s.0.lock().unwrap().done)
    }
}

fn work(s: &(Mutex<State>, Condvar), ready: &dyn Fn()) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
    }
    // The file read last stays open while there's more to do.
    let mut open: Option<(std::path::PathBuf, VideoReader)> = None;
    loop {
        crate::proxy::wait_while_playing();
        let w = {
            let mut st = s.0.lock().unwrap();
            if st.queue.is_empty() {
                open = None;
                while st.queue.is_empty() {
                    st = s.1.wait(st).unwrap();
                }
            }
            let w = st.queue.remove(0);
            st.now = Some(w.clone());
            w
        };
        let f = read(&w, &mut open);
        let mut st = s.0.lock().unwrap();
        st.now = None;
        st.done.push((w, f));
        drop(st);
        ready();
    }
}

fn read(w: &Want, open: &mut Option<(std::path::PathBuf, VideoReader)>) -> Option<Frame> {
    let info = w.media.info.get()?;
    // The proxy has a key frame every half second, so it's much quicker to read.
    let piece = w.media.proxy.get().and_then(|p| p.at(w.at));
    let (path, at) = piece.map_or((w.media.path.clone(), w.at), |p| (p.path, w.at - p.off));
    if open.as_ref().is_none_or(|o| o.0 != path) {
        *open = None;
        let size = fit(info.width, info.height, MAX_W, MAX_H);
        *open = Some((path.clone(), VideoReader::open(&path, Some(size)).ok()?));
    }
    let (tw, th) = fit(info.width, info.height, MAX_W, MAX_H);
    let f = open.as_mut()?.1.frame_at(at).ok()??;
    Some(if (f.w, f.h) == (tw, th) { f.clone() } else { crate::media::scale_frame(f, tw, th) })
}
