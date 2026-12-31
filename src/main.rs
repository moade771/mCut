//! mCut: a light video editor for Windows.
//! simple to start with, full editing tools and shortcuts, plain Win32 + tiny-skia.

#![windows_subsystem = "windows"]

mod ahead;
mod audio_out;
mod back;
#[cfg(test)]
mod e2e_tests;
mod effects;
mod engine;
mod export;
mod focus;
mod gpu;
mod gui;
mod h264;
mod heads;
mod i18n;
#[allow(dead_code)] // shared with mCam: not every icon is used here
mod icons;
mod media;
mod model;
mod mp4;
mod prof;
mod proxy;
mod render;
mod store;
#[allow(dead_code)]
mod ui;
mod update;

fn main() {
    // A crash leaves its reason in %TEMP%\mcut-crash.txt (the app has no console).
    std::panic::set_hook(Box::new(|info| {
        let bt = std::backtrace::Backtrace::force_capture();
        let _ = std::fs::write(std::env::temp_dir().join("mcut-crash.txt"), format!("{info}\n\n{bt}"));
    }));
    if let Err(e) = gui::run() {
        gui::error_box(&format!("{e:#}"));
    }
}
