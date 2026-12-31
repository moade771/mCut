//! Media I/O on macOS: AVFoundation + VideoToolbox + CoreVideo Metal textures + ImageIO.

use anyhow::{Context, Result, bail};
use std::ffi::{CString, c_char, c_void};
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use crate::focus::Focus;
use crate::gpu::{GpuDevice, MtlObj};

pub const HNS: i64 = 10_000_000;
/// Mixing rate of the whole app (preview and export).
pub const RATE: u32 = 48_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MediaKind {
    Video,
    Audio,
    Image,
}

#[derive(Clone, Debug)]
pub struct MediaInfo {
    pub kind: MediaKind,
    /// Length in 100 ns units (photos: the default clip length).
    pub duration: i64,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub has_audio: bool,
}

/// A decoded picture: BGRA rows, `w * 4` bytes each, alpha 255.
#[derive(Clone, Default)]
pub struct Frame {
    pub w: u32,
    pub h: u32,
    pub ts: i64,
    pub dur: i64,
    pub data: Vec<u8>,
}

const IMAGE_EXT: [&str; 11] = ["png", "jpg", "jpeg", "bmp", "gif", "tif", "tiff", "webp", "jfif", "heic", "heif"];
const AUDIO_EXT: [&str; 9] = ["mp3", "wav", "m4a", "aac", "flac", "wma", "ogg", "opus", "aiff"];

unsafe extern "C" {
    fn mcut_free(ptr: *mut c_void);
    fn mcut_image_size(path: *const c_char, out_w: *mut u32, out_h: *mut u32) -> i32;
    fn mcut_load_image_bgra(path: *const c_char, max_dim: u32, out_w: *mut u32, out_h: *mut u32, out_data: *mut *mut u8) -> i32;
    fn mcut_probe_av(
        path: *const c_char,
        audio_only: bool,
        out_kind: *mut u32,
        out_dur_hns: *mut i64,
        out_w: *mut u32,
        out_h: *mut u32,
        out_fps: *mut f32,
        out_has_audio: *mut bool,
    ) -> i32;
    fn mcut_vr_open(
        path: *const c_char,
        want_w: u32,
        want_h: u32,
        nv12: bool,
        mtl_dev: *mut c_void,
        out_w: *mut u32,
        out_h: *mut u32,
    ) -> *mut c_void;
    fn mcut_vr_close(vr: *mut c_void);
    fn mcut_vr_seek(vr: *mut c_void, t_hns: i64) -> i32;
    fn mcut_vr_next(
        vr: *mut c_void,
        out_ts_hns: *mut i64,
        out_dur_hns: *mut i64,
        out_w: *mut u32,
        out_h: *mut u32,
        want_cpu: bool,
        out_buf: *mut u8,
        out_cap: usize,
        out_mtl_tex: *mut *mut c_void,
    ) -> i32;
    fn mcut_decode_audio_pcm(
        path: *const c_char,
        cb: extern "C" fn(*mut c_void, *const i16, usize, i64),
        ctx: *mut c_void,
    ) -> i32;
}

fn cpath(path: &Path) -> Result<CString> {
    CString::new(path.as_os_str().as_encoded_bytes()).context("invalid path")
}

fn ext(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

pub fn is_image(path: &Path) -> bool {
    IMAGE_EXT.contains(&ext(path).as_str())
}

pub fn probe(path: &Path) -> Result<MediaInfo> {
    if is_image(path) {
        let img = load_image(path, 64)?;
        let (w, h) = image_size(path).unwrap_or((img.w, img.h));
        return Ok(MediaInfo { kind: MediaKind::Image, duration: 5 * HNS, width: w, height: h, fps: 0.0, has_audio: false });
    }
    let audio_only = AUDIO_EXT.contains(&ext(path).as_str());
    let cp = cpath(path)?;
    let (mut kind, mut dur, mut w, mut h, mut fps, mut has_audio) = (0u32, 0i64, 0u32, 0u32, 0.0f32, false);
    let rc = unsafe { mcut_probe_av(cp.as_ptr(), audio_only, &mut kind, &mut dur, &mut w, &mut h, &mut fps, &mut has_audio) };
    if rc != 0 {
        bail!("this file type isn't supported");
    }
    Ok(MediaInfo {
        kind: if kind == 0 { MediaKind::Video } else { MediaKind::Audio },
        duration: dur,
        width: w,
        height: h,
        fps,
        has_audio,
    })
}

// ------------------------------------------------------------------ GPU

static USE_GPU: AtomicBool = AtomicBool::new(true);

pub fn set_gpu(on: bool) {
    USE_GPU.store(on, Ordering::Relaxed);
}

pub fn gpu_available() -> bool {
    USE_GPU.load(Ordering::Relaxed) && crate::gpu::default_device().is_some()
}

pub fn gpu_device() -> Option<GpuDevice> {
    if !USE_GPU.load(Ordering::Relaxed) {
        return None;
    }
    crate::gpu::default_device()
}

// ------------------------------------------------------------------ VideoReader

pub struct VideoReader {
    raw: *mut c_void,
    pub w: u32,
    pub h: u32,
    cur: Option<Frame>,
    cur_tex: Option<MtlObj>,
    eof: bool,
    pub gpu: bool,
    keep: bool,
    nv12: bool,
    fresh: Option<i64>,
    floor: i64,
    pub used: Arc<Mutex<Vec<Vec<u8>>>>,
}

unsafe impl Send for VideoReader {}

impl Drop for VideoReader {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { mcut_vr_close(self.raw) };
            self.raw = std::ptr::null_mut();
        }
    }
}

impl VideoReader {
    pub fn open(path: &Path, want: Option<(u32, u32)>) -> Result<Self> {
        Self::open_opts(path, want, false)
    }

    pub fn open_opts(path: &Path, want: Option<(u32, u32)>, keep: bool) -> Result<Self> {
        let dev = gpu_device();
        let mtl_ptr = if keep { dev.as_ref().map_or(std::ptr::null_mut(), |d| d.dev.as_ptr()) } else { std::ptr::null_mut() };
        let cp = cpath(path)?;
        let (ww, wh) = want.unwrap_or((0, 0));
        let (mut w, mut h) = (0u32, 0u32);
        let raw = unsafe { mcut_vr_open(cp.as_ptr(), ww, wh, false, mtl_ptr, &mut w, &mut h) };
        if raw.is_null() {
            bail!("no decoder for this video");
        }
        Ok(Self {
            raw,
            w,
            h,
            cur: None,
            cur_tex: None,
            eof: false,
            gpu: dev.is_some(),
            keep: keep && !mtl_ptr.is_null(),
            nv12: false,
            fresh: Some(i64::MIN),
            floor: 0,
            used: Arc::default(),
        })
    }

    pub fn open_nv12(path: &Path, size: (u32, u32)) -> Result<Self> {
        let cp = cpath(path)?;
        let (mut w, mut h) = (0u32, 0u32);
        let raw = unsafe { mcut_vr_open(cp.as_ptr(), size.0, size.1, true, std::ptr::null_mut(), &mut w, &mut h) };
        if raw.is_null() {
            bail!("can't decode NV12 for this video");
        }
        let mut v = Self {
            raw,
            w,
            h,
            cur: None,
            cur_tex: None,
            eof: false,
            gpu: gpu_available(),
            keep: false,
            nv12: true,
            fresh: Some(i64::MIN),
            floor: 0,
            used: Arc::default(),
        };
        if (v.w, v.h) != size || v.next_frame()?.is_none() {
            bail!("no pictures of that size");
        }
        Ok(v)
    }

    fn seek(&mut self, t: i64) -> Result<()> {
        crate::prof::event(&format!("seek {:.3}", t as f64 / HNS as f64));
        let rc = unsafe { mcut_vr_seek(self.raw, t.max(0)) };
        if rc != 0 {
            bail!("seek failed");
        }
        self.cur = None;
        self.cur_tex = None;
        self.eof = false;
        self.fresh = Some(t);
        Ok(())
    }

    /// Read the next sample from AVAssetReader.
    fn read_next(&mut self, want_cpu: bool, want_gpu: bool) -> Result<Option<(Frame, Option<MtlObj>)>> {
        let mut ts = 0i64;
        let mut dur = 0i64;
        let mut w = self.w;
        let mut h = self.h;
        let cap = if want_cpu {
            if self.nv12 { (w as usize) * (h as usize) * 3 / 2 } else { (w as usize) * (h as usize) * 4 }
        } else {
            0
        };
        let mut buf = if want_cpu {
            let mut b = self.used.lock().unwrap().pop().unwrap_or_default();
            b.resize(cap, 0);
            b
        } else {
            Vec::new()
        };
        let mut tex_ptr: *mut c_void = std::ptr::null_mut();
        let rc = unsafe {
            mcut_vr_next(
                self.raw,
                &mut ts,
                &mut dur,
                &mut w,
                &mut h,
                want_cpu,
                if want_cpu { buf.as_mut_ptr() } else { std::ptr::null_mut() },
                buf.len(),
                if want_gpu { &mut tex_ptr } else { std::ptr::null_mut() },
            )
        };
        if rc == 0 {
            self.eof = true;
            return Ok(None);
        }
        if rc < 0 {
            bail!("video decode error ({rc})");
        }
        self.w = w;
        self.h = h;
        let tex = unsafe { MtlObj::from_retained(tex_ptr) };
        let frame = Frame { w, h, ts, dur, data: buf };
        Ok(Some((frame, tex)))
    }

    pub fn frame_at(&mut self, t: i64) -> Result<Option<&Frame>> {
        if let Some(f) = &self.cur {
            if (t >= f.ts.min(self.floor) && t < f.ts + f.dur) || (self.eof && t >= f.ts) {
                return Ok(self.cur.as_ref());
            }
        }
        let need_seek = match &self.cur {
            None => t > HNS / 4,
            Some(f) => t < f.ts || t > f.ts + 2 * HNS,
        };
        if need_seek {
            self.seek(t)?;
        }
        let want_gpu = self.keep && !self.nv12;
        let want_cpu = !want_gpu;
        let mut last: Option<(Frame, Option<MtlObj>)> = None;
        for _ in 0..1200 {
            let Some((f, tex)) = self.read_next(want_cpu, want_gpu)? else { break };
            let end = f.ts + f.dur;
            last = Some((f, tex));
            if end > t {
                break;
            }
        }
        let fresh = self.fresh.take();
        if let Some((f, tex)) = last {
            self.floor = match fresh {
                Some(from) if f.ts > t => from.min(t),
                _ => f.ts,
            };
            self.cur = Some(f);
            self.cur_tex = tex;
        }
        Ok(self.cur.as_ref())
    }

    pub fn next_frame(&mut self) -> Result<Option<&Frame>> {
        let Some((f, _)) = self.read_next(true, false)? else { return Ok(None) };
        self.fresh = None;
        self.floor = f.ts;
        self.cur = Some(f);
        self.cur_tex = None;
        Ok(self.cur.as_ref())
    }

    pub fn shows(&self, t: i64) -> bool {
        self.cur.as_ref().is_some_and(|f| t >= f.ts.min(self.floor) && t < f.ts + f.dur)
    }

    pub fn start_at(&mut self, t: i64) -> Result<()> {
        self.seek(t)
    }

    pub fn advance(&mut self, want: &dyn Fn(i64, i64) -> bool) -> Result<Option<(i64, i64, bool)>> {
        let want_gpu = self.keep && !self.nv12;
        let want_cpu = !want_gpu;
        let Some((f, tex)) = self.read_next(want_cpu, want_gpu)? else { return Ok(None) };
        self.fresh = None;
        let (ts, d) = (f.ts, f.dur);
        let shown = want(ts, d);
        if shown {
            self.cur = Some(f);
            self.cur_tex = tex;
        }
        Ok(Some((ts, d, shown)))
    }

    pub fn is_jump(&self, t: i64) -> bool {
        self.cur.as_ref().is_none_or(|f| t < f.ts.min(self.floor) || t > f.ts + 4 * f.dur)
    }

    pub fn is_far(&self, t: i64) -> bool {
        match &self.cur {
            None => t > HNS / 4,
            Some(f) => t < f.ts.min(self.floor) || t > f.ts + HNS / 4,
        }
    }

    pub fn current(&self) -> Option<&Frame> {
        self.cur.as_ref()
    }

    /// Current frame's zero-copy Metal texture when `keep` is enabled.
    pub fn gpu_texture(&self) -> Option<(MtlObj, u32)> {
        self.cur_tex.as_ref().map(|t| (t.clone(), 0))
    }
}

/// One small frame from about a second in (media bin / timeline thumbnails).
pub fn thumbnail(path: &Path, info: &MediaInfo, max_w: u32, max_h: u32) -> Result<Frame> {
    let (w, h) = fit(info.width, info.height, max_w, max_h);
    if info.kind == MediaKind::Image {
        let img = load_image(path, max_w.max(max_h))?;
        return Ok(scale_frame(&img, w, h));
    }
    let mut r = VideoReader::open(path, Some((w, h)))?;
    let at = (info.duration / 3).min(HNS);
    let f = r.frame_at(at)?.context("no frames")?.clone();
    Ok(if f.w == w && f.h == h { f } else { scale_frame(&f, w, h) })
}

/// Largest size with the aspect of `w` x `h` inside `mw` x `mh` (even numbers).
pub fn fit(w: u32, h: u32, mw: u32, mh: u32) -> (u32, u32) {
    if w == 0 || h == 0 {
        return (mw.max(2) & !1, mh.max(2) & !1);
    }
    let s = (mw as f32 / w as f32).min(mh as f32 / h as f32);
    (((w as f32 * s).round() as u32).max(2) & !1, ((h as f32 * s).round() as u32).max(2) & !1)
}

/// Plain bilinear resize.
pub fn scale_frame(f: &Frame, w: u32, h: u32) -> Frame {
    let mut out = Frame { w, h, ts: f.ts, dur: f.dur, data: vec![0u8; (w * h * 4) as usize] };
    crate::render::blit(&mut out.data, w, h, &f.data, f.w, f.h, (0, 0, w as i32, h as i32), None, 1.0);
    out
}

// ------------------------------------------------------------------ photos

fn image_size(path: &Path) -> Result<(u32, u32)> {
    let cp = cpath(path)?;
    let (mut w, mut h) = (0u32, 0u32);
    let rc = unsafe { mcut_image_size(cp.as_ptr(), &mut w, &mut h) };
    if rc != 0 {
        bail!("cannot inspect image");
    }
    Ok((w, h))
}

/// Decode a photo to BGRA (on black), at most `max` pixels on its long side.
pub fn load_image(path: &Path, max: u32) -> Result<Frame> {
    let cp = cpath(path)?;
    let (mut w, mut h) = (0u32, 0u32);
    let mut ptr: *mut u8 = std::ptr::null_mut();
    let rc = unsafe { mcut_load_image_bgra(cp.as_ptr(), max, &mut w, &mut h, &mut ptr) };
    if rc != 0 || ptr.is_null() {
        bail!("cannot load image");
    }
    let len = (w as usize) * (h as usize) * 4;
    let data = unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec();
    unsafe { mcut_free(ptr as *mut c_void) };
    Ok(Frame { w, h, ts: 0, dur: 0, data })
}

// ------------------------------------------------------------------ PcmCache & audio decode

/// 48 kHz stereo i16 PCM in an unlinked temporary file, in blocks of a second that
/// can come in any order.
pub struct PcmCache {
    file: File,
    map: RwLock<Vec<u32>>,
    slots: AtomicU32,
    pub(crate) end: AtomicI64,
    done: AtomicBool,
}

pub(crate) const BLOCK: i64 = RATE as i64;
static TEMP_N: AtomicU32 = AtomicU32::new(0);

impl PcmCache {
    #[cfg(test)]
    pub fn from_samples(s: &[i16]) -> PcmCache {
        let c = PcmCache::create().unwrap();
        for (k, b) in s.chunks(BLOCK as usize * 2).enumerate() {
            c.put(k, b).unwrap();
        }
        c.end.store(s.len() as i64 / 2, Ordering::Release);
        c.finish();
        c
    }

    pub fn create() -> Result<PcmCache> {
        let tmp = std::env::temp_dir().join(format!(
            "mcut-{}-{}.pcm",
            std::process::id(),
            TEMP_N.fetch_add(1, Ordering::Relaxed)
        ));
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&tmp)
            .with_context(|| format!("create {}", tmp.display()))?;
        let _ = std::fs::remove_file(&tmp);
        Ok(PcmCache {
            file,
            map: RwLock::new(Vec::new()),
            slots: AtomicU32::new(0),
            end: AtomicI64::new(i64::MAX),
            done: AtomicBool::new(false),
        })
    }

    #[cfg(test)]
    pub fn frames(&self) -> i64 {
        self.end.load(Ordering::Acquire).min(self.map.read().unwrap().len() as i64 * BLOCK)
    }

    pub fn finish(&self) {
        self.done.store(true, Ordering::Release);
    }

    pub fn is_done(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }

    pub(crate) fn slot(&self, k: usize) -> Option<u64> {
        self.map.read().unwrap().get(k).filter(|s| **s > 0).map(|s| (*s - 1) as u64)
    }

    pub(crate) fn has(&self, k: usize) -> bool {
        self.slot(k).is_some() || k as i64 * BLOCK >= self.end.load(Ordering::Acquire)
    }

    pub fn has_all(&self, from: i64, to: i64) -> bool {
        self.is_done() || (from.max(0) / BLOCK..=(to - 1).max(0) / BLOCK).all(|k| self.has(k as usize))
    }

    pub(crate) fn put(&self, k: usize, s: &[i16]) -> Result<()> {
        let bytes: Vec<u8> = s.iter().flat_map(|v| v.to_le_bytes()).collect();
        let slot = self.slots.fetch_add(1, Ordering::AcqRel);
        let at = slot as u64 * BLOCK as u64 * 4;
        let mut put = 0;
        while put < bytes.len() {
            match self.file.write_at(&bytes[put..], at + put as u64)? {
                0 => bail!("disk full"),
                n => put += n,
            }
        }
        let mut map = self.map.write().unwrap();
        if map.len() <= k {
            map.resize(k + 1, 0);
        }
        map[k] = slot + 1;
        Ok(())
    }

    pub fn read(&self, pos: i64, out: &mut [i16]) {
        out.fill(0);
        let stop = pos + (out.len() / 2) as i64;
        let mut p = pos.max(0);
        let mut bytes = Vec::new();
        while p < stop {
            let k = p / BLOCK;
            let n = ((k + 1) * BLOCK).min(stop) - p;
            if let Some(slot) = self.slot(k as usize) {
                bytes.resize(n as usize * 4, 0);
                let at = (slot * BLOCK as u64 + (p - k * BLOCK) as u64) * 4;
                let mut got = 0;
                while got < bytes.len() {
                    match self.file.read_at(&mut bytes[got..], at + got as u64) {
                        Ok(0) | Err(_) => break,
                        Ok(k) => got += k,
                    }
                }
                let o = ((p - pos) * 2) as usize;
                for (i, ch) in bytes[..got].chunks_exact(2).enumerate() {
                    out[o + i] = i16::from_le_bytes([ch[0], ch[1]]);
                }
            }
            p += n;
        }
    }
}

#[cfg(test)]
pub fn decode_audio(path: &Path) -> Result<PcmCache> {
    let pcm = PcmCache::create()?;
    let r = decode_audio_into(path, &pcm, &Focus::default(), &mut |_, _| {});
    pcm.finish();
    r.map(|_| pcm)
}

struct AudioCollect<'a> {
    pcm: &'a PcmCache,
    more: &'a mut dyn FnMut(usize, &[u8]),
    buf: Vec<i16>,
    block_idx: usize,
    total_frames: i64,
    err: Option<anyhow::Error>,
}

extern "C" fn on_pcm_chunk(ctx: *mut c_void, samples: *const i16, sample_count: usize, _pts_hns: i64) {
    let st = unsafe { &mut *(ctx as *mut AudioCollect) };
    if st.err.is_some() || samples.is_null() || sample_count == 0 {
        return;
    }
    let slice = unsafe { std::slice::from_raw_parts(samples, sample_count) };
    st.buf.extend_from_slice(slice);
    let block_samples = BLOCK as usize * 2;
    while st.buf.len() >= block_samples {
        let block: Vec<i16> = st.buf.drain(..block_samples).collect();
        if let Err(e) = st.pcm.put(st.block_idx, &block) {
            st.err = Some(e);
            return;
        }
        (st.more)(st.block_idx, &levels(&block));
        st.block_idx += 1;
        st.total_frames += BLOCK;
    }
}

pub fn decode_audio_into(path: &Path, pcm: &PcmCache, _focus: &Focus, more: &mut dyn FnMut(usize, &[u8])) -> Result<()> {
    let cp = cpath(path)?;
    let mut collect = AudioCollect {
        pcm,
        more,
        buf: Vec::with_capacity(BLOCK as usize * 2),
        block_idx: 0,
        total_frames: 0,
        err: None,
    };
    let rc = unsafe { mcut_decode_audio_pcm(cp.as_ptr(), on_pcm_chunk, &mut collect as *mut AudioCollect as *mut c_void) };
    if let Some(e) = collect.err {
        return Err(e);
    }
    if rc != 0 {
        bail!("audio decode failed ({rc})");
    }
    if !collect.buf.is_empty() || collect.block_idx == 0 {
        let tail_frames = (collect.buf.len() / 2) as i64;
        collect.total_frames += tail_frames;
        let block_samples = BLOCK as usize * 2;
        collect.buf.resize(block_samples, 0);
        pcm.put(collect.block_idx, &collect.buf)?;
        (collect.more)(collect.block_idx, &levels(&collect.buf));
    }
    pcm.end.store(collect.total_frames, Ordering::Release);
    Ok(())
}

/// Peak level per 10 ms (0..255) of some stereo samples, for drawing waveforms.
fn levels(s: &[i16]) -> Vec<u8> {
    s.chunks(RATE as usize / 100 * 2)
        .map(|b| ((b.iter().map(|v| v.unsigned_abs()).max().unwrap_or(0) as f32 / 32768.0).sqrt() * 255.0).min(255.0) as u8)
        .collect()
}
