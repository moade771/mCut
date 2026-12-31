//! Updating mCut from its GitHub releases.
//!
//! `check` asks GitHub for the newest release and looks for `mCut-<version>-win64.zip` in
//! it (the version comes from that name, not from the release's tag, so the program that
//! gets installed is the one that was promised). `install` downloads it, compares its
//! SHA-256 with the one GitHub gives, takes `mcut.exe` out and puts it where the running
//! one is: Windows lets a running program be renamed, so the old one steps aside as
//! `mcut.<number>.old` and is deleted the next time mCut starts.
//!
//! Both work on their own thread and say how it goes through `state` (and `set_notify`).

use anyhow::{Context, Result, anyhow, bail};
#[cfg(windows)]
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
#[cfg(windows)]
use windows::Win32::Networking::WinHttp::*;
#[cfg(windows)]
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
#[cfg(windows)]
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RELEASES_PAGE: &str = "https://github.com/moade771/mCut/releases/latest";
/// The effects library of the website.
pub const EFFECTS_PAGE: &str = "https://mcut.idiken.com/effects";

// (a test build can be pointed at a local server when it's compiled)
const API: &str = match option_env!("MCUT_TEST_UPDATE") {
    Some(u) => u,
    None => "https://api.github.com/repos/moade771/mCut/releases/latest",
};
const FILES: &str = match option_env!("MCUT_TEST_UPDATE") {
    Some(_) => "http://localhost:",
    None => "https://github.com/moade771/mCut/releases/download/",
};

/// Nothing we download is bigger.
const MAX_ZIP: usize = 64 << 20;

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub size: u64,
    url: String,
    sha256: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// Nothing asked yet (or a check in the background that failed).
    Idle,
    Checking,
    Newest,
    Available(Release),
    /// Percent.
    Downloading(Release, u8),
    /// Installed: runs from the next start.
    Ready(String),
    Failed(String),
}

static STATE: Mutex<State> = Mutex::new(State::Idle);
static NOTIFY: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

pub fn state() -> State {
    STATE.lock().map(|s| s.clone()).unwrap_or(State::Idle)
}

fn set(s: State) {
    if let Ok(mut g) = STATE.lock() {
        *g = s;
    }
    if let Some(n) = NOTIFY.get() {
        n();
    }
}

/// Called (on any thread) when `state` changed.
pub fn set_notify(f: Box<dyn Fn() + Send + Sync>) {
    let _ = NOTIFY.set(f);
}

/// Look for a newer version. `quiet`: a failure isn't reported (the check at the start).
pub fn check(quiet: bool) {
    if matches!(state(), State::Checking | State::Downloading(..) | State::Ready(_)) {
        return;
    }
    set(State::Checking);
    std::thread::spawn(move || {
        set(match newest() {
            Ok(Some(r)) if newer(&r.version, VERSION) => State::Available(r),
            Ok(_) => State::Newest,
            Err(_) if quiet => State::Idle,
            Err(e) => State::Failed(format!("{e:#}")),
        })
    });
}

/// Download and install the release found by `check`.
pub fn install() {
    let State::Available(r) = state() else { return };
    set(State::Downloading(r.clone(), 0));
    std::thread::spawn(move || {
        let done = std::env::current_exe().context("mcut.exe").and_then(|exe| {
            let mut last = 0;
            let zip = get(&r.url, MAX_ZIP, |n| {
                let pct = (n as u64 * 100 / r.size.max(1)).min(100) as u8;
                if pct != last {
                    last = pct;
                    set(State::Downloading(r.clone(), pct));
                }
            })?;
            if sha256(&zip)? != r.sha256 {
                bail!("The download is damaged.");
            }
            replace(&exe, &exe_from_zip(&zip)?)
        });
        set(match done {
            Ok(()) => State::Ready(r.version),
            Err(e) => State::Failed(format!("{e:#}")),
        });
    });
}

/// Start the installed version (when this one has finished), with the same project.
pub fn start_again(project: Option<PathBuf>) {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).args(project).spawn();
    }
}

/// Delete what an update left beside the program. (One that's still running stays.)
pub fn clean_up() {
    let Ok(exe) = std::env::current_exe() else { return };
    let (Some(dir), Some(stem)) = (exe.parent(), exe.file_stem().and_then(|s| s.to_str())) else { return };
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.file_name().to_str().is_some_and(|n| is_left_over(n, stem)) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// `mcut.123.old`
fn is_left_over(name: &str, stem: &str) -> bool {
    let n = name.strip_prefix(stem).and_then(|n| n.strip_prefix('.')).and_then(|n| n.strip_suffix(".old"));
    n.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn replace(exe: &Path, new: &[u8]) -> Result<()> {
    let tmp = exe.with_extension("new");
    let old = exe.with_extension(format!("{}.old", std::process::id()));
    std::fs::write(&tmp, new).with_context(|| format!("Can't write in {}", exe.parent().unwrap_or(exe).display()))?;
    let _ = std::fs::remove_file(&old);
    let r = std::fs::rename(exe, &old).and_then(|_| {
        std::fs::rename(&tmp, exe).inspect_err(|_| {
            // Put the old one back.
            let _ = std::fs::rename(&old, exe);
        })
    });
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r.context("Can't replace mcut.exe")
}

// ------------------------------------------------------------------ the release

fn numbers(v: &str) -> Option<Vec<u32>> {
    v.split('.').map(|p| p.parse().ok()).collect()
}

fn newer(a: &str, b: &str) -> bool {
    match (numbers(a), numbers(b)) {
        (Some(mut a), Some(mut b)) => {
            let n = a.len().max(b.len());
            a.resize(n, 0);
            b.resize(n, 0);
            a > b
        }
        _ => false,
    }
}

fn newest() -> Result<Option<Release>> {
    let text = String::from_utf8(get(API, 4 << 20, |_| {})?)?;
    release(&Json::parse(&text).ok_or_else(|| anyhow!("GitHub's answer can't be read"))?)
}

/// Release notes without the Markdown marks for titles and bold text.
fn plain(md: &str) -> String {
    let lines: Vec<&str> = md.lines().map(|l| l.trim_start_matches('#').trim()).collect();
    lines.join("\n").replace("**", "").trim().to_string()
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
const ASSET_SUFFIX: &str = "-macos-arm64.zip";
#[cfg(all(target_os = "macos", not(target_arch = "aarch64")))]
const ASSET_SUFFIX: &str = "-macos-x86_64.zip";
#[cfg(not(target_os = "macos"))]
const ASSET_SUFFIX: &str = "-win64.zip";

/// The release in GitHub's answer; None when it has no zip for us.
fn release(j: &Json) -> Result<Option<Release>> {
    for f in j.get("assets").map(Json::items).unwrap_or_default() {
        let text = |k: &str| f.get(k).and_then(Json::text).unwrap_or("");
        let Some(version) = text("name").strip_prefix("mCut-").and_then(|n| n.strip_suffix(ASSET_SUFFIX)) else { continue };
        if numbers(version).is_none() {
            continue;
        }
        let url = text("browser_download_url");
        let sha256 = text("digest").strip_prefix("sha256:").unwrap_or("");
        if !url.starts_with(FILES) || sha256.len() != 64 {
            bail!("GitHub's answer can't be used");
        }
        return Ok(Some(Release {
            version: version.to_string(),
            notes: plain(j.get("body").and_then(Json::text).unwrap_or("")),
            size: f.get("size").and_then(Json::num).unwrap_or(0.0) as u64,
            url: url.to_string(),
            sha256: sha256.to_ascii_lowercase(),
        }));
    }
    Ok(None)
}

// ------------------------------------------------------------------ downloading

#[cfg(windows)]
struct Handle(*mut c_void);

#[cfg(windows)]
impl Handle {
    fn new(h: *mut c_void) -> Result<Self> {
        if h.is_null() { Err(windows::core::Error::from_thread().into()) } else { Ok(Self(h)) }
    }
}

#[cfg(windows)]
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

/// GET `url` (redirects are followed, never from https to http).
#[cfg(windows)]
fn get(url: &str, max: usize, mut progress: impl FnMut(usize)) -> Result<Vec<u8>> {
    let wide: Vec<u16> = url.encode_utf16().collect();
    let mut p = URL_COMPONENTS {
        dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
        dwHostNameLength: u32::MAX,
        dwUrlPathLength: u32::MAX,
        dwExtraInfoLength: u32::MAX,
        ..Default::default()
    };
    unsafe {
        WinHttpCrackUrl(&wide, 0, &mut p)?;
        let part = |s: PWSTR, n: u32| if s.is_null() { &[][..] } else { std::slice::from_raw_parts(s.0, n as usize) };
        let host = HSTRING::from_wide(part(p.lpszHostName, p.dwHostNameLength));
        let mut path = part(p.lpszUrlPath, p.dwUrlPathLength).to_vec();
        path.extend_from_slice(part(p.lpszExtraInfo, p.dwExtraInfoLength));
        let path = HSTRING::from_wide(&path);
        let flags = if url.starts_with("https://") { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };

        let agent = HSTRING::from(format!("mCut/{VERSION}"));
        let ses = Handle::new(WinHttpOpen(&agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(ses.0, 15_000, 15_000, 15_000, 30_000)?;
        let con = Handle::new(WinHttpConnect(ses.0, &host, p.nPort, 0))?;
        let req = Handle::new(WinHttpOpenRequest(con.0, w!("GET"), &path, PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags))?;
        WinHttpSendRequest(req.0, None, None, 0, 0, 0).map_err(|_| anyhow!("No connection to {host}"))?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut()).map_err(|_| anyhow!("No answer from {host}"))?;
        let (mut code, mut n) = (0u32, 4u32);
        WinHttpQueryHeaders(req.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut code as *mut u32 as *mut c_void), &mut n, std::ptr::null_mut())?;
        if code != 200 {
            bail!("{host} answered {code}");
        }
        let mut out = Vec::new();
        let mut buf = vec![0u8; 64 << 10];
        loop {
            let mut got = 0u32;
            WinHttpReadData(req.0, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut got).context("The connection was lost")?;
            if got == 0 {
                return Ok(out);
            }
            out.extend_from_slice(&buf[..got as usize]);
            if out.len() > max {
                bail!("The download is too big.");
            }
            progress(out.len());
        }
    }
}

#[cfg(windows)]
fn sha256(data: &[u8]) -> Result<String> {
    let mut h = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut h) }.ok()?;
    Ok(h.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(target_os = "macos")]
fn get(url: &str, max: usize, mut progress: impl FnMut(usize)) -> Result<Vec<u8>> {
    let data = crate::platform::http_get(url, max)?;
    progress(data.len());
    Ok(data)
}

#[cfg(target_os = "macos")]
fn sha256(data: &[u8]) -> Result<String> {
    Ok(crate::platform::sha256_hex(data))
}

// ------------------------------------------------------------------ the zip

fn u16_at(d: &[u8], i: usize) -> Option<usize> {
    Some(u16::from_le_bytes(d.get(i..i + 2)?.try_into().ok()?) as usize)
}

fn u32_at(d: &[u8], i: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(i..i + 4)?.try_into().ok()?) as usize)
}

/// `mcut.exe` out of the zip (in its top folder or in one inside it).
fn exe_from_zip(z: &[u8]) -> Result<Vec<u8>> {
    let exe = find_in_zip(z, "mcut.exe").ok_or_else(|| anyhow!("The download has no mcut.exe."))?;
    if exe.get(..2) != Some(b"MZ") {
        bail!("The mcut.exe in the download isn't a program.");
    }
    Ok(exe)
}

fn find_in_zip(z: &[u8], want: &str) -> Option<Vec<u8>> {
    // The list of files is at the end; "PK 5 6" says where it starts.
    let end = (0..=z.len().checked_sub(22)?).rev().find(|&i| z[i..].starts_with(b"PK\x05\x06"))?;
    let mut at = u32_at(z, end + 16)?;
    for _ in 0..u16_at(z, end + 10)? {
        if !z.get(at..)?.starts_with(b"PK\x01\x02") {
            return None;
        }
        let (method, packed, size) = (u16_at(z, at + 10)?, u32_at(z, at + 20)?, u32_at(z, at + 24)?);
        let (name_n, extra_n, note_n) = (u16_at(z, at + 28)?, u16_at(z, at + 30)?, u16_at(z, at + 32)?);
        let name = String::from_utf8_lossy(z.get(at + 46..at + 46 + name_n)?);
        if name.rsplit(['/', '\\']).next()?.eq_ignore_ascii_case(want) {
            let local = u32_at(z, at + 42)?;
            let start = local + 30 + u16_at(z, local + 26)? + u16_at(z, local + 28)?;
            let data = z.get(start..start.checked_add(packed)?)?;
            let out = match method {
                0 => data.to_vec(),
                8 if size <= MAX_ZIP => miniz_oxide::inflate::decompress_to_vec_with_limit(data, size).ok()?,
                _ => return None,
            };
            return (out.len() == size).then_some(out);
        }
        at += 46 + name_n + extra_n + note_n;
    }
    None
}

// ------------------------------------------------------------------ JSON

#[derive(Debug, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Text(String),
    List(Vec<Json>),
    Map(Vec<(String, Json)>),
}

impl Json {
    fn parse(s: &str) -> Option<Json> {
        let mut p = Parser { s: s.as_bytes(), i: 0 };
        let v = p.value(0)?;
        p.space();
        (p.i == s.len()).then_some(v)
    }

    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Map(m) => m.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn items(&self) -> &[Json] {
        if let Json::List(v) = self { v } else { &[] }
    }

    fn text(&self) -> Option<&str> {
        if let Json::Text(s) = self { Some(s) } else { None }
    }

    fn num(&self) -> Option<f64> {
        if let Json::Num(n) = self { Some(*n) } else { None }
    }
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn space(&mut self) {
        while self.s.get(self.i).is_some_and(|c| c.is_ascii_whitespace()) {
            self.i += 1;
        }
    }

    fn eat(&mut self, w: &str) -> Option<()> {
        self.space();
        self.s[self.i..].starts_with(w.as_bytes()).then(|| self.i += w.len())
    }

    fn value(&mut self, deep: usize) -> Option<Json> {
        if deep > 32 {
            return None;
        }
        self.space();
        match *self.s.get(self.i)? {
            b'{' => {
                self.i += 1;
                let mut m = Vec::new();
                if self.eat("}").is_some() {
                    return Some(Json::Map(m));
                }
                loop {
                    self.space();
                    let k = self.string()?;
                    self.eat(":")?;
                    m.push((k, self.value(deep + 1)?));
                    if self.eat(",").is_none() {
                        self.eat("}")?;
                        return Some(Json::Map(m));
                    }
                }
            }
            b'[' => {
                self.i += 1;
                let mut v = Vec::new();
                if self.eat("]").is_some() {
                    return Some(Json::List(v));
                }
                loop {
                    v.push(self.value(deep + 1)?);
                    if self.eat(",").is_none() {
                        self.eat("]")?;
                        return Some(Json::List(v));
                    }
                }
            }
            b'"' => self.string().map(Json::Text),
            b't' => self.eat("true").map(|_| Json::Bool(true)),
            b'f' => self.eat("false").map(|_| Json::Bool(false)),
            b'n' => self.eat("null").map(|_| Json::Null),
            _ => {
                let from = self.i;
                while self.s.get(self.i).is_some_and(|c| matches!(c, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')) {
                    self.i += 1;
                }
                std::str::from_utf8(&self.s[from..self.i]).ok()?.parse().ok().map(Json::Num)
            }
        }
    }

    fn hex4(&mut self) -> Option<u16> {
        let h = std::str::from_utf8(self.s.get(self.i..self.i + 4)?).ok()?;
        self.i += 4;
        u16::from_str_radix(h, 16).ok()
    }

    fn string(&mut self) -> Option<String> {
        if self.s.get(self.i) != Some(&b'"') {
            return None;
        }
        self.i += 1;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let c = *self.s.get(self.i)?;
            self.i += 1;
            match c {
                b'"' => return String::from_utf8(out).ok(),
                b'\\' => {
                    let e = *self.s.get(self.i)?;
                    self.i += 1;
                    let ch = match e {
                        b'n' => '\n',
                        b't' => '\t',
                        b'r' => '\r',
                        b'b' | b'f' => ' ',
                        b'u' => {
                            let a = self.hex4()?;
                            let mut units = vec![a];
                            if (0xD800..0xDC00).contains(&a) && self.s[self.i..].starts_with(b"\\u") {
                                self.i += 2;
                                units.push(self.hex4()?);
                            }
                            char::decode_utf16(units).next()?.unwrap_or('\u{FFFD}')
                        }
                        c => c as char,
                    };
                    out.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
                }
                c => out.push(c),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(newer("0.2.0", "0.1.0") && newer("0.10.0", "0.9.9") && newer("1.0", "0.9.9") && newer("0.2.0.1", "0.2.0"));
        assert!(!newer("0.2.0", "0.2.0") && !newer("0.2", "0.2.0") && !newer("0.1.9", "0.2.0") && !newer("x", "0.1.0"));
    }

    #[test]
    fn json() {
        let j = Json::parse(r#" {"a": [1, -2.5e1, true, null, {}, []], "b": "x\n\"\u00e9\ud83d\ude00\/é"} "#).unwrap();
        assert_eq!(j.get("a").unwrap().items()[1].num(), Some(-25.0));
        assert_eq!(j.get("b").unwrap().text(), Some("x\n\"é😀/é"));
        for bad in ["", "{", "[1,", "{\"a\"}", "\"a", "1 2", "\"\\u12", "nul"] {
            assert!(Json::parse(bad).is_none(), "{bad}");
        }
        assert!(Json::parse(&"[".repeat(5000)).is_none());
    }

    fn answer(name: &str, url: &str, digest: &str) -> Json {
        Json::parse(&format!(r###"{{"tag_name":"9","body":"## New:\r\n- **a** ","assets":[{{"name":"mcut.exe","size":1}},{{"name":"{name}","size":12,"digest":"{digest}","browser_download_url":"{url}"}}]}}"###)).unwrap()
    }

    #[test]
    fn finds_the_release() {
        let pkg = format!("mCut-0.2.0{ASSET_SUFFIX}");
        let (url, sum) = (format!("{FILES}0.2.0/x.zip"), format!("sha256:{}", "AB".repeat(32)));
        let r = release(&answer(&pkg, &url, &sum)).unwrap().unwrap();
        assert_eq!((r.version.as_str(), r.size, r.notes.as_str(), r.sha256.as_str()), ("0.2.0", 12, "New:\n- a", "ab".repeat(32).as_str()));
        // Other files, a download from somewhere else, and one without its checksum.
        assert_eq!(release(&answer("mCut-src.zip", &url, &sum)).unwrap(), None);
        assert!(release(&answer(&pkg, "https://example.com/x.zip", &sum)).is_err());
        assert!(release(&answer(&pkg, &url, "")).is_err());
    }

    /// A zip with one file.
    fn zip(name: &str, method: u16, data: &[u8], size: usize) -> Vec<u8> {
        let head = |z: &mut Vec<u8>| {
            for v in [20u16, 0, method, 0, 0] {
                z.extend(v.to_le_bytes());
            }
            for v in [0u32, data.len() as u32, size as u32] {
                z.extend(v.to_le_bytes());
            }
            z.extend((name.len() as u16).to_le_bytes());
            z.extend(0u16.to_le_bytes());
        };
        let mut z = b"PK\x03\x04".to_vec();
        head(&mut z);
        z.extend(name.as_bytes());
        z.extend(data);
        let dir = z.len() as u32;
        z.extend(b"PK\x01\x02\x14\x00");
        head(&mut z);
        z.extend([0u8; 14]);
        z.extend(name.as_bytes());
        let len = z.len() as u32 - dir;
        z.extend(b"PK\x05\x06\x00\x00\x00\x00\x01\x00\x01\x00");
        z.extend(len.to_le_bytes());
        z.extend(dir.to_le_bytes());
        z.extend([0, 0]);
        z
    }

    #[test]
    fn unzips() {
        let exe: Vec<u8> = b"MZ".iter().copied().chain((0..50_000u32).map(|i| (i * i >> 7) as u8)).collect();
        let packed = miniz_oxide::deflate::compress_to_vec(&exe, 6);
        assert_eq!(exe_from_zip(&zip("mcut.exe", 8, &packed, exe.len())).unwrap(), exe);
        assert_eq!(exe_from_zip(&zip("mCut-1/mcut.exe", 0, &exe, exe.len())).unwrap(), exe);
        // Something else, not a program, cut short, the wrong size, and rubbish.
        assert!(exe_from_zip(&zip("other.exe", 0, &exe, exe.len())).is_err());
        assert!(exe_from_zip(&zip("mcut.exe", 0, b"hello", 5)).is_err());
        let good = zip("mcut.exe", 8, &packed, exe.len());
        for n in [0, 10, 21, 22, 60, good.len() - 30, good.len() - 1] {
            assert!(exe_from_zip(&good[..n]).is_err());
        }
        assert!(exe_from_zip(&zip("mcut.exe", 8, &packed, exe.len() - 1)).is_err());
        assert!(exe_from_zip(&[b'P'; 4000]).is_err());
    }

    #[test]
    fn hashes() {
        assert_eq!(sha256(b"abc").unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn replaces_and_cleans_up() {
        let dir = std::env::temp_dir().join(format!("mcut-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("mcut.exe");
        std::fs::write(&exe, b"old").unwrap();
        replace(&exe, b"new").unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        let mut names: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names.len(), 2);
        assert!(is_left_over(&names[0], "mcut"), "{names:?}");
        assert!(!is_left_over("mcut.exe", "mcut") && !is_left_over("mcut.my.old", "mcut") && !is_left_over("mcut..old", "mcut"));
        std::fs::remove_dir_all(&dir).unwrap();
        // A folder that isn't there: an error, nothing else.
        assert!(replace(&exe, b"new").is_err());
    }
}
