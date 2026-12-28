//! Proxies: small, easy-to-decode copies of big videos (at most 960 x 540, H.264 with a
//! key frame every half second) that the preview plays instead of the original, so
//! high-resolution footage plays smoothly on slow PCs. Export always uses the originals.
//!
//! They're made in parts of 10 seconds, the ones needed first, on a low-priority background
//! thread (waiting while the preview plays, unless the PC has plenty of power to spare) and
//! kept in `%LOCALAPPDATA%\mCut\proxies`, named after the original's path, size and date, so
//! each file is converted only once.

use anyhow::{Context, Result, bail};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, SyncSender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
use windows::core::HSTRING;

use crate::h264;
use crate::media::{Frame, MediaInfo, MediaKind, VideoReader};
use crate::model::{HNS, MediaShared, NO_PROXY};

pub const MAX_W: u32 = 960;
pub const MAX_H: u32 = 540;
/// Bumped when the proxy format changes, so old ones are made again.
const VERSION: u32 = 1;

/// Which videos get a proxy: 0 none, 1 auto (bigger than 1080p, 1080p at more than
/// 45 fps, or bigger than 720p and the graphics chip can't decode it), 2 bigger than 720p, 3 all.
static MODE: AtomicU8 = AtomicU8::new(1);
/// The preview uses proxies (when they're ready).
static USE: AtomicBool = AtomicBool::new(true);
/// The preview is playing: leave the processor to it.
static PAUSED: AtomicBool = AtomicBool::new(false);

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

/// While playing: how much of its time the preview needs for a frame, in percent (it
/// starts at 100 and settles within a second or so).
static BUSY: AtomicU8 = AtomicU8::new(100);

pub fn set_busy(spent: f32, frame: f32) {
    let now = (spent / frame.max(1e-4) * 100.0).min(250.0);
    let b = BUSY.load(Ordering::Relaxed) as f32;
    // (rounded towards the new value, so it gets there)
    let b = b + (now - b) * 0.05;
    BUSY.store(if now < b { b.floor() } else { b.ceil() } as u8, Ordering::Relaxed);
}

/// Is there time (and disk) for background work? While the preview plays only if that's
/// easy for this PC.
pub fn room() -> bool {
    static CORES: OnceLock<usize> = OnceLock::new();
    let cores = *CORES.get_or_init(|| std::thread::available_parallelism().map_or(1, |n| n.get()));
    !SEEKING.load(Ordering::Relaxed) && (!PAUSED.load(Ordering::Relaxed) || (cores >= 4 && BUSY.load(Ordering::Relaxed) <= 40))
}

/// The preview is getting the picture at another place: that goes before everything else.
static SEEKING: AtomicBool = AtomicBool::new(false);

pub fn set_seeking(on: bool) {
    SEEKING.store(on, Ordering::Relaxed);
}

pub fn wait_for_room() {
    while !room() {
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Background work that competes with the preview for the disk and the decoder waits here.
pub fn wait_while_playing() {
    while PAUSED.load(Ordering::Relaxed) || SEEKING.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Does this video get a proxy with the current setting? (May open the file to see
/// whether the graphics chip decodes it.)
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

/// Size of the proxy of a `w` x `h` video (even numbers, never bigger than the video).
pub fn size_of(w: u32, h: u32) -> (u32, u32) {
    let (pw, ph) = crate::media::fit(w, h, MAX_W.min(w), MAX_H.min(h));
    (pw.max(2) & !1, ph.max(2) & !1)
}

pub fn dir() -> PathBuf {
    let base = std::env::var_os("MCUT_PROXY_DIR").map(PathBuf::from).or_else(|| std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("mCut").join("proxies")));
    base.unwrap_or_else(|| std::env::temp_dir().join("mCut-proxies"))
}

/// Where the proxy of `src` goes (changes when the file does).
pub fn path_for(src: &Path) -> PathBuf {
    dir().join(format!("{}.mp4", name_for(src)))
}

/// Where the parts of it go.
pub fn parts_dir(src: &Path) -> PathBuf {
    path_for(src).with_extension("parts2")
}

/// Where the sound of `src` is kept as a small file of its own.
pub fn sound_path(src: &Path) -> PathBuf {
    let base = dir();
    base.parent().unwrap_or(&base).join("audio").join(format!("{}.m4a", name_for(src)))
}

/// Keep the folder of `sound_path` under 1 GB (about ten hours or more): the oldest files
/// go first.
pub fn trim_sounds(newest: &Path) {
    const MOST: u64 = 1 << 30;
    let Some(list) = newest.parent().and_then(|d| std::fs::read_dir(d).ok()) else { return };
    newest.parent().into_iter().for_each(remove_leftovers);
    let mut files: Vec<_> = list
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "m4a"))
        .filter_map(|e| e.metadata().ok().and_then(|m| Some((m.modified().ok()?, m.len(), e.path()))))
        .collect();
    files.sort();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    for (_, len, p) in files {
        if total <= MOST {
            break;
        }
        if p != newest && std::fs::remove_file(&p).is_ok() {
            total -= len;
        }
    }
}

/// Remove unfinished files left in `dir` by an app that was closed or crashed: those not
/// written to for a day (newer ones may belong to another window).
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
    let mtime = meta.and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0);
    let key = format!("{}|{len}|{mtime}|{VERSION}", src.to_string_lossy().to_lowercase());
    // FNV-1a.
    let mut h: u64 = 0xcbf29ce484222325;
    for b in key.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    let stem = src.file_stem().map(|s| s.to_string_lossy().chars().filter(|c| c.is_alphanumeric()).take(24).collect::<String>()).unwrap_or_default();
    format!("{stem}-{h:016x}")
}

/// How much of the video one part of a proxy covers.
pub const PART: i64 = 10 * HNS;
/// Parts are read this much later (0.5 ms): their time stamps are rounded.
const LATE: i64 = HNS / 2000;

/// The proxy of a video: a file for every `PART` of it, each used as soon as it's there
/// (or one file for all of it, from earlier versions).
pub struct Proxy {
    pub w: u32,
    pub h: u32,
    whole: Option<PathBuf>,
    dir: PathBuf,
    /// Per part: `TODO`, `READY` or `NONE`.
    parts: Vec<AtomicU8>,
}

const TODO: u8 = 0;
const READY: u8 = 1;
/// There are no pictures there, or they can't be read.
const NONE: u8 = 2;

/// Where a moment of a video is found: its time in the file is the time in the video
/// minus `off`, up to time `end` in the video.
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
            // (complete ones only: they get this name last)
            let name = f.file_name().to_string_lossy().into_owned();
            if let Some(k) = name.strip_suffix(".mp4").and_then(|k| k.parse::<usize>().ok()).filter(|k| *k < n) {
                parts[k] = AtomicU8::new(READY);
            }
        }
        Proxy { w, h, whole: None, dir, parts }
    }

    fn file(&self, k: usize) -> PathBuf {
        self.dir.join(format!("{k}.mp4"))
    }

    fn settled(&self, k: usize) -> bool {
        self.whole.is_some() || self.parts[k].load(Ordering::Acquire) != TODO
    }

    /// Where time `t` of the video is, if that part is there.
    pub fn at(&self, t: i64) -> Option<Piece> {
        if let Some(p) = &self.whole {
            return Some(Piece { path: p.clone(), off: -LATE, end: i64::MAX });
        }
        let k = (t.max(0) / PART) as usize;
        (self.parts.get(k)?.load(Ordering::Acquire) == READY).then(|| Piece { path: self.file(k), off: k as i64 * PART - LATE, end: (k as i64 + 1) * PART })
    }

    fn left(&self) -> usize {
        (0..self.parts.len()).filter(|k| !self.settled(*k)).count()
    }

    fn percent(&self) -> u8 {
        (100 - self.left() * 100 / self.parts.len().max(1)) as u8
    }
}

/// The proxy of `src` made by an earlier version, all in one file.
fn existing(src: &Path, info: &MediaInfo) -> Option<Proxy> {
    let p = path_for(src);
    if !p.exists() {
        return None;
    }
    let pi = crate::media::probe(&p).ok()?;
    // A cut-short file (the app was closed while making it) is made again.
    if pi.kind != MediaKind::Video || pi.duration < info.duration - HNS / 2 {
        return None;
    }
    Some(Proxy { w: pi.width, h: pi.height, whole: Some(p), dir: PathBuf::new(), parts: Vec::new() })
}

struct Queue {
    jobs: Mutex<VecDeque<Arc<MediaShared>>>,
    cv: Condvar,
    /// Called after each step (progress or done) to repaint.
    notify: Mutex<Option<Box<dyn Fn() + Send>>>,
}

fn queue() -> &'static Queue {
    static Q: OnceLock<Queue> = OnceLock::new();
    Q.get_or_init(|| {
        let _ = std::thread::Builder::new().name("proxies".into()).spawn(worker);
        Queue { jobs: Mutex::new(VecDeque::new()), cv: Condvar::new(), notify: Mutex::new(None) }
    })
}

/// What to call when a proxy makes progress or is done (from the worker thread).
pub fn set_notify(f: Box<dyn Fn() + Send>) {
    *queue().notify.lock().unwrap() = Some(f);
}

/// Use what there is of the proxy of `m` (right after probing: the preview then has to
/// touch the big file less, or never).
pub fn use_existing(m: &MediaShared) {
    let Some(info) = m.info.get().filter(|i| i.kind == MediaKind::Video) else { return };
    if MODE.load(Ordering::Relaxed) != 0 && m.proxy.get().is_none() {
        if let Some(p) = existing(&m.path, info) {
            let _ = m.proxy.set(p);
        } else if parts_dir(&m.path).exists() {
            let _ = m.proxy.set(Proxy::new(&m.path, info));
        }
    }
}

/// Use the proxy of `m`, and queue what's missing of it to be made (if it's wanted).
/// Call after the media was probed.
pub fn request(m: &Arc<MediaShared>) {
    let Some(info) = m.info.get() else { return };
    if m.proxy.get().is_some_and(|p| p.left() == 0) || !wanted(&m.path, info) {
        return;
    }
    use_existing(m);
    if m.proxy.get_or_init(|| Proxy::new(&m.path, info)).left() == 0 {
        return;
    }
    let q = queue();
    let mut jobs = q.jobs.lock().unwrap();
    if jobs.iter().any(|j| Arc::ptr_eq(j, m)) {
        return;
    }
    // (an unfinished one from an earlier version)
    let _ = std::fs::remove_file(path_for(&m.path).with_extension("mp4.part"));
    // (parts whose pictures could be some frames late, see `media::lateness`)
    let _ = std::fs::remove_dir_all(path_for(&m.path).with_extension("parts"));
    m.proxy_pct.store(0, Ordering::Relaxed);
    jobs.push_back(m.clone());
    q.cv.notify_one();
}

/// Videos waiting for or getting a proxy.
pub fn pending() -> usize {
    queue().jobs.lock().map(|j| j.len()).unwrap_or(0)
}

fn worker() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
    }
    let notify = || {
        if let Some(f) = queue().notify.lock().unwrap().as_ref() {
            f();
        }
    };
    let mut cut: Option<Cutter> = None;
    loop {
        // The part that's needed most, of all the videos.
        let (m, k) = {
            let q = queue();
            let mut jobs = q.jobs.lock().unwrap();
            loop {
                let next = jobs
                    .iter()
                    .filter_map(|m| {
                        let p = m.proxy.get()?;
                        let before = cut.as_ref().filter(|c| c.src == m.path).and_then(|c| c.next.checked_sub(1));
                        let (k, rank) = m.focus.next(before, PART, p.parts.len(), &|k| p.settled(k))?;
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
                cut = None;
                jobs = q.cv.wait(jobs).unwrap();
            }
        };
        let (Some(info), Some(p)) = (m.info.get(), m.proxy.get()) else { continue };
        let r = part(&mut cut, &m.path, info, p, k);
        crate::prof::event(&format!("proxy part {k}: {r:?}"));
        if r.is_err() {
            cut = None;
        }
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

/// Make all of a video's proxy, here and now (tests).
#[cfg(test)]
pub fn make(m: &MediaShared) -> Result<()> {
    let info = m.info.get().context("not probed")?;
    let p = m.proxy.get_or_init(|| Proxy::new(&m.path, info));
    let mut cut = None;
    let mut before = None;
    while let Some((k, _)) = m.focus.next(before, PART, p.parts.len(), &|k| p.settled(k)) {
        let some = part(&mut cut, &m.path, info, p, k)?;
        p.parts[k].store(if some { READY } else { NONE }, Ordering::Release);
        before = Some(k);
    }
    Ok(())
}

/// Encode with our own fast encoder (`h264.rs`): every half second is a piece of its own,
/// and several of them are worked on at the same time.
fn encode(rx: Receiver<Result<Frame>>, info: &MediaInfo, (w, h): (u32, u32), part: &Path, used: &Mutex<Vec<Vec<u8>>>) -> Result<bool> {
    let mut rx = rx.into_iter();
    let Some(first) = rx.next() else { return Ok(false) };
    let fps = if info.fps > 0.0 { info.fps as f64 } else { 30.0 };
    // A key frame every half second: seeking only ever decodes a few frames.
    let gop = ((fps / 2.0).round() as usize).clamp(1, 60);
    let writer = unsafe {
        let mut a = None;
        MFCreateAttributes(&mut a, 1)?;
        let a = a.context("attributes")?;
        a.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(part.as_os_str()), None, &a)?;
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pack(w, h))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pack((fps * 1000.0).round() as u32, 1000))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
        t.SetUINT32(&MF_MT_AVG_BITRATE, bits_per_second(w, h, fps))?;
        t.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Base.0 as u32)?;
        t.SetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &h264::header(w, h, fps))?;
        // (the same type in and out: the writer only puts it in the file)
        let vs = writer.AddStream(&t)?;
        writer.SetInputMediaType(vs, &t, None)?;
        writer.BeginWriting()?;
        writer
    };
    let write = |(ts, dur, key, data): (i64, i64, bool, Vec<u8>)| -> Result<()> {
        unsafe {
            let buf = MFCreateMemoryBuffer(data.len() as u32)?;
            let mut p = std::ptr::null_mut();
            buf.Lock(&mut p, None, None)?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
            buf.Unlock()?;
            buf.SetCurrentLength(data.len() as u32)?;
            let s = MFCreateSample()?;
            s.AddBuffer(&buf)?;
            s.SetSampleTime(ts)?;
            s.SetSampleDuration(dur)?;
            s.SetUINT32(&MFSampleExtension_CleanPoint, key as u32)?;
            Ok(writer.WriteSample(0, &s)?)
        }
    };
    // One more than there are cores, so none waits for the decoder. (Each holds up to half a
    // second of pictures: 24 MB at 60 frames a second.)
    let most = std::thread::available_parallelism().map_or(1, |n| n.get()).min(4) + 1;
    let mut rate = h264::Rate::new(bits_per_second(w, h, fps) as f64, fps, w, h);
    std::thread::scope(|s| -> Result<()> {
        let mut busy = VecDeque::new();
        let mut now: Option<std::sync::mpsc::Sender<Frame>> = None;
        let (mut n, mut last_t) = (0usize, -1i64);
        for f in std::iter::once(first).chain(rx) {
            let mut f = f?;
            // Some files repeat a time stamp; the writer wants them increasing.
            f.ts = f.ts.max(last_t + 1);
            last_t = f.ts;
            if n % gop == 0 {
                drop(now.take());
                if busy.len() == most {
                    let first: std::thread::ScopedJoinHandle<_> = busy.pop_front().unwrap();
                    let (done, learned): (Vec<_>, _) = first.join().map_err(|_| anyhow::anyhow!("the encoder failed"))?;
                    rate = learned;
                    done.into_iter().try_for_each(write)?;
                }
                let (tx, rx) = std::sync::mpsc::channel::<Frame>();
                let id = (n / gop) as u32;
                busy.push_back(s.spawn(move || {
                    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST) };
                    let mut e = h264::Gop::new(w, h, id, gop as u32, rate);
                    let mut done = Vec::new();
                    for (i, f) in rx.iter().enumerate() {
                        done.push((f.ts, f.dur, i == 0, e.frame(&f.data)));
                        let mut u = used.lock().unwrap();
                        // (when Windows copies the pictures they aren't used again)
                        if u.len() < 16 {
                            u.push(f.data);
                        }
                    }
                    (done, e.rate())
                }));
                now = Some(tx);
            }
            let _ = now.as_ref().unwrap().send(f);
            n += 1;
        }
        drop(now);
        for b in busy {
            let (done, _) = b.join().map_err(|_| anyhow::anyhow!("the encoder failed"))?;
            done.into_iter().try_for_each(write)?;
        }
        Ok(())
    })?;
    unsafe { writer.Finalize()? };
    Ok(true)
}

/// What our encoder may use: half more than `encode_by_windows`, for the same quality.
fn bits_per_second(w: u32, h: u32, fps: f64) -> u32 {
    (((w * h * 15 / 2).max(1_500_000)) as f64 * more_frames(fps)) as u32
}

/// How much more a video with more than 60 frames a second gets (they differ less).
fn more_frames(fps: f64) -> f64 {
    (fps / 60.0).clamp(1.0, 4.0).sqrt()
}

fn pack(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | lo as u64
}

#[derive(Clone, Copy, PartialEq)]
enum Encoder {
    Chip,
    Own,
    Windows,
}

/// The graphics chip's encoder: not tried yet, makes good proxies, or doesn't.
static HW: AtomicU8 = AtomicU8::new(HW_NEW);
const HW_NEW: u8 = 0;
const HW_GOOD: u8 = 1;
const HW_BAD: u8 = 2;

/// Is there an H.264 encoder on the graphics chip? (Without one Windows would quietly take
/// its slow one.)
fn chip_encodes() -> bool {
    let o = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_H264 };
    let (mut list, mut n) = (std::ptr::null_mut(), 0u32);
    unsafe {
        if MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE, None, Some(&o), &mut list, &mut n).is_err() || list.is_null() {
            return false;
        }
        for i in 0..n as usize {
            drop((*list.add(i)).take());
        }
        CoTaskMemFree(Some(list as _));
    }
    n > 0
}

/// Make part `k` of proxy `p`. False: there are no pictures there.
fn part(cut: &mut Option<Cutter>, src: &Path, info: &MediaInfo, p: &Proxy, k: usize) -> Result<bool> {
    std::fs::create_dir_all(&p.dir)?;
    let tmp = p.dir.join(format!("{k}.{}.part", std::process::id()));
    let mut go = |by: Encoder| -> Result<bool> {
        if cut.as_ref().is_none_or(|c| c.src != src) {
            *cut = Some(Cutter::open(src, (p.w, p.h))?);
        }
        let c = cut.as_mut().unwrap();
        let last = k + 1 == p.parts.len();
        let r = convert(c, k, last, info, &tmp, by);
        if r.is_err() {
            // (part of it was used up)
            *cut = None;
        }
        r
    };
    // On the graphics chip's own encoder if there is one, else with ours; Windows' is several
    // times slower than that, for when all else fails.
    let mut r = Ok(false);
    let mut hw = HW.load(Ordering::Relaxed);
    if hw == HW_NEW && !chip_encodes() {
        hw = HW_BAD;
        HW.store(hw, Ordering::Relaxed);
    }
    if hw != HW_BAD {
        r = go(Encoder::Chip);
        if hw == HW_NEW && r.as_ref().is_ok_and(|some| *some) {
            r = if often_a_key_frame(&tmp) { Ok(true) } else { Err(anyhow::anyhow!("few key frames")) };
        }
        HW.store(if r.is_ok() { HW_GOOD } else { HW_BAD }, Ordering::Relaxed);
    }
    if HW.load(Ordering::Relaxed) == HW_BAD {
        r = go(Encoder::Own);
        if r.is_err() {
            r = go(Encoder::Windows);
        }
    }
    if r.as_ref().is_ok_and(|some| *some) {
        std::fs::rename(&tmp, p.file(k))?;
    } else {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// Key frames at least every second, as asked for? (Some encoders do what they like, and
/// the proxy would then be as slow to jump around in as the original.)
fn often_a_key_frame(path: &Path) -> bool {
    let look = || -> Result<bool> {
        unsafe {
            let r = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), None)?;
            let vs = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
            r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            r.SetStreamSelection(vs, true)?;
            let mut key = 0i64;
            loop {
                let (mut flags, mut ts, mut s) = (0u32, 0i64, None);
                r.ReadSample(vs, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut s))?;
                if let Some(s) = s {
                    if s.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0 {
                        key = ts;
                    }
                }
                if ts - key > HNS {
                    return Ok(false);
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 || ts > 5 * HNS {
                    return Ok(true);
                }
            }
        }
    };
    look().unwrap_or(false)
}

/// Reads a video from part to part.
struct Cutter {
    src: PathBuf,
    r: VideoReader,
    size: (u32, u32),
    /// The part it's at the start of, with the pictures it already has of it.
    next: usize,
    have: Vec<Frame>,
}

impl Cutter {
    fn open(src: &Path, size: (u32, u32)) -> Result<Cutter> {
        let r = match VideoReader::open_nv12(src, size) {
            Ok(r) => r,
            Err(_) => VideoReader::open(src, Some(size))?,
        };
        if (r.w, r.h) != size {
            bail!("the video can't be scaled while decoding");
        }
        Ok(Cutter { src: src.to_path_buf(), r, size, next: usize::MAX, have: Vec::new() })
    }

    /// Send the pictures of part `k` as NV12, with times in that part.
    fn send(&mut self, k: usize, last: bool, tx: &SyncSender<Result<Frame>>) -> Result<()> {
        let (a, b) = (k as i64 * PART, if last { i64::MAX } else { (k as i64 + 1) * PART });
        if self.next != k {
            self.have.clear();
            self.r.start_at(a)?;
        }
        self.next = usize::MAX;
        let mut have = std::mem::take(&mut self.have).into_iter();
        loop {
            let f = match have.next() {
                Some(f) => f,
                None => {
                    wait_for_room();
                    // (from the key frame before to the first picture that's still on at `a`)
                    let Some(f) = self.r.advance_ahead(&|ts, d| ts + d > a + LATE)? else { break };
                    if self.r.is_nv12() {
                        f
                    } else {
                        let mut data = vec![0u8; (self.size.0 * self.size.1 * 3 / 2) as usize];
                        crate::render::to_nv12(&f.data, self.size.0 as usize, self.size.1 as usize, &mut data);
                        Frame { data, ..f }
                    }
                }
            };
            let end = f.ts.saturating_add(f.dur);
            // The picture that's on when the next part starts is in both.
            if end > b.saturating_add(LATE) {
                self.have.push(f.clone());
            }
            if f.ts >= b {
                self.have.extend(have);
                break;
            }
            let ts = (f.ts - a).max(0);
            if tx.send(Ok(Frame { ts, dur: (end - a - ts).max(1), ..f })).is_err() {
                bail!("not wanted any more");
            }
            if end >= b.saturating_sub(LATE) && end <= b.saturating_add(LATE) {
                break;
            }
        }
        self.next = k + 1;
        Ok(())
    }
}

/// Decode and scale on one thread, encode on this one: `hw` allows the graphics chip's
/// encoder. False: no pictures.
fn convert(c: &mut Cutter, k: usize, last: bool, info: &MediaInfo, to: &Path, by: Encoder) -> Result<bool> {
    let size = c.size;
    let used = c.r.used.clone();
    let (tx, rx) = std::sync::mpsc::sync_channel::<Result<Frame>>(6);
    std::thread::scope(|s| {
        s.spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
            }
            if let Err(e) = c.send(k, last, &tx) {
                let _ = tx.send(Err(e));
            }
        });
        // (dropping the receiver, also on an error, ends the decoding thread)
        match by {
            Encoder::Own => encode(rx, info, size, to, &used),
            _ => encode_by_windows(rx, info, size, to, by == Encoder::Chip),
        }
    })
}

fn encode_by_windows(rx: Receiver<Result<Frame>>, info: &MediaInfo, (w, h): (u32, u32), part: &Path, hw: bool) -> Result<bool> {
    let mut rx = rx.into_iter();
    let Some(first) = rx.next() else { return Ok(false) };
    let fps = if info.fps > 0.0 { info.fps } else { 30.0 };
    unsafe {
        let mut a = None;
        MFCreateAttributes(&mut a, 2)?;
        let a = a.context("attributes")?;
        a.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
        if hw {
            a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        }
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(part.as_os_str()), None, &a)?;
        let ty = |sub: &windows::core::GUID| -> Result<IMFMediaType> {
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, sub)?;
            t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            t.SetUINT64(&MF_MT_FRAME_SIZE, pack(w, h))?;
            t.SetUINT64(&MF_MT_FRAME_RATE, pack((fps * 1000.0).round() as u32, 1000))?;
            t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
            Ok(t)
        };
        let o = ty(&MFVideoFormat_H264)?;
        o.SetUINT32(&MF_MT_AVG_BITRATE, ((w * h * 5).max(1_000_000) as f64 * more_frames(fps as f64)) as u32)?;
        // Baseline: no B-frames, the cheapest to decode.
        o.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Base.0 as u32)?;
        let vs = writer.AddStream(&o)?;
        // A key frame every half second: seeking only ever decodes a few frames.
        let mut enc = None;
        MFCreateAttributes(&mut enc, 2)?;
        let enc = enc.context("attributes")?;
        enc.SetUINT32(&CODECAPI_AVEncMPVGOPSize, ((fps / 2.0).round() as u32).max(1))?;
        enc.SetUINT32(&CODECAPI_AVEncMPVDefaultBPictureCount, 0)?;
        writer.SetInputMediaType(vs, &ty(&MFVideoFormat_NV12)?, &enc)?;
        writer.BeginWriting()?;
        let mut last_t = -1i64;
        for f in std::iter::once(first).chain(rx) {
            let f = f?;
            // Some files repeat a time stamp; the writer wants them increasing.
            let ts = f.ts.max(last_t + 1);
            last_t = ts;
            let buf = MFCreateMemoryBuffer(f.data.len() as u32)?;
            let mut p = std::ptr::null_mut();
            buf.Lock(&mut p, None, None)?;
            std::ptr::copy_nonoverlapping(f.data.as_ptr(), p, f.data.len());
            buf.Unlock()?;
            buf.SetCurrentLength(f.data.len() as u32)?;
            let s = MFCreateSample()?;
            s.AddBuffer(&buf)?;
            s.SetSampleTime(ts)?;
            s.SetSampleDuration(f.dur)?;
            writer.WriteSample(vs, &s)?;
        }
        writer.Finalize()?;
    }
    Ok(true)
}
