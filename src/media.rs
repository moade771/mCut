//! Reading media with what Windows already has: Media Foundation for video and audio
//! (H.264, HEVC, VP9, AAC, MP3, ... whatever codecs the PC has), WIC for photos.
//!
//! - `probe` reads a file's kind, length and size.
//! - `VideoReader` decodes frames to BGRA, scaled by Media Foundation's video processor
//!   when it can (so 4K sources stay cheap in the small preview), seeking only when the
//!   wanted time isn't just ahead of the current frame. With GPU decoding on, decoding,
//!   colour conversion and scaling run on the graphics chip (DXVA through a shared D3D11
//!   device) and only the small finished picture is copied back; if the GPU path fails
//!   for a file, that reader quietly switches to the CPU.
//! - `decode_audio` turns a file's audio into 48 kHz stereo 16-bit PCM in a temporary
//!   file that deletes itself; mixing then just reads sample ranges from it, so long
//!   sources don't sit in memory. It can be read while it's still being filled.
//! - `load_image` decodes a photo (downscaled to at most 1920 px).

use anyhow::{Context, Result, bail};
use std::collections::VecDeque;
use std::fs::File;
use std::os::windows::fs::{FileExt, OpenOptionsExt};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::path::PathBuf;
use windows::Win32::Foundation::{GENERIC_READ, HMODULE};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12;
use windows::Win32::Graphics::Dxgi::IDXGIAdapter;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{GUID, HSTRING, Interface};

use crate::focus::Focus;
use crate::mp4::Sound;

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

const IMAGE_EXT: [&str; 9] = ["png", "jpg", "jpeg", "bmp", "gif", "tif", "tiff", "webp", "jfif"];
const AUDIO_EXT: [&str; 9] = ["mp3", "wav", "m4a", "aac", "flac", "wma", "ogg", "opus", "aiff"];

fn ext(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

pub fn is_image(path: &Path) -> bool {
    IMAGE_EXT.contains(&ext(path).as_str())
}

fn pack(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | lo as u64
}

fn unpack(v: u64) -> (u32, u32) {
    ((v >> 32) as u32, v as u32)
}

unsafe fn attrs(n: u32) -> Result<IMFAttributes> {
    let mut a = None;
    unsafe { MFCreateAttributes(&mut a, n)? };
    a.context("MFCreateAttributes")
}

fn url(path: &Path) -> HSTRING {
    HSTRING::from(path.as_os_str())
}

pub fn probe(path: &Path) -> Result<MediaInfo> {
    if is_image(path) {
        let img = load_image(path, 64)?; // tiny decode just to validate + get the aspect
        let (w, h) = image_size(path).unwrap_or((img.w, img.h));
        return Ok(MediaInfo { kind: MediaKind::Image, duration: 5 * HNS, width: w, height: h, fps: 0.0, has_audio: false });
    }
    let audio_only = AUDIO_EXT.contains(&ext(path).as_str());
    unsafe {
        let r = MFCreateSourceReaderFromURL(&url(path), None).context("this file type isn't supported")?;
        let pv = r.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)?;
        let duration = u64::try_from(&pv).unwrap_or(0) as i64;
        let mut info = MediaInfo { kind: MediaKind::Audio, duration, width: 0, height: 0, fps: 0.0, has_audio: false };
        let mut has_video = false;
        let mut i = 0u32;
        while let Ok(t) = r.GetNativeMediaType(i, 0) {
            let major = t.GetGUID(&MF_MT_MAJOR_TYPE).unwrap_or_default();
            if major == MFMediaType_Video && !has_video && !audio_only {
                if let Ok(sz) = t.GetUINT64(&MF_MT_FRAME_SIZE) {
                    let (w, h) = unpack(sz);
                    info.width = w;
                    info.height = h;
                    has_video = w > 0 && h > 0;
                }
                if let Ok(fr) = t.GetUINT64(&MF_MT_FRAME_RATE) {
                    let (n, d) = unpack(fr);
                    info.fps = if d > 0 { n as f32 / d as f32 } else { 0.0 };
                }
            } else if major == MFMediaType_Audio {
                info.has_audio = true;
            }
            i += 1;
        }
        if has_video {
            info.kind = MediaKind::Video;
        } else if !info.has_audio {
            bail!("no audio or video found");
        }
        if info.duration <= 0 {
            bail!("unknown length");
        }
        Ok(info)
    }
}

// ------------------------------------------------------------------ GPU

/// The D3D11 device and its manager are free-threaded (multithread-protected device).
struct Gpu(IMFDXGIDeviceManager, ID3D11Device);
unsafe impl Send for Gpu {}
unsafe impl Sync for Gpu {}

static GPU: OnceLock<Option<Gpu>> = OnceLock::new();
static USE_GPU: AtomicBool = AtomicBool::new(true);

/// Turn GPU decoding on or off for readers opened from now on.
pub fn set_gpu(on: bool) {
    USE_GPU.store(on, Ordering::Relaxed);
}

/// Is GPU decoding on and a usable graphics device present?
pub fn gpu_available() -> bool {
    gpu_manager().is_some()
}

/// The shared D3D11 device (the same one the decoders write into), if GPU use is on.
pub fn gpu_device() -> Option<ID3D11Device> {
    gpu_manager()?;
    GPU.get().and_then(|g| g.as_ref()).map(|g| g.1.clone())
}

/// One D3D11 device on the default graphics chip, shared by every reader.
fn gpu_manager() -> Option<&'static IMFDXGIDeviceManager> {
    if !USE_GPU.load(Ordering::Relaxed) {
        return None;
    }
    GPU.get_or_init(|| unsafe {
        let mut device = None;
        let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_9_3];
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )
        .ok()?;
        let device: ID3D11Device = device?;
        // Media Foundation and our threads use the device concurrently.
        let mt: ID3D11Multithread = device.cast().ok()?;
        let _ = mt.SetMultithreadProtected(true);
        let mut token = 0;
        let mut manager = None;
        MFCreateDXGIDeviceManager(&mut token, &mut manager).ok()?;
        let manager = manager?;
        manager.ResetDevice(&device, token).ok()?;
        Some(Gpu(manager, device))
    })
    .as_ref()
    .map(|g| &g.0)
}

// ------------------------------------------------------------------ video

pub struct VideoReader {
    r: IMFSourceReader,
    pub w: u32,
    pub h: u32,
    stride: i32,
    cur: Option<Frame>,
    eof: bool,
    /// Decoding on the graphics chip.
    pub gpu: bool,
    path: PathBuf,
    want: Option<(u32, u32)>,
    /// Keep decoded GPU frames as textures (no copy back to memory); `cur.data` is then
    /// empty and the picture is in `cur_sample`.
    keep: bool,
    /// Pictures come as NV12 (`w * h * 3 / 2` bytes) instead of BGRA.
    nv12: bool,
    cur_sample: Option<IMFSample>,
    /// Where reading (re)started: the open or the last seek, until a frame is read.
    fresh: Option<i64>,
    /// `cur` also stands for times from here up to its own start: it was the first frame
    /// after a seek to here (streams often start a little after 0).
    floor: i64,
    /// Taken off the time stamps, see `lateness`.
    late: i64,
    /// See `advance_ahead`.
    coming: VecDeque<Coming>,
    spare: Vec<ID3D11Texture2D>,
    /// Pictures nobody needs any more, to be written over.
    pub used: Arc<Mutex<Vec<Vec<u8>>>>,
}

/// A picture on its way from the graphics chip's memory.
struct Coming {
    ts: i64,
    dur: i64,
    from: Source,
}

enum Source {
    Sample(IMFSample),
    Copy(ID3D11Texture2D),
}

// Used by one thread at a time (all of them in the same multithreaded COM apartment),
// but handed over between them (`ahead`).
unsafe impl Send for VideoReader {}

const VSTREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const ASTREAM: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;

impl VideoReader {
    /// Open `path` decoding to BGRA, scaled to `want` if the video processor can do it.
    /// Uses the GPU when it's enabled and works for this file, else the CPU.
    pub fn open(path: &Path, want: Option<(u32, u32)>) -> Result<Self> {
        Self::open_opts(path, want, false)
    }

    /// Like `open`; with `keep`, GPU-decoded frames stay on the graphics chip (read them
    /// with `gpu_texture`) for the GPU compositor.
    pub fn open_opts(path: &Path, want: Option<(u32, u32)>, keep: bool) -> Result<Self> {
        if let Some(m) = gpu_manager() {
            if let Ok(mut v) = Self::open_with(path, want, Some(m), false) {
                v.keep = keep;
                // Decode one frame now: some files only fail on the GPU when reading.
                if v.frame_at(0).is_ok_and(|f| f.is_some()) {
                    return Ok(v);
                }
            }
        }
        Self::open_with(path, want, None, false)
    }

    /// Like `open`, for making a proxy: NV12 pictures of exactly this size (what encoders
    /// take, and less to copy). Fails if this file can't be decoded like that.
    pub fn open_nv12(path: &Path, size: (u32, u32)) -> Result<Self> {
        let first = |gpu| -> Result<Self> {
            let mut v = Self::open_with(path, Some(size), gpu, true)?;
            if (v.w, v.h) != size || v.next_frame()?.is_none() {
                bail!("no pictures of that size");
            }
            Ok(v)
        };
        if let Some(m) = gpu_manager() {
            if let Ok(v) = first(Some(m)) {
                return Ok(v);
            }
        }
        first(None)
    }

    fn open_with(path: &Path, want: Option<(u32, u32)>, gpu: Option<&IMFDXGIDeviceManager>, nv12: bool) -> Result<Self> {
        unsafe {
            let a = attrs(4)?;
            a.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
            if let Some(m) = gpu {
                a.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, m)?;
                a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            }
            let r = MFCreateSourceReaderFromURL(&url(path), &a)?;
            r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            r.SetStreamSelection(VSTREAM, true)?;
            let mk = |size: Option<(u32, u32)>| -> Result<IMFMediaType> {
                let t = MFCreateMediaType()?;
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                t.SetGUID(&MF_MT_SUBTYPE, if nv12 { &MFVideoFormat_NV12 } else { &MFVideoFormat_RGB32 })?;
                if let Some((w, h)) = size {
                    t.SetUINT64(&MF_MT_FRAME_SIZE, pack(w.max(2) & !1, h.max(2) & !1))?;
                    t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
                }
                Ok(t)
            };
            let scaled = match want {
                Some(s) => r.SetCurrentMediaType(VSTREAM, None, &mk(Some(s))?).is_ok(),
                None => false,
            };
            if !scaled && nv12 {
                bail!("can't scale while decoding");
            }
            if !scaled {
                r.SetCurrentMediaType(VSTREAM, None, &mk(None)?).context("no decoder for this video")?;
            }
            let mut v = Self { r, w: 0, h: 0, stride: 0, cur: None, eof: false, gpu: gpu.is_some(), path: path.to_path_buf(), want, keep: false, nv12, cur_sample: None, fresh: Some(i64::MIN), floor: 0, late: lateness(path)[0], coming: VecDeque::new(), spare: Vec::new(), used: Arc::default() };
            v.read_format()?;
            Ok(v)
        }
    }

    fn read_format(&mut self) -> Result<()> {
        unsafe {
            let t = self.r.GetCurrentMediaType(VSTREAM)?;
            let (w, h) = unpack(t.GetUINT64(&MF_MT_FRAME_SIZE)?);
            self.w = w;
            self.h = h;
            self.stride = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|s| s as i32).unwrap_or((w * 4) as i32);
        }
        Ok(())
    }

    fn seek(&mut self, t: i64) -> Result<()> {
        crate::prof::event(&format!("seek {:.3}", t as f64 / HNS as f64));
        unsafe {
            // (it seeks by the file's own times, half as far off; too early does no harm)
            let pv = PROPVARIANT::from((t + self.late / 2).max(0));
            self.r.SetCurrentPosition(&GUID::zeroed(), &pv)?;
        }
        self.cur = None;
        self.cur_sample = None;
        self.eof = false;
        self.fresh = Some(t);
        Ok(())
    }

    /// Next decoded sample: (time, duration, sample), or None at the end.
    fn read(&mut self) -> Result<Option<(i64, i64, IMFSample)>> {
        for _ in 0..64 {
            let (mut idx, mut flags, mut ts) = (0u32, 0u32, 0i64);
            let mut s = None;
            unsafe { self.r.ReadSample(VSTREAM, 0, Some(&mut idx), Some(&mut flags), Some(&mut ts), Some(&mut s))? };
            if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                self.read_format()?;
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                self.eof = true;
                return Ok(None);
            }
            if let Some(s) = s {
                let d = unsafe { s.GetSampleDuration() }.unwrap_or(0);
                return Ok(Some((ts - self.late, if d > 0 { d } else { HNS / 30 }, s)));
            }
        }
        Ok(None)
    }

    fn copy(&self, s: &IMFSample, ts: i64, dur: i64) -> Result<Frame> {
        let (w, h) = (self.w as usize, self.h as usize);
        if self.nv12 {
            unsafe {
                // (packed rows, whatever the decoder's own layout is)
                let buf = s.ConvertToContiguousBuffer()?;
                let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
                buf.Lock(&mut p, None, Some(&mut len))?;
                let data = (len as usize == w * h * 3 / 2).then(|| std::slice::from_raw_parts(p, len as usize).to_vec());
                buf.Unlock()?;
                return Ok(Frame { w: self.w, h: self.h, ts, dur, data: data.context("unexpected picture layout")? });
            }
        }
        let mut data = vec![0u8; w * h * 4];
        unsafe {
            let buf = s.ConvertToContiguousBuffer()?;
            let rows = |p: *const u8, pitch: isize, data: &mut [u8]| {
                for y in 0..h {
                    let src = std::slice::from_raw_parts(p.offset(y as isize * pitch), w * 4);
                    data[y * w * 4..(y + 1) * w * 4].copy_from_slice(src);
                }
            };
            if let Ok(b2) = buf.cast::<IMF2DBuffer>() {
                let (mut p, mut pitch) = (std::ptr::null_mut(), 0i32);
                b2.Lock2D(&mut p, &mut pitch)?;
                rows(p, pitch as isize, &mut data);
                b2.Unlock2D()?;
            } else {
                let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
                buf.Lock(&mut p, None, Some(&mut len))?;
                let stride = self.stride as isize;
                if (len as usize) >= w * h * 4 {
                    if stride < 0 {
                        rows(p.offset((h as isize - 1) * -stride), stride, &mut data);
                    } else {
                        rows(p, stride.max((w * 4) as isize), &mut data);
                    }
                }
                buf.Unlock()?;
            }
        }
        for px in data.chunks_exact_mut(4) {
            px[3] = 255;
        }
        Ok(Frame { w: self.w, h: self.h, ts, dur, data })
    }

    /// The frame showing at source time `t`.
    pub fn frame_at(&mut self, t: i64) -> Result<Option<&Frame>> {
        if self.gpu {
            if let Err(e) = self.frame_at_inner(t) {
                // The GPU path broke (driver reset, unsupported stream): carry on on the CPU.
                let Ok(mut cpu) = Self::open_with(&self.path.clone(), self.want, None, self.nv12) else { return Err(e) };
                cpu.keep = self.keep;
                *self = cpu;
            } else {
                return Ok(self.cur.as_ref());
            }
        }
        self.frame_at_inner(t)
    }

    fn frame_at_inner(&mut self, t: i64) -> Result<Option<&Frame>> {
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
        let mut pending: Option<(i64, i64, IMFSample)> = None;
        for _ in 0..1200 {
            let Some((ts, d, s)) = self.read()? else { break };
            if ts + d > t {
                pending = Some((ts, d, s));
                break;
            }
            pending = Some((ts, d, s)); // keep the last one in case the stream ends
        }
        let fresh = self.fresh.take();
        if let Some((ts, d, s)) = pending {
            self.floor = match fresh {
                Some(from) if ts > t => from.min(t),
                _ => ts,
            };
            self.set(ts, d, s)?;
        }
        Ok(self.cur.as_ref())
    }

    fn set(&mut self, ts: i64, d: i64, s: IMFSample) -> Result<()> {
        if self.keep && unsafe { s.GetBufferByIndex(0) }.is_ok_and(|b| b.cast::<IMFDXGIBuffer>().is_ok()) {
            self.cur = Some(Frame { w: self.w, h: self.h, ts, dur: d, data: Vec::new() });
            self.cur_sample = Some(s);
        } else {
            self.cur = Some(self.copy(&s, ts, d)?);
            self.cur_sample = None;
        }
        Ok(())
    }
}

impl VideoReader {
    /// The next frame in the file, in memory (reading straight through, e.g. to make a
    /// proxy); None at the end.
    pub fn next_frame(&mut self) -> Result<Option<&Frame>> {
        let Some((ts, d, s)) = self.read()? else { return Ok(None) };
        self.fresh = None;
        self.floor = ts;
        self.cur = Some(self.copy(&s, ts, d)?);
        self.cur_sample = None;
        Ok(self.cur.as_ref())
    }

    /// The next picture `want`ed (time stamp, length), for reading straight through. A few
    /// are decoded ahead, so copying one from the graphics chip doesn't wait for it.
    pub fn advance_ahead(&mut self, want: &dyn Fn(i64, i64) -> bool) -> Result<Option<Frame>> {
        let ahead = if self.gpu && self.nv12 { 4 } else { 1 };
        while !self.eof && self.coming.len() < ahead {
            let Some((ts, dur, s)) = self.read()? else { break };
            self.fresh = None;
            if want(ts, dur) {
                let from = self.start_copy(&s).map_or(Source::Sample(s), Source::Copy);
                self.coming.push_back(Coming { ts, dur, from });
            }
        }
        let Some(c) = self.coming.pop_front() else { return Ok(None) };
        match c.from {
            Source::Sample(s) => self.copy(&s, c.ts, c.dur).map(Some),
            Source::Copy(t) => {
                let data = self.end_copy(&t)?;
                self.spare.push(t);
                Ok(Some(Frame { w: self.w, h: self.h, ts: c.ts, dur: c.dur, data }))
            }
        }
    }

    /// Have the graphics chip copy an NV12 picture to where the processor can read it.
    fn start_copy(&mut self, s: &IMFSample) -> Option<ID3D11Texture2D> {
        if !self.gpu || !self.nv12 {
            return None;
        }
        unsafe {
            let b: IMFDXGIBuffer = s.GetBufferByIndex(0).ok()?.cast().ok()?;
            let mut p = std::ptr::null_mut();
            b.GetResource(&ID3D11Texture2D::IID, &mut p).ok()?;
            let src = ID3D11Texture2D::from_raw(p);
            let sub = b.GetSubresourceIndex().ok()?;
            let mut d = D3D11_TEXTURE2D_DESC::default();
            src.GetDesc(&mut d);
            if d.Format != DXGI_FORMAT_NV12 || d.Width < self.w || d.Height < self.h {
                return None;
            }
            let dev = src.GetDevice().ok()?;
            let to = match self.spare.pop() {
                Some(t) => t,
                None => {
                    let d = D3D11_TEXTURE2D_DESC { MipLevels: 1, ArraySize: 1, Usage: D3D11_USAGE_STAGING, BindFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, MiscFlags: 0, ..d };
                    let mut t = None;
                    dev.CreateTexture2D(&d, None, Some(&mut t)).ok()?;
                    t?
                }
            };
            let ctx = dev.GetImmediateContext().ok()?;
            ctx.CopySubresourceRegion(&to, 0, 0, 0, 0, &src, sub, None);
            // (get going now, not when it's asked for)
            ctx.Flush();
            Some(to)
        }
    }

    fn end_copy(&self, t: &ID3D11Texture2D) -> Result<Vec<u8>> {
        let (w, h) = (self.w as usize, self.h as usize);
        let mut out = self.used.lock().unwrap().pop().unwrap_or_default();
        out.clear();
        out.reserve_exact(w * h * 3 / 2);
        unsafe {
            let ctx = t.GetDevice()?.GetImmediateContext()?;
            let mut d = D3D11_TEXTURE2D_DESC::default();
            t.GetDesc(&mut d);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(t, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let pitch = m.RowPitch as usize;
            let p = m.pData as *const u8;
            for y in 0..h {
                out.extend_from_slice(std::slice::from_raw_parts(p.add(y * pitch), w));
            }
            for y in 0..h / 2 {
                out.extend_from_slice(std::slice::from_raw_parts(p.add((d.Height as usize + y) * pitch), w));
            }
            ctx.Unmap(t, 0);
        }
        Ok(out)
    }

    pub fn is_nv12(&self) -> bool {
        self.nv12
    }

    /// Is `t` on the frame it's on?
    pub fn shows(&self, t: i64) -> bool {
        self.cur.as_ref().is_some_and(|f| t >= f.ts.min(self.floor) && t < f.ts + f.dur)
    }

    /// Go to the key frame at or before `t`, to read on from there with `advance`.
    pub fn start_at(&mut self, t: i64) -> Result<()> {
        self.coming.clear();
        self.seek(t)
    }

    /// Decode the next frame: its time, how long it lasts and whether `want(time, duration)`
    /// asked for its picture (it's then the current one). None at the end.
    pub fn advance(&mut self, want: &dyn Fn(i64, i64) -> bool) -> Result<Option<(i64, i64, bool)>> {
        let Some((ts, d, s)) = self.read()? else { return Ok(None) };
        self.fresh = None;
        let shown = want(ts, d);
        if shown {
            self.set(ts, d, s)?;
        }
        Ok(Some((ts, d, shown)))
    }

    /// Is showing `t` more work than the next frame or two?
    pub fn is_jump(&self, t: i64) -> bool {
        self.cur.as_ref().is_none_or(|f| t < f.ts.min(self.floor) || t > f.ts + 4 * f.dur)
    }

    /// Would showing `t` mean jumping, or decoding a lot of frames in between?
    pub fn is_far(&self, t: i64) -> bool {
        match &self.cur {
            None => t > HNS / 4,
            Some(f) => t < f.ts.min(self.floor) || t > f.ts + HNS / 4,
        }
    }

    /// The frame `frame_at` last returned (its `data` is empty when kept on the GPU).
    pub fn current(&self) -> Option<&Frame> {
        self.cur.as_ref()
    }

    /// The current frame's texture and subresource index, when it was kept on the GPU.
    pub fn gpu_texture(&self) -> Option<(ID3D11Texture2D, u32)> {
        let s = self.cur_sample.as_ref()?;
        unsafe {
            let b: IMFDXGIBuffer = s.GetBufferByIndex(0).ok()?.cast().ok()?;
            let mut p = std::ptr::null_mut();
            b.GetResource(&ID3D11Texture2D::IID, &mut p).ok()?;
            let tex = ID3D11Texture2D::from_raw(p);
            Some((tex, b.GetSubresourceIndex().unwrap_or(0)))
        }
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

fn wic() -> Result<IWICImagingFactory> {
    unsafe { Ok(CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?) }
}

fn image_size(path: &Path) -> Result<(u32, u32)> {
    unsafe {
        let f = wic()?;
        let dec = f.CreateDecoderFromFilename(&url(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let fr = dec.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        fr.GetSize(&mut w, &mut h)?;
        Ok((w, h))
    }
}

/// Decode a photo to BGRA (on black), at most `max` pixels on its long side.
pub fn load_image(path: &Path, max: u32) -> Result<Frame> {
    unsafe {
        let f = wic()?;
        let dec = f.CreateDecoderFromFilename(&url(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).context("can't read this picture")?;
        let fr = dec.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        fr.GetSize(&mut w, &mut h)?;
        if w == 0 || h == 0 {
            bail!("empty picture");
        }
        let mut src: IWICBitmapSource = fr.cast()?;
        let (tw, th) = if w.max(h) > max { fit(w, h, max, max) } else { (w, h) };
        if (tw, th) != (w, h) {
            let sc = f.CreateBitmapScaler()?;
            sc.Initialize(&src, tw, th, WICBitmapInterpolationModeFant)?;
            src = sc.cast()?;
        }
        let conv = WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, &src)?;
        // Premultiplied BGRA: transparent PNGs, GIFs, WebPs... keep their alpha.
        let mut data = vec![0u8; (tw * th * 4) as usize];
        conv.CopyPixels(std::ptr::null(), tw * 4, &mut data)?;
        Ok(Frame { w: tw, h: th, ts: 0, dur: 0, data })
    }
}

// ------------------------------------------------------------------ audio

/// 48 kHz stereo i16 PCM in a self-deleting temporary file, in blocks of a second that
/// can come in any order.
pub struct PcmCache {
    file: File,
    /// Where each block is in the file, plus one; 0: not there yet.
    map: RwLock<Vec<u32>>,
    slots: AtomicU32,
    /// Length in frames, once the end was seen (else `i64::MAX`).
    end: AtomicI64,
    /// Nothing more is coming.
    done: AtomicBool,
}

/// Frames per block.
const BLOCK: i64 = RATE as i64;

impl PcmCache {
    /// A cache holding these stereo samples (tests).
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

    /// An empty cache for `decode_audio_into`.
    pub fn create() -> Result<PcmCache> {
        const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
        // Windows keeps such a file in memory when it can.
        const FILE_ATTRIBUTE_TEMPORARY: u32 = 0x100;
        let tmp = std::env::temp_dir().join(format!("mcut-{}-{}.pcm", std::process::id(), TEMP_N.fetch_add(1, Ordering::Relaxed)));
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .attributes(FILE_ATTRIBUTE_TEMPORARY)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
            .open(&tmp)
            .with_context(|| format!("create {}", tmp.display()))?;
        Ok(PcmCache { file, map: RwLock::new(Vec::new()), slots: AtomicU32::new(0), end: AtomicI64::new(i64::MAX), done: AtomicBool::new(false) })
    }

    /// Its length, as far as it's known.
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

    /// Is there anything in it yet?
    fn any(&self) -> bool {
        self.slots.load(Ordering::Acquire) > 0
    }

    fn slot(&self, k: usize) -> Option<u64> {
        self.map.read().unwrap().get(k).filter(|s| **s > 0).map(|s| (*s - 1) as u64)
    }

    /// Block `k` is there (or past the end).
    fn has(&self, k: usize) -> bool {
        self.slot(k).is_some() || k as i64 * BLOCK >= self.end.load(Ordering::Acquire)
    }

    /// Has all of frames `from..to` been read?
    pub fn has_all(&self, from: i64, to: i64) -> bool {
        self.is_done() || (from.max(0) / BLOCK..=(to - 1).max(0) / BLOCK).all(|k| self.has(k as usize))
    }

    /// Put in block `k` (readers see it once it's written).
    fn put(&self, k: usize, s: &[i16]) -> Result<()> {
        let bytes: Vec<u8> = s.iter().flat_map(|v| v.to_le_bytes()).collect();
        let slot = self.slots.fetch_add(1, Ordering::AcqRel);
        let at = slot as u64 * BLOCK as u64 * 4;
        let mut put = 0;
        while put < bytes.len() {
            match self.file.seek_write(&bytes[put..], at + put as u64)? {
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

    /// Go over from what's there to `s` (`rising`) or from `s` to what's there, over the
    /// length of `s` from frame `at` (inside one block): where stretches that were read
    /// separately meet, they can be some milliseconds apart, and that would click.
    fn blend(&self, at: i64, s: &[i16], rising: bool) -> Result<()> {
        let Some(slot) = self.slot((at / BLOCK) as usize) else { return Ok(()) };
        let mut old = vec![0i16; s.len()];
        self.read(at, &mut old);
        let n = (s.len() / 2) as i32;
        let mix = |i: usize| {
            let k = i as i32 / 2 + 1;
            let k = if rising { k } else { n + 1 - k };
            ((s[i] as i32 * k + old[i] as i32 * (n + 1 - k)) / (n + 1)) as i16
        };
        let bytes: Vec<u8> = (0..s.len()).flat_map(|i| mix(i).to_le_bytes()).collect();
        let to = (slot * BLOCK as u64 + (at % BLOCK) as u64) * 4;
        if self.file.seek_write(&bytes, to)? != bytes.len() {
            bail!("disk full");
        }
        Ok(())
    }

    /// Read stereo frames starting at frame `pos` into `out` (silence outside the file and
    /// where it isn't read yet).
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
                    match self.file.seek_read(&mut bytes[got..], at + got as u64) {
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

static TEMP_N: AtomicU32 = AtomicU32::new(0);

/// Linear resampler + channel mapping for sources the reader won't convert itself.
struct Resampler {
    rate: u32,
    ch: usize,
    pos: f64,
    prev: [f32; 2],
}

impl Resampler {
    fn push(&mut self, input: &[i16], out: &mut Vec<i16>) {
        let frames = input.len() / self.ch.max(1);
        let get = |i: usize| -> [f32; 2] {
            let b = i * self.ch;
            let l = input[b] as f32;
            let r = if self.ch > 1 { input[b + 1] as f32 } else { l };
            [l, r]
        };
        let step = self.rate as f64 / RATE as f64;
        // pos is relative to the start of this block; -1 = the previous block's last frame.
        while self.pos < frames as f64 - 1.0 {
            let i = self.pos.floor();
            let fr = (self.pos - i) as f32;
            let a = if i < 0.0 { self.prev } else { get(i as usize) };
            let b = get((i + 1.0) as usize);
            out.push((a[0] + (b[0] - a[0]) * fr) as i16);
            out.push((a[1] + (b[1] - a[1]) * fr) as i16);
            self.pos += step;
        }
        if frames > 0 {
            self.prev = get(frames - 1);
            self.pos -= frames as f64;
        }
    }
}

/// Decode a file's sound into a new cache, all of it (tests; the app uses `decode_audio_into`).
#[cfg(test)]
pub fn decode_audio(path: &Path) -> Result<PcmCache> {
    let pcm = PcmCache::create()?;
    let r = decode_audio_into(path, &pcm, &Focus::default(), &mut |_, _| {});
    pcm.finish();
    r.map(|_| pcm)
}

/// Decode a file's sound into `pcm`, which can be read from while this runs: the parts
/// `focus` asks for first, if the file allows it. `more` gets every second of it that's
/// ready: which one, and its waveform (100 levels).
pub fn decode_audio_into(path: &Path, pcm: &PcmCache, focus: &Focus, more: &mut dyn FnMut(usize, &[u8])) -> Result<()> {
    let late = sound_lateness(path);
    // Read before: the small file with just its sound is still there.
    let kept = crate::proxy::sound_path(path);
    if kept.exists() {
        match decode_track(&open_file(&kept)?, late, pcm, Some(focus), more) {
            Err(_) if !pcm.any() => drop(std::fs::remove_file(&kept)),
            r => return r,
        }
    }
    // Only the sound of an MP4 / MOV is read from the disk (see `mp4`); anything else, or
    // a file that doesn't work that way, is read whole.
    let quick = sound_only(path).and_then(|s| {
        // (a file that's little else than sound is quick enough itself)
        if std::fs::metadata(path).is_ok_and(|m| m.len() > s.len * 4) {
            let _ = s.save_as(&kept);
        }
        let r = open_sound(&s).and_then(|r| decode_track(&r, late, pcm, Some(focus), more));
        pcm.finish();
        s.close(r.is_ok());
        crate::proxy::trim_sounds(&kept);
        r
    });
    match quick {
        Err(_) if !pcm.any() => decode_track(&open_file(path)?, late, pcm, None, more),
        r => r,
    }
}

/// How much later than they should Windows hands out a file's pictures and its sound. Its
/// MP4 reader adds what the edit list says to leave out instead of taking it away: with
/// B-frames the picture came out 1 to 4 frames late, the sound 0.04 s.
fn lateness(path: &Path) -> [i64; 2] {
    static KNOWN: Mutex<Vec<(PathBuf, [i64; 2])>> = Mutex::new(Vec::new());
    if let Some(k) = KNOWN.lock().unwrap().iter().find(|k| k.0 == path) {
        return k.1;
    }
    let first = |stream: u32| -> Result<i64> {
        unsafe {
            // (as it's in the file, without decoding)
            let r = open_file(path)?;
            r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            r.SetStreamSelection(stream, true)?;
            let (mut flags, mut ts, mut s) = (0u32, 0i64, None);
            r.ReadSample(stream, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut s))?;
            s.context("empty")?;
            Ok(ts)
        }
    };
    // What it says is compared with what it should say, in case a Windows gets it right.
    let should = Sound::starts(path).unwrap_or_default();
    let late = [(VSTREAM, should[0]), (ASTREAM, should[1])].map(|(stream, should)| {
        let late = should.and_then(|s| Some(first(stream).ok()? - s)).unwrap_or(0);
        // (seconds, if it was cut without encoding it again)
        if (0..120 * HNS).contains(&late) { late } else { 0 }
    });
    let mut k = KNOWN.lock().unwrap();
    k.truncate(500);
    k.insert(0, (path.to_path_buf(), late));
    late
}

/// `lateness` of the sound, for `decode_track`.
pub fn sound_lateness(path: &Path) -> i64 {
    lateness(path)[1]
}

pub fn open_file(path: &Path) -> Result<IMFSourceReader> {
    unsafe { Ok(MFCreateSourceReaderFromURL(&url(path), None)?) }
}

pub fn open_sound(s: &Arc<Sound>) -> Result<IMFSourceReader> {
    unsafe { Ok(MFCreateSourceReaderFromByteStream(&s.stream(), None)?) }
}

/// Just the sound of `path`: the track Windows would play.
pub fn sound_only(path: &Path) -> Result<Arc<Sound>> {
    let s = Arc::new(Sound::open(path, 0)?);
    if s.tracks == 1 {
        return Ok(s);
    }
    // Several (game and microphone...): make sure it's the same one.
    let want = packets(&open_file(path)?)?;
    if packets(&open_sound(&s)?)? == want {
        return Ok(s);
    }
    for k in 1..s.tracks {
        let s = Arc::new(Sound::open(path, k)?);
        if packets(&open_sound(&s)?)? == want {
            return Ok(s);
        }
    }
    bail!("can't tell the audio tracks apart")
}

/// Some of the still encoded sound, from the start and the middle of the file.
fn packets(r: &IMFSourceReader) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    unsafe {
        r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        r.SetStreamSelection(ASTREAM, true)?;
        let pv = r.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)?;
        let mid = u64::try_from(&pv).unwrap_or(0) as i64 / 2;
        for at in [0, mid] {
            r.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(at))?;
            for _ in 0..40 {
                let (mut flags, mut s) = (0u32, None);
                r.ReadSample(ASTREAM, 0, None, Some(&mut flags), None, Some(&mut s))?;
                if let Some(s) = s {
                    let buf = s.ConvertToContiguousBuffer()?;
                    let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
                    buf.Lock(&mut p, None, Some(&mut len))?;
                    out.extend_from_slice(std::slice::from_raw_parts(p, len as usize));
                    buf.Unlock()?;
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    break;
                }
            }
        }
    }
    Ok(out)
}

/// Decode the reader's sound into `cache`. With `focus` it jumps to what's needed first;
/// without, it goes from start to end. Every sample goes where its time stamp says, so
/// the sound stays in step with the picture whatever is missing from the recording.
pub fn decode_track(r: &IMFSourceReader, late: i64, cache: &PcmCache, focus: Option<&Focus>, more: &mut dyn FnMut(usize, &[u8])) -> Result<()> {
    unsafe {
        r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        r.SetStreamSelection(ASTREAM, true)?;
        let pcm = MFCreateMediaType()?;
        pcm.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        pcm.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
        pcm.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        pcm.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
        pcm.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        pcm.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
        pcm.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, RATE * 4)?;
        let mut rs = None;
        if r.SetCurrentMediaType(ASTREAM, None, &pcm).is_err() {
            // Let the decoder keep its own rate / channels; convert here.
            let p2 = MFCreateMediaType()?;
            p2.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            p2.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
            p2.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            r.SetCurrentMediaType(ASTREAM, None, &p2).context("no decoder for this audio")?;
            let cur = r.GetCurrentMediaType(ASTREAM)?;
            let rate = cur.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND).unwrap_or(RATE);
            let ch = cur.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).unwrap_or(2).max(1) as usize;
            rs = Some(Resampler { rate, ch, pos: 0.0, prev: [0.0; 2] });
        }
        let long = r.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION).ok().and_then(|v| u64::try_from(&v).ok()).unwrap_or(0) as i64;
        // (without a length there's no telling where to jump to)
        let focus = focus.filter(|_| long > 0);
        let count = if long > 0 { (long / HNS + 2) as usize } else { usize::MAX };
        // What's decoded but not in the cache yet: `buf` starts at frame `at`.
        let mut buf: Vec<i16> = Vec::new();
        let mut at = 0i64;
        let mut fresh = true;
        let mut before: Option<usize> = None;
        let mut last = 0i64;
        loop {
            let k = match focus {
                Some(f) => {
                    let next = f.next(before, HNS, count, &|k| cache.has(k));
                    // Playing, and what it needs is there: leave it the disk.
                    if next.is_some_and(|n| n.1 > 0) && !crate::proxy::room() {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        continue;
                    }
                    next.map(|n| n.0)
                }
                None => Some(before.map_or(0, |b| b + 1)).filter(|k| !cache.has(*k)),
            };
            let Some(k) = k else { break };
            let (start, stop) = (k as i64 * BLOCK, (k as i64 + 1) * BLOCK);
            let jumped = before.map_or(0, |b| b + 1) != k;
            if jumped {
                // A little earlier: decoders need a run-up.
                r.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(((start as i128 * HNS as i128 / RATE as i128) as i64 - HNS / 8 + late / 2).max(0)))?;
                buf.clear();
                fresh = true;
                if let Some(rs) = &mut rs {
                    (rs.pos, rs.prev) = (0.0, [0.0; 2]);
                }
            }
            before = Some(k);
            let mut end = false;
            let meets = cache.slot(k + 1).is_some();
            let need = if meets { stop + FADE } else { stop };
            while !end && (fresh || need > at + (buf.len() / 2) as i64) {
                let (mut flags, mut ts, mut s) = (0u32, 0i64, None);
                r.ReadSample(ASTREAM, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut s))?;
                end = flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0;
                let Some(s) = s else { continue };
                let stamp = (((ts - late) as i128 * RATE as i128 + HNS as i128 / 2).div_euclid(HNS as i128)) as i64;
                if fresh {
                    fresh = false;
                    at = stamp;
                }
                let have = at + (buf.len() / 2) as i64;
                // Time stamps jitter; more than this is a hole in the recording, or an overlap.
                let mut skip = 0;
                if stamp - have > SLACK {
                    buf.resize(buf.len() + ((stamp - have).min(count as i64 * BLOCK) * 2) as usize, 0);
                } else if have - stamp > SLACK {
                    skip = have - stamp;
                }
                let from = buf.len();
                let b = s.ConvertToContiguousBuffer()?;
                let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
                b.Lock(&mut p, None, Some(&mut len))?;
                let samples = std::slice::from_raw_parts(p as *const i16, len as usize / 2);
                match rs.as_mut() {
                    Some(rs) => rs.push(samples, &mut buf),
                    None => buf.extend_from_slice(samples),
                }
                b.Unlock()?;
                if skip > 0 {
                    let to = (from + skip as usize * 2).min(buf.len());
                    buf.drain(from..to);
                }
                last = last.max(at + (buf.len() / 2) as i64);
            }
            if end {
                // (never before what's there already)
                cache.end.fetch_min(last.max(start), Ordering::AcqRel);
            }
            // This second out of `buf`, silent where there's nothing.
            let mut out = vec![0i16; BLOCK as usize * 2];
            let have = at + (buf.len() / 2) as i64;
            let (a, b) = (start.max(at), stop.min(have));
            if b > a {
                out[((a - start) * 2) as usize..((b - start) * 2) as usize].copy_from_slice(&buf[((a - at) * 2) as usize..((b - at) * 2) as usize]);
            }
            if !end || b > a || k == 0 {
                cache.put(k, &out)?;
                more(k, &levels(&out));
            }
            // Smooth seams to the seconds before and after that were read at another time.
            let part = |from: i64| {
                let i = usize::try_from((from - at) * 2).ok()?;
                buf.get(i..i + FADE as usize * 2)
            };
            if let Some(s) = part(start - FADE).filter(|_| jumped && k > 0) {
                cache.blend(start - FADE, s, true)?;
            }
            if let Some(s) = part(stop).filter(|_| meets) {
                cache.blend(stop, s, false)?;
            }
            // The rest is the start of the next one.
            let gone = (stop - at).clamp(0, (buf.len() / 2) as i64);
            buf.drain(..(gone * 2) as usize);
            at += gone;
        }
    }
    Ok(())
}

/// Sound this far (frames: 20 ms) from where its time stamp says is moved there.
const SLACK: i64 = RATE as i64 / 50;

/// See `PcmCache::blend`: 10 ms.
const FADE: i64 = RATE as i64 / 100;

/// Peak level per 10 ms (0..255) of some stereo samples, for drawing waveforms.
fn levels(s: &[i16]) -> Vec<u8> {
    s.chunks(RATE as usize / 100 * 2)
        // Gentle curve so quiet speech is still visible.
        .map(|b| ((b.iter().map(|v| v.unsigned_abs()).max().unwrap_or(0) as f32 / 32768.0).sqrt() * 255.0).min(255.0) as u8)
        .collect()
}
