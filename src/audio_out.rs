//! Sound during playback: a WASAPI shared-mode stream (48 kHz stereo 16-bit; Windows
//! converts to the device format) fed by `render::mix` from its own thread. The stream is
//! opened once and kept, so playback starts at once, and it tells which moment is being
//! heard: the picture follows that (`clock`).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;

use crate::media::RATE;
use crate::model::{HNS, Timeline};

/// Loudest sample (0..32768) per channel since the meters last read them.
static METER: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];

/// The peak level per channel (0..1) since the last call (for the audio meters).
pub fn take_peaks() -> [f32; 2] {
    [METER[0].swap(0, Ordering::Relaxed) as f32 / 32768.0, METER[1].swap(0, Ordering::Relaxed) as f32 / 32768.0]
}

#[derive(Default)]
struct State {
    tl: Option<Arc<Timeline>>,
    /// Playing from this time.
    play: Option<i64>,
    /// Counts the plays (and stops), so the thread notices a new one.
    turn: u64,
    /// What was heard when.
    heard: Option<(i64, Instant)>,
    /// No sound this time (no device...).
    failed: bool,
    quit: bool,
}

pub struct AudioOut {
    s: Arc<(Mutex<State>, Condvar)>,
}

impl AudioOut {
    /// Opens the sound device in the background.
    pub fn open() -> AudioOut {
        let s = Arc::new((Mutex::new(State::default()), Condvar::new()));
        let s2 = s.clone();
        let _ = std::thread::Builder::new().name("audio-out".into()).spawn(move || run(&s2));
        AudioOut { s }
    }

    /// Start playing the timeline from time `t`.
    pub fn play(&self, tl: Arc<Timeline>, t: i64) {
        self.set(|st| (st.tl, st.play) = (Some(tl), Some(t)));
    }

    pub fn stop(&self) {
        self.set(|st| (st.tl, st.play) = (None, None));
    }

    fn set(&self, f: impl FnOnce(&mut State)) {
        let mut st = self.s.0.lock().unwrap();
        f(&mut st);
        st.turn += 1;
        (st.heard, st.failed) = (None, false);
        drop(st);
        self.s.1.notify_all();
    }

    /// The edit changed while playing.
    pub fn set_timeline(&self, tl: Arc<Timeline>) {
        let mut st = self.s.0.lock().unwrap();
        if st.play.is_some() {
            st.tl = Some(tl);
        }
    }

    /// The timeline time being heard now (at normal speed). None: nothing yet.
    pub fn clock(&self) -> Option<i64> {
        let st = self.s.0.lock().unwrap();
        // (if the device stops telling, time doesn't run away)
        st.heard.map(|(t, at)| t + (at.elapsed().as_nanos() / 100).min(HNS as u128) as i64)
    }

    /// Wait until the first sound is heard; false if it doesn't come.
    pub fn wait(&self) -> bool {
        let until = Instant::now() + Duration::from_millis(600);
        let mut st = self.s.0.lock().unwrap();
        while st.heard.is_none() && !st.failed {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            st = self.s.1.wait_timeout(st, left).unwrap().0;
        }
        st.heard.is_some()
    }
}

impl Drop for AudioOut {
    fn drop(&mut self) {
        self.set(|st| (st.tl, st.play, st.quit) = (None, None, true));
    }
}

struct Device {
    id: String,
    client: IAudioClient,
    render: IAudioRenderClient,
    clock: IAudioClock,
    freq: u64,
    size: u32,
}

fn default_device() -> windows::core::Result<(IMMDevice, String)> {
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let dev = en.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let p = dev.GetId()?;
        let id = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        Ok((dev, id))
    }
}

impl Device {
    fn open((dev, id): (IMMDevice, String)) -> windows::core::Result<Device> {
        unsafe {
            let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
            let fmt = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM as u16,
                nChannels: 2,
                nSamplesPerSec: RATE,
                nAvgBytesPerSec: RATE * 4,
                nBlockAlign: 4,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                HNS / 5, // 200 ms buffer
                0,
                &fmt,
                None,
            )?;
            let clock: IAudioClock = client.GetService()?;
            Ok(Device { id, render: client.GetService()?, freq: clock.GetFrequency()?.max(1), clock, size: client.GetBufferSize()?, client })
        }
    }

    /// Mix and hand over `n` frames from `pos`.
    fn fill(&self, n: u32, pos: &mut i64, tl: &Timeline, tmp: &mut Vec<i16>) -> windows::core::Result<()> {
        if n == 0 {
            return Ok(());
        }
        // (mixed before taking the device's buffer: reading may take a moment)
        let mut out = vec![0i16; n as usize * 2];
        crate::render::mix(tl, *pos, &mut out, tmp);
        for ch in 0..2 {
            let peak = out.iter().skip(ch).step_by(2).map(|v| v.unsigned_abs() as u32).max().unwrap_or(0);
            METER[ch].fetch_max(peak, Ordering::Relaxed);
        }
        unsafe {
            let p = self.render.GetBuffer(n)?;
            std::ptr::copy_nonoverlapping(out.as_ptr(), p as *mut i16, out.len());
            self.render.ReleaseBuffer(n, 0)?;
        }
        *pos += n as i64;
        Ok(())
    }

    /// How long it has been playing since `restart`.
    fn played(&self) -> windows::core::Result<i64> {
        let mut p = 0u64;
        unsafe { self.clock.GetPosition(&mut p, None)? };
        Ok((p as i128 * HNS as i128 / self.freq as i128) as i64)
    }
}

fn run(s: &(Mutex<State>, Condvar)) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let mut dev = default_device().and_then(Device::open).ok();
    let mut seen = 0;
    loop {
        let (turn, from) = {
            let mut st = s.0.lock().unwrap();
            loop {
                if st.quit {
                    return;
                }
                if st.turn != seen {
                    seen = st.turn;
                    if let Some(t) = st.play {
                        break (seen, t);
                    }
                }
                st = s.1.wait(st).unwrap();
            }
        };
        // Another device may be the default one by now.
        let now = default_device();
        if !now.as_ref().is_ok_and(|n| dev.as_ref().is_some_and(|d| d.id == n.1)) {
            dev = now.and_then(Device::open).ok();
        }
        if dev.as_ref().is_none_or(|d| play(s, turn, from, d).is_err()) {
            // Unplugged, or none at all: silence, and a fresh start next time.
            dev = None;
            let mut st = s.0.lock().unwrap();
            if st.turn == turn {
                (st.heard, st.failed) = (None, true);
            }
            drop(st);
            s.1.notify_all();
        }
    }
}

fn play(s: &(Mutex<State>, Condvar), turn: u64, from: i64, d: &Device) -> windows::core::Result<()> {
    let mut pos = (from as i128 * RATE as i128 / HNS as i128) as i64;
    let mut tmp = Vec::new();
    // The timeline, while this is still the play to do.
    let current = || {
        let st = s.0.lock().unwrap();
        st.tl.clone().filter(|_| st.turn == turn)
    };
    let Some(tl) = current() else { return Ok(()) };
    unsafe {
        let _ = d.client.Stop();
        d.client.Reset()?;
        d.fill(d.size, &mut pos, &tl, &mut tmp)?;
        d.client.Start()?;
        while let Some(tl) = current() {
            let played = d.played()?;
            if played > 0 {
                let mut st = s.0.lock().unwrap();
                if st.turn == turn {
                    let first = st.heard.is_none();
                    st.heard = Some((from + played, Instant::now()));
                    if first {
                        s.1.notify_all();
                    }
                }
            }
            let pad = d.client.GetCurrentPadding()?;
            d.fill(d.size - pad, &mut pos, &tl, &mut tmp)?;
            std::thread::sleep(Duration::from_millis(if played > 0 { 10 } else { 2 }));
        }
        let _ = d.client.Stop();
    }
    Ok(())
}
