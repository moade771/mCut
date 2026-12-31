//! The sound of an MP4 / MOV file without its video.
//!
//! Media Foundation reads a file from start to end even when only its audio is wanted:
//! gigabytes for a few megabytes of sound. The file's index (`moov`) says where every
//! piece of audio is, so `Sound` stands in for a small audio-only file: the track's own
//! headers as they are (only the positions change), then its pieces one after another,
//! fetched from the big file as they're asked for. Media Foundation reads it as a byte
//! stream. What was read is also kept as a real file, so next time (opening the project
//! again) the big one isn't touched.

use anyhow::{Context, Result, bail};
use std::fs::File;
#[cfg(windows)]
use std::os::windows::fs::{FileExt, OpenOptionsExt};
#[cfg(unix)]
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::sync::mpsc::{Sender, channel};
#[cfg(windows)]
use std::sync::Arc;
use std::sync::Mutex;
#[cfg(windows)]
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG, E_NOTIMPL, S_OK};
#[cfg(windows)]
use windows::Win32::Media::MediaFoundation::*;
#[cfg(windows)]
use windows::core::{BOOL, HRESULT, IUnknown, Interface, Ref, implement};

/// Pieces closer together than this are read in one go: skipping less costs a hard disk
/// as much as reading it.
const GAP: u64 = 64 * 1024;
/// Sound fetched at a time.
const AHEAD: usize = 128 * 1024;
const MAX_INDEX: u64 = 256 << 20;

fn be32(b: &[u8], o: usize) -> Result<u32> {
    Ok(u32::from_be_bytes(b.get(o..o + 4).context("short box")?.try_into()?))
}
fn be64(b: &[u8], o: usize) -> Result<u64> {
    Ok(u64::from_be_bytes(b.get(o..o + 8).context("short box")?.try_into()?))
}

/// A box inside `b`: (type, start of the box, start of its contents, end).
type Bx = ([u8; 4], usize, usize, usize);

fn boxes(b: &[u8], from: usize, to: usize) -> Result<Vec<Bx>> {
    let mut v = Vec::new();
    let mut p = from;
    while p + 8 <= to {
        let mut head = 8;
        let mut size = be32(b, p)? as u64;
        if size == 1 {
            size = be64(b, p + 8)?;
            head = 16;
        } else if size == 0 {
            size = (to - p) as u64;
        }
        if size < head as u64 || size > (to - p) as u64 {
            bail!("damaged index");
        }
        v.push((b[p + 4..p + 8].try_into()?, p, p + head, p + size as usize));
        p += size as usize;
    }
    Ok(v)
}

fn child(b: &[u8], of: Bx, name: &[u8; 4]) -> Result<Bx> {
    boxes(b, of.2, of.3)?.into_iter().find(|x| &x.0 == name).with_context(|| format!("no {}", String::from_utf8_lossy(name)))
}

fn enabled(b: &[u8], trak: Bx) -> bool {
    child(b, trak, b"tkhd").is_ok_and(|h| b.get(h.2 + 3).is_some_and(|f| f & 1 != 0))
}

fn read_exact_at(f: &File, mut buf: &mut [u8], mut at: u64) -> Result<()> {
    while !buf.is_empty() {
        #[cfg(windows)]
        let n = f.seek_read(buf, at)?;
        #[cfg(unix)]
        let n = f.read_at(buf, at)?;
        if n == 0 {
            bail!("the file ends early");
        }
        at += n as u64;
        buf = &mut buf[n..];
    }
    Ok(())
}

/// An audio-only MP4 file that is put together while it's read.
pub struct Sound {
    f: File,
    head: Vec<u8>,
    /// Pieces of audio: (where in this file, where in the big one, size).
    list: Vec<(u64, u64, u64)>,
    pub len: u64,
    /// How many audio tracks the big file has.
    pub tracks: usize,
    /// The last part fetched.
    buf: Mutex<(u64, Vec<u8>)>,
    save: Mutex<Option<Save>>,
}

/// Keeps what's read as a file.
struct Save {
    f: File,
    part: PathBuf,
    to: PathBuf,
    /// What's written: (from, to), in order, not touching.
    have: Vec<(u64, u64)>,
}

impl Save {
    fn add(&mut self, mut from: u64, mut to: u64) {
        self.have.retain(|x| {
            let apart = x.1 < from || x.0 > to;
            if !apart {
                (from, to) = (from.min(x.0), to.max(x.1));
            }
            apart
        });
        let i = self.have.partition_point(|x| x.0 < from);
        self.have.insert(i, (from, to));
    }

    /// The first part that's missing.
    fn hole(&self, len: u64) -> Option<(u64, u64)> {
        let from = self.have.first().filter(|x| x.0 == 0).map_or(0, |x| x.1);
        let to = self.have.iter().map(|x| x.0).find(|a| *a > from).unwrap_or(len);
        (from < len).then_some((from, to))
    }
}

impl Sound {
/// The file, its length, its type box and its index.
fn index(src: &Path) -> Result<(File, u64, Vec<u8>, Vec<u8>)> {
    #[cfg(windows)]
    let f = {
        const FILE_FLAG_RANDOM_ACCESS: u32 = 0x1000_0000;
        std::fs::OpenOptions::new().read(true).custom_flags(FILE_FLAG_RANDOM_ACCESS).open(src)?
    };
    #[cfg(not(windows))]
    let f = std::fs::OpenOptions::new().read(true).open(src)?;
    let len = f.metadata()?.len();
    // The top level: find the type and the index.
    let (mut ftyp, mut moov) = (None, None);
    let mut p = 0u64;
    while p + 8 <= len && moov.is_none() {
        let mut h = [0u8; 16];
        let n = (len - p).min(16) as usize;
        read_exact_at(&f, &mut h[..n], p)?;
        let mut size = be32(&h, 0)? as u64;
        if size == 1 {
            size = be64(&h, 8)?;
        } else if size == 0 {
            size = len - p;
        }
        if size < 8 || size > len - p {
            bail!("not an MP4 file");
        }
        let name = &h[4..8];
        if p == 0 && !matches!(name, b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip") {
            bail!("not an MP4 file");
        }
        if name == b"ftyp" || name == b"moov" {
            if size > MAX_INDEX {
                bail!("index too big");
            }
            let mut b = vec![0u8; size as usize];
            read_exact_at(&f, &mut b, p)?;
            if name == b"ftyp" { ftyp = Some(b) } else { moov = Some(b) }
        }
        p += size;
    }
    let moov = moov.context("no index")?;
    let ftyp = ftyp.unwrap_or_else(|| b"\0\0\0\x14ftypisom\0\0\x02\0isom".to_vec());
    Ok((f, len, ftyp, moov))
}

/// When the first picture and the first sound of an MP4 / MOV really start (in 100 ns),
/// where its edit list says so. Files with B-frames or AAC mostly have one: "leave out the
/// first moment", which only exists so that everything can be decoded in time.
pub fn starts(src: &Path) -> Result<[Option<i64>; 2]> {
    let (_, _, _, moov) = Self::index(src)?;
    let b = &moov[..];
    let root = boxes(b, 0, b.len())?[0];
    let mut traks: Vec<Bx> = boxes(b, root.2, root.3)?.into_iter().filter(|x| &x.0 == b"trak").collect();
    traks.sort_by_key(|t| !enabled(b, *t));
    let start = |kind: &[u8]| -> Result<i64> {
        let of = |t: &&Bx| child(b, **t, b"mdia").and_then(|m| child(b, m, b"hdlr")).is_ok_and(|h| b.get(h.2 + 8..h.2 + 12) == Some(kind));
        let trak = *traks.iter().find(of).context("no such track")?;
        let elst = child(b, child(b, trak, b"edts")?, b"elst")?;
        // (with several parts it's a real edit, or the track starts later)
        if be32(b, elst.2 + 4)? != 1 {
            bail!("several edits");
        }
        let skip = if b[elst.2] == 1 { be64(b, elst.2 + 16)? as i64 } else { be32(b, elst.2 + 12)? as i32 as i64 };
        let mdia = child(b, trak, b"mdia")?;
        let mdhd = child(b, mdia, b"mdhd")?;
        let scale = be32(b, mdhd.2 + if b[mdhd.2] == 1 { 20 } else { 12 })? as i64;
        if skip <= 0 || scale == 0 {
            bail!("nothing is left out");
        }
        let stbl = child(b, child(b, mdia, b"minf")?, b"stbl")?;
        let first = child(b, stbl, b"ctts").and_then(|c| be32(b, c.2 + 12)).map_or(0, |v| v as i32 as i64);
        Ok(((first - skip) as i128 * crate::model::HNS as i128 / scale as i128) as i64)
    };
    Ok([start(b"vide").ok(), start(b"soun").ok()])
}

/// The `nth` audio track of `src`, counting enabled ones first. Fails for files that
/// aren't plain MP4 / MOV (the caller then reads them the slow way).
pub fn open(src: &Path, nth: usize) -> Result<Sound> {
    let (f, len, ftyp, moov) = Self::index(src)?;
    let b = &moov[..];
    let root = boxes(b, 0, b.len())?[0];
    let kids = boxes(b, root.2, root.3)?;
    if kids.iter().any(|x| &x.0 == b"mvex") {
        bail!("fragmented");
    }
    let mvhd = *kids.iter().find(|x| &x.0 == b"mvhd").context("no mvhd")?;
    let mut traks: Vec<Bx> = kids
        .iter()
        .filter(|x| &x.0 == b"trak")
        .filter(|t| child(b, **t, b"mdia").and_then(|m| child(b, m, b"hdlr")).is_ok_and(|h| b.get(h.2 + 8..h.2 + 12) == Some(b"soun")))
        .copied()
        .collect();
    traks.sort_by_key(|t| !enabled(b, *t));
    let trak = *traks.get(nth).context("no audio track")?;
    let stbl = child(b, child(b, child(b, trak, b"mdia")?, b"minf")?, b"stbl")?;

    // Raw PCM in MOV counts its samples differently: only packet codecs.
    let stsd = child(b, stbl, b"stsd")?;
    if !matches!(b.get(stsd.2 + 12..stsd.2 + 16), Some(b"mp4a" | b"ac-3" | b"ec-3" | b"alac" | b"Opus" | b"fLaC" | b".mp3")) {
        bail!("another kind of audio");
    }
    // How big each chunk is: samples per chunk x sample sizes.
    let stsz = child(b, stbl, b"stsz")?;
    let (fixed, samples) = (be32(b, stsz.2 + 4)?, be32(b, stsz.2 + 8)? as usize);
    let sizes = &b[stsz.2 + 12..stsz.3];
    if fixed == 0 && sizes.len() < samples * 4 {
        bail!("damaged index");
    }
    let stsc = child(b, stbl, b"stsc")?;
    let runs = be32(b, stsc.2 + 4)? as usize;
    let (co, wide) = match child(b, stbl, b"stco") {
        Ok(x) => (x, false),
        Err(_) => (child(b, stbl, b"co64")?, true),
    };
    let chunks = be32(b, co.2 + 4)? as usize;
    let step = if wide { 8 } else { 4 };
    if co.2 + 8 + chunks * step > co.3 || stsc.2 + 8 + runs * 12 > stsc.3 || chunks == 0 {
        bail!("damaged index");
    }
    let mut list: Vec<(u64, u64)> = Vec::with_capacity(chunks);
    let (mut run, mut s) = (0usize, 0usize);
    for c in 0..chunks {
        while run + 1 < runs && be32(b, stsc.2 + 8 + (run + 1) * 12)? as usize <= c + 1 {
            run += 1;
        }
        let n = (be32(b, stsc.2 + 8 + run * 12 + 4)? as usize).min(samples - s);
        let size = if fixed > 0 { fixed as u64 * n as u64 } else { sizes[s * 4..(s + n) * 4].chunks_exact(4).map(|x| u32::from_be_bytes([x[0], x[1], x[2], x[3]]) as u64).sum() };
        s += n;
        let at = co.2 + 8 + c * step;
        let off = if wide { be64(b, at)? } else { be32(b, at)? as u64 };
        if off.checked_add(size).is_none_or(|e| e > len) {
            bail!("the file ends early");
        }
        list.push((off, size));
    }

    // The new index: this track only, with the chunks one after another.
    let mut trk = b[trak.1..trak.3].to_vec();
    // (references to tracks that aren't there, e.g. chapters)
    for x in boxes(b, trak.2, trak.3)?.iter().filter(|x| &x.0 == b"tref") {
        trk[x.1 - trak.1 + 4..x.1 - trak.1 + 8].copy_from_slice(b"free");
    }
    let index = 8 + (mvhd.3 - mvhd.1) + trk.len();
    let mut pos = (ftyp.len() + index + 16) as u64;
    let total: u64 = list.iter().map(|x| x.1).sum();
    if !wide && pos + total > u32::MAX as u64 {
        bail!("too much audio");
    }
    for (c, (_, size)) in list.iter().enumerate() {
        let at = co.2 + 8 + c * step - trak.1;
        if wide {
            trk[at..at + 8].copy_from_slice(&pos.to_be_bytes());
        } else {
            trk[at..at + 4].copy_from_slice(&(pos as u32).to_be_bytes());
        }
        pos += size;
    }
    let mut head = ftyp;
    head.extend_from_slice(&(index as u32).to_be_bytes());
    head.extend_from_slice(b"moov");
    head.extend_from_slice(&b[mvhd.1..mvhd.3]);
    head.extend_from_slice(&trk);
    head.extend_from_slice(&1u32.to_be_bytes());
    head.extend_from_slice(b"mdat");
    head.extend_from_slice(&(total + 16).to_be_bytes());
    let mut at = head.len() as u64;
    let list = list.into_iter().map(|(off, size)| { at += size; (at - size, off, size) }).collect();
    Ok(Sound { f, len: head.len() as u64 + total, head, list, tracks: traks.len(), buf: Mutex::new((0, Vec::new())), save: Mutex::new(None) })
}

    /// Keep what's read from now on as the file `to` (once all of it was read).
    pub fn save_as(&self, to: &Path) -> Result<()> {
        std::fs::create_dir_all(to.parent().context("no folder")?)?;
        let part = to.with_extension(format!("{}.part", std::process::id()));
        let f = File::create(&part)?;
        *self.save.lock().unwrap() = Some(Save { f, part, to: to.to_path_buf(), have: Vec::new() });
        Ok(())
    }

    /// Reading is over. The saved file gets its name; if all went well, what was never
    /// asked for is read now to complete it, else it goes.
    pub fn close(&self, ok: bool) {
        *self.buf.lock().unwrap() = (0, Vec::new());
        let hole = || self.save.lock().unwrap().as_ref().and_then(|s| s.hole(self.len));
        while let Some((from, to)) = hole().filter(|_| ok) {
            crate::proxy::wait_for_room();
            let mut b = vec![0u8; ((to - from) as usize).min(AHEAD)];
            if self.fetch(from, &mut b).is_err() || hole().is_some_and(|h| h.0 == from) {
                break;
            }
        }
        if let Some(s) = self.save.lock().unwrap().take() {
            let whole = s.hole(self.len).is_none();
            drop(s.f);
            if !whole || std::fs::rename(&s.part, &s.to).is_err() {
                let _ = std::fs::remove_file(&s.part);
            }
        }
    }

    /// Up to `out.len()` bytes from `at`; returns how many there were.
    pub fn read(&self, at: u64, out: &mut [u8]) -> Result<usize> {
        let n = (out.len() as u64).min(self.len.saturating_sub(at)) as usize;
        let mut b = self.buf.lock().unwrap();
        let mut got = 0;
        while got < n {
            let p = at + got as u64;
            if p < b.0 || p >= b.0 + b.1.len() as u64 {
                let size = (AHEAD as u64).min(self.len - p) as usize;
                let mut v = std::mem::take(&mut b.1);
                v.resize(size, 0);
                self.fetch(p, &mut v)?;
                *b = (p, v);
            }
            let o = (p - b.0) as usize;
            let k = (b.1.len() - o).min(n - got);
            out[got..got + k].copy_from_slice(&b.1[o..o + k]);
            got += k;
        }
        Ok(n)
    }

    fn fetch(&self, at: u64, out: &mut [u8]) -> Result<()> {
        let end = at + out.len() as u64;
        let head = self.head.len() as u64;
        if at < head {
            let n = (head.min(end) - at) as usize;
            out[..n].copy_from_slice(&self.head[at as usize..at as usize + n]);
        }
        let l = &self.list;
        let mut i = l.partition_point(|x| x.0 + x.2 <= at);
        let mut tmp = Vec::new();
        while i < l.len() && l[i].0 < end {
            // Neighbouring pieces are read together.
            let from = l[i].1;
            let mut to = from + l[i].2;
            let mut k = i + 1;
            while k < l.len() && l[k].0 < end && l[k].1 >= to && l[k].1 - to <= GAP {
                to = l[k].1 + l[k].2;
                k += 1;
            }
            tmp.resize((to - from) as usize, 0);
            read_exact_at(&self.f, &mut tmp, from)?;
            for x in &l[i..k] {
                let (a, b) = (x.0.max(at), (x.0 + x.2).min(end));
                if b > a {
                    let o = (x.1 - from + a - x.0) as usize;
                    out[(a - at) as usize..(b - at) as usize].copy_from_slice(&tmp[o..o + (b - a) as usize]);
                }
            }
            i = k;
        }
        let mut save = self.save.lock().unwrap();
        if let Some(s) = save.as_mut() {
            #[cfg(windows)]
            let ok = s.f.seek_write(out, at).is_ok_and(|n| n == out.len());
            #[cfg(unix)]
            let ok = s.f.write_at(out, at).is_ok_and(|n| n == out.len());
            if ok {
                s.add(at, end);
            }
        }
        Ok(())
    }

    /// This file as Media Foundation reads it.
    #[cfg(windows)]
    pub fn stream(self: &Arc<Self>) -> IMFByteStream {
        let (tx, rx) = channel::<Job>();
        let (snd, done) = (self.clone(), Arc::new(Mutex::new(Vec::new())));
        let d2 = done.clone();
        let _ = std::thread::Builder::new().name("sound-file".into()).spawn(move || {
            for j in rx {
                // Media Foundation keeps the buffer until EndRead.
                let out = unsafe { std::slice::from_raw_parts_mut(j.to, j.n) };
                let r = snd.read(j.at, out);
                unsafe {
                    let _ = j.result.SetStatus(if r.is_ok() { S_OK } else { E_FAIL });
                    d2.lock().unwrap().push((j.result.as_raw() as usize, r.map(|n| n as u32).map_err(|_| E_FAIL)));
                    let _ = MFInvokeCallback(&j.result);
                }
            }
        });
        Stream { s: self.clone(), pos: Mutex::new(0), tx: Mutex::new(tx), done }.into()
    }
}

/// A read to do on the stream's own thread.
#[cfg(windows)]
struct Job {
    at: u64,
    to: *mut u8,
    n: usize,
    result: IMFAsyncResult,
}
// Media Foundation's results and callbacks may be used from any thread.
#[cfg(windows)]
unsafe impl Send for Job {}

#[cfg(windows)]
#[implement(IMFByteStream)]
struct Stream {
    s: Arc<Sound>,
    pos: Mutex<u64>,
    tx: Mutex<Sender<Job>>,
    /// Finished reads: (the result object, bytes read).
    done: Arc<Mutex<Vec<(usize, std::result::Result<u32, HRESULT>)>>>,
}

#[cfg(windows)]
type W<T> = windows::core::Result<T>;

#[cfg(windows)]
impl IMFByteStream_Impl for Stream_Impl {
    fn GetCapabilities(&self) -> W<u32> {
        Ok(MFBYTESTREAM_IS_READABLE | MFBYTESTREAM_IS_SEEKABLE)
    }
    fn GetLength(&self) -> W<u64> {
        Ok(self.s.len)
    }
    fn SetLength(&self, _: u64) -> W<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetCurrentPosition(&self) -> W<u64> {
        Ok(*self.pos.lock().unwrap())
    }
    fn SetCurrentPosition(&self, p: u64) -> W<()> {
        *self.pos.lock().unwrap() = p.min(self.s.len);
        Ok(())
    }
    fn IsEndOfStream(&self) -> W<BOOL> {
        Ok((*self.pos.lock().unwrap() >= self.s.len).into())
    }
    fn Read(&self, pb: *mut u8, cb: u32, got: *mut u32) -> W<()> {
        let mut p = self.pos.lock().unwrap();
        let n = self.s.read(*p, unsafe { std::slice::from_raw_parts_mut(pb, cb as usize) }).map_err(|_| E_FAIL)?;
        *p += n as u64;
        if !got.is_null() {
            unsafe { *got = n as u32 };
        }
        Ok(())
    }
    fn BeginRead(&self, pb: *mut u8, cb: u32, cbk: Ref<IMFAsyncCallback>, state: Ref<IUnknown>) -> W<()> {
        let result = unsafe { MFCreateAsyncResult(None::<&IUnknown>, cbk.as_ref(), state.as_ref())? };
        let mut p = self.pos.lock().unwrap();
        let at = *p;
        *p = (at + cb as u64).min(self.s.len);
        self.tx.lock().unwrap().send(Job { at, to: pb, n: cb as usize, result }).map_err(|_| E_FAIL.into())
    }
    fn EndRead(&self, r: Ref<IMFAsyncResult>) -> W<u32> {
        let id = r.as_ref().map(|r| r.as_raw() as usize).ok_or(E_INVALIDARG)?;
        let mut d = self.done.lock().unwrap();
        let i = d.iter().position(|x| x.0 == id).ok_or(E_INVALIDARG)?;
        Ok(d.swap_remove(i).1?)
    }
    fn Write(&self, _: *const u8, _: u32) -> W<u32> {
        Err(E_NOTIMPL.into())
    }
    fn BeginWrite(&self, _: *const u8, _: u32, _: Ref<IMFAsyncCallback>, _: Ref<IUnknown>) -> W<()> {
        Err(E_NOTIMPL.into())
    }
    fn EndWrite(&self, _: Ref<IMFAsyncResult>) -> W<u32> {
        Err(E_NOTIMPL.into())
    }
    fn Seek(&self, from: MFBYTESTREAM_SEEK_ORIGIN, by: i64, _: u32) -> W<u64> {
        let mut p = self.pos.lock().unwrap();
        let base = if from == msoCurrent { *p as i64 } else { 0 };
        *p = (base.saturating_add(by).max(0) as u64).min(self.s.len);
        Ok(*p)
    }
    fn Flush(&self) -> W<()> {
        Ok(())
    }
    fn Close(&self) -> W<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_what_it_cannot_read() {
        let dir = std::env::temp_dir();
        let src = dir.join(format!("mcut-mp4-{}.bin", std::process::id()));
        for data in [&b""[..], b"RIFF....WAVE", b"\0\0\0\x10ftypisom\0\0\0\0", b"\0\0\0\x08moov", b"\0\0\0\x18moov\0\0\0\x10trak\0\0\0\x09mdia", b"\x7f\xff\xff\xffmoov1234"] {
            std::fs::write(&src, data).unwrap();
            assert!(Sound::open(&src, 0).is_err());
        }
        let _ = std::fs::remove_file(&src);
    }
}
