//! mCut: a light video editor for Windows and macOS.
//! simple to start with, full editing tools and shortcuts, native UI + tiny-skia + GPU compositing.

#![cfg_attr(windows, windows_subsystem = "windows")]

mod ahead;
#[cfg(windows)]
mod audio_out;
#[cfg(target_os = "macos")]
#[path = "audio_mac.rs"]
mod audio_out;
mod back;
#[cfg(test)]
mod e2e_tests;
mod effects;
mod engine;
#[cfg(windows)]
mod export;
#[cfg(target_os = "macos")]
#[path = "export_mac.rs"]
mod export;
mod focus;
#[cfg(windows)]
mod gpu;
#[cfg(target_os = "macos")]
#[path = "gpu_mac.rs"]
mod gpu;
mod gui;
#[cfg_attr(not(windows), allow(dead_code))]
mod h264;
mod heads;
mod i18n;
#[allow(dead_code)] // shared with mCam: not every icon is used here
mod icons;
#[cfg(windows)]
mod media;
#[cfg(target_os = "macos")]
#[path = "media_mac.rs"]
mod media;
mod model;
#[cfg_attr(not(windows), allow(dead_code))]
mod mp4;
mod platform;
mod prof;
#[cfg(windows)]
mod proxy;
#[cfg(target_os = "macos")]
#[path = "proxy_mac.rs"]
mod proxy;
mod render;
mod store;
#[allow(dead_code)]
mod ui;
mod update;

fn main() {
    // A crash leaves its reason in temp/mcut-crash.txt.
    std::panic::set_hook(Box::new(|info| {
        let bt = std::backtrace::Backtrace::force_capture();
        let _ = std::fs::write(std::env::temp_dir().join("mcut-crash.txt"), format!("{info}\n\n{bt}"));
    }));
    if let Err(e) = gui::run() {
        gui::error_box(&format!("{e:#}"));
    }
}
