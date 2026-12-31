//! Cross-platform OS utilities (paths, locale, thread priority, SHA-256, HTTP).

use std::path::PathBuf;

/// Opaque window handle (`HWND` on Windows, `NSWindow*` on macOS).
pub type WinHandle = isize;

/// Callback invoked on the main thread when a background thread posts an app message.
#[cfg(target_os = "macos")]
static MSG_HANDLER: std::sync::OnceLock<fn(WinHandle, u32, usize, isize)> = std::sync::OnceLock::new();

#[cfg(target_os = "macos")]
pub fn set_app_msg_handler(f: fn(WinHandle, u32, usize, isize)) {
    let _ = MSG_HANDLER.set(f);
}

/// Post an asynchronous app message (`WM_ENGINE_FRAME`, `WM_EXPORT_PROGRESS`, etc.)
/// to the GUI main loop from any background thread.
pub fn post_app_msg(hwnd: WinHandle, msg: u32, wparam: usize, lparam: isize) {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
        let _ = PostMessageW(Some(HWND(hwnd as *mut _)), msg, WPARAM(wparam), LPARAM(lparam));
    }
    #[cfg(target_os = "macos")]
    {
        if hwnd == 0 {
            return;
        }
        unsafe extern "C" {
            fn mcut_dispatch_main_msg(hwnd: isize, msg: u32, wparam: usize, lparam: isize);
        }
        unsafe {
            mcut_dispatch_main_msg(hwnd, msg, wparam, lparam);
        }
    }
}

#[cfg(target_os = "macos")]
#[unsafe(no_mangle)]
pub extern "C" fn mcut_rust_handle_app_msg(hwnd: isize, msg: u32, wparam: usize, lparam: isize) {
    if let Some(f) = MSG_HANDLER.get() {
        f(hwnd, msg, wparam, lparam);
    }
}

/// Display refresh rate in Hz (supports ProMotion 120 Hz on macOS).
pub fn display_refresh_rate(hwnd: WinHandle) -> u32 {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn mcut_display_refresh_rate(hwnd: isize) -> u32;
        }
        let hz = unsafe { mcut_display_refresh_rate(hwnd) };
        if hz > 1 { hz } else { 60 }
    }
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::Graphics::Gdi::{
            DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW,
            MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow,
        };
        use windows::core::PCWSTR;
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        let mut dm = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
        let ok = GetMonitorInfoW(MonitorFromWindow(HWND(hwnd as *mut _), MONITOR_DEFAULTTONEAREST), &mut mi.monitorInfo).as_bool()
            && EnumDisplaySettingsW(PCWSTR(mi.szDevice.as_ptr()), ENUM_CURRENT_SETTINGS, &mut dm).as_bool();
        if ok && dm.dmDisplayFrequency > 1 { dm.dmDisplayFrequency } else { 60 }
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = hwnd;
        60
    }
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn mcut_system_lang() -> u32;
    fn mcut_set_thread_low_priority();
    fn mcut_sha256(data: *const u8, len: usize, out: *mut u8);
    fn mcut_http_get(
        url: *const std::ffi::c_char,
        max_bytes: usize,
        out_buf: *mut *mut u8,
        out_len: *mut usize,
        err_buf: *mut std::ffi::c_char,
        err_cap: usize,
    ) -> i32;
    fn mcut_free(ptr: *mut std::ffi::c_void);
}

/// Application Support / AppData folder: `~/Library/Application Support/mCut` on macOS,
/// `%APPDATA%\mCut` on Windows.
pub fn app_support_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library").join("Application Support").join("mCut"))
    }
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("mCut"))
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config").join("mCut"))
    }
}

/// Cache / LocalAppData folder: `~/Library/Caches/mCut` on macOS,
/// `%LOCALAPPDATA%\mCut` on Windows.
pub fn caches_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library").join("Caches").join("mCut"))
    }
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("mCut"))
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache").join("mCut"))
    }
}

/// Default folder for projects: `~/Documents/mCut Projects`.
pub fn default_project_dir() -> PathBuf {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE")
            .map(|u| PathBuf::from(u).join("Documents").join("mCut Projects"))
            .unwrap_or_else(|| PathBuf::from("."))
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join("Documents").join("mCut Projects"))
            .unwrap_or_else(|| PathBuf::from("."))
    }
}

/// System UI language mapped to `i18n::LANG_NAMES` index.
pub fn system_lang() -> usize {
    #[cfg(target_os = "macos")]
    {
        unsafe { mcut_system_lang() as usize }
    }
    #[cfg(windows)]
    {
        let id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3FF;
        match id {
            0x0C => 1,
            0x01 => 2,
            0x0A => 3,
            0x07 => 4,
            _ => 0,
        }
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        0
    }
}

/// Initialize COM on Windows background threads; no-op on macOS.
pub fn init_thread_media() {
    #[cfg(windows)]
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_MULTITHREADED,
        );
    }
}

/// Lower current thread priority for background proxy / thumbnail work.
pub fn set_thread_low_priority() {
    #[cfg(target_os = "macos")]
    unsafe {
        mcut_set_thread_low_priority();
    }
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
    }
}

/// Lowercase hex SHA-256 of `data`.
#[cfg(target_os = "macos")]
pub fn sha256_hex(data: &[u8]) -> String {
    let mut hash = [0u8; 32];
    unsafe {
        mcut_sha256(data.as_ptr(), data.len(), hash.as_mut_ptr());
    }
    let mut s = String::with_capacity(64);
    for b in hash {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

/// Simple synchronous HTTP(S) GET using macOS `NSURLSession`.
#[cfg(target_os = "macos")]
pub fn http_get(url: &str, max_bytes: usize) -> anyhow::Result<Vec<u8>> {
    use anyhow::bail;
    let c_url = std::ffi::CString::new(url)?;
    let mut buf: *mut u8 = std::ptr::null_mut();
    let mut len: usize = 0;
    let mut err = [0u8; 256];
    let rc = unsafe {
        mcut_http_get(
            c_url.as_ptr(),
            max_bytes,
            &mut buf,
            &mut len,
            err.as_mut_ptr() as *mut std::ffi::c_char,
            err.len(),
        )
    };
    if rc != 0 {
        let msg = unsafe { std::ffi::CStr::from_ptr(err.as_ptr() as *const std::ffi::c_char) }
            .to_string_lossy()
            .into_owned();
        if msg.is_empty() {
            bail!("HTTP request failed ({rc})");
        } else {
            bail!("{msg}");
        }
    }
    let bytes = if buf.is_null() {
        Vec::new()
    } else {
        let slice = unsafe { std::slice::from_raw_parts(buf, len) };
        let v = slice.to_vec();
        unsafe { mcut_free(buf as *mut std::ffi::c_void) };
        v
    };
    Ok(bytes)
}
