//! Export: render every frame with the same compositor as the preview (on the GPU when
//! possible, which also converts to NV12), and hand it to Media Foundation's H.264
//! encoder (the graphics chip's own when it has one); the mixed sound goes in as AAC.
//! Written to `<name>.part` and renamed when complete.

use anyhow::{Context, Result, bail};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
use windows::core::HSTRING;

use crate::media::RATE;
use crate::model::{HNS, Timeline};
use crate::render::{Compositor, mix};

pub const WM_EXPORT_PROGRESS: u32 = WM_APP + 20;

pub struct Job {
    pub path: PathBuf,
    pub w: u32,
    pub h: u32,
    pub fps: u32,
    pub bitrate: u32,
    pub start: i64,
    pub end: i64,
    pub tl: Arc<Timeline>,
}

#[derive(Default)]
pub struct State {
    pub pct: AtomicU32,
    pub cancel: AtomicBool,
    pub done: Mutex<Option<Result<PathBuf, String>>>,
}

pub fn spawn(job: Job, st: Arc<State>, hwnd: HWND) {
    let hw = hwnd.0 as isize;
    let _ = std::thread::Builder::new().name("export".into()).spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let post = || unsafe {
            let _ = PostMessageW(Some(HWND(hw as *mut _)), WM_EXPORT_PROGRESS, WPARAM(0), LPARAM(0));
        };
        let r = run(&job, &st, &post).map(|_| job.path.clone()).map_err(|e| format!("{e:#}"));
        *st.done.lock().unwrap() = Some(r);
        post();
    });
}

/// Export on the calling thread (tests).
#[cfg(test)]
pub fn run_blocking(job: &Job, st: &State) -> Result<()> {
    run(job, st, &|| {})
}

fn pack(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | lo as u64
}

unsafe fn video_type(j: &Job, sub: &windows::core::GUID) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, sub)?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pack(j.w, j.h))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pack(j.fps, 1))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
        t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        Ok(t)
    }
}

unsafe fn sample(bytes: &[u8], t: i64, d: i64) -> Result<IMFSample> {
    unsafe {
        let buf = MFCreateMemoryBuffer(bytes.len() as u32)?;
        let mut p = std::ptr::null_mut();
        buf.Lock(&mut p, None, None)?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        buf.Unlock()?;
        buf.SetCurrentLength(bytes.len() as u32)?;
        let s = MFCreateSample()?;
        s.AddBuffer(&buf)?;
        s.SetSampleTime(t)?;
        s.SetSampleDuration(d.max(1))?;
        Ok(s)
    }
}

fn run(j: &Job, st: &State, post: &dyn Fn()) -> Result<()> {
    if j.end <= j.start {
        bail!("nothing to export");
    }
    // Sound that's still being read (just imported) would be missing from the file.
    for m in &j.tl.media {
        while m.pcm.get().is_some_and(|p| !p.is_done()) || (m.pcm.get().is_none() && m.audio_due.load(Ordering::Relaxed)) {
            if st.cancel.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    // The graphics chip's encoder when there is one (much faster); if it refuses the
    // job or fails along the way, start over with Windows' software encoder.
    #[cfg(test)]
    let try_hw = !FORCE_SW.load(Ordering::Relaxed);
    #[cfg(not(test))]
    let try_hw = true;
    if try_hw && crate::media::gpu_available() {
        match run_with(j, st, post, true) {
            Ok(()) => return Ok(()),
            Err(_) if st.cancel.load(Ordering::Relaxed) => bail!("cancelled"),
            Err(_) => {}
        }
    }
    run_with(j, st, post, false)
}

/// Which encoder the last export used (tests).
#[cfg(test)]
pub static FORCE_SW: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
pub static LAST_HW: AtomicBool = AtomicBool::new(false);

fn run_with(j: &Job, st: &State, post: &dyn Fn(), hw: bool) -> Result<()> {
    let part = j.path.with_extension("mp4.part");
    let mut comp = Compositor::new(j.w, j.h).context("out of memory")?;
    unsafe {
        let mut a = None;
        MFCreateAttributes(&mut a, 2)?;
        let a = a.context("attributes")?;
        a.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
        if hw {
            a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        }
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(part.as_os_str()), None, &a).with_context(|| format!("cannot create {}", part.display()))?;

        let out = video_type(j, &MFVideoFormat_H264)?;
        out.SetUINT32(&MF_MT_AVG_BITRATE, j.bitrate)?;
        out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        let vs = writer.AddStream(&out).context("no H.264 encoder on this PC")?;
        writer.SetInputMediaType(vs, &video_type(j, &MFVideoFormat_NV12)?, None).context("H.264 encoder rejected the frame size")?;

        let ao = MFCreateMediaType()?;
        ao.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        ao.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
        ao.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        ao.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
        ao.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        ao.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 192_000 / 8)?;
        let as_ = writer.AddStream(&ao).context("no AAC encoder on this PC")?;
        let ai = MFCreateMediaType()?;
        ai.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        ai.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
        ai.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        ai.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
        ai.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        ai.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
        ai.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, RATE * 4)?;
        writer.SetInputMediaType(as_, &ai, None)?;
        writer.BeginWriting().context("start encoding")?;

        let fps = j.fps.max(1) as i64;
        let frames = ((j.end - j.start) as i128 * fps as i128 / HNS as i128).max(1) as i64;
        let (w, h) = (j.w as usize, j.h as usize);
        let mut nv12 = vec![0u8; w * h * 3 / 2];
        let mut pcm: Vec<i16> = Vec::new();
        let mut tmp = Vec::new();
        let a0 = (j.start as i128 * RATE as i128 / HNS as i128) as i64;
        let mut apos: i64 = 0; // sample frames written
        let mut last_pct = u32::MAX;
        for n in 0..frames {
            if st.cancel.load(Ordering::Relaxed) {
                drop(writer);
                let _ = std::fs::remove_file(&part);
                bail!("cancelled");
            }
            let t = j.start + (n as i128 * HNS as i128 / fps as i128) as i64;
            comp.render_nv12(&j.tl, t, &mut nv12);
            let vt = (n as i128 * HNS as i128 / fps as i128) as i64;
            let vt1 = ((n + 1) as i128 * HNS as i128 / fps as i128) as i64;
            writer.WriteSample(vs, &sample(&nv12, vt, vt1 - vt)?)?;
            // Sound up to the end of this frame.
            let aend = ((n + 1) as i128 * RATE as i128 / fps as i128) as i64;
            if aend > apos {
                let cnt = (aend - apos) as usize;
                pcm.resize(cnt * 2, 0);
                mix(&j.tl, a0 + apos, &mut pcm, &mut tmp);
                let bytes = std::slice::from_raw_parts(pcm.as_ptr() as *const u8, pcm.len() * 2);
                let at = (apos as i128 * HNS as i128 / RATE as i128) as i64;
                let at1 = (aend as i128 * HNS as i128 / RATE as i128) as i64;
                writer.WriteSample(as_, &sample(bytes, at, at1 - at)?)?;
                apos = aend;
            }
            let pct = ((n + 1) * 100 / frames) as u32;
            if pct != last_pct {
                last_pct = pct;
                st.pct.store(pct, Ordering::Relaxed);
                post();
            }
        }
        writer.Finalize().context("finish the MP4")?;
    }
    #[cfg(test)]
    LAST_HW.store(hw, Ordering::Relaxed);
    drop(comp);
    if j.path.exists() {
        let _ = std::fs::remove_file(&j.path);
    }
    std::fs::rename(&part, &j.path).context("move the finished video into place")?;
    Ok(())
}
