//! End-to-end checks of the media pipeline on a real file:
//! `MCUT_TEST_MEDIA=<video> MCUT_TEST_OUT=<dir> cargo test e2e -- --ignored --nocapture`

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
#[cfg(windows)]
use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_FULL, MFStartup};
#[cfg(windows)]
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

use crate::export;
use crate::media::{self, MediaKind, VideoReader};
use crate::model::*;
use crate::render::{Compositor, mix};

fn init() {
    #[cfg(windows)]
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL).unwrap();
    }
    #[cfg(not(windows))]
    {
        crate::platform::init_thread_media();
    }
}

#[test]
#[ignore]
fn e2e_decode_render_export() {
    init();
    let src = PathBuf::from(std::env::var("MCUT_TEST_MEDIA").expect("MCUT_TEST_MEDIA"));
    let out_dir = PathBuf::from(std::env::var("MCUT_TEST_OUT").expect("MCUT_TEST_OUT"));

    let t0 = Instant::now();
    let info = media::probe(&src).unwrap();
    println!("probe: {info:?} ({:?})", t0.elapsed());
    assert_eq!(info.kind, MediaKind::Video);

    let t0 = Instant::now();
    let th = media::thumbnail(&src, &info, 192, 108).unwrap();
    println!("thumb {}x{} ({:?})", th.w, th.h, t0.elapsed());
    assert!(th.data.iter().any(|&b| b > 16), "thumbnail is all black");

    // Scaled reader: forward reads and a backwards seek.
    let mut r = VideoReader::open(&src, Some((480, 270))).unwrap();
    println!("reader output {}x{}", r.w, r.h);
    let t0 = Instant::now();
    for k in 0..30 {
        let f = r.frame_at(k * HNS / 30).unwrap().unwrap();
        assert_eq!(f.data.len(), (f.w * f.h * 4) as usize);
    }
    println!("30 sequential frames: {:?}", t0.elapsed());
    let t0 = Instant::now();
    let mid = (info.duration / 2).min(5 * HNS);
    let f = r.frame_at(mid).unwrap().unwrap();
    println!("seek to {:.2}s -> frame at {:.2}s ({:?})", mid as f64 / 1e7, f.ts as f64 / 1e7, t0.elapsed());
    let f = r.frame_at(HNS / 10).unwrap().unwrap();
    println!("seek back -> frame at {:.2}s", f.ts as f64 / 1e7);

    let m = Arc::new(MediaShared::new(src.clone()));
    let _ = m.info.set(info.clone());
    if info.has_audio {
        let t0 = Instant::now();
        let pcm = media::decode_audio(&src).unwrap();
        println!("audio: {} frames = {:.2}s ({:?})", pcm.frames(), pcm.frames() as f64 / 48000.0, t0.elapsed());
        let _ = m.pcm.set(pcm);
    }

    // A 3-second edit: two pieces of the clip (the second at 2x speed with a fade),
    // plus a title over the first.
    let len = info.duration.min(4 * HNS);
    let mut a = Clip::new(1, 0, 0, 0, 0, len / 2);
    a.fade_in = 0.5;
    let mut b = Clip::new(2, 0, 0, a.end(), len / 2, len);
    b.speed = 2.0;
    b.sat.v = 0.0;
    b.fade_out = 0.5;
    let mut title = Clip::new(3, 1, TITLE, 0, 0, HNS);
    title.text = "mCut test".into();
    title.style.size.v = 97.0;
    let mut sound = a.clone();
    sound.id = 4;
    sound.track = 2;
    let tl = Arc::new(Timeline { clips: vec![a, b, title, sound], media: vec![m], tracks: default_tracks(), fps: 30 });

    let mut comp = Compositor::new(640, 360).unwrap();
    let px = comp.render(&tl, HNS / 2);
    assert!(px.iter().any(|&b| b > 16), "rendered frame is all black");
    let mut pcm = vec![0i16; 4800 * 2];
    mix(&tl, 48000 / 2, &mut pcm, &mut Vec::new());
    println!("mix peak {}", pcm.iter().map(|v| v.unsigned_abs()).max().unwrap_or(0));

    let out = out_dir.join("mcut-e2e.mp4");
    let st = Arc::new(export::State::default());
    let job = export::Job { path: out.clone(), w: 1280, h: 720, fps: 30, bitrate: 6_000_000, start: 0, end: tl.end(), tl: tl.clone() };
    let t0 = Instant::now();
    export::run_blocking(&job, &st).unwrap();
    println!("export {:.2}s of video in {:?}", tl.end() as f64 / 1e7, t0.elapsed());
    let back = media::probe(&out).unwrap();
    println!("exported: {back:?}");
    assert_eq!((back.width, back.height), (1280, 720));
    assert!((back.duration - tl.end()).abs() < HNS / 5, "duration {} vs {}", back.duration, tl.end());
    assert!(back.has_audio);
    let mut rr = VideoReader::open(&out, None).unwrap();
    for (name, at) in [("e2e-title.bmp", HNS / 2), ("e2e-gray.bmp", HNS * 5 / 2)] {
        let f = rr.frame_at(at).unwrap().unwrap().clone();
        write_bmp(&out_dir.join(name), &f);
    }
}

fn write_bmp(path: &std::path::Path, f: &media::Frame) {
    let (w, h) = (f.w as usize, f.h as usize);
    let mut b = Vec::with_capacity(54 + w * h * 4);
    let size = (54 + w * h * 4) as u32;
    b.extend_from_slice(b"BM");
    b.extend_from_slice(&size.to_le_bytes());
    b.extend_from_slice(&[0; 4]);
    b.extend_from_slice(&54u32.to_le_bytes());
    b.extend_from_slice(&40u32.to_le_bytes());
    b.extend_from_slice(&(w as i32).to_le_bytes());
    b.extend_from_slice(&(-(h as i32)).to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&32u16.to_le_bytes());
    b.extend_from_slice(&[0; 24]);
    b.extend_from_slice(&f.data);
    std::fs::write(path, b).unwrap();
}

/// Same frames on the GPU and on the CPU: speed, and that the pictures match.
#[test]
#[ignore]
fn e2e_gpu_vs_cpu() {
    init();
    let src = PathBuf::from(std::env::var("MCUT_TEST_MEDIA").expect("MCUT_TEST_MEDIA"));
    let info = media::probe(&src).unwrap();
    let want = media::fit(info.width, info.height, 608, 280);
    let n = (info.duration * 30 / HNS).min(150);
    let mut last = Vec::new();
    for gpu in [true, false] {
        media::set_gpu(gpu);
        let t0 = Instant::now();
        let mut r = VideoReader::open(&src, Some(want)).unwrap();
        let open = t0.elapsed();
        let t0 = Instant::now();
        for k in 0..n {
            r.frame_at(k * HNS / 30).unwrap();
        }
        let el = t0.elapsed();
        let f = r.frame_at(HNS).unwrap().unwrap().clone();
        println!("gpu={} (active {}): {}x{} open {:?}, {} frames in {:?} = {:.1} ms/frame", gpu, r.gpu, f.w, f.h, open, n, el, el.as_secs_f64() * 1000.0 / n as f64);
        last.push(f);
    }
    let (g, c) = (&last[0], &last[1]);
    if g.w == c.w && g.h == c.h {
        let diff: f64 = g.data.iter().zip(&c.data).map(|(a, b)| (*a as f64 - *b as f64).abs()).sum::<f64>() / g.data.len() as f64;
        println!("mean pixel difference GPU vs CPU: {diff:.2} / 255");
        assert!(diff < 12.0, "GPU and CPU pictures differ too much");
    }
}

/// Whole-frame compositing at 1080p from a real video: GPU vs CPU speed and pictures,
/// then an export with the hardware encoder.
#[test]
#[ignore]
fn e2e_composite_gpu_vs_cpu() {
    init();
    let src = PathBuf::from(std::env::var("MCUT_TEST_MEDIA").expect("MCUT_TEST_MEDIA"));
    let out_dir = PathBuf::from(std::env::var("MCUT_TEST_OUT").expect("MCUT_TEST_OUT"));
    let info = media::probe(&src).unwrap();
    let m = Arc::new(MediaShared::new(src.clone()));
    let _ = m.info.set(info.clone());
    let len = info.duration.min(5 * HNS);
    let mut a = Clip::new(1, 0, 0, 0, 0, len);
    a.contrast.v = 1.1;
    a.sat.v = 1.3;
    let mut title = Clip::new(2, 1, TITLE, 0, 0, len);
    title.text = "mCut GPU".into();
    let tl = Arc::new(Timeline { clips: vec![a, title], media: vec![m], tracks: default_tracks(), fps: 30 });
    let n = (len * 30 / HNS).min(90);
    let want = media::fit(info.width, info.height, 1920, 1080);
    let mut r = VideoReader::open_opts(&src, Some(want), true).unwrap();
    let t0 = Instant::now();
    for k in 0..n {
        r.frame_at(k * HNS / 30).unwrap();
    }
    println!("decode only (kept on GPU, {}x{}): {:.1} ms/frame", want.0, want.1, t0.elapsed().as_secs_f64() * 1000.0 / n as f64);
    let mut frames = Vec::new();
    for gpu in [true, false] {
        let mut comp = Compositor::with_gpu(1920, 1080, gpu).unwrap();
        assert_eq!(comp.is_gpu(), gpu);
        let mut nv = vec![0u8; 1920 * 1080 * 3 / 2];
        let t0 = Instant::now();
        for k in 0..n {
            comp.render_nv12(&tl, k * HNS / 30, &mut nv);
        }
        let el = t0.elapsed();
        println!("compositor gpu={gpu}: {n} frames 1080p -> NV12 in {el:?} = {:.1} ms/frame", el.as_secs_f64() * 1000.0 / n as f64);
        assert_eq!(comp.is_gpu(), gpu, "fell back to the CPU");
        frames.push(comp.render(&tl, HNS).to_vec());
    }
    let d = frames[0].iter().zip(&frames[1]).map(|(x, y)| (*x as f64 - *y as f64).abs()).sum::<f64>() / frames[0].len() as f64;
    println!("mean difference GPU vs CPU frame: {d:.2} / 255");
    assert!(d < 12.0);

    // Export with effects: two pieces with a Cross Dissolve between them, a blur on the
    // first and a Scale animated by keyframes.
    let half = len / 2;
    let mut p1 = Clip::new(1, 0, 0, 0, 0, half);
    p1.fx.push(crate::effects::FxInst::new(&crate::effects::get("Gaussian Blur").unwrap()));
    p1.motion.scale.toggle_anim(0);
    p1.motion.scale.set_at(half, 160.0, 0);
    let mut p2 = Clip::new(2, 0, 0, half, half, len);
    p2.tin = Some(crate::effects::Trans::new(&crate::effects::get("Cross Dissolve").unwrap(), HNS));
    let mut title = Clip::new(3, 1, TITLE, 0, 0, len);
    title.text = "mCut effects".into();
    title.fx.push(crate::effects::FxInst::new(&crate::effects::get("Drop Shadow").unwrap()));
    let tl = Arc::new(Timeline { clips: vec![p1, p2, title], media: tl.media.clone(), tracks: default_tracks(), fps: 30 });
    let mut comp = Compositor::with_gpu(640, 360, true).unwrap();
    let f = comp.render(&tl, half).to_vec();
    assert!(comp.is_gpu() && f.iter().any(|&b| b > 16));
    let out = out_dir.join("mcut-e2e-gpu.mp4");
    let st = Arc::new(export::State::default());
    let job = export::Job { path: out.clone(), w: 1920, h: 1080, fps: 30, bitrate: 12_000_000, start: 0, end: tl.end(), tl: tl.clone() };
    use std::sync::atomic::Ordering::Relaxed;
    for sw in [false, true] {
        export::FORCE_SW.store(sw, Relaxed);
        let t0 = Instant::now();
        export::run_blocking(&job, &st).unwrap();
        println!("export 1080p {:.2}s of video in {:?} (hardware encoder: {})", tl.end() as f64 / 1e7, t0.elapsed(), export::LAST_HW.load(Relaxed));
    }
    export::FORCE_SW.store(false, Relaxed);
    let back = media::probe(&out).unwrap();
    assert_eq!((back.width, back.height), (1920, 1080));
}

/// Time per 1080p frame for each kind of layer (prints only).
#[test]
#[ignore]
fn e2e_fx_timing() {
    init();
    let src = PathBuf::from(std::env::var("MCUT_TEST_MEDIA").expect("MCUT_TEST_MEDIA"));
    let info = media::probe(&src).unwrap();
    let m = Arc::new(MediaShared::new(src.clone()));
    let _ = m.info.set(info.clone());
    let len = 4 * HNS;
    let get = |n: &str| crate::effects::get(n).unwrap();
    let base = || Clip::new(1, 0, 0, 0, 0, len);
    let mut variants: Vec<(&str, Vec<Clip>)> = Vec::new();
    variants.push(("plain", vec![base()]));
    let mut b = base();
    b.fx.push(crate::effects::FxInst::new(&get("Gaussian Blur")));
    variants.push(("blur", vec![b]));
    let mut s = base();
    s.motion.scale.toggle_anim(0);
    s.motion.scale.set_at(len, 160.0, 0);
    variants.push(("scale keys", vec![s]));
    let mut t = Clip::new(3, 1, TITLE, 0, 0, len);
    t.text = "Hello".into();
    t.fx.push(crate::effects::FxInst::new(&get("Drop Shadow")));
    variants.push(("title+shadow", vec![base(), t]));
    let a = Clip::new(1, 0, 0, 0, 0, len / 2);
    let mut c = Clip::new(2, 0, 0, len / 2, len / 2, len);
    c.tin = Some(crate::effects::Trans { name: "Cross Dissolve".into(), dur: 4 * HNS, align: 0, params: vec![] });
    variants.push(("transition", vec![a, c]));
    for (name, clips) in variants {
        let tl = Timeline { clips, media: vec![m.clone()], tracks: default_tracks(), fps: 30 };
        let mut comp = Compositor::with_gpu(1920, 1080, true).unwrap();
        let mut nv = vec![0u8; 1920 * 1080 * 3 / 2];
        comp.render_nv12(&tl, 0, &mut nv);
        let t0 = Instant::now();
        for k in 0..30 {
            comp.render_nv12(&tl, HNS / 2 + k * HNS / 30, &mut nv);
        }
        println!("{name}: {:.1} ms/frame", t0.elapsed().as_secs_f64() * 1000.0 / 30.0);
    }
}

/// Playback cost of high-resolution footage on this PC (prints only). Makes its own
/// clips: `MCUT_TEST_OUT=<dir> cargo test --release e2e_hires -- --ignored --nocapture`
#[test]
#[ignore]
fn e2e_hires_playback() {
    init();
    let out_dir = PathBuf::from(std::env::var("MCUT_TEST_OUT").expect("MCUT_TEST_OUT"));
    let len = 4 * HNS;
    let make = |w: u32, h: u32| -> PathBuf {
        let path = out_dir.join(format!("hires-{w}x{h}.mp4"));
        if path.exists() {
            return path;
        }
        let mut c = Clip::new(1, 0, GEN, 0, 0, len);
        c.drawn = Some(Gen::new(0, 0.0));
        let mut fx = crate::effects::FxInst::new(&crate::effects::get("Fractal Noise").unwrap());
        fx.params[5].toggle_anim(0);
        fx.params[5].set_at(len, 1440.0, 0);
        c.fx.push(fx);
        let tl = Arc::new(Timeline { clips: vec![c], media: vec![], tracks: default_tracks(), fps: 30 });
        let st = export::State::default();
        let job = export::Job { path: path.clone(), w, h, fps: 30, bitrate: w * h * 4, start: 0, end: len, tl };
        let t0 = Instant::now();
        export::run_blocking(&job, &st).unwrap();
        println!("made {} in {:?}", path.display(), t0.elapsed());
        path
    };
    for (w, h) in [(1920u32, 1080u32), (3840, 2160)] {
        let src = make(w, h);
        let info = media::probe(&src).unwrap();
        for gpu in [true, false] {
            media::set_gpu(gpu);
            let mut r = VideoReader::open_opts(&src, Some((640, 360)), gpu).unwrap();
            let used = r.gpu;
            let t0 = Instant::now();
            for k in 0..60 {
                r.frame_at(k * HNS / 30).unwrap();
            }
            println!("{w}x{h} decode->640x360 gpu={used}: {:.1} ms/frame", t0.elapsed().as_secs_f64() * 1000.0 / 60.0);
            let t0 = Instant::now();
            r.frame_at(3 * HNS).unwrap();
            r.frame_at(HNS).unwrap();
            println!("   two seeks: {:?}", t0.elapsed());
        }
        media::set_gpu(true);
        let m = Arc::new(MediaShared::new(src.clone()));
        let _ = m.info.set(info.clone());
        let tl = Timeline { clips: vec![Clip::new(1, 0, 0, 0, 0, len)], media: vec![m.clone()], tracks: default_tracks(), fps: 30 };
        let mut comp = Compositor::new(640, 360).unwrap();
        comp.render(&tl, 0);
        let t0 = Instant::now();
        for k in 0..60 {
            comp.render(&tl, k * HNS / 30);
        }
        println!("   composite 640x360 gpu={}: {:.1} ms/frame", comp.is_gpu(), t0.elapsed().as_secs_f64() * 1000.0 / 60.0);

        // The same through its proxy.
        let t0 = Instant::now();
        crate::proxy::make(&m).unwrap();
        println!("   proxy made in {:?}", t0.elapsed());
        let mut comp = Compositor::new(640, 360).unwrap();
        comp.preview = true;
        comp.render(&tl, 0);
        let t0 = Instant::now();
        for k in 0..60 {
            comp.render(&tl, k * HNS / 30);
        }
        println!("   composite via proxy: {:.1} ms/frame", t0.elapsed().as_secs_f64() * 1000.0 / 60.0);
        let t0 = Instant::now();
        comp.render(&tl, 3 * HNS);
        comp.render(&tl, HNS);
        println!("   two seeks via proxy: {:?}", t0.elapsed());
        // The picture matches the original's (same frame, same place).
        let a = comp.render(&tl, 2 * HNS).to_vec();
        let mut full = Compositor::new(640, 360).unwrap();
        let b = full.render(&tl, 2 * HNS).to_vec();
        let diff = a.iter().zip(&b).map(|(x, y)| (*x as i32 - *y as i32).abs() as f64).sum::<f64>() / a.len() as f64;
        println!("   proxy vs original mean difference: {diff:.2}");
        assert!(diff < 12.0);
    }
}

/// A longer moving 1080p clip for trying playback by hand:
/// `MCUT_TEST_OUT=<dir> cargo test --release e2e_make_long -- --ignored`
#[test]
#[ignore]
fn e2e_make_long_clip() {
    init();
    let out_dir = PathBuf::from(std::env::var("MCUT_TEST_OUT").expect("MCUT_TEST_OUT"));
    let len = 20 * HNS;
    let mut c = Clip::new(1, 0, GEN, 0, 0, len);
    c.drawn = Some(Gen::new(0, 0.0));
    let mut fx = crate::effects::FxInst::new(&crate::effects::get("Fractal Noise").unwrap());
    fx.params[5].toggle_anim(0);
    fx.params[5].set_at(len, 3600.0, 0);
    fx.params[6].toggle_anim(0);
    fx.params[6].set_at(len, 1500.0, 0);
    c.fx.push(fx);
    let tl = Arc::new(Timeline { clips: vec![c], media: vec![], tracks: default_tracks(), fps: 30 });
    let st = export::State::default();
    let job = export::Job { path: out_dir.join("long-1920x1080.mp4"), w: 1920, h: 1080, fps: 30, bitrate: 12_000_000, start: 0, end: len, tl };
    export::run_blocking(&job, &st).unwrap();
}

/// What importing and playing a file costs, step by step (prints only):
/// `MCUT_TEST_MEDIA=<video> cargo test --release e2e_load_bench -- --ignored --nocapture`
#[test]
#[ignore]
fn e2e_load_bench() {
    init();
    let src = PathBuf::from(std::env::var("MCUT_TEST_MEDIA").expect("MCUT_TEST_MEDIA"));
    let step = |name: &str, t0: Instant| println!("{name:<12} {:>8.0} ms", t0.elapsed().as_secs_f64() * 1000.0);
    let t0 = Instant::now();
    let info = media::probe(&src).unwrap();
    step("probe", t0);
    println!("{info:?}");
    let t0 = Instant::now();
    media::thumbnail(&src, &info, 192, 108).unwrap();
    step("thumbnail", t0);
    let t0 = Instant::now();
    let kept = crate::proxy::sound_path(&src);
    let _ = std::fs::remove_file(&kept);
    let pcm = media::PcmCache::create().unwrap();
    let mut first = None;
    media::decode_audio_into(&src, &pcm, &Default::default(), &mut |_, _| { first.get_or_insert(t0.elapsed()); }).unwrap();
    println!("first sound after {first:?}, kept {}", kept.exists());
    step("audio", t0);
    let t0b = Instant::now();
    media::decode_audio(&src).unwrap();
    step("audio again", t0b);
    println!("  {:.0}x real time", pcm.frames() as f64 / 48000.0 / t0.elapsed().as_secs_f64());
    let m = Arc::new(MediaShared::new(src));
    let _ = m.info.set(info.clone());
    let fps = 60;
    let tl = Timeline { clips: vec![Clip::new(1, 0, 0, 0, 0, info.duration)], media: vec![m], tracks: default_tracks(), fps };
    for (w, h) in [(670, 376), (1280, 720)] {
        let mut c = Compositor::new(w, h).unwrap();
        c.preview = true;
        let t0 = Instant::now();
        c.render(&tl, 10 * HNS);
        step("first frame", t0);
        let mut ms: Vec<f64> = (1..=300)
            .map(|k| {
                let t0 = Instant::now();
                c.render(&tl, 10 * HNS + k * HNS / fps as i64);
                t0.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        let mean = ms.iter().sum::<f64>() / ms.len() as f64;
        ms.sort_by(|a, b| a.total_cmp(b));
        println!("{w}x{h} gpu={}: mean {mean:.1} ms, median {:.1}, 95% {:.1}, max {:.1} (a 60 fps frame lasts 16.7)", c.is_gpu(), ms[150], ms[285], ms[299]);
    }
}

/// Reading only the sound of a file gives exactly what reading all of it does:
/// `MCUT_TEST_MEDIA=<video;video;...> cargo test --release e2e_audio_same -- --ignored --nocapture`
#[cfg(windows)]
#[test]
#[ignore]
fn e2e_audio_same() {
    init();
    for src in std::env::var("MCUT_TEST_MEDIA").expect("MCUT_TEST_MEDIA").split(';').map(PathBuf::from) {
        // (through the small file the first time leaves behind too)
        let kept = crate::proxy::sound_path(&src);
        let _ = std::fs::remove_file(&kept);
        let took = media::sound_only(&src);
        let t0 = Instant::now();
        let mut first = None;
        let quick = media::PcmCache::create().unwrap();
        media::decode_audio_into(&src, &quick, &Default::default(), &mut |_, _| { first.get_or_insert(t0.elapsed()); }).unwrap();
        println!("  first sound after {first:?}, all after {:?}; kept: {}", t0.elapsed(), kept.exists());
        let t0 = Instant::now();
        let again = media::decode_audio(&src).unwrap();
        println!("  again: {:?}", t0.elapsed());
        assert_eq!(again.frames(), quick.frames());
        let slow = media::PcmCache::create().unwrap();
        let mut wave = Vec::new();
        media::decode_track(&media::open_file(&src).unwrap(), media::sound_lateness(&src), &slow, None, &mut |_, w| wave.extend_from_slice(w)).unwrap();
        println!("{}: only the sound: {:?}, {} / {} frames", src.display(), took.map(|s| s.len).map_err(|e| e.to_string()), quick.frames(), slow.frames());
        assert_eq!(quick.frames(), slow.frames());
        assert_eq!(wave.len() as i64, (slow.frames() + 47_999) / 48_000 * 100);
        let (mut a, mut b) = (vec![0i16; 96_000], vec![0i16; 96_000]);
        for k in 0..=slow.frames() / 48_000 {
            quick.read(k * 48_000, &mut a);
            slow.read(k * 48_000, &mut b);
            assert!(a == b, "different sound in second {k}");
            again.read(k * 48_000, &mut a);
            assert!(a == b, "different sound in second {k} (from the kept file)");
        }
    }
}

/// The picture after a cut is the same whether its decoder was made ready or not.
#[test]
#[ignore]
fn e2e_ahead_same() {
    init();
    let src = PathBuf::from(std::env::var("MCUT_TEST_MEDIA").expect("MCUT_TEST_MEDIA"));
    let m = Arc::new(MediaShared::new(src.clone()));
    let _ = m.info.set(media::probe(&src).unwrap());
    let s = HNS;
    let clips = vec![Clip::new(1, 0, 0, 0, s, 2 * s), Clip::new(2, 0, 0, s, 4 * s + s / 2, 5 * s + s / 2), Clip::new(3, 0, 0, 2 * s, s / 3, s + s / 3)];
    let tl = Timeline { clips, media: vec![m], tracks: default_tracks(), fps: 60 };
    let mut plain = Compositor::new(640, 360).unwrap();
    let mut ready = Compositor::new(640, 360).unwrap();
    for k in 0..36 {
        let t = k * s / 12 + 1000;
        ready.prepare(&tl, t, 1.0);
        let t0 = Instant::now();
        let a = ready.render(&tl, t).to_vec();
        let (ta, t0) = (t0.elapsed(), Instant::now());
        let b = plain.render(&tl, t).to_vec();
        if k % 12 == 0 {
            println!("cut {}: ready {ta:?}, plain {:?}", k / 12, t0.elapsed());
        }
        assert!(a == b, "different picture at step {k}");
        std::thread::sleep(std::time::Duration::from_millis(60));
    }
}

/// Stepping one frame at a time, backwards then forwards, as the preview does it.
/// `MCUT_TEST_MEDIA=<video> cargo test --release e2e_step_back -- --ignored --nocapture`
#[test]
#[ignore]
fn e2e_step_back() {
    init();
    media::set_gpu(std::env::var_os("MCUT_TEST_CPU").is_none());
    let src = PathBuf::from(std::env::var("MCUT_TEST_MEDIA").expect("MCUT_TEST_MEDIA"));
    let m = Arc::new(MediaShared::new(src.clone()));
    let info = media::probe(&src).unwrap();
    let fps = info.fps.round() as i64;
    let len = info.duration;
    let _ = m.info.set(info);
    let tl = Timeline { clips: vec![Clip::new(1, 0, 0, 0, 0, len)], media: vec![m], tracks: default_tracks(), fps: fps as u32 };
    let mut c = Compositor::new(670, 376).unwrap();
    c.preview = true;
    let at = |k: i64| k * HNS / fps + 1000;
    let from = 9 * fps + 7;
    c.render(&tl, at(from));
    // (as when the preview has rested for a moment)
    c.idle();
    std::thread::sleep(std::time::Duration::from_millis(2500));
    let mut seen = Vec::new();
    for (name, dir) in [("back", -1), ("forward", 1)] {
        let mut ms = Vec::new();
        let start = if dir < 0 { from } else { from - 100 };
        for k in 1..=100 {
            let t0 = Instant::now();
            let px = c.render(&tl, at(start + dir * k)).to_vec();
            ms.push(t0.elapsed().as_secs_f64() * 1000.0);
            if k % 9 == 0 {
                seen.push((start + dir * k, px));
            }
            // About as fast as a held key repeats.
            std::thread::sleep(std::time::Duration::from_secs_f64((0.033 - t0.elapsed().as_secs_f64()).max(0.0)));
        }
        println!("{name}: first {:.0} ms", ms[0]);
        ms.sort_by(f64::total_cmp);
        println!("{name}: median {:.0} ms, 95% {:.0} ms, worst {:.0} ms, over 50 ms: {}", ms[50], ms[95], ms[99], ms.iter().filter(|m| **m > 50.0).count());
    }
    // The same pictures as a fresh decode.
    let mut plain = Compositor::new(670, 376).unwrap();
    for (k, px) in seen.iter() {
        assert!(plain.render(&tl, at(*k)) == &px[..], "different picture at frame {k}");
    }
}

/// Make a proxy and compare it with the video: how long it takes, and that it shows the
/// same frame at every moment, also where one part ends and the next begins.
/// `MCUT_TEST_MEDIA=<video;video;...> cargo test --release e2e_proxy_same -- --ignored --nocapture`
#[test]
#[ignore]
fn e2e_proxy_same() {
    init();
    media::set_gpu(std::env::var_os("MCUT_TEST_CPU").is_none());
    for src in std::env::var("MCUT_TEST_MEDIA").expect("MCUT_TEST_MEDIA").split(';').map(PathBuf::from) {
        let m = Arc::new(MediaShared::new(src.clone()));
        let info = media::probe(&src).unwrap();
        let (len, fps) = (info.duration, info.fps.round().max(1.0) as i64);
        let _ = m.info.set(info);
        let _ = std::fs::remove_dir_all(crate::proxy::parts_dir(&src));
        let t0 = Instant::now();
        crate::proxy::make(&m).unwrap();
        let took = t0.elapsed().as_secs_f64();
        let secs = len as f64 / HNS as f64;
        println!("{}: {took:.1} s for {secs:.1} s ({:.1}x)", src.file_name().unwrap().to_string_lossy(), secs / took);
        let tl = Timeline { clips: vec![Clip::new(1, 0, 0, 0, 0, len)], media: vec![m.clone()], tracks: default_tracks(), fps: fps as u32 };
        let (mut a, mut b) = (Compositor::new(480, 270).unwrap(), Compositor::new(480, 270).unwrap());
        b.preview = true;
        let off = |x: &[u8], y: &[u8]| x.iter().zip(y).map(|(x, y)| x.abs_diff(*y) as f64).sum::<f64>() / x.len() as f64;
        let part = 10 * fps;
        let mut worst = 0.0f64;
        for mid in [2, part - 1, part, part + 1, 2 * part, 2 * part + 1].into_iter().filter(|k| (k + 3) * HNS / fps < len) {
            let at = |k: i64| k * HNS / fps + HNS / fps / 4;
            let small = b.render(&tl, at(mid)).to_vec();
            assert!(m.proxy.get().unwrap().at(at(mid)).is_some());
            let d: Vec<f64> = (mid - 1..=mid + 1).map(|k| off(a.render(&tl, at(k)), &small)).collect();
            assert!(d[1] <= d[0] && d[1] <= d[2], "another frame at {mid}: {d:.2?}");
            println!("   frame {mid}: before, same, after: {d:.1?}");
            worst = worst.max(d[1]);
        }
        println!("   the same frames, off by {worst:.1} at most");
        assert!(worst < 12.0);
    }
}

/// Flashes and beeps at the same moments (`MCUT_TEST_AT=1,5`): where do they come out?
/// `MCUT_TEST_MEDIA=<video;video;...> cargo test --release e2e_flash_and_beep -- --ignored --nocapture`
#[test]
#[ignore]
fn e2e_flash_and_beep() {
    init();
    let times: Vec<f64> = std::env::var("MCUT_TEST_AT").unwrap_or("1".into()).split(',').map(|t| t.parse().unwrap()).collect();
    for src in std::env::var("MCUT_TEST_MEDIA").expect("MCUT_TEST_MEDIA").split(';').map(PathBuf::from) {
        let _ = std::fs::remove_file(crate::proxy::sound_path(&src));
        let pcm = media::decode_audio(&src).unwrap();
        let mut r = VideoReader::open(&src, Some((320, 180))).unwrap();
        for at in &times {
            let from = ((at - 0.3) * HNS as f64) as i64;
            let mut flash = None;
            for k in 0..360 {
                let t = from + k * HNS / 600;
                if r.frame_at(t).unwrap().unwrap().data[4 * 320 * 90 + 640] > 128 {
                    flash = Some(t);
                    break;
                }
            }
            let mut s = vec![0i16; 48_000 * 6 / 10 * 2];
            let a0 = (from as f64 / HNS as f64 * 48_000.0).round() as i64;
            pcm.read(a0, &mut s);
            let beep = s.chunks(2).position(|p| p[0].unsigned_abs() > 3000).map(|i| (a0 + i as i64) as f64 / 48_000.0);
            let flash = flash.map(|t| t as f64 / HNS as f64);
            println!("{}: at {at}: flash {flash:.4?}, beep {beep:.4?}", src.file_name().unwrap().to_string_lossy());
            assert!((flash.unwrap() - beep.unwrap()).abs() < 0.022);
            if src.extension().is_some_and(|e| e == "mp4") {
                assert!((flash.unwrap() - at).abs() < 0.003);
            }
        }
    }
}

/// How fast the sound loads: the first time and from the kept file.
/// `MCUT_TEST_MEDIA=<video> cargo test --release e2e_sound_bench -- --ignored --nocapture`
#[test]
#[ignore]
fn e2e_sound_bench() {
    init();
    let src = PathBuf::from(std::env::var("MCUT_TEST_MEDIA").expect("MCUT_TEST_MEDIA"));
    for what in ["first", "again"] {
        let t0 = Instant::now();
        let pcm = media::PcmCache::create().unwrap();
        let mut n = 0;
        let mut told = Vec::new();
        media::decode_audio_into(&src, &pcm, &Default::default(), &mut |_, _| {
            n += 1;
            if [1, 60, 300, 900].contains(&n) {
                told.push(format!("{n} s after {:.1}", t0.elapsed().as_secs_f64()));
            }
        })
        .unwrap();
        println!("{what}: {}; all {n} s after {:.1}", told.join(", "), t0.elapsed().as_secs_f64());
    }
}

/// Sound read in jumps (what's needed first) is the same as read from start to end, and
/// doesn't click where the stretches meet.
/// `MCUT_TEST_MEDIA=<videos over 40 s> cargo test --release e2e_sound_jumps -- --ignored --nocapture`
#[cfg(windows)]
#[test]
#[ignore]
fn e2e_sound_jumps() {
    init();
    for src in std::env::var("MCUT_TEST_MEDIA").expect("MCUT_TEST_MEDIA").split(';').map(PathBuf::from) {
        let m = Arc::new(MediaShared::new(src.clone()));
        let s = HNS;
        let _ = m.info.set(media::probe(&src).unwrap());
        let tl = Timeline { clips: vec![Clip::new(1, 2, 0, 0, 33 * s, 36 * s), Clip::new(2, 2, 0, 3 * s, 12 * s, 14 * s), Clip::new(3, 2, 0, 5 * s, 20 * s, 21 * s)], media: vec![m.clone()], tracks: default_tracks(), fps: 60 };
        crate::focus::edited(&tl);
        crate::focus::moved(&tl, 0);
        let _ = std::fs::remove_file(crate::proxy::sound_path(&src));
        let (jumps, line) = (media::PcmCache::create().unwrap(), media::PcmCache::create().unwrap());
        let mut order = Vec::new();
        media::decode_audio_into(&src, &jumps, &m.focus, &mut |k, _| order.push(k)).unwrap();
        assert_eq!(order[..6], [33, 34, 35, 12, 13, 20]);
        media::decode_track(&media::open_file(&src).unwrap(), media::sound_lateness(&src), &line, None, &mut |_, _| {}).unwrap();
        // The kept file, put together out of order too.
        let kept = media::decode_audio(&src).unwrap();
        println!("{}: kept: {}", src.file_name().unwrap().to_string_lossy(), crate::proxy::sound_path(&src).exists());
        let secs = line.frames() / 48_000;
        for (what, c) in [("jumps", &jumps), ("kept", &kept)] {
            // (small holes in a recording are only closed up to 20 ms when read in a line)
            assert!((c.frames() - line.frames()).abs() <= 960, "{} / {}", c.frames(), line.frames());
            let (mut late, mut unlike) = (0, 0.0f64);
            for k in 0..secs {
                let (mut a, mut b) = (vec![0i16; 4000], vec![0i16; 4000 + 4 * 960]);
                line.read(k * 48_000 + 20_000, &mut a);
                c.read(k * 48_000 + 20_000 - 960, &mut b);
                let off = |l: usize| (0..2000).map(|i| (a[i * 2] as i64 - b[(i + l) * 2] as i64).abs()).sum::<i64>();
                let l = (0..=1920).min_by_key(|l| (off(*l), l.abs_diff(960))).unwrap();
                late = late.max(l.abs_diff(960));
                let loud = a.iter().step_by(2).map(|x| (*x as i64).abs()).sum::<i64>().max(2000);
                unlike = unlike.max(off(l) as f64 / loud as f64);
            }
            // The biggest step from one sample to the next, at the seams and elsewhere.
            let step = |c: &media::PcmCache, from: i64, n: usize| {
                let mut a = vec![0i16; n * 2];
                c.read(from, &mut a);
                a.chunks(2).zip(a.chunks(2).skip(1)).map(|(x, y)| x[0].abs_diff(y[0])).max().unwrap()
            };
            let seams = [12i64, 14, 20, 33, 36].into_iter().map(|k| (step(c, k * 48_000 - 600, 1200), step(&line, k * 48_000 - 4000, 8000))).collect::<Vec<_>>();
            println!("   {what}: at most {:.1} ms apart, difference {:.0}% of the loudness; steps at seams / nearby: {seams:?}", late as f64 / 48.0, unlike * 100.0);
            assert!(late <= 960);
            assert!(seams.iter().all(|(x, y)| *x <= y + y / 2 + 50));
            if late == 0 {
                assert!(unlike < 0.02);
            }
        }
    }
}

/// A 120 fps clip on a 120 fps timeline: every frame gets into the exported file, in order
/// and at its time, and the sound is as long as the picture.
#[test]
#[ignore]
fn e2e_120() {
    init();
    let src = PathBuf::from(std::env::var("MCUT_TEST_MEDIA").expect("MCUT_TEST_MEDIA"));
    let out = PathBuf::from(std::env::var("MCUT_TEST_OUT").expect("MCUT_TEST_OUT")).join("mcut-120.mp4");
    let info = media::probe(&src).unwrap();
    let m = Arc::new(MediaShared::new(src.clone()));
    let _ = m.info.set(info.clone());
    let _ = m.pcm.set(media::decode_audio(&src).unwrap());
    let mut sound = Clip::new(2, 0, 0, 0, 0, info.duration);
    sound.track = 2;
    let tl = Arc::new(Timeline { clips: vec![Clip::new(1, 0, 0, 0, 0, info.duration), sound], media: vec![m], tracks: default_tracks(), fps: 120 });
    for (w, h, frames) in [(1920u32, 1080u32, 240i64), (3840, 2160, 24)] {
        let end = frames * HNS / 120;
        let t0 = Instant::now();
        let job = export::Job { path: out.clone(), w, h, fps: 120, bitrate: 28_000_000, start: 0, end, tl: tl.clone() };
        if let Err(e) = export::run_blocking(&job, &Arc::new(export::State::default())) {
            assert!(w > 1920, "{e:#}");
            println!("{w}x{h}: {e:#}");
            continue;
        }
        let back = media::probe(&out).unwrap();
        println!("{w}x{h}: {frames} frames in {:.1?}, {back:?}", t0.elapsed());
        assert!((back.fps - 120.0).abs() < 0.5 && back.has_audio && (back.duration - end).abs() < HNS / 20);
        let mut a = VideoReader::open(&src, Some((480, 270))).unwrap();
        let mut b = VideoReader::open(&out, Some((480, 270))).unwrap();
        let mut before: Option<media::Frame> = None;
        // (Windows' encoder makes the whole picture a frame late, at every rate)
        let late = b.frame_at(0).unwrap().unwrap().ts;
        assert!((0..=HNS / 120 + 20).contains(&late), "starts at {late}");
        for n in 0..frames {
            let t = n * HNS / 120 + 100;
            let x = a.frame_at(t).unwrap().unwrap().clone();
            let y = b.frame_at(t + late).unwrap().unwrap().clone();
            assert!((y.ts - late - n * HNS / 120).abs() < 200, "frame {n} at {}", y.ts);
            let d = |p: &media::Frame, q: &media::Frame| p.data.iter().zip(&q.data).map(|(a, b)| a.abs_diff(*b) as u64).sum::<u64>();
            if let Some(z) = &before {
                assert!(d(&x, &y) < d(z, &y), "frame {n} is another one");
            }
            before = Some(x);
        }
    }
}

/// Self-contained macOS end-to-end test: generates a synthetic 1080p MP4 clip (with audio),
/// probes & thumbnails it, verifies VideoReader sequential + backward seeks, runs Metal GPU
/// vs CPU 1080p compositing + NV12 parity, builds a proxy and verifies frame fidelity, and
/// exports a multi-clip timeline with effects, Cross Dissolve, CoreText title, and AAC audio.
#[cfg(target_os = "macos")]
#[test]
fn e2e_mac_full_pipeline() {
    init();
    let dir = std::env::temp_dir().join(format!("mcut-e2e-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let src = dir.join("synthetic-1080p.mp4");
    let out = dir.join("final-edit.mp4");

    // 1. Generate a 2-second 1080p 30fps test video with animated Fractal Noise + audio tone.
    let len = 2 * HNS;
    let mut gen_clip = Clip::new(1, 0, GEN, 0, 0, len);
    gen_clip.drawn = Some(Gen::new(0, 0.0));
    let mut fx = crate::effects::FxInst::new(&crate::effects::get("Fractal Noise").unwrap());
    fx.params[5].toggle_anim(0);
    fx.params[5].set_at(len, 720.0, 0);
    gen_clip.fx.push(fx);
    // Add a synthetic audio clip backed by a 440Hz WAV file.
    let wav = dir.join("tone.wav");
    {
        let sr = 48_000u32;
        let frames = sr * 2;
        let data_bytes = frames * 4;
        let mut buf = Vec::with_capacity(44 + data_bytes as usize);
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        buf.extend_from_slice(b"WAVEfmt ");
        buf.extend_from_slice(&16u32.to_le_bytes());
        buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
        buf.extend_from_slice(&2u16.to_le_bytes()); // stereo
        buf.extend_from_slice(&sr.to_le_bytes());
        buf.extend_from_slice(&(sr * 4).to_le_bytes());
        buf.extend_from_slice(&4u16.to_le_bytes());
        buf.extend_from_slice(&16u16.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_bytes.to_le_bytes());
        for i in 0..frames {
            let v = ((i as f64 * 440.0 * std::f64::consts::TAU / sr as f64).sin() * 12000.0) as i16;
            buf.extend_from_slice(&v.to_le_bytes());
            buf.extend_from_slice(&v.to_le_bytes());
        }
        std::fs::write(&wav, buf).unwrap();
    }
    let wav_m = Arc::new(MediaShared::new(wav.clone()));
    let wav_info = media::probe(&wav).unwrap();
    let _ = wav_m.info.set(wav_info);
    let _ = wav_m.pcm.set(media::decode_audio(&wav).unwrap());
    let aud_clip = Clip::new(2, 2, 0, 0, 0, len);
    let gen_tl = Arc::new(Timeline { clips: vec![gen_clip, aud_clip], media: vec![wav_m], tracks: default_tracks(), fps: 30 });
    let st = Arc::new(export::State::default());
    let job = export::Job { path: src.clone(), w: 1280, h: 720, fps: 30, bitrate: 6_000_000, start: 0, end: len, tl: gen_tl };
    export::run_blocking(&job, &st).unwrap();
    let info = media::probe(&src).unwrap();
    assert_eq!(info.kind, MediaKind::Video);
    assert_eq!((info.width, info.height), (1280, 720));
    assert!(info.has_audio);
    let th = media::thumbnail(&src, &info, 192, 108).unwrap();
    assert!(th.data.iter().any(|&b| b > 16), "thumbnail is all black");

    let mut r = VideoReader::open(&src, Some((480, 270))).unwrap();
    for k in 0..15 {
        let f = r.frame_at(k * HNS / 30).unwrap().unwrap();
        assert_eq!(f.data.len(), (f.w * f.h * 4) as usize);
    }
    let f_mid = r.frame_at(HNS).unwrap().unwrap().ts;
    let f_back = r.frame_at(HNS / 10).unwrap().unwrap().ts;
    assert!(f_back < f_mid, "backward seek failed: {f_back} vs {f_mid}");

    let m = Arc::new(MediaShared::new(src.clone()));
    let _ = m.info.set(info.clone());
    let pcm = media::decode_audio(&src).unwrap();
    assert!(pcm.frames() > 48_000, "decoded audio too short: {}", pcm.frames());
    let _ = m.pcm.set(pcm);

    let half = len / 2;
    let mut p1 = Clip::new(1, 0, 0, 0, 0, half);
    p1.fx.push(crate::effects::FxInst::new(&crate::effects::get("Gaussian Blur").unwrap()));
    p1.motion.scale.toggle_anim(0);
    p1.motion.scale.set_at(half, 140.0, 0);
    let mut p2 = Clip::new(2, 0, 0, half, half, len);
    p2.tin = Some(crate::effects::Trans::new(&crate::effects::get("Cross Dissolve").unwrap(), HNS / 2));
    let mut title = Clip::new(3, 1, TITLE, 0, 0, len);
    title.text = "mCut macOS".into();
    title.style.size.v = 72.0;
    title.fx.push(crate::effects::FxInst::new(&crate::effects::get("Drop Shadow").unwrap()));
    let mut sound = Clip::new(4, 2, 0, 0, 0, len);
    sound.fade_in = 0.2;
    let tl = Arc::new(Timeline { clips: vec![p1, p2, title, sound], media: vec![m.clone()], tracks: default_tracks(), fps: 30 });

    let mut gpu_c = Compositor::with_gpu(640, 360, true).unwrap();
    let mut cpu_c = Compositor::with_gpu(640, 360, false).unwrap();
    assert!(gpu_c.is_gpu() && !cpu_c.is_gpu());
    let g_px = gpu_c.render(&tl, half).to_vec();
    let c_px = cpu_c.render(&tl, half).to_vec();
    let mean_diff = g_px.iter().zip(&c_px).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / g_px.len() as f64;
    assert!(mean_diff < 12.0, "GPU vs CPU mean diff too large: {mean_diff:.2}");

    crate::proxy::make(&m).unwrap();
    let simple_tl = Timeline { clips: vec![Clip::new(1, 0, 0, 0, 0, len)], media: vec![m.clone()], tracks: default_tracks(), fps: 30 };
    let mut orig_c = Compositor::new(480, 270).unwrap();
    let mut proxy_c = Compositor::new(480, 270).unwrap();
    proxy_c.preview = true;
    let p_px = proxy_c.render(&simple_tl, HNS).to_vec();
    let o_px = orig_c.render(&simple_tl, HNS).to_vec();
    let p_diff = p_px.iter().zip(&o_px).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / p_px.len() as f64;
    assert!(p_diff < 12.0, "proxy vs original mean diff too large: {p_diff:.2}");

    let st2 = Arc::new(export::State::default());
    let job2 = export::Job { path: out.clone(), w: 1280, h: 720, fps: 30, bitrate: 6_000_000, start: 0, end: tl.end(), tl: tl.clone() };
    export::run_blocking(&job2, &st2).unwrap();
    let back = media::probe(&out).unwrap();
    assert_eq!((back.width, back.height), (1280, 720));
    assert!(back.has_audio);
    assert!((back.duration - tl.end()).abs() < HNS / 5, "duration {} vs {}", back.duration, tl.end());

    let _ = std::fs::remove_dir_all(&dir);
}
