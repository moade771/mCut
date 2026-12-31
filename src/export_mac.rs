//! Export on macOS: Metal/CPU compositor -> AVFoundation `AVAssetWriter`
//! (VideoToolbox hardware H.264 + CoreAudio AAC) with atomic `.mp4.part` -> `.mp4` rename.

use anyhow::{Context, Result, bail};
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use crate::media::RATE;
use crate::model::{HNS, Timeline};
use crate::platform::{WinHandle, post_app_msg};
use crate::render::{Compositor, mix};

pub const WM_EXPORT_PROGRESS: u32 = 0x8000 + 20;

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
    fn mcut_writer_video_ready(ptr: *mut c_void) -> i32;
    fn mcut_writer_audio_ready(ptr: *mut c_void) -> i32;
    fn mcut_writer_status_ok(ptr: *mut c_void) -> i32;
    fn mcut_writer_mark_video_done(ptr: *mut c_void);
    fn mcut_writer_mark_audio_done(ptr: *mut c_void);
    fn mcut_writer_write_nv12(ptr: *mut c_void, nv12: *const u8, w: u32, h: u32, pts_hns: i64) -> i32;
    fn mcut_writer_write_pcm(ptr: *mut c_void, pcm: *const i16, frames: u32, pts_hns: i64) -> i32;
    fn mcut_writer_finish(ptr: *mut c_void, err_buf: *mut c_char, err_cap: usize) -> i32;
    fn mcut_writer_cancel(ptr: *mut c_void);
}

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

#[cfg(test)]
pub static FORCE_SW: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
pub static LAST_HW: AtomicBool = AtomicBool::new(false);

pub fn spawn(job: Job, st: Arc<State>, hwnd: WinHandle) {
    let _ = std::thread::Builder::new().name("export".into()).spawn(move || {
        let post = || post_app_msg(hwnd, WM_EXPORT_PROGRESS, 0, 0);
        let r = run(&job, &st, &post).map(|_| job.path.clone()).map_err(|e| format!("{e:#}"));
        *st.done.lock().unwrap() = Some(r);
        post();
    });
}

#[cfg(test)]
pub fn run_blocking(job: &Job, st: &State) -> Result<()> {
    run(job, st, &|| {})
}

fn run(j: &Job, st: &State, post: &dyn Fn()) -> Result<()> {
    if j.end <= j.start {
        bail!("nothing to export");
    }
    for m in &j.tl.media {
        while m.pcm.get().is_some_and(|p| !p.is_done()) || (m.pcm.get().is_none() && m.audio_due.load(Ordering::Relaxed)) {
            if st.cancel.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    let part = j.path.with_extension("mp4.part");
    let c_part = CString::new(part.as_os_str().as_encoded_bytes()).context("invalid export path")?;
    let mut comp = Compositor::new(j.w, j.h).context("out of memory")?;

    let mut err = [0u8; 512];
    let writer = unsafe {
        mcut_writer_open(
            c_part.as_ptr(),
            j.w,
            j.h,
            j.fps,
            j.bitrate,
            true,
            err.as_mut_ptr() as *mut c_char,
            err.len(),
        )
    };
    if writer.is_null() {
        let msg = unsafe { CStr::from_ptr(err.as_ptr() as *const c_char) }.to_string_lossy().into_owned();
        bail!("cannot start MP4 export: {msg}");
    }

    let fps = j.fps.max(1) as i64;
    let frames = ((j.end - j.start) as i128 * fps as i128 / HNS as i128).max(1) as i64;
    let total_audio = ((frames as i128 * RATE as i128) / fps as i128).max(1) as i64;
    let (w, h) = (j.w as usize, j.h as usize);
    let mut nv12 = vec![0u8; w * h * 3 / 2];
    let mut pcm: Vec<i16> = Vec::new();
    let mut tmp = Vec::new();
    let a0 = (j.start as i128 * RATE as i128 / HNS as i128) as i64;
    let mut v_next: i64 = 0;
    let mut a_next: i64 = 0;
    let mut v_marked = false;
    let mut a_marked = false;
    let mut last_pct = u32::MAX;
    const ACHUNK: i64 = 2048;

    while v_next < frames || a_next < total_audio {
        if st.cancel.load(Ordering::Relaxed) {
            unsafe { mcut_writer_cancel(writer) };
            let _ = std::fs::remove_file(&part);
            bail!("cancelled");
        }
        let v_want = v_next < frames;
        let a_want = a_next < total_audio;
        let v_ready = v_want && unsafe { mcut_writer_video_ready(writer) } != 0;
        let a_ready = a_want && unsafe { mcut_writer_audio_ready(writer) } != 0;
        if !v_ready && !a_ready {
            if unsafe { mcut_writer_status_ok(writer) } == 0 {
                unsafe { mcut_writer_cancel(writer) };
                let _ = std::fs::remove_file(&part);
                bail!("AVAssetWriter stopped unexpectedly");
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
            continue;
        }
        let v_pts = (v_next as i128 * HNS as i128 / fps as i128) as i64;
        let a_pts = (a_next as i128 * HNS as i128 / RATE as i128) as i64;
        if a_ready && (!v_ready || a_pts <= v_pts) {
            let cnt = (total_audio - a_next).min(ACHUNK) as usize;
            pcm.resize(cnt * 2, 0);
            mix(&j.tl, a0 + a_next, &mut pcm, &mut tmp);
            let rc = unsafe { mcut_writer_write_pcm(writer, pcm.as_ptr(), cnt as u32, a_pts) };
            if rc != 0 {
                unsafe { mcut_writer_cancel(writer) };
                let _ = std::fs::remove_file(&part);
                bail!("audio encode failed ({rc})");
            }
            a_next += cnt as i64;
            if a_next >= total_audio && !a_marked {
                unsafe { mcut_writer_mark_audio_done(writer) };
                a_marked = true;
            }
        } else if v_ready {
            let t = j.start + v_pts;
            comp.render_nv12(&j.tl, t, &mut nv12);
            let rc = unsafe { mcut_writer_write_nv12(writer, nv12.as_ptr(), j.w, j.h, v_pts) };
            if rc != 0 {
                unsafe { mcut_writer_cancel(writer) };
                let _ = std::fs::remove_file(&part);
                bail!("video frame encode failed ({rc})");
            }
            v_next += 1;
            if v_next >= frames && !v_marked {
                unsafe { mcut_writer_mark_video_done(writer) };
                v_marked = true;
            }
            let pct = (v_next * 100 / frames) as u32;
            if pct != last_pct {
                last_pct = pct;
                st.pct.store(pct, Ordering::Relaxed);
                post();
            }
        }
    }

    let rc = unsafe { mcut_writer_finish(writer, err.as_mut_ptr() as *mut c_char, err.len()) };
    if rc != 0 {
        let msg = unsafe { CStr::from_ptr(err.as_ptr() as *const c_char) }.to_string_lossy().into_owned();
        let _ = std::fs::remove_file(&part);
        bail!("finish MP4 failed: {msg}");
    }
    #[cfg(test)]
    LAST_HW.store(true, Ordering::Relaxed);
    drop(comp);
    if j.path.exists() {
        let _ = std::fs::remove_file(&j.path);
    }
    std::fs::rename(&part, &j.path).context("move the finished video into place")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::{Frame, MediaInfo, MediaKind, PcmCache, VideoReader, decode_audio, probe};
    use crate::model::{Clip, MediaShared, TITLE, default_tracks};

    #[test]
    fn exports_mp4_with_video_title_effects_and_audio_then_probes_and_decodes_back() {
        let dir = std::env::temp_dir();
        let out = dir.join(format!("mcut-mac-stage3-{}.mp4", std::process::id()));
        let _ = std::fs::remove_file(&out);

        // Synthetic 160x90 image + 1 second 440 Hz stereo audio tone + title + Glow effect
        let (iw, ih) = (160u32, 90u32);
        let mut data = vec![0u8; (iw * ih * 4) as usize];
        for y in 0..ih {
            for x in 0..iw {
                let o = ((y * iw + x) * 4) as usize;
                data[o..o + 4].copy_from_slice(&[40, 120, 220, 255]); // BGRA warm orange
            }
        }
        let mut samples = vec![0i16; RATE as usize * 2];
        for i in 0..RATE as usize {
            let v = ((i as f32 * 440.0 * std::f32::consts::TAU / RATE as f32).sin() * 12000.0) as i16;
            samples[i * 2] = v;
            samples[i * 2 + 1] = v;
        }
        let m = Arc::new(MediaShared::new("synth.png".into()));
        let _ = m.info.set(MediaInfo { kind: MediaKind::Image, duration: HNS, width: iw, height: ih, fps: 0.0, has_audio: true });
        let _ = m.image.set(Frame { w: iw, h: ih, ts: 0, dur: 0, data });
        let _ = m.pcm.set(PcmCache::from_samples(&samples));

        let mut img_clip = Clip::new(1, 0, 0, 0, 0, HNS);
        if let Some(def) = crate::effects::get("Gaussian Blur") {
            let mut fx = crate::effects::FxInst::new(&def);
            fx.params[0].v = 4.0;
            img_clip.fx.push(fx);
        }
        let mut title = Clip::new(2, 1, TITLE, 0, 0, HNS);
        title.text = "mCut macOS".into();
        let audio_clip = Clip::new(3, 2, 0, 0, 0, HNS);

        let tl = Arc::new(Timeline {
            clips: vec![img_clip, title, audio_clip],
            media: vec![m],
            tracks: default_tracks(),
            fps: 30,
        });

        let job = Job {
            path: out.clone(),
            w: 320,
            h: 180,
            fps: 30,
            bitrate: 2_000_000,
            start: 0,
            end: HNS,
            tl,
        };
        let st = State::default();
        run_blocking(&job, &st).expect("export MP4");
        assert!(out.exists());

        // Probe the exported MP4 with AVFoundation
        let info = probe(&out).expect("probe exported MP4");
        assert_eq!(info.kind, MediaKind::Video);
        assert_eq!((info.width, info.height), (320, 180));
        assert!(info.has_audio);
        assert!(info.duration >= HNS * 8 / 10);

        // Decode video frame back via VideoReader (CPU + Metal zero-copy)
        let mut vr = VideoReader::open(&out, None).expect("VideoReader::open");
        let f = vr.frame_at(HNS / 2).expect("frame_at").expect("some frame");
        assert_eq!((f.w, f.h), (320, 180));
        assert_eq!(f.data.len(), 320 * 180 * 4);
        // Orange pixels should still be warm (R > B)
        let corner = (10 * 320 + 10) * 4;
        assert!(f.data[corner + 2] > f.data[corner] + 60, "corner pixel {:?}", &f.data[corner..corner + 4]);

        // Decode audio back via AVFoundation and verify non-silent tone
        let pcm = decode_audio(&out).expect("decode_audio");
        let mut back_pcm = vec![0i16; 4096 * 2];
        pcm.read(RATE as i64 / 4, &mut back_pcm);
        let peak = back_pcm.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
        assert!(peak > 3000, "exported audio too quiet: peak={peak}");

        let _ = std::fs::remove_file(&out);
    }
}
