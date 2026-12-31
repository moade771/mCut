//! Background proxy clips on macOS: 10-second seek-friendly H.264 segments (<= 960x540)
//! encoded via VideoToolbox in `~/Library/Caches/mCut/proxies` on a low-priority thread.

#[cfg(test)]
use anyhow::Context;
use anyhow::{Result, bail};
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

use crate::media::{MediaInfo, MediaKind, VideoReader};
use crate::model::{HNS, MediaShared, NO_PROXY};

pub const MAX_W: u32 = 960;
pub const MAX_H: u32 = 540;
const VERSION: u32 = 1;

static MODE: AtomicU8 = AtomicU8::new(1);
static USE: AtomicBool = AtomicBool::new(true);
static PAUSED: AtomicBool = AtomicBool::new(false);
static BUSY: AtomicU8 = AtomicU8::new(100);
static SEEKING: AtomicBool = AtomicBool::new(false);

unsafe extern "C" {
    fn mcut_writer_open(
        path: *const c_char,
        w: u32,
        h: u32,
        fps: u32,
        bitrate: u32,
        has_audio: bool,
        err_buf: *mut c_char,
        err_cap: usize,
    ) -> *mut c_void;
    fn mcut_writer_write_nv12(ptr: *mut c_void, nv12: *const u8, w: u32, h: u32, pts_hns: i64) -> i32;
    fn mcut_writer_finish(ptr: *mut c_void, err_buf: *mut c_char, err_cap: usize) -> i32;
    fn mcut_writer_cancel(ptr: *mut c_void);
}

pub fn set_mode(m: u8) {
    MODE.store(m.min(3), Ordering::Relaxed);
}
pub fn set_use(on: bool) {
    USE.store(on, Ordering::Relaxed);
}
pub fn in_use() -> bool {
    USE.load(Ordering::Relaxed)
}
pub fn set_paused(on: bool) {
    BUSY.store(100, Ordering::Relaxed);
    PAUSED.store(on, Ordering::Relaxed);
}

pub fn set_busy(spent: f32, frame: f32) {
    let now = (spent / frame.max(1e-4) * 100.0).min(250.0);
    let b = BUSY.load(Ordering::Relaxed) as f32;
    let b = b + (now - b) * 0.05;
    BUSY.store(if now < b { b.floor() } else { b.ceil() } as u8, Ordering::Relaxed);
}

pub fn room() -> bool {
    static CORES: OnceLock<usize> = OnceLock::new();
    let cores = *CORES.get_or_init(|| std::thread::available_parallelism().map_or(1, |n| n.get()));
    !SEEKING.load(Ordering::Relaxed) && (!PAUSED.load(Ordering::Relaxed) || (cores >= 4 && BUSY.load(Ordering::Relaxed) <= 40))
}

pub fn set_seeking(on: bool) {
    SEEKING.store(on, Ordering::Relaxed);
}

pub fn wait_for_room() {
    while !room() {
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub fn wait_while_playing() {
    while PAUSED.load(Ordering::Relaxed) || SEEKING.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(200));
    }
}

pub fn wanted(path: &Path, info: &MediaInfo) -> bool {
    if info.kind != MediaKind::Video {
        return false;
    }
    let px = info.width as u64 * info.height as u64;
    match MODE.load(Ordering::Relaxed) {
        0 => false,
        1 => px > 1920 * 1088 || px as f32 * info.fps > (1920 * 1088 * 45) as f32 || (px > 1280 * 720 && !VideoReader::open(path, Some(size_of(info.width, info.height))).is_ok_and(|r| r.gpu)),
        2 => px > 1280 * 720,
        _ => info.width > MAX_W || info.height > MAX_H,
    }
}

pub fn size_of(w: u32, h: u32) -> (u32, u32) {
    let (pw, ph) = crate::media::fit(w, h, MAX_W.min(w), MAX_H.min(h));
    (pw.max(2) & !1, ph.max(2) & !1)
}

pub fn dir() -> PathBuf {
    let base = std::env::var_os("MCUT_PROXY_DIR")
        .map(PathBuf::from)
        .or_else(|| crate::platform::caches_dir().map(|d| d.join("proxies")));
    base.unwrap_or_else(|| std::env::temp_dir().join("mCut-proxies"))
}

pub fn path_for(src: &Path) -> PathBuf {
    dir().join(format!("{}.mp4", name_for(src)))
}

pub fn parts_dir(src: &Path) -> PathBuf {
    path_for(src).with_extension("parts2")
}

pub fn sound_path(src: &Path) -> PathBuf {
    let base = dir();
    base.parent().unwrap_or(&base).join("audio").join(format!("{}.m4a", name_for(src)))
}

fn remove_leftovers(dir: &Path) {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let old = f.metadata().ok().and_then(|m| m.modified().ok()?.elapsed().ok()).is_some_and(|t| t.as_secs() > 24 * 3600);
        if old && f.path().extension().is_some_and(|x| x == "part") {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

fn name_for(src: &Path) -> String {
    let meta = std::fs::metadata(src).ok();
    let len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    let mtime = meta
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let key = format!("{}|{len}|{mtime}|{VERSION}", src.to_string_lossy().to_lowercase());
    let mut h: u64 = 0xcbf29ce484222325;
    for b in key.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    let stem = src
        .file_stem()
        .map(|s| s.to_string_lossy().chars().filter(|c| c.is_alphanumeric()).take(24).collect::<String>())
        .unwrap_or_default();
    format!("{stem}-{h:016x}")
}

pub const PART: i64 = 10 * HNS;
const LATE: i64 = HNS / 2000;

pub struct Proxy {
    pub w: u32,
    pub h: u32,
    whole: Option<PathBuf>,
    dir: PathBuf,
    parts: Vec<AtomicU8>,
}

const TODO: u8 = 0;
const READY: u8 = 1;
const NONE: u8 = 2;

#[derive(Clone, PartialEq, Debug)]
pub struct Piece {
    pub path: PathBuf,
    pub off: i64,
    pub end: i64,
}

impl Proxy {
    fn new(src: &Path, info: &MediaInfo) -> Proxy {
        let (w, h) = size_of(info.width, info.height);
        let dir = parts_dir(src);
        remove_leftovers(&dir);
        let n = ((info.duration + PART - 1) / PART).max(1) as usize;
        let mut parts: Vec<AtomicU8> = (0..n).map(|_| AtomicU8::new(TODO)).collect();
        for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            if let Some(k) = name.strip_suffix(".mp4").and_then(|k| k.parse::<usize>().ok()).filter(|k| *k < n) {
                parts[k] = AtomicU8::new(READY);
            }
        }
        Proxy { w, h, whole: None, dir, parts }
    }

    fn file(&self, k: usize) -> PathBuf {
        self.dir.join(format!("{k:04}.mp4"))
    }

    pub fn at(&self, t: i64) -> Option<Piece> {
        if !in_use() {
            return None;
        }
        if let Some(p) = &self.whole {
            return Some(Piece { path: p.clone(), off: 0, end: i64::MAX });
        }
        let k = (t.max(0) / PART) as usize;
        (self.parts.get(k)?.load(Ordering::Acquire) == READY).then(|| {
            let off = k as i64 * PART;
            Piece { path: self.file(k), off: off - LATE, end: off + PART }
        })
    }

    fn settled(&self, k: usize) -> bool {
        self.parts[k].load(Ordering::Acquire) != TODO
    }

    fn left(&self) -> usize {
        self.parts.iter().filter(|p| p.load(Ordering::Acquire) == TODO).count()
    }

    fn percent(&self) -> u8 {
        let n = self.parts.len().max(1);
        ((n - self.left()) * 100 / n) as u8
    }
}

struct Queue {
    jobs: Mutex<Vec<Arc<MediaShared>>>,
    cv: Condvar,
    notify: Mutex<Option<Box<dyn Fn() + Send>>>,
}

static QUEUE: OnceLock<Queue> = OnceLock::new();

fn queue() -> &'static Queue {
    QUEUE.get_or_init(|| {
        let _ = std::thread::Builder::new().name("proxy".into()).spawn(worker);
        Queue { jobs: Mutex::new(Vec::new()), cv: Condvar::new(), notify: Mutex::new(None) }
    })
}

pub fn set_notify(f: Box<dyn Fn() + Send>) {
    *queue().notify.lock().unwrap() = Some(f);
}

pub fn use_existing(m: &MediaShared) {
    let Some(info) = m.info.get() else { return };
    if info.kind != MediaKind::Video {
        return;
    }
    let old = path_for(&m.path);
    if old.exists() {
        let (w, h) = size_of(info.width, info.height);
        let _ = m.proxy.set(Proxy { w, h, whole: Some(old), dir: PathBuf::new(), parts: Vec::new() });
        return;
    }
    if parts_dir(&m.path).is_dir() {
        let p = Proxy::new(&m.path, info);
        if p.left() < p.parts.len() {
            let _ = m.proxy.set(p);
        }
    }
}

pub fn request(m: &Arc<MediaShared>) {
    let Some(info) = m.info.get() else { return };
    if !wanted(&m.path, info) {
        return;
    }
    let p = m.proxy.get_or_init(|| Proxy::new(&m.path, info));
    if p.left() == 0 {
        return;
    }
    let q = queue();
    let mut jobs = q.jobs.lock().unwrap();
    if jobs.iter().any(|j| Arc::ptr_eq(j, m)) {
        return;
    }
    m.proxy_pct.store(p.percent().min(99), Ordering::Relaxed);
    jobs.push(m.clone());
    drop(jobs);
    q.cv.notify_one();
}

pub fn pending() -> usize {
    QUEUE.get().map_or(0, |q| q.jobs.lock().unwrap().len())
}

fn worker() {
    crate::platform::set_thread_low_priority();
    let notify = || {
        if let Some(f) = queue().notify.lock().unwrap().as_ref() {
            f();
        }
    };
    loop {
        let (m, k) = {
            let q = queue();
            let mut jobs = q.jobs.lock().unwrap();
            loop {
                let next = jobs
                    .iter()
                    .filter_map(|m| {
                        let p = m.proxy.get()?;
                        let (k, rank) = m.focus.next(None, PART, p.parts.len(), &|k| p.settled(k))?;
                        Some((rank, m.clone(), k))
                    })
                    .min_by_key(|x| x.0);
                if let Some((_, m, k)) = next {
                    break (m, k);
                }
                for m in jobs.drain(..) {
                    m.proxy_pct.store(NO_PROXY, Ordering::Relaxed);
                }
                notify();
                jobs = q.cv.wait(jobs).unwrap();
            }
        };
        let (Some(info), Some(p)) = (m.info.get(), m.proxy.get()) else { continue };
        let r = encode_part(&m.path, info, p, k);
        p.parts[k].store(if r.is_ok_and(|some| some) { READY } else { NONE }, Ordering::Release);
        if p.left() == 0 {
            m.proxy_pct.store(NO_PROXY, Ordering::Relaxed);
            queue().jobs.lock().unwrap().retain(|j| !Arc::ptr_eq(j, &m));
        } else {
            m.proxy_pct.store(p.percent().min(99), Ordering::Relaxed);
        }
        notify();
    }
}

#[cfg(test)]
pub fn make(m: &MediaShared) -> Result<()> {
    let info = m.info.get().context("not probed")?;
    let p = m.proxy.get_or_init(|| Proxy::new(&m.path, info));
    let mut before = None;
    while let Some((k, _)) = m.focus.next(before, PART, p.parts.len(), &|k| p.settled(k)) {
        let some = encode_part(&m.path, info, p, k)?;
        p.parts[k].store(if some { READY } else { NONE }, Ordering::Release);
        before = Some(k);
    }
    Ok(())
}

fn encode_part(src: &Path, info: &MediaInfo, p: &Proxy, k: usize) -> Result<bool> {
    wait_for_room();
    std::fs::create_dir_all(&p.dir)?;
    let dst = p.file(k);
    if dst.exists() {
        return Ok(true);
    }
    let tmp = dst.with_extension(format!("{}.part", std::process::id()));
    let start = k as i64 * PART;
    let end = start + PART;

    let mut reader = VideoReader::open_nv12(src, (p.w, p.h))?;
    if start > 0 {
        reader.start_at(start)?;
    }

    let c_tmp = CString::new(tmp.as_os_str().as_encoded_bytes())?;
    let fps = if info.fps > 1.0 { info.fps.round() as u32 } else { 30 };
    let mut err = [0u8; 512];
    let writer = unsafe { mcut_writer_open(c_tmp.as_ptr(), p.w, p.h, fps, 2_500_000, false, err.as_mut_ptr() as *mut c_char, err.len()) };
    if writer.is_null() {
        bail!("cannot create proxy writer");
    }

    let mut count = 0usize;
    loop {
        wait_for_room();
        let Some(f) = reader.next_frame()? else { break };
        if f.ts >= end {
            break;
        }
        if f.ts + f.dur <= start {
            continue;
        }
        let pts = (f.ts - start).max(0);
        if unsafe { mcut_writer_write_nv12(writer, f.data.as_ptr(), p.w, p.h, pts) } != 0 {
            unsafe { mcut_writer_cancel(writer) };
            let _ = std::fs::remove_file(&tmp);
            bail!("proxy encode write failed");
        }
        count += 1;
    }

    if count == 0 {
        unsafe { mcut_writer_cancel(writer) };
        let _ = std::fs::remove_file(&tmp);
        return Ok(false);
    }
    if unsafe { mcut_writer_finish(writer, err.as_mut_ptr() as *mut c_char, err.len()) } != 0 {
        let msg = unsafe { CStr::from_ptr(err.as_ptr() as *const c_char) }.to_string_lossy().into_owned();
        let _ = std::fs::remove_file(&tmp);
        bail!("proxy finish failed: {msg}");
    }
    std::fs::rename(&tmp, &dst)?;
    Ok(true)
}
