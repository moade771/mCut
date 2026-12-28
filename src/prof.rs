//! A tiny profiler for finding slow spots: set `MCUT_PROFILE=1` and every two seconds
//! the average time of each measured step (and how often it ran) is appended to
//! `%TEMP%\mcut-profile.txt`. Costs nothing when the variable isn't set.

use std::sync::Mutex;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

struct State {
    since: Instant,
    /// (name, total time, count)
    rows: Vec<(&'static str, Duration, u32)>,
}

fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("MCUT_PROFILE").is_some())
}

/// `MCUT_PROFILE=2`: also log single events as they happen (`event`).
fn tracing() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("MCUT_PROFILE").is_ok_and(|v| v == "2"))
}

/// Log one event right away (with `MCUT_PROFILE=2`), e.g. a slow frame and why.
pub fn event(what: &str) {
    if !tracing() {
        return;
    }
    static T0: OnceLock<Instant> = OnceLock::new();
    let t = T0.get_or_init(Instant::now).elapsed().as_secs_f64();
    let path = std::env::temp_dir().join("mcut-trace.txt");
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        // (one write: several threads log at once)
        let _ = f.write_all(format!("{t:9.3} {what}\n").as_bytes());
    }
}

fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(State { since: Instant::now(), rows: Vec::new() }))
}

/// Time of one run of step `name`.
pub fn add(name: &'static str, d: Duration) {
    if !enabled() {
        return;
    }
    let Ok(mut s) = state().lock() else { return };
    match s.rows.iter_mut().find(|r| r.0 == name) {
        Some(r) => {
            r.1 += d;
            r.2 += 1;
        }
        None => s.rows.push((name, d, 1)),
    }
    if s.since.elapsed() >= Duration::from_secs(2) {
        let secs = s.since.elapsed().as_secs_f64();
        let mut txt = format!("--- {secs:.1} s\n");
        for (n, t, c) in &s.rows {
            txt += &format!("{n:<24} {:>8.2} ms avg  {:>6.1} /s\n", t.as_secs_f64() * 1000.0 / *c as f64, *c as f64 / secs);
        }
        let path = std::env::temp_dir().join("mcut-profile.txt");
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = f.write_all(txt.as_bytes());
        }
        s.rows.clear();
        s.since = Instant::now();
    }
}

/// Measures the rest of the scope it's made in.
pub struct Timer(&'static str, Instant);

impl Drop for Timer {
    fn drop(&mut self) {
        add(self.0, self.1.elapsed());
    }
}

pub fn time(name: &'static str) -> Timer {
    Timer(name, Instant::now())
}
