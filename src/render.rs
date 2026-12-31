//! Turning the timeline into pictures and sound. The same code renders the preview
//! (small, in the preview thread) and the export (full size), so what you see is what
//! you get, titles included. Pictures are composited on the GPU (`gpu.rs`) when there
//! is a usable graphics device, else on the CPU with the same maths.

use anyhow::Context;
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(windows)]
use windows::Win32::Graphics::Gdi::*;

use crate::ahead::{Ahead, Want};
use crate::back::{Back, Kept};
use crate::effects::{FxDef, FxKind, MotionAt};
use crate::gpu::{Adjust, Dst, PAD0, PAD1, Painter, Tex, TexView, rect_quad};
use crate::media::{MediaKind, RATE, VideoReader};
use crate::model::{Clip, HNS, Timeline, VLayer};
use crate::proxy::{PART, Piece};
#[cfg(windows)]
use crate::ui::{Surface, colorref};

pub type Lut = [u8; 256];

/// Brightness / contrast / fade as one lookup table.
pub fn make_lut(bright: f32, contrast: f32, gain: f32) -> Lut {
    let mut l = [0u8; 256];
    for (i, v) in l.iter_mut().enumerate() {
        let x = i as f32 / 255.0;
        let y = ((x - 0.5) * contrast + 0.5 + bright * 0.5) * gain;
        *v = (y.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    l
}

/// Draw BGRA `src` scaled (bilinear) into rect `(x, y, w, h)` of `dst`, clipped, with an
/// optional colour table and saturation.
#[allow(clippy::too_many_arguments)]
pub fn blit(dst: &mut [u8], dw: u32, dh: u32, src: &[u8], sw: u32, sh: u32, r: (i32, i32, i32, i32), lut: Option<&Lut>, sat: f32) {
    let (rx, ry, rw, rh) = r;
    if rw <= 0 || rh <= 0 || sw == 0 || sh == 0 || src.len() < (sw * sh * 4) as usize {
        return;
    }
    let (x0, x1) = (rx.max(0), (rx + rw).min(dw as i32));
    let (y0, y1) = (ry.max(0), (ry + rh).min(dh as i32));
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let same = rw as u32 == sw && rh as u32 == sh;
    let (fx, fy) = (sw as f32 / rw as f32, sh as f32 / rh as f32);
    let map = |d: i32, o: i32, f: f32, n: u32| -> (usize, usize, u32) {
        let s = (((d - o) as f32 + 0.5) * f - 0.5).clamp(0.0, (n - 1) as f32);
        let i0 = s.floor() as usize;
        let i1 = (i0 + 1).min(n as usize - 1);
        (i0, i1, ((s - i0 as f32) * 256.0) as u32)
    };
    let xs: Vec<(usize, usize, u32)> = (x0..x1).map(|dx| map(dx, rx, fx, sw)).collect();
    let s256 = (sat * 256.0) as i32;
    let do_sat = (sat - 1.0).abs() > 0.01;
    let stride = sw as usize * 4;
    for dy in y0..y1 {
        let (j0, j1, wy) = map(dy, ry, fy, sh);
        let (row0, row1) = (&src[j0 * stride..(j0 + 1) * stride], &src[j1 * stride..(j1 + 1) * stride]);
        let drow = &mut dst[(dy as usize * dw as usize + x0 as usize) * 4..(dy as usize * dw as usize + x1 as usize) * 4];
        for (k, &(i0, i1, wx)) in xs.iter().enumerate() {
            let mut px = [0i32; 3];
            if same {
                let o = (x0 - rx) as usize + k;
                for c in 0..3 {
                    px[c] = row0[o * 4 + c] as i32;
                }
            } else {
                for c in 0..3 {
                    let a = row0[i0 * 4 + c] as u32 * (256 - wx) + row0[i1 * 4 + c] as u32 * wx;
                    let b = row1[i0 * 4 + c] as u32 * (256 - wx) + row1[i1 * 4 + c] as u32 * wx;
                    px[c] = ((a * (256 - wy) + b * wy) >> 16) as i32;
                }
            }
            if do_sat {
                // BGRA order: 0 = B, 1 = G, 2 = R
                let l = (px[2] * 54 + px[1] * 183 + px[0] * 19) >> 8;
                for v in px.iter_mut() {
                    *v = (l + (((*v - l) * s256) >> 8)).clamp(0, 255);
                }
            }
            let o = &mut drow[k * 4..k * 4 + 4];
            match lut {
                Some(l) => {
                    o[0] = l[px[0] as usize];
                    o[1] = l[px[1] as usize];
                    o[2] = l[px[2] as usize];
                }
                None => {
                    o[0] = px[0] as u8;
                    o[1] = px[1] as u8;
                    o[2] = px[2] as u8;
                }
            }
            o[3] = 255;
        }
    }
}

/// Where a `sw` x `sh` picture goes in a `w` x `h` frame (letterboxed, or cropped to fill).
pub fn place(sw: u32, sh: u32, w: u32, h: u32, fill: bool) -> (i32, i32, i32, i32) {
    if sw == 0 || sh == 0 {
        return (0, 0, w as i32, h as i32);
    }
    let (ax, ay) = (w as f32 / sw as f32, h as f32 / sh as f32);
    let s = if fill { ax.max(ay) } else { ax.min(ay) };
    let (rw, rh) = ((sw as f32 * s).round() as i32, (sh as f32 * s).round() as i32);
    ((w as i32 - rw) / 2, (h as i32 - rh) / 2, rw, rh)
}

/// A title drawn once: premultiplied BGRA, cropped to where the text is, placed at
/// (`x`, `y`) in a frame of the size it was made for.
pub struct TitleBmp {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
    /// The text block (with its box, if any) as (x, y, w, h) in the frame.
    pub block: (i32, i32, i32, i32),
}

/// A text style with its keyframes worked out for one moment (sizes in 1080p pixels).
#[derive(Clone, Debug, PartialEq)]
pub struct StyleAt {
    font: String,
    size: f32,
    bold: bool,
    italic: bool,
    underline: bool,
    align: u8,
    color: u32,
    tracking: f32,
    leading: f32,
    outline: Option<(f32, u32)>,
    /// (colour, opacity 0..1, distance, angle, blur)
    shadow: Option<(u32, f32, f32, f32, f32)>,
    /// (colour, opacity 0..1, padding, roundness)
    bg: Option<(u32, f32, f32, f32)>,
}

impl StyleAt {
    pub fn of(st: &crate::model::TextStyle, s: i64) -> StyleAt {
        StyleAt {
            font: st.font.clone(),
            size: st.size.at(s).max(1.0),
            bold: st.bold,
            italic: st.italic,
            underline: st.underline,
            align: st.align,
            color: st.color,
            tracking: st.tracking.at(s),
            leading: st.leading.at(s).max(10.0),
            outline: (st.outline && st.outline_w.at(s) > 0.05).then(|| (st.outline_w.at(s), st.outline_color)),
            shadow: st.shadow.then(|| (st.shadow_color, (st.shadow_opacity.at(s) / 100.0).clamp(0.0, 1.0), st.shadow_dist.at(s), st.shadow_angle.at(s), st.shadow_blur.at(s).max(0.0))),
            bg: st.bg.then(|| (st.bg_color, (st.bg_opacity.at(s) / 100.0).clamp(0.0, 1.0), st.bg_pad.at(s).max(0.0), st.bg_round.at(s).max(0.0))),
        }
    }
}

/// Draws text with GDI into a coverage mask (white on black), then builds the outline
/// (from a distance map, so it's smooth at any width), the shadow (shifted and blurred)
/// and the background box itself, and puts them together with real transparency, for
/// the CPU path or as a GPU texture.
#[cfg(windows)]
#[derive(Default)]
struct TitleMaker {
    sf: Option<Surface>,
    fonts: Vec<((i32, bool, bool, bool, String), HFONT)>,
}

#[cfg(target_os = "macos")]
#[derive(Default)]
struct TitleMaker {
    buf: Vec<u8>,
    bw: u32,
    bh: u32,
    fonts: Vec<((i32, bool, bool, bool, String), *mut std::ffi::c_void)>,
}

#[cfg(target_os = "macos")]
unsafe impl Send for TitleMaker {}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn mcut_ct_font_new(family: *const std::ffi::c_char, px: f32, weight: i32, italic: bool) -> *mut std::ffi::c_void;
    fn mcut_ct_font_release(font: *mut std::ffi::c_void);
    fn mcut_ct_font_metrics(font: *mut std::ffi::c_void, asc: *mut f32, desc: *mut f32, height: *mut f32);
    fn mcut_ct_measure_width(font: *mut std::ffi::c_void, utf8: *const std::ffi::c_char, len: usize, tracking: f32) -> f32;
    fn mcut_ct_draw_title_line(
        buf: *mut u8,
        buf_w: u32,
        buf_h: u32,
        font: *mut std::ffi::c_void,
        utf8: *const std::ffi::c_char,
        len: usize,
        x: i32,
        y_top: i32,
        tracking: f32,
        underline: bool,
    );
}

const FAR: f32 = 1.0e10;

/// Squared distance along one line (Felzenszwalb & Huttenlocher).
fn edt_1d(f: &[f32], d: &mut [f32], v: &mut [usize], z: &mut [f32]) {
    let n = f.len();
    if n == 0 {
        return;
    }
    let mut k = 0usize;
    v[0] = 0;
    z[0] = -FAR;
    z[1] = FAR;
    for q in 1..n {
        let qf = q as f32;
        let mut s;
        loop {
            let vk = v[k] as f32;
            s = ((f[q] + qf * qf) - (f[v[k]] + vk * vk)) / (2.0 * qf - 2.0 * vk);
            if s <= z[k] && k > 0 {
                k -= 1;
            } else {
                break;
            }
        }
        if s <= z[k] {
            // only when k == 0 and the parabola at 0 is dominated: replace it
            v[0] = q;
            z[0] = -FAR;
            z[1] = FAR;
            continue;
        }
        k += 1;
        v[k] = q;
        z[k] = s;
        z[k + 1] = FAR;
    }
    k = 0;
    for q in 0..n {
        while z[k + 1] < q as f32 {
            k += 1;
        }
        let dq = q as f32 - v[k] as f32;
        d[q] = dq * dq + f[v[k]];
    }
}

/// Distance (pixels) from every pixel to the nearest pixel where `mask` >= 128.
fn distance_map(mask: &[u8], w: usize, h: usize) -> Vec<f32> {
    let mut g: Vec<f32> = mask.iter().map(|m| if *m >= 128 { 0.0 } else { FAR }).collect();
    let n = w.max(h);
    let (mut f, mut d, mut v, mut z) = (vec![0f32; n], vec![0f32; n], vec![0usize; n], vec![0f32; n + 1]);
    for x in 0..w {
        for y in 0..h {
            f[y] = g[y * w + x];
        }
        edt_1d(&f[..h], &mut d[..h], &mut v, &mut z);
        for y in 0..h {
            g[y * w + x] = d[y];
        }
    }
    for y in 0..h {
        f[..w].copy_from_slice(&g[y * w..(y + 1) * w]);
        edt_1d(&f[..w], &mut d[..w], &mut v, &mut z);
        for x in 0..w {
            g[y * w + x] = d[x].sqrt();
        }
    }
    g
}

/// Box blur (in place), repeated three times: close to a Gaussian.
fn blur3(a: &mut [f32], w: usize, h: usize, r: usize) {
    if r == 0 {
        return;
    }
    let mut tmp = vec![0f32; w.max(h)];
    for _ in 0..3 {
        for y in 0..h {
            let row = &mut a[y * w..(y + 1) * w];
            let mut acc = 0.0;
            for x in 0..(r + 1).min(w) {
                acc += row[x];
            }
            for x in 0..w {
                tmp[x] = acc / (2 * r + 1) as f32;
                if x + r + 1 < w {
                    acc += row[x + r + 1];
                }
                if x >= r {
                    acc -= row[x - r];
                }
            }
            row.copy_from_slice(&tmp[..w]);
        }
        for x in 0..w {
            let mut acc = 0.0;
            for y in 0..(r + 1).min(h) {
                acc += a[y * w + x];
            }
            for y in 0..h {
                tmp[y] = acc / (2 * r + 1) as f32;
                if y + r + 1 < h {
                    acc += a[(y + r + 1) * w + x];
                }
                if y >= r {
                    acc -= a[(y - r) * w + x];
                }
            }
            for y in 0..h {
                a[y * w + x] = tmp[y];
            }
        }
    }
}

#[cfg(windows)]
impl TitleMaker {
    fn font(&mut self, px: i32, st: &StyleAt) -> HFONT {
        let key = (px, st.bold, st.italic, st.underline, st.font.clone());
        if let Some((_, f)) = self.fonts.iter().find(|(k, _)| *k == key) {
            return *f;
        }
        if self.fonts.len() > 24 {
            for (_, f) in self.fonts.drain(..) {
                unsafe {
                    let _ = DeleteObject(f.into());
                }
            }
        }
        let face = windows::core::HSTRING::from(st.font.as_str());
        let f = unsafe {
            CreateFontW(
                -px,
                0,
                0,
                0,
                if st.bold { 700 } else { 400 },
                st.italic as u32,
                st.underline as u32,
                0,
                DEFAULT_CHARSET,
                OUT_TT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
                &face,
            )
        };
        self.fonts.push((key, f));
        f
    }

    fn make(&mut self, text: &str, st: &StyleAt, pos: u8, w: u32, h: u32) -> Option<TitleBmp> {
        if !self.sf.as_ref().is_some_and(|s| s.w == w && s.h == h) {
            self.sf = Some(Surface::new(w, h)?);
        }
        let k = h as f32 / 1080.0;
        let px = (st.size * k).round().max(4.0) as i32;
        let font = self.font(px, st);
        let (wi, hi) = (w as i32, h as i32);
        let margin = wi / 16;
        let maxw = (wi - 2 * margin).max(16);
        let sf = self.sf.as_mut()?;
        sf.bytes().fill(0);
        let dc = sf.dc;
        // Lay the lines out: paragraphs on newlines, words wrapped to the frame width.
        let mut lines: Vec<(Vec<u16>, i32)> = Vec::new();
        let line_h;
        let asc_h;
        unsafe {
            let old = SelectObject(dc, font.into());
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, colorref(0xFFFFFF));
            SetTextCharacterExtra(dc, (st.tracking * k).round() as i32);
            let width = |s: &[u16]| -> i32 {
                let mut sz = windows::Win32::Foundation::SIZE::default();
                let _ = GetTextExtentPoint32W(dc, s, &mut sz);
                sz.cx
            };
            for para in text.replace('\r', "").split('\n') {
                let mut cur: Vec<u16> = Vec::new();
                for word in para.split(' ') {
                    let mut cand = cur.clone();
                    if !cand.is_empty() {
                        cand.push(' ' as u16);
                    }
                    cand.extend(word.encode_utf16());
                    if !cur.is_empty() && width(&cand) > maxw {
                        let wdt = width(&cur);
                        lines.push((std::mem::take(&mut cur), wdt));
                        cur = word.encode_utf16().collect();
                    } else {
                        cur = cand;
                    }
                }
                let wdt = width(&cur);
                lines.push((cur, wdt));
            }
            let mut tm = TEXTMETRICW::default();
            let _ = GetTextMetricsW(dc, &mut tm);
            asc_h = tm.tmHeight;
            line_h = (tm.tmHeight as f32 * st.leading / 100.0).round() as i32;
            let block_h = line_h * (lines.len() as i32 - 1) + asc_h;
            let y0 = match pos {
                0 => hi * 8 / 100,
                1 => (hi - block_h) / 2,
                _ => hi - hi * 10 / 100 - block_h,
            };
            for (i, (l, lw)) in lines.iter().enumerate() {
                let x = match st.align {
                    0 => margin,
                    2 => wi - margin - lw,
                    _ => (wi - lw) / 2,
                };
                if !l.is_empty() {
                    let _ = TextOutW(dc, x, y0 + i as i32 * line_h, l);
                }
            }
            let _ = GdiFlush();
            SelectObject(dc, old);
            SetTextCharacterExtra(dc, 0);
            if lines.iter().all(|(l, _)| l.is_empty()) {
                return None;
            }
            // The text block, then room for the outline, shadow and box around it.
            let (tx0, tx1) = lines.iter().map(|(_, lw)| match st.align {
                0 => (margin, margin + lw),
                2 => (wi - margin - lw, wi - margin),
                _ => ((wi - lw) / 2, (wi + lw) / 2),
            }).fold((wi, 0), |(a, b), (c, d)| (a.min(c), b.max(d)));
            let (ty0, ty1) = (y0, y0 + block_h);
            let o = st.outline.map_or(0.0, |(ow, _)| ow * k);
            let sh = st.shadow.map_or(0.0, |(_, _, d, _, b)| (d + b * 2.0) * k);
            let bp = st.bg.map_or(0.0, |(_, _, p, _)| p * k);
            let grow = (o.max(bp) + sh + 4.0).ceil() as i32 + (st.italic as i32) * px / 4;
            let (rx0, ry0) = ((tx0 - grow).max(0), (ty0 - grow).max(0));
            let (rx1, ry1) = ((tx1 + grow).min(wi), (ty1 + grow).min(hi));
            let (rw, rh) = ((rx1 - rx0).max(1) as usize, (ry1 - ry0).max(1) as usize);
            let bytes = sf.bytes();
            let mut m = vec![0u8; rw * rh];
            for y in 0..rh {
                for x in 0..rw {
                    m[y * rw + x] = bytes[(((ry0 as usize + y) * w as usize) + rx0 as usize + x) * 4 + 1];
                }
            }
            let mf: Vec<f32> = m.iter().map(|v| *v as f32 / 255.0).collect();
            // Outline: everything within `o` pixels of the letters (smooth edge).
            let outline: Option<Vec<f32>> = (o > 0.0).then(|| {
                let dist = distance_map(&m, rw, rh);
                dist.iter().zip(&mf).map(|(d, a)| (o + 0.5 - d).clamp(0.0, 1.0).max(*a)).collect()
            });
            let shape: Vec<f32> = match &outline {
                Some(ol) => ol.clone(),
                None => mf.clone(),
            };
            // Shadow: the letters (with outline) moved and blurred.
            let shadow: Option<Vec<f32>> = st.shadow.map(|(_, op, d, ang, b)| {
                let (sn, cs) = (ang.to_radians() - std::f32::consts::FRAC_PI_2).sin_cos();
                let (dx, dy) = ((cs * d * k).round() as i32, (sn * d * k).round() as i32);
                let mut s = vec![0f32; rw * rh];
                for y in 0..rh as i32 {
                    let sy = y - dy;
                    if sy < 0 || sy >= rh as i32 {
                        continue;
                    }
                    for x in 0..rw as i32 {
                        let sx = x - dx;
                        if sx >= 0 && sx < rw as i32 {
                            s[(y as usize) * rw + x as usize] = shape[(sy as usize) * rw + sx as usize];
                        }
                    }
                }
                blur3(&mut s, rw, rh, (b * k / 2.0).round() as usize);
                s.iter_mut().for_each(|v| *v *= op);
                s
            });
            // Box behind the text block.
            let bg: Option<Vec<f32>> = st.bg.map(|(_, op, p, r)| {
                let (cx, cy) = ((tx0 + tx1) as f32 / 2.0 - rx0 as f32, (ty0 + ty1) as f32 / 2.0 - ry0 as f32);
                let (hx, hy) = ((tx1 - tx0) as f32 / 2.0 + p * k, (ty1 - ty0) as f32 / 2.0 + p * k);
                let rr = (r * k).min(hx).min(hy);
                let mut b = vec![0f32; rw * rh];
                for y in 0..rh {
                    for x in 0..rw {
                        let (qx, qy) = ((x as f32 + 0.5 - cx).abs() - hx + rr, (y as f32 + 0.5 - cy).abs() - hy + rr);
                        let d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - rr;
                        b[y * rw + x] = (0.5 - d).clamp(0.0, 1.0) * op;
                    }
                }
                b
            });
            // Put it together (premultiplied): box, shadow, outline, letters.
            let mut out = vec![0f32; rw * rh * 4];
            let mut over = |col: u32, a: &[f32]| {
                let c = [(col & 0xFF) as f32 / 255.0, ((col >> 8) & 0xFF) as f32 / 255.0, ((col >> 16) & 0xFF) as f32 / 255.0];
                for (i, av) in a.iter().enumerate() {
                    if *av <= 0.0 {
                        continue;
                    }
                    let o4 = &mut out[i * 4..i * 4 + 4];
                    for ch in 0..3 {
                        o4[ch] = c[ch] * av + o4[ch] * (1.0 - av);
                    }
                    o4[3] = av + o4[3] * (1.0 - av);
                }
            };
            if let (Some((col, ..)), Some(b)) = (st.bg, &bg) {
                over(col, b);
            }
            if let (Some((col, ..)), Some(s)) = (st.shadow, &shadow) {
                over(col, s);
            }
            if let (Some((_, col)), Some(ol)) = (st.outline, &outline) {
                over(col, ol);
            }
            over(st.color, &mf);
            let data: Vec<u8> = out.iter().map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8).collect();
            let bpi = bp.round() as i32;
            let block = (tx0 - bpi, ty0 - bpi, tx1 - tx0 + 2 * bpi, ty1 - ty0 + 2 * bpi);
            Some(TitleBmp { x: rx0, y: ry0, w: rw as u32, h: rh as u32, data, block })
        }
    }
}

#[cfg(windows)]
impl Drop for TitleMaker {
    fn drop(&mut self) {
        for (_, f) in self.fonts.drain(..) {
            unsafe {
                let _ = DeleteObject(f.into());
            }
        }
    }
}

#[cfg(target_os = "macos")]
impl TitleMaker {
    fn font(&mut self, px: i32, st: &StyleAt) -> *mut std::ffi::c_void {
        let key = (px, st.bold, st.italic, st.underline, st.font.clone());
        if let Some((_, f)) = self.fonts.iter().find(|(k, _)| *k == key) {
            return *f;
        }
        if self.fonts.len() > 24 {
            for (_, f) in self.fonts.drain(..) {
                unsafe { mcut_ct_font_release(f) };
            }
        }
        let fam = std::ffi::CString::new(st.font.as_str()).unwrap_or_else(|_| std::ffi::CString::new("").unwrap());
        let f = unsafe { mcut_ct_font_new(fam.as_ptr(), px as f32, if st.bold { 700 } else { 400 }, st.italic) };
        self.fonts.push((key, f));
        f
    }

    fn make(&mut self, text: &str, st: &StyleAt, pos: u8, w: u32, h: u32) -> Option<TitleBmp> {
        let need = (w as usize) * (h as usize) * 4;
        if self.bw != w || self.bh != h || self.buf.len() != need {
            self.buf.resize(need, 0);
            self.bw = w;
            self.bh = h;
        }
        self.buf.fill(0);
        let k = h as f32 / 1080.0;
        let px = (st.size * k).round().max(4.0) as i32;
        let font = self.font(px, st);
        if font.is_null() {
            return None;
        }
        let (wi, hi) = (w as i32, h as i32);
        let margin = wi / 16;
        let maxw = (wi - 2 * margin).max(16);
        let tracking = st.tracking * k;

        let width = |s: &str| -> i32 {
            if s.is_empty() {
                return 0;
            }
            unsafe { mcut_ct_measure_width(font, s.as_ptr() as *const std::ffi::c_char, s.len(), tracking).round() as i32 }
        };

        let mut lines: Vec<(String, i32)> = Vec::new();
        for para in text.replace('\r', "").split('\n') {
            let mut cur = String::new();
            for word in para.split(' ') {
                let mut cand = cur.clone();
                if !cand.is_empty() {
                    cand.push(' ');
                }
                cand.push_str(word);
                if !cur.is_empty() && width(&cand) > maxw {
                    let wdt = width(&cur);
                    lines.push((std::mem::take(&mut cur), wdt));
                    cur = word.to_string();
                } else {
                    cur = cand;
                }
            }
            let wdt = width(&cur);
            lines.push((cur, wdt));
        }
        if lines.iter().all(|(l, _)| l.is_empty()) {
            return None;
        }

        let (mut asc, mut desc, mut mh) = (0.0f32, 0.0f32, 0.0f32);
        unsafe { mcut_ct_font_metrics(font, &mut asc, &mut desc, &mut mh) };
        let asc_h = mh.round().max(px as f32) as i32;
        let line_h = (asc_h as f32 * st.leading / 100.0).round() as i32;
        let block_h = line_h * (lines.len() as i32 - 1) + asc_h;
        let y0 = match pos {
            0 => hi * 8 / 100,
            1 => (hi - block_h) / 2,
            _ => hi - hi * 10 / 100 - block_h,
        };

        for (i, (l, lw)) in lines.iter().enumerate() {
            let x = match st.align {
                0 => margin,
                2 => wi - margin - lw,
                _ => (wi - lw) / 2,
            };
            if !l.is_empty() {
                unsafe {
                    mcut_ct_draw_title_line(
                        self.buf.as_mut_ptr(),
                        w,
                        h,
                        font,
                        l.as_ptr() as *const std::ffi::c_char,
                        l.len(),
                        x,
                        y0 + i as i32 * line_h,
                        tracking,
                        st.underline,
                    );
                }
            }
        }

        let (tx0, tx1) = lines
            .iter()
            .map(|(_, lw)| match st.align {
                0 => (margin, margin + lw),
                2 => (wi - margin - lw, wi - margin),
                _ => ((wi - lw) / 2, (wi + lw) / 2),
            })
            .fold((wi, 0), |(a, b), (c, d)| (a.min(c), b.max(d)));
        let (ty0, ty1) = (y0, y0 + block_h);
        let o = st.outline.map_or(0.0, |(ow, _)| ow * k);
        let sh = st.shadow.map_or(0.0, |(_, _, d, _, b)| (d + b * 2.0) * k);
        let bp = st.bg.map_or(0.0, |(_, _, p, _)| p * k);
        let grow = (o.max(bp) + sh + 4.0).ceil() as i32 + (st.italic as i32) * px / 4;
        let (rx0, ry0) = ((tx0 - grow).max(0), (ty0 - grow).max(0));
        let (rx1, ry1) = ((tx1 + grow).min(wi), (ty1 + grow).min(hi));
        let (rw, rh) = ((rx1 - rx0).max(1) as usize, (ry1 - ry0).max(1) as usize);
        let bytes = &self.buf;
        let mut m = vec![0u8; rw * rh];
        for y in 0..rh {
            for x in 0..rw {
                m[y * rw + x] = bytes[(((ry0 as usize + y) * w as usize) + rx0 as usize + x) * 4 + 1];
            }
        }
        let mf: Vec<f32> = m.iter().map(|v| *v as f32 / 255.0).collect();
        let outline: Option<Vec<f32>> = (o > 0.0).then(|| {
            let dist = distance_map(&m, rw, rh);
            dist.iter().zip(&mf).map(|(d, a)| (o + 0.5 - d).clamp(0.0, 1.0).max(*a)).collect()
        });
        let shape: Vec<f32> = match &outline {
            Some(ol) => ol.clone(),
            None => mf.clone(),
        };
        let shadow: Option<Vec<f32>> = st.shadow.map(|(_, op, d, ang, b)| {
            let (sn, cs) = (ang.to_radians() - std::f32::consts::FRAC_PI_2).sin_cos();
            let (dx, dy) = ((cs * d * k).round() as i32, (sn * d * k).round() as i32);
            let mut s = vec![0f32; rw * rh];
            for y in 0..rh as i32 {
                let sy = y - dy;
                if sy < 0 || sy >= rh as i32 {
                    continue;
                }
                for x in 0..rw as i32 {
                    let sx = x - dx;
                    if sx >= 0 && sx < rw as i32 {
                        s[(y as usize) * rw + x as usize] = shape[(sy as usize) * rw + sx as usize];
                    }
                }
            }
            blur3(&mut s, rw, rh, (b * k / 2.0).round() as usize);
            s.iter_mut().for_each(|v| *v *= op);
            s
        });
        let bg: Option<Vec<f32>> = st.bg.map(|(_, op, p, r)| {
            let (cx, cy) = ((tx0 + tx1) as f32 / 2.0 - rx0 as f32, (ty0 + ty1) as f32 / 2.0 - ry0 as f32);
            let (hx, hy) = ((tx1 - tx0) as f32 / 2.0 + p * k, (ty1 - ty0) as f32 / 2.0 + p * k);
            let rr = (r * k).min(hx).min(hy);
            let mut b = vec![0f32; rw * rh];
            for y in 0..rh {
                for x in 0..rw {
                    let (qx, qy) = ((x as f32 + 0.5 - cx).abs() - hx + rr, (y as f32 + 0.5 - cy).abs() - hy + rr);
                    let d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - rr;
                    b[y * rw + x] = (0.5 - d).clamp(0.0, 1.0) * op;
                }
            }
            b
        });
        let mut out = vec![0f32; rw * rh * 4];
        let mut over = |col: u32, a: &[f32]| {
            let c = [(col & 0xFF) as f32 / 255.0, ((col >> 8) & 0xFF) as f32 / 255.0, ((col >> 16) & 0xFF) as f32 / 255.0];
            for (i, av) in a.iter().enumerate() {
                if *av <= 0.0 {
                    continue;
                }
                let o4 = &mut out[i * 4..i * 4 + 4];
                for ch in 0..3 {
                    o4[ch] = c[ch] * av + o4[ch] * (1.0 - av);
                }
                o4[3] = av + o4[3] * (1.0 - av);
            }
        };
        if let (Some((col, ..)), Some(b)) = (st.bg, &bg) {
            over(col, b);
        }
        if let (Some((col, ..)), Some(s)) = (st.shadow, &shadow) {
            over(col, s);
        }
        if let (Some((_, col)), Some(ol)) = (st.outline, &outline) {
            over(col, ol);
        }
        over(st.color, &mf);
        let data: Vec<u8> = out.iter().map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8).collect();
        let bpi = bp.round() as i32;
        let block = (tx0 - bpi, ty0 - bpi, tx1 - tx0 + 2 * bpi, ty1 - ty0 + 2 * bpi);
        Some(TitleBmp { x: rx0, y: ry0, w: rw as u32, h: rh as u32, data, block })
    }
}

#[cfg(target_os = "macos")]
impl Drop for TitleMaker {
    fn drop(&mut self) {
        for (_, f) in self.fonts.drain(..) {
            unsafe { mcut_ct_font_release(f) };
        }
    }
}

/// Lay premultiplied `b` over the BGRA frame `dst` at `opacity`.
fn blend_over(dst: &mut [u8], dw: u32, dh: u32, b: &TitleBmp, opacity: f32) {
    let op = (opacity.clamp(0.0, 1.0) * 256.0) as u32;
    for y in 0..b.h as i32 {
        let dy = y + b.y;
        if dy < 0 || dy >= dh as i32 {
            continue;
        }
        for x in 0..b.w as i32 {
            let dx = x + b.x;
            if dx < 0 || dx >= dw as i32 {
                continue;
            }
            let s = ((y * b.w as i32 + x) * 4) as usize;
            let a = (b.data[s + 3] as u32 * op) >> 8;
            if a == 0 {
                continue;
            }
            let d = ((dy * dw as i32 + dx) * 4) as usize;
            for k in 0..3 {
                let sv = (b.data[s + k] as u32 * op) >> 8;
                dst[d + k] = (sv + ((dst[d + k] as u32 * (255 - a)) + 127) / 255).min(255) as u8;
            }
        }
    }
}

/// Where the text of title `c` sits at source time `s` in a `w` x `h` frame, before
/// Motion, as fractions of the frame (x, y, w, h). For the monitor's handles.
pub fn title_rect(c: &Clip, s: i64, w: u32, h: u32) -> Option<(f32, f32, f32, f32)> {
    use std::cell::RefCell;
    thread_local! {
        static CACHE: RefCell<(TitleMaker, Vec<(String, Option<(f32, f32, f32, f32)>)>)> = RefCell::new(Default::default());
    }
    if c.text.trim().is_empty() || w == 0 || h == 0 {
        return None;
    }
    // Laid out smaller (the layout scales with the frame), cached by look.
    let k = (540.0 / h as f32).min(1.0);
    let (lw, lh) = (((w as f32 * k).round() as u32).max(16), ((h as f32 * k).round() as u32).max(16));
    let st = StyleAt::of(&c.style, s);
    let key = title_key(c, &st, lw, lh);
    CACHE.with(|cell| {
        let mut cc = cell.borrow_mut();
        if let Some((_, r)) = cc.1.iter().find(|(k, _)| *k == key) {
            return *r;
        }
        let r = cc.0.make(&c.text, &st, c.text_pos, lw, lh).map(|b| {
            let (x, y, bw, bh) = b.block;
            (x as f32 / lw as f32, y as f32 / lh as f32, bw as f32 / lw as f32, bh as f32 / lh as f32)
        });
        if cc.1.len() > 32 {
            cc.1.clear();
        }
        cc.1.push((key, r));
        r
    })
}

fn title_key(c: &Clip, st: &StyleAt, w: u32, h: u32) -> String {
    format!("{}|{:?}|{}|{w}x{h}", c.text, st, c.text_pos)
}


struct Reader {
    /// The video, and the file it's read from: that or a part of its proxy (`Piece`).
    file: PathBuf,
    path: PathBuf,
    off: i64,
    end: i64,
    want: (u32, u32),
    r: VideoReader,
    tex: Option<Tex>,
    used: bool,
    /// Shown instead of the reader's own frame (stepping back, see `back`).
    kept: Option<Kept>,
    /// The time in the file shown last.
    last: i64,
}

impl Reader {
    fn new(m: &crate::model::MediaShared, piece: &Piece, want: (u32, u32), r: VideoReader) -> Reader {
        Reader { file: m.path.clone(), path: piece.path.clone(), off: piece.off, end: piece.end, want, r, tex: None, used: false, kept: None, last: i64::MIN / 2 }
    }

    /// What it shows, when that's in memory.
    fn picture(&self) -> Option<&crate::media::Frame> {
        match &self.kept {
            Some(Kept::Mem(f)) => Some(f),
            Some(Kept::Tex(_)) => None,
            None => self.r.current(),
        }
    }
}

/// Where a clip's picture comes from.
#[derive(Clone, Copy)]
enum Src {
    /// An adjustment layer: its effects apply to everything under it.
    Adjust,
    /// A solid / shape: shape, r, g, b, width, height, softness, roundness; then
    /// mode (1 = blur what's underneath) and blur strength.
    Gen([f32; 10]),
    Title(usize),
    Image(usize),
    Video(usize),
}

/// One clip's picture at a moment: source, placement, colour, motion and effects.
struct Pic {
    src: Src,
    rect: (i32, i32, i32, i32),
    adj: Adjust,
    motion: MotionAt,
    blend: u8,
    fx: Vec<(Arc<FxDef>, Vec<f32>)>,
    /// Seconds into the clip.
    time: f32,
}

/// One track's contribution, bottom first.
enum Layer {
    One(Pic),
    Trans { a: Option<Pic>, b: Pic, def: Option<Arc<FxDef>>, values: Vec<f32>, p: f32 },
}

struct Cached<T> {
    key: T,
    used: bool,
}

const MAX_READERS: usize = 6;
const MAX_TITLES: usize = 8;
const MAX_IMAGES: usize = 16;

/// Renders timeline frames. On the GPU when a usable graphics device is present (and GPU
/// use is on): decoded frames stay textures, effects and transitions run as shaders, and
/// only the finished picture comes back. Otherwise, or if the GPU fails, the pictures are
/// made on the CPU (Motion, Opacity, blend modes and dissolve-style transitions; shader
/// effects need the GPU).
pub struct Compositor {
    pub w: u32,
    pub h: u32,
    /// The picture size that decides how big videos are decoded (the preview's full size,
    /// also when it plays at a lower resolution: the decoders stay the same).
    pub base: (u32, u32),
    frame: Vec<u8>,
    gpu: Option<Painter>,
    readers: Vec<Reader>,
    bad: Vec<PathBuf>,
    images: Vec<(Cached<(usize, u32, u32)>, Tex)>,
    titles: Vec<(Cached<String>, Option<TitleBmp>, Option<Tex>)>,
    maker: TitleMaker,
    /// CPU scratch frames for transitions.
    buf_a: Vec<u8>,
    buf_b: Vec<u8>,
    /// Renders the preview: plays videos' proxies when they're ready (not for export).
    pub preview: bool,
    /// Gets the clips after the next cuts ready while playing.
    ahead: Option<Ahead>,
    asked: Vec<(Want, bool)>,
    /// Pictures kept for stepping backwards.
    back: Option<Back>,
    /// The last frame had to wait for a decoder to open or jump (a cut): how long it took
    /// says nothing about the picture size.
    pub jumped: bool,
}

/// See `Compositor::swap`.
#[derive(Default)]
pub struct Decoders {
    gpu: Option<bool>,
    readers: Vec<Reader>,
    ahead: Option<Ahead>,
    asked: Vec<(Want, bool)>,
    back: Option<Back>,
}

impl Compositor {
    pub fn new(w: u32, h: u32) -> Option<Self> {
        Self::with_gpu(w, h, true)
    }

    /// `gpu: false` forces the CPU path (tests compare the two).
    pub fn with_gpu(w: u32, h: u32, gpu: bool) -> Option<Self> {
        let (w, h) = (w.max(2) & !1, h.max(2) & !1);
        let gpu = if gpu { crate::media::gpu_device().and_then(|d| Painter::new(&d, w, h).ok()) } else { None };
        Some(Self {
            w,
            h,
            base: (w, h),
            frame: Vec::new(),
            gpu,
            readers: Vec::new(),
            bad: Vec::new(),
            images: Vec::new(),
            titles: Vec::new(),
            maker: TitleMaker::default(),
            buf_a: Vec::new(),
            buf_b: Vec::new(),
            preview: false,
            ahead: None,
            asked: Vec::new(),
            back: None,
            jumped: false,
        })
    }

    /// Exchange the open decoders and what belongs to them: the preview's compositors (one
    /// per resolution) take turns with the same ones, so changing the resolution, playing
    /// or stopping never has to find its place in a file again.
    pub fn swap(&mut self, d: &mut Decoders) {
        if d.gpu.is_some_and(|g| g != self.is_gpu()) {
            *d = Decoders::default();
        }
        d.gpu = Some(self.is_gpu());
        std::mem::swap(&mut self.readers, &mut d.readers);
        std::mem::swap(&mut self.ahead, &mut d.ahead);
        std::mem::swap(&mut self.asked, &mut d.asked);
        std::mem::swap(&mut self.back, &mut d.back);
    }

    /// Compositing on the graphics chip?
    pub fn is_gpu(&self) -> bool {
        self.gpu.is_some()
    }

    /// Give up on the GPU (device lost, driver trouble): everything from now on is CPU.
    fn drop_gpu(&mut self) {
        self.gpu = None;
        self.back = None;
        self.readers.clear();
        self.images.clear();
        for t in &mut self.titles {
            t.2 = None;
        }
    }

    /// The frame at timeline time `t` (BGRA, `w * h * 4` bytes).
    pub fn render(&mut self, tl: &Timeline, t: i64) -> &[u8] {
        if self.gpu.is_some() {
            let drawn = {
                let _t = crate::prof::time("render.gpu_draw");
                self.render_gpu(tl, t).is_ok()
            };
            let ok = drawn && {
                let _t = crate::prof::time("render.readback");
                let Compositor { gpu, frame, .. } = self;
                gpu.as_ref().is_some_and(|p| p.read_bgra(frame).is_ok())
            };
            if ok {
                return &self.frame;
            }
            self.drop_gpu();
        }
        self.render_cpu(tl, t);
        &self.frame
    }

    /// The picture `render` made last.
    pub fn picture(&self) -> &[u8] {
        &self.frame
    }

    /// The frame at `t` as NV12 (BT.709, limited range) for the encoder; on the GPU the
    /// conversion is a shader too.
    pub fn render_nv12(&mut self, tl: &Timeline, t: i64, out: &mut [u8]) {
        if self.gpu.is_some() {
            if self.render_gpu(tl, t).is_ok() && self.gpu.as_mut().is_some_and(|p| p.read_nv12(out).is_ok()) {
                return;
            }
            self.drop_gpu();
        }
        self.render_cpu(tl, t);
        to_nv12(&self.frame, self.w as usize, self.h as usize, out);
    }

    /// Work out the layers at `t`: decode the video frames, make the titles.
    fn layers(&mut self, tl: &Timeline, t: i64) -> Vec<Layer> {
        // Forget what wasn't used last frame once there's too much (before any index
        // is handed out, so the ones below stay valid for this frame).
        if self.readers.len() > MAX_READERS {
            self.readers.retain(|r| r.used);
        }
        if self.titles.len() > MAX_TITLES {
            self.titles.retain(|x| x.0.used);
        }
        if self.images.len() > MAX_IMAGES {
            self.images.retain(|x| x.0.used);
        }
        self.readers.iter_mut().for_each(|r| r.used = false);
        self.titles.iter_mut().for_each(|x| x.0.used = false);
        self.images.iter_mut().for_each(|x| x.0.used = false);
        self.jumped = false;

        let mut out = Vec::new();
        for l in tl.video_layers_at(t) {
            match l {
                VLayer::Clip(c) => {
                    if let Some(p) = self.pic(tl, c, t) {
                        out.push(Layer::One(p));
                    }
                }
                VLayer::Trans { b, .. } if b.is_adjust() => {
                    if let Some(p) = self.pic(tl, b, t) {
                        out.push(Layer::One(p));
                    }
                }
                VLayer::Trans { a, b, p } => {
                    let pa = a.and_then(|a| self.pic(tl, a, t));
                    let Some(pb) = self.pic(tl, b, t) else {
                        if let Some(pa) = pa {
                            out.push(Layer::One(pa));
                        }
                        continue;
                    };
                    let tr = b.tin.as_ref().unwrap();
                    let def = crate::effects::get(&tr.name).filter(|d| d.kind == FxKind::Transition);
                    out.push(Layer::Trans { a: pa, b: pb, def, values: tr.params.clone(), p });
                }
            }
        }
        out
    }

    /// Which file time `s` of a clip's video is read from, and the size it's decoded at.
    fn video_source(&self, m: &crate::model::MediaShared, info: &crate::media::MediaInfo, rect: (i32, i32, i32, i32), motion: &MotionAt, s: i64) -> (Piece, (u32, u32)) {
        // The preview plays the small copy where there is one.
        let small = m.proxy.get().filter(|_| self.preview && crate::proxy::in_use()).and_then(|p| Some((p.at(s)?, p.w, p.h)));
        let (piece, sw, sh) = match small.filter(|x| !self.bad.contains(&x.0.path)) {
            Some(x) => x,
            None => (Piece { path: m.path.clone(), off: 0, end: i64::MAX }, info.width, info.height),
        };
        // Decode at the size it's shown (never bigger than the source). Zoomed-in
        // clips decode bigger, in steps, so animating Scale doesn't reopen the
        // decoder every frame.
        let big = motion.kx().max(motion.ky());
        let k = [1.0f32, 2.0, 4.0].into_iter().find(|k| big <= *k + 1e-3).unwrap_or(4.0);
        (piece, (((rect.2.max(2) as f32 * k) as u32).min(sw).max(2) & !1, ((rect.3.max(2) as f32 * k) as u32).min(sh).max(2) & !1))
    }

    /// Playing forwards at `rate` and now at `t`: get the clips that start in the next few
    /// seconds ready (see `ahead`).
    pub fn prepare(&mut self, tl: &Timeline, t: i64, rate: f32) {
        const LEAD: i64 = 4 * HNS;
        const MOST: usize = 3;
        // (the frame at the cut itself still has to find its decoder)
        const JUST: i64 = HNS / 2;
        let until = t + (LEAD as f32 * rate.max(0.0)) as i64;
        let mut next: Vec<(i64, Want)> = Vec::new();
        for c in &tl.clips {
            if c.end() <= t - JUST || c.start > until + LEAD || c.is_generated() || tl.tracks.get(c.track).is_none_or(|k| k.off || k.kind != crate::model::TrackKind::Video) {
                continue;
            }
            let Some(m) = tl.media.get(c.media) else { continue };
            let Some(info) = m.info.get().filter(|i| i.kind == MediaKind::Video) else { continue };
            let rect = place(info.width, info.height, self.base.0, self.base.1, c.fill);
            let mut add = |at: i64, s: i64| {
                let s = s.clamp(0, (info.duration - 1).max(0));
                let (piece, size) = self.video_source(m, info, rect, &MotionAt::of(&c.motion, s), s);
                if !self.bad.contains(&piece.path) {
                    next.push((at, Want { path: piece.path, size, at: s - piece.off }));
                }
            };
            // The next part of its proxy begins (or stops being there).
            if let Some(px) = m.proxy.get().filter(|_| self.preview && !c.remapped() && c.speed > 0.0) {
                let mut k = (c.src_at(c.start.max(t - JUST)) / PART + 1).max(1);
                loop {
                    let at = c.start + ((k * PART - c.src_in) as f64 / c.speed as f64) as i64;
                    if at > until || at >= c.end() {
                        break;
                    }
                    if at > t - JUST && px.at(k * PART - 1).map(|p| p.path) != px.at(k * PART).map(|p| p.path) {
                        add(at, k * PART);
                    }
                    k += 1;
                }
            }
            let prev = crate::model::prev_adjacent(&tl.clips, c);
            let from = c.trans_range(prev.is_some()).filter(|_| c.tin.is_some()).map_or(c.start, |r| r.0);
            if from <= t - JUST || from > until {
                continue;
            }
            let s = c.src_at(from);
            // A cut without a jump: the same decoder just carries on.
            if c.tin.is_none() && prev.is_some_and(|p| p.media == c.media && (0..HNS / 10).contains(&(s - p.src_at(from)))) {
                continue;
            }
            add(from, s);
        }
        next.sort_by_key(|n| n.0);
        let past = next.iter().filter(|n| n.0 <= t).count();
        next.truncate(past + MOST);
        let list: Vec<(Want, bool)> = next.into_iter().map(|n| (n.1, n.0 > t)).collect();
        if list != self.asked {
            let keep = self.gpu.is_some();
            self.ahead.get_or_insert_with(|| Ahead::start(keep)).want(&list);
            self.asked = list;
        }
    }

    /// The preview rests: get the frames before the ones it shows ready, for a step back.
    pub fn idle(&mut self) {
        let keep = self.gpu.is_some();
        for r in self.readers.iter().filter(|r| r.used) {
            self.back.get_or_insert_with(|| Back::start(keep)).idle(&r.path, r.want, r.last);
        }
    }

    /// The playhead jumps, or playback starts: stop getting other frames ready.
    pub fn hold(&mut self) {
        if let Some(b) = &self.back {
            b.hold();
        }
    }

    /// A clip's picture at `t` (which may be just outside the clip, during a transition).
    fn pic(&mut self, tl: &Timeline, c: &Clip, t: i64) -> Option<Pic> {
        let (w, h) = (self.w, self.h);
        let s = c.src_at(t);
        let motion = MotionAt::of(&c.motion, s);
        let fx = if self.gpu.is_some() {
            c.fx.iter()
                .filter(|f| f.on)
                .filter_map(|f| {
                    let d = crate::effects::get(&f.name).filter(|d| d.kind == FxKind::Effect)?;
                    let vals = f.params.iter().map(|p| p.at(s)).collect();
                    Some((d, vals))
                })
                .collect()
        } else {
            Vec::new()
        };
        let time = (t - c.start) as f32 / HNS as f32;
        let fade = c.fade_gain(t);
        if let (true, Some(g)) = (c.is_shape(), &c.drawn) {
            let col = g.color;
            let ch = |k: u32| ((col >> k) & 0xFF) as f32 / 255.0;
            let vals = [g.shape as f32, ch(16), ch(8), ch(0), g.w.at(s) / 100.0, g.h.at(s) / 100.0, g.soft.at(s) / 100.0, g.round.at(s) / 100.0, g.mode as f32, g.blur.at(s)];
            let adj = Adjust { opacity: fade * motion.opacity, ..Adjust::NONE };
            return Some(Pic { src: Src::Gen(vals), rect: (0, 0, w as i32, h as i32), adj, motion, blend: c.motion.blend, fx, time });
        }
        if c.is_adjust() {
            if fx.is_empty() {
                return None;
            }
            let adj = Adjust { opacity: fade * motion.opacity, ..Adjust::NONE };
            return Some(Pic { src: Src::Adjust, rect: (0, 0, w as i32, h as i32), adj, motion, blend: c.motion.blend, fx, time });
        }
        if c.is_title() {
            if c.text.trim().is_empty() {
                return None;
            }
            let st = StyleAt::of(&c.style, s);
            let key = title_key(c, &st, w, h);
            let i = match self.titles.iter().position(|x| x.0.key == key) {
                Some(i) => i,
                None => {
                    let bmp = self.maker.make(&c.text, &st, c.text_pos, w, h);
                    self.titles.push((Cached { key, used: false }, bmp, None));
                    self.titles.len() - 1
                }
            };
            self.titles[i].0.used = true;
            let b = self.titles[i].1.as_ref()?;
            let rect = (b.x, b.y, b.w as i32, b.h as i32);
            let adj = Adjust { opacity: fade * motion.opacity, ..Adjust::NONE };
            return Some(Pic { src: Src::Title(i), rect, adj, motion, blend: c.motion.blend, fx, time });
        }
        let m = tl.media.get(c.media)?;
        let info = m.info.get()?;
        let rect = place(info.width, info.height, w, h, c.fill);
        let adj = Adjust { bright: c.bright.at(s), contrast: c.contrast.at(s), gain: fade, sat: c.sat.at(s), opacity: motion.opacity };
        let src = match info.kind {
            MediaKind::Image => {
                m.image.get()?;
                Src::Image(c.media)
            }
            MediaKind::Video => {
                let st = s.clamp(0, (info.duration - 1).max(0));
                let (mut piece, want) = self.video_source(m, info, place(info.width, info.height, self.base.0, self.base.1, c.fill), &motion, st);
                if self.bad.contains(&piece.path) {
                    return None;
                }
                let keep = self.gpu.is_some();
                let mut pos = self.readers.iter().position(|r| r.path == piece.path && r.want == want && !r.used);
                if pos.is_none_or(|i| self.readers[i].r.is_far(st - piece.off)) {
                    // Already at this moment in the video itself, or in the part of its proxy:
                    // stay there (which one is wanted may just have changed).
                    let near = self.readers.iter().position(|r| !r.used && r.file == m.path && r.path != piece.path && st < r.end && !r.r.is_far(st - r.off));
                    // A cut: take over the decoder that's already there.
                    if let Some(r) = self.ahead.as_ref().and_then(|ah| ah.take(&piece.path, want, st - piece.off, near.is_none())) {
                        crate::prof::event("cut: was ready");
                        self.jumped = true;
                        match (pos, &self.ahead) {
                            (Some(i), Some(ah)) => ah.give(piece.path.clone(), want, std::mem::replace(&mut self.readers[i].r, r)),
                            _ => {
                                self.readers.push(Reader::new(m, &piece, want, r));
                                pos = Some(self.readers.len() - 1);
                            }
                        }
                    } else if let Some(i) = near {
                        (piece.off, piece.end) = (self.readers[i].off, self.readers[i].end);
                        piece.path = self.readers[i].path.clone();
                        pos = Some(i);
                    }
                }
                let pos = match pos {
                    Some(p) => p,
                    None => match {
                        crate::prof::event(&format!("open reader {}x{}", want.0, want.1));
                        VideoReader::open_opts(&piece.path, Some(want), keep)
                    } {
                        Ok(r) => {
                            self.readers.push(Reader::new(m, &piece, want, r));
                            self.readers.len() - 1
                        }
                        Err(_) => {
                            self.bad.push(piece.path);
                            return None;
                        }
                    },
                };
                let st = st - piece.off;
                let path = &piece.path;
                let want = self.readers[pos].want;
                let rd = &mut self.readers[pos];
                rd.used = true;
                let back = (1..=crate::back::STEP).contains(&(rd.last - st));
                rd.last = st;
                rd.kept = None;
                if self.preview && !rd.r.shows(st) {
                    if back && self.back.is_none() {
                        self.back = Some(Back::start(keep));
                    }
                    if let Some(b) = &self.back {
                        if back {
                            b.stepped(path, want, st);
                        }
                        rd.kept = b.get(path, want, st);
                        if rd.kept.is_none() && back {
                            self.jumped = true;
                            rd.kept = b.wait(path, want, st);
                        }
                    }
                }
                if rd.kept.is_none() {
                    if rd.r.is_jump(st) {
                        self.jumped = true;
                        if let Some(b) = &self.back {
                            b.hold();
                        }
                    }
                    rd.r.frame_at(st).ok()??;
                }
                Src::Video(pos)
            }
            MediaKind::Audio => return None,
        };
        Some(Pic { src, rect, adj, motion, blend: c.motion.blend, fx, time })
    }

    fn render_cpu(&mut self, tl: &Timeline, t: i64) {
        let layers = self.layers(tl, t);
        let (w, h) = (self.w, self.h);
        let n = (w * h * 4) as usize;
        self.frame.resize(n, 0);
        for px in self.frame.chunks_exact_mut(4) {
            px.copy_from_slice(&[0, 0, 0, 255]);
        }
        let mut frame = std::mem::take(&mut self.frame);
        let (mut ba, mut bb) = (std::mem::take(&mut self.buf_a), std::mem::take(&mut self.buf_b));
        for l in &layers {
            match l {
                Layer::One(p) => self.cpu_pic(tl, &mut frame, p, p.blend),
                Layer::Trans { a, b, def, p, .. } => {
                    ba.clear();
                    ba.resize(n, 0);
                    bb.clear();
                    bb.resize(n, 0);
                    if let Some(a) = a {
                        self.cpu_pic(tl, &mut ba, a, 0);
                    }
                    self.cpu_pic(tl, &mut bb, b, 0);
                    let name = def.as_ref().map(|d| d.name.as_str()).unwrap_or("");
                    let dip = match name {
                        "Dip to Black" => Some(0u8),
                        "Dip to White" => Some(255u8),
                        _ => None,
                    };
                    let p = p.clamp(0.0, 1.0);
                    for i in (0..n).step_by(4) {
                        let mut px = [0f32; 4];
                        for k in 0..4 {
                            let (av, bv) = (ba[i + k] as f32, bb[i + k] as f32);
                            px[k] = match dip {
                                Some(kv) => {
                                    let kc = if k == 3 { 255.0 } else { kv as f32 };
                                    if p < 0.5 { av + (kc - av) * p * 2.0 } else { kc + (bv - kc) * (p * 2.0 - 1.0) }
                                }
                                None => av + (bv - av) * p,
                            };
                        }
                        let sa = px[3] / 255.0;
                        for k in 0..4 {
                            let d = frame[i + k] as f32;
                            frame[i + k] = (px[k] + d * (1.0 - sa)).round().clamp(0.0, 255.0) as u8;
                        }
                    }
                }
            }
        }
        self.frame = frame;
        self.buf_a = ba;
        self.buf_b = bb;
    }

    /// Draw one picture into a BGRA frame on the CPU.
    fn cpu_pic(&self, tl: &Timeline, dst: &mut [u8], p: &Pic, blend: u8) {
        let (w, h) = (self.w, self.h);
        let simple = p.motion.still() && blend == 0;
        match p.src {
            // Shader effects only: nothing to do without the GPU.
            Src::Adjust => {}
            // A blur area needs the GPU.
            Src::Gen(vals) if vals[8] > 0.5 => {}
            Src::Gen(vals) => {
                let bmp = gen_bitmap(&vals, w, h);
                let q = p.motion.quad((0, 0, w as i32, h as i32), w, h);
                draw_affine(dst, w, h, &bmp, w, h, q, None, 1.0, p.adj.opacity, blend);
            }
            Src::Title(i) => {
                let Some(b) = &self.titles[i].1 else { return };
                if simple {
                    blend_over(dst, w, h, b, p.adj.opacity);
                } else {
                    let q = p.motion.quad(p.rect, w, h);
                    draw_affine(dst, w, h, &b.data, b.w, b.h, q, None, 1.0, p.adj.opacity, blend);
                }
            }
            Src::Image(_) | Src::Video(_) => {
                let (data, sw, sh) = match p.src {
                    Src::Image(mi) => match tl.media.get(mi).and_then(|m| m.image.get()) {
                        Some(img) => (&img.data, img.w, img.h),
                        None => return,
                    },
                    Src::Video(ri) => match self.readers[ri].picture() {
                        Some(f) if !f.data.is_empty() => (&f.data, f.w, f.h),
                        _ => return,
                    },
                    Src::Title(_) | Src::Adjust | Src::Gen(_) => return,
                };
                let lut = make_lut(p.adj.bright, p.adj.contrast, p.adj.gain);
                // Pictures may be transparent: the plain copy is for video only.
                if simple && p.adj.opacity >= 0.999 && matches!(p.src, Src::Video(_)) {
                    blit(dst, w, h, data, sw, sh, p.rect, Some(&lut), p.adj.sat);
                } else {
                    let q = p.motion.quad(p.rect, w, h);
                    draw_affine(dst, w, h, data, sw, sh, q, Some(&lut), p.adj.sat, p.adj.opacity, blend);
                }
            }
        }
    }

    fn render_gpu(&mut self, tl: &Timeline, t: i64) -> anyhow::Result<()> {
        let layers = {
            let _t = crate::prof::time("render.layers+decode");
            self.layers(tl, t)
        };
        let Compositor { gpu, readers, images, titles, .. } = self;
        let p = gpu.as_mut().context("no GPU")?;
        let _lock = p.lock();
        p.clear();
        let mut cx = GpuCtx { tl, readers, images, titles };
        for l in &layers {
            match l {
                Layer::One(pic) => cx.draw(p, pic, Dst::Out, pic.blend)?,
                Layer::Trans { a, b, def, values, p: prog } => {
                    let Some(def) = def else {
                        cx.draw(p, b, Dst::Out, b.blend)?;
                        continue;
                    };
                    p.clear_scratch(2)?;
                    p.clear_scratch(3)?;
                    if let Some(a) = a {
                        cx.draw(p, a, Dst::S(2), 0)?;
                    }
                    cx.draw(p, b, Dst::S(3), 0)?;
                    if !p.transition(def, values, *prog, 2, 3)? {
                        cx.draw(p, b, Dst::Out, b.blend)?;
                    }
                }
            }
        }
        Ok(())
    }
}

/// The caches a GPU draw needs (split out of `Compositor` for the borrow checker).
struct GpuCtx<'a> {
    tl: &'a Timeline,
    readers: &'a mut Vec<Reader>,
    images: &'a mut Vec<(Cached<(usize, u32, u32)>, Tex)>,
    titles: &'a mut Vec<(Cached<String>, Option<TitleBmp>, Option<Tex>)>,
}

impl GpuCtx<'_> {
    /// The picture's source as a texture view.
    fn source(&mut self, p: &Painter, src: Src) -> anyhow::Result<Option<TexView>> {
        Ok(match src {
            Src::Adjust => p.out_view(),
            Src::Gen(_) => None,
            Src::Title(i) => {
                let (_, bmp, tex) = &mut self.titles[i];
                let Some(b) = bmp else { return Ok(None) };
                if tex.is_none() {
                    *tex = Some(p.texture(&b.data, b.w, b.h)?);
                }
                tex.as_ref().map(|t| t.srv.clone())
            }
            Src::Image(mi) => {
                let Some(img) = self.tl.media.get(mi).and_then(|m| m.image.get()) else { return Ok(None) };
                let key = (img.data.as_ptr() as usize, img.w, img.h);
                let i = match self.images.iter().position(|x| x.0.key == key) {
                    Some(i) => i,
                    None => {
                        self.images.push((Cached { key, used: false }, p.texture(&img.data, img.w, img.h)?));
                        self.images.len() - 1
                    }
                };
                self.images[i].0.used = true;
                Some(self.images[i].1.srv.clone())
            }
            Src::Video(ri) => {
                let rd = &mut self.readers[ri];
                if let Some(Kept::Tex(t)) = &rd.kept {
                    return Ok(Some(t.srv.clone()));
                }
                if let Some(Kept::Mem(f)) = &rd.kept {
                    p.upload(&mut rd.tex, &f.data, f.w, f.h)?;
                    return Ok(rd.tex.as_ref().map(|t| t.srv.clone()));
                }
                match rd.r.gpu_texture() {
                    Some((tex, sub)) => p.copy_in(&mut rd.tex, &tex, sub)?,
                    None => {
                        let Some(f) = rd.r.current() else { return Ok(None) };
                        p.upload(&mut rd.tex, &f.data, f.w, f.h)?;
                    }
                }
                rd.tex.as_ref().map(|t| t.srv.clone())
            }
        })
    }

    fn draw(&mut self, p: &mut Painter, pic: &Pic, dst: Dst, blend: u8) -> anyhow::Result<()> {
        if matches!(pic.src, Src::Adjust) && dst != Dst::Out {
            return Ok(());
        }
        if let Src::Gen(vals) = pic.src {
            let (w, h) = (p.w, p.h);
            if vals[8] > 0.5 {
                // Blur area: blur (and run the clip's effects on) a copy of what's under
                // it, then show that copy only inside the shape (placed by Motion).
                if dst != Dst::Out {
                    return Ok(());
                }
                p.copy_out(0)?;
                let mut cur = 0;
                if let Some(def) = crate::effects::get("Gaussian Blur") {
                    cur = p.effect(&def, &[vals[9], 0.0], pic.time, cur, 1 - cur)?;
                }
                for (def, v) in &pic.fx {
                    cur = p.effect(def, v, pic.time, cur, 1 - cur)?;
                }
                let mut mask = vals;
                mask[1..4].copy_from_slice(&[1.0, 1.0, 1.0]);
                let shape: [f32; 8] = mask[..8].try_into().unwrap();
                p.generate(&shape, 2)?;
                p.clear_scratch(3)?;
                let sv = p.scratch_view(2).context("scratch")?;
                p.draw_quad(&sv, pic.motion.quad((0, 0, w as i32, h as i32), w, h), Adjust::NONE, 0, Dst::S(3));
                p.masked(cur, 3, pic.adj.opacity, blend)?;
                return Ok(());
            }
            // Drawn by a shader into a scratch picture, then effects and Motion as usual.
            let vals8: [f32; 8] = vals[..8].try_into().unwrap();
            p.generate(&vals8, 0)?;
            let full = (0, 0, w as i32, h as i32);
            let (px, py) = fx_margin(pic, full, w, h);
            if px > 0 || py > 0 {
                let sv = p.scratch_view(0).context("scratch")?;
                return padded_fx(p, pic, &sv, full, Adjust::NONE, px, py, blend, dst);
            }
            let mut cur = 0;
            for (def, v) in &pic.fx {
                cur = p.effect(def, v, pic.time, cur, 1 - cur)?;
            }
            let sv = p.scratch_view(cur).context("scratch")?;
            let full = (0, 0, w as i32, h as i32);
            p.draw_quad(&sv, pic.motion.quad(full, w, h), Adjust { opacity: pic.adj.opacity, ..Adjust::NONE }, blend, dst);
            return Ok(());
        }
        let Some(srv) = self.source(p, pic.src)? else { return Ok(()) };
        let (w, h) = (p.w, p.h);
        if pic.fx.is_empty() {
            p.draw_quad(&srv, pic.motion.quad(pic.rect, w, h), pic.adj, blend, dst);
            return Ok(());
        }
        // Effects work on the clip as placed in the frame, before Motion; with a margin
        // when Motion shows what's past the frame's edges (a glow around a scaled-down
        // video).
        let (px, py) = fx_margin(pic, pic.rect, w, h);
        if px > 0 || py > 0 {
            return padded_fx(p, pic, &srv, pic.rect, pic.adj, px, py, blend, dst);
        }
        p.clear_scratch(0)?;
        p.draw_quad(&srv, rect_quad(pic.rect), Adjust { opacity: 1.0, ..pic.adj }, 0, Dst::S(0));
        let mut cur = 0;
        for (def, vals) in &pic.fx {
            cur = p.effect(def, vals, pic.time, cur, 1 - cur)?;
        }
        let sv = p.scratch_view(cur).context("scratch")?;
        let full = (0, 0, w as i32, h as i32);
        p.draw_quad(&sv, pic.motion.quad(full, w, h), Adjust { opacity: pic.adj.opacity, ..Adjust::NONE }, blend, dst);
        Ok(())
    }
}

/// The margin (pixels per side) a layer's effects need: how far past the frame's edges
/// Motion makes the layer's space visible, near its content (`rect`), at most a quarter
/// of the frame height. (0, 0): none, the effects run on a frame-sized canvas.
fn fx_margin(pic: &Pic, rect: (i32, i32, i32, i32), w: u32, h: u32) -> (u32, u32) {
    if pic.fx.is_empty() {
        return (0, 0);
    }
    let m = &pic.motion;
    let (wf, hf) = (w as f32, h as f32);
    let (cx, cy) = (wf / 2.0, hf / 2.0);
    let (sn, cs) = m.rot.to_radians().sin_cos();
    let (kx, ky) = (m.kx().max(1e-3), m.ky().max(1e-3));
    // The frame's corners in the layer's space (Motion undone).
    let back = |x: f32, y: f32| {
        let (dx, dy) = (x - cx - m.x * wf, y - cy - m.y * hf);
        [cx + (dx * cs + dy * sn) / kx, cy + (-dx * sn + dy * cs) / ky]
    };
    let q = [back(0.0, 0.0), back(wf, 0.0), back(0.0, hf), back(wf, hf)];
    let reach = (hf / 4.0).ceil();
    let (vx0, vx1) = (q.iter().map(|p| p[0]).fold(f32::MAX, f32::min), q.iter().map(|p| p[0]).fold(f32::MIN, f32::max));
    let (vy0, vy1) = (q.iter().map(|p| p[1]).fold(f32::MAX, f32::min), q.iter().map(|p| p[1]).fold(f32::MIN, f32::max));
    // What could show: the visible part of the content plus `reach` around it.
    let (x0, x1) = (vx0.max(rect.0 as f32 - reach), vx1.min((rect.0 + rect.2) as f32 + reach));
    let (y0, y1) = (vy0.max(rect.1 as f32 - reach), vy1.min((rect.1 + rect.3) as f32 + reach));
    let need = |lo: f32, hi: f32, size: f32| -> u32 {
        if hi <= lo {
            return 0;
        }
        let n = (-lo).max(hi - size).max(0.0).min(reach);
        // In steps, so a moving layer doesn't reallocate the canvas every frame.
        if n < 1.0 { 0 } else { ((n / 32.0).ceil() * 32.0) as u32 }
    };
    (need(x0, x1, wf), need(y0, y1, hf))
}

/// Run a layer's effects on a canvas with a `px` x `py` margin around the frame, then
/// draw it with Motion.
#[allow(clippy::too_many_arguments)]
fn padded_fx(p: &mut Painter, pic: &Pic, srv: &TexView, rect: (i32, i32, i32, i32), adj: Adjust, px: u32, py: u32, blend: u8, dst: Dst) -> anyhow::Result<()> {
    let (w, h) = (p.w, p.h);
    p.set_pad(px, py);
    p.clear_scratch(PAD0)?;
    p.draw_quad(srv, rect_quad(rect), Adjust { opacity: 1.0, ..adj }, 0, Dst::S(PAD0));
    let mut cur = PAD0;
    for (def, vals) in &pic.fx {
        cur = p.effect(def, vals, pic.time, cur, PAD0 + PAD1 - cur)?;
    }
    let sv = p.scratch_view(cur).context("scratch")?;
    let big = (-(px as i32), -(py as i32), (w + 2 * px) as i32, (h + 2 * py) as i32);
    p.draw_quad(&sv, pic.motion.quad(big, w, h), Adjust { opacity: adj.opacity, ..Adjust::NONE }, blend, dst);
    Ok(())
}

/// A solid / shape as a premultiplied BGRA frame (the CPU version of `ps_gen`).
fn gen_bitmap(v: &[f32; 10], w: u32, h: u32) -> Vec<u8> {
    let col = [(v[3] * 255.0) as u8, (v[2] * 255.0) as u8, (v[1] * 255.0) as u8];
    let mut out = vec![0u8; (w * h * 4) as usize];
    let (fw, fh) = (w as f32, h as f32);
    let (hx, hy) = ((v[4] * fw * 0.5).max(0.5), (v[5] * fh * 0.5).max(0.5));
    let soft = (v[6] * fw.min(fh)).max(0.75);
    let r = v[7] * hx.min(hy);
    for y in 0..h {
        for x in 0..w {
            let a = if v[0] < 0.5 {
                1.0
            } else {
                let (px, py) = (x as f32 + 0.5 - fw / 2.0, y as f32 + 0.5 - fh / 2.0);
                let d = if v[0] < 1.5 {
                    let (qx, qy) = (px.abs() - hx + r, py.abs() - hy + r);
                    (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r
                } else {
                    (((px / hx).powi(2) + (py / hy).powi(2)).sqrt() - 1.0) * hx.min(hy)
                };
                (0.5 - d / soft).clamp(0.0, 1.0)
            };
            if a > 0.0 {
                let o = ((y * w + x) * 4) as usize;
                for k in 0..3 {
                    out[o + k] = (col[k] as f32 * a) as u8;
                }
                out[o + 3] = (a * 255.0) as u8;
            }
        }
    }
    out
}

/// Draw premultiplied-or-opaque BGRA `src` onto the parallelogram `q` (top-left,
/// top-right, bottom-left, bottom-right) of `dst`, with colour table / saturation for
/// opaque sources, opacity and a blend mode (`effects::BLEND_KEYS`).
#[allow(clippy::too_many_arguments)]
fn draw_affine(dst: &mut [u8], dw: u32, dh: u32, src: &[u8], sw: u32, sh: u32, q: [[f32; 2]; 4], lut: Option<&Lut>, sat: f32, opacity: f32, blend: u8) {
    if sw == 0 || sh == 0 || src.len() < (sw * sh * 4) as usize || opacity <= 0.0 {
        return;
    }
    let (ox, oy) = (q[0][0], q[0][1]);
    let (ux, uy) = (q[1][0] - ox, q[1][1] - oy);
    let (vx, vy) = (q[2][0] - ox, q[2][1] - oy);
    let det = ux * vy - uy * vx;
    if det.abs() < 1e-6 {
        return;
    }
    let xs = q.iter().map(|p| p[0]);
    let ys = q.iter().map(|p| p[1]);
    let x0 = xs.clone().fold(f32::MAX, f32::min).floor().max(0.0) as i32;
    let x1 = xs.fold(f32::MIN, f32::max).ceil().min(dw as f32) as i32;
    let y0 = ys.clone().fold(f32::MAX, f32::min).floor().max(0.0) as i32;
    let y1 = ys.fold(f32::MIN, f32::max).ceil().min(dh as f32) as i32;
    let stride = sw as usize * 4;
    let do_sat = (sat - 1.0).abs() > 0.01;
    for y in y0..y1 {
        for x in x0..x1 {
            let (px, py) = (x as f32 + 0.5 - ox, y as f32 + 0.5 - oy);
            let u = (px * vy - py * vx) / det;
            let v = (ux * py - uy * px) / det;
            if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
                continue;
            }
            let sx = (u * sw as f32 - 0.5).clamp(0.0, (sw - 1) as f32);
            let sy = (v * sh as f32 - 0.5).clamp(0.0, (sh - 1) as f32);
            let (i0, j0) = (sx as usize, sy as usize);
            let (i1, j1) = ((i0 + 1).min(sw as usize - 1), (j0 + 1).min(sh as usize - 1));
            let (fx, fy) = (sx - i0 as f32, sy - j0 as f32);
            let mut c = [0f32; 4];
            for (k, ck) in c.iter_mut().enumerate() {
                let a = src[j0 * stride + i0 * 4 + k] as f32 * (1.0 - fx) + src[j0 * stride + i1 * 4 + k] as f32 * fx;
                let b = src[j1 * stride + i0 * 4 + k] as f32 * (1.0 - fx) + src[j1 * stride + i1 * 4 + k] as f32 * fx;
                *ck = a * (1.0 - fy) + b * fy;
            }
            if lut.is_some() || do_sat {
                // Opaque source: colour settings as in `blit`.
                if do_sat {
                    let l = (c[2] * 54.0 + c[1] * 183.0 + c[0] * 19.0) / 256.0;
                    for v in c.iter_mut().take(3) {
                        *v = (l + (*v - l) * sat).clamp(0.0, 255.0);
                    }
                }
                if let Some(l) = lut {
                    for v in c.iter_mut().take(3) {
                        *v = l[(*v as usize).min(255)] as f32;
                    }
                }
            }
            for v in c.iter_mut() {
                *v *= opacity;
            }
            let o = ((y as u32 * dw + x as u32) * 4) as usize;
            let sa = c[3] / 255.0;
            for k in 0..4 {
                let d = dst[o + k] as f32;
                let s = c[k];
                let r = if k == 3 {
                    s + d * (1.0 - sa)
                } else {
                    match blend {
                        1 => s.max(d),
                        2 => s + d,
                        3 => s * d / 255.0 + d * (1.0 - sa),
                        4 => s + d * (1.0 - s / 255.0),
                        _ => s + d * (1.0 - sa),
                    }
                };
                dst[o + k] = r.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// BGRA -> NV12 (BT.709, limited range).
pub fn to_nv12(src: &[u8], w: usize, h: usize, dst: &mut [u8]) {
    let (yp, uv) = dst.split_at_mut(w * h);
    for y in 0..h {
        let row = &src[y * w * 4..(y + 1) * w * 4];
        let out = &mut yp[y * w..(y + 1) * w];
        for x in 0..w {
            let (b, g, r) = (row[x * 4] as i32, row[x * 4 + 1] as i32, row[x * 4 + 2] as i32);
            out[x] = (((47 * r + 157 * g + 16 * b + 128) >> 8) + 16) as u8;
        }
    }
    for y in (0..h).step_by(2) {
        let (r0, r1) = (&src[y * w * 4..], &src[(y + 1).min(h - 1) * w * 4..]);
        let out = &mut uv[(y / 2) * w..(y / 2) * w + w];
        for x in (0..w).step_by(2) {
            let mut s = [0i32; 3];
            for row in [r0, r1] {
                for dx in 0..2 {
                    let o = (x + dx).min(w - 1) * 4;
                    for c in 0..3 {
                        s[c] += row[o + c] as i32;
                    }
                }
            }
            let (b, g, r) = (s[0] / 4, s[1] / 4, s[2] / 4);
            out[x] = (((-26 * r - 87 * g + 112 * b + 128) >> 8) + 128).clamp(0, 255) as u8;
            out[x + 1] = (((112 * r - 102 * g - 10 * b + 128) >> 8) + 128).clamp(0, 255) as u8;
        }
    }
}

fn to_frames(t: i64) -> i64 {
    (t as i128 * RATE as i128 / HNS as i128) as i64
}

/// Mix the timeline's sound into `out` (interleaved stereo i16) starting at sample
/// frame `start` (48 kHz). Only clips on audio tracks make sound (a video file's sound is
/// a linked clip on an audio track). Each clip gets its volume, fades, audio transitions
/// (crossfades into the clip after it) and audio effects.
pub fn mix(tl: &Timeline, start: i64, out: &mut [i16], tmp: &mut Vec<i16>) {
    let n = (out.len() / 2) as i64;
    let mut acc = vec![0f32; out.len()];
    for c in &tl.clips {
        if !tl.audible(c) {
            continue;
        }
        let Some(m) = tl.media.get(c.media) else { continue };
        let Some(pcm) = m.pcm.get() else { continue };
        let span = audio_span(tl, c);
        let (s, e) = (span.r0.max(start), span.r1.min(start + n));
        if e <= s {
            continue;
        }
        // Filters need the sound just before the block to settle (their state isn't kept
        // between calls).
        let warm = (s - span.r0).clamp(0, warm_frames(c));
        let mut sig = clip_sound(c, pcm, &span, s - warm, e, tmp);
        audio_fx(c, &mut sig, s - warm);
        let skip = (warm * 2) as usize;
        let o = ((s - start) * 2) as usize;
        for (k, v) in sig[skip..].iter().enumerate() {
            acc[o + k] += v;
        }
    }
    for (o, v) in out.iter_mut().zip(acc) {
        *o = v.clamp(-32768.0, 32767.0) as i16;
    }
}

/// Where a clip sounds (sample frames) and its crossfades: in from the clip before it
/// (its own transition) and out into the clip after it (that clip's transition).
struct Span {
    r0: i64,
    r1: i64,
    fade_in: Option<(i64, i64, String)>,
    fade_out: Option<(i64, i64, String)>,
    ramp: Option<Ramp>,
}

fn audio_trans(c: &Clip) -> Option<&crate::effects::Trans> {
    c.tin.as_ref().filter(|t| crate::effects::get(&t.name).is_some_and(|d| d.kind == FxKind::AudioTransition))
}

fn audio_span(tl: &Timeline, c: &Clip) -> Span {
    let mut sp = Span { r0: to_frames(c.start), r1: to_frames(c.end()), fade_in: None, fade_out: None, ramp: None };
    if let Some(tr) = audio_trans(c) {
        let prev = crate::model::prev_adjacent(&tl.clips, c).is_some();
        if let Some((a, b)) = c.trans_range(prev) {
            sp.r0 = sp.r0.min(to_frames(a));
            sp.fade_in = Some((to_frames(a), to_frames(b), tr.name.clone()));
        }
    }
    if let Some(nx) = crate::model::next_adjacent(&tl.clips, c) {
        if let (Some(tr), Some((a, b))) = (audio_trans(nx), nx.trans_range(true)) {
            sp.r1 = sp.r1.max(to_frames(b));
            sp.fade_out = Some((to_frames(a), to_frames(b), tr.name.clone()));
            if tr.name == "Tempo Match" {
                if let Some((_, _, r)) = tempo_match(&tl.media, c, nx) {
                    let keep_pitch = tr.params.get(2).copied().unwrap_or(1.0) > 0.5;
                    sp.ramp = Some(Ramp { a: to_frames(a), b: to_frames(b), r, keep_pitch });
                }
            }
        }
    }
    sp
}

/// A clip's sound for frames [s, e) (stereo, f32) with volume, fades and crossfades.
fn clip_sound(c: &Clip, pcm: &crate::media::PcmCache, sp: &Span, s: i64, e: i64, tmp: &mut Vec<i16>) -> Vec<f32> {
    let count = (e - s).max(0) as usize;
    let mut out = vec![0f32; count * 2];
    if count == 0 {
        return out;
    }
    let cs = to_frames(c.start);
    let src0 = to_frames(c.src_in);
    let speed = c.speed as f64;
    let gain = |f: i64| {
        let t = (f as i128 * HNS as i128 / RATE as i128) as i64;
        let vol = if c.volume.animated() { c.volume.at(c.src_at(t)) } else { c.volume.v };
        let mut g = vol * c.fade_gain(t);
        if let Some((a, b, name)) = &sp.fade_in {
            if f < *b {
                g *= crate::effects::audio_curve(name, (f - a) as f32 / (b - a).max(1) as f32);
            }
        }
        if let Some((a, b, name)) = &sp.fade_out {
            if f >= *a {
                g *= crate::effects::audio_curve(name, 1.0 - (f - a) as f32 / (b - a).max(1) as f32);
            }
        }
        if f < sp.r0 || f >= sp.r1 { 0.0 } else { g }
    };
    // Source frame (fractional) for timeline frame `f`, with a Tempo Match ramp.
    let ramp = sp.ramp.filter(|r| e > r.a && (r.r - 1.0).abs() > 1e-4);
    let pos = |f: i64| -> f64 {
        let mut d = (f - cs) as f64;
        if let Some(rp) = ramp {
            if f > rp.a {
                let fb = f.min(rp.b);
                let x = (fb - rp.a) as f64;
                let l = (rp.b - rp.a).max(1) as f64;
                d = (rp.a - cs) as f64 + x + (rp.r - 1.0) * x * x / (2.0 * l) + (f - fb) as f64 * rp.r;
            }
        }
        src0 as f64 + d * speed
    };
    if (speed - 1.0).abs() < 1e-3 && ramp.is_none() {
        tmp.resize(count * 2, 0);
        pcm.read(src0 + (s - cs), tmp);
        for k in 0..count {
            let g = gain(s + k as i64);
            out[k * 2] = tmp[k * 2] as f32 * g;
            out[k * 2 + 1] = tmp[k * 2 + 1] as f32 * g;
        }
    } else {
        let a = pos(s).floor() as i64;
        let b = pos(e).ceil() as i64 + 2;
        let len = (b - a).max(2) as usize;
        tmp.resize(len * 2, 0);
        pcm.read(a, tmp);
        for k in 0..count {
            let f = s + k as i64;
            let p = pos(f) - a as f64;
            let i = (p.max(0.0) as usize).min(len - 2);
            let fr = (p - i as f64).clamp(0.0, 1.0) as f32;
            let g = gain(f);
            for ch in 0..2 {
                let v0 = tmp[i * 2 + ch] as f32;
                let v1 = tmp[(i + 1) * 2 + ch] as f32;
                out[k * 2 + ch] = (v0 + (v1 - v0) * fr) * g;
            }
        }
        // Tempo Match keeping the pitch: the ramp part again, time-stretched.
        if let Some(rp) = ramp.filter(|r| r.keep_pitch) {
            let (s2, e2) = (s.max(rp.a), e);
            if e2 > s2 {
                let st = stretch(pcm, &pos, speed, s2, e2);
                for k in 0..(e2 - s2) as usize {
                    let f = s2 + k as i64;
                    let g = gain(f);
                    let o = ((f - s) * 2) as usize;
                    out[o] = st[k * 2] * g;
                    out[o + 1] = st[k * 2 + 1] * g;
                }
            }
        }
    }
    out
}

// ------------------------------------------------------------------ tempo match

/// Tempo Match: over [a, b) (sample frames) the outgoing clip's playback rate goes
/// from 1 to `r` (so its beat reaches the incoming clip's tempo at the end).
#[derive(Clone, Copy, Debug)]
struct Ramp {
    a: i64,
    b: i64,
    r: f64,
    keep_pitch: bool,
}

/// Envelope hop for beat tracking (frames): 187.5 envelope values per second.
const BEAT_HOP: usize = 256;
/// How much sound is analysed for a tempo (seconds).
const BEAT_SECS: i64 = 15;

/// The tempo (beats per minute, 60..200) of stereo 48 kHz samples, from the
/// autocorrelation of their onset strength (rises in loudness). None for silence or
/// when there's no clear beat.
pub fn detect_bpm(samples: &[i16]) -> Option<f32> {
    let frames = samples.len() / 2;
    let n = frames / BEAT_HOP;
    if n < 64 {
        return None;
    }
    // Loudness per hop (log energy), then how much it rises.
    let e: Vec<f32> = (0..n)
        .map(|i| {
            let s = &samples[i * BEAT_HOP * 2..(i + 1) * BEAT_HOP * 2];
            let en: f64 = s.chunks_exact(2).map(|f| {
                let m = (f[0] as f64 + f[1] as f64) * 0.5;
                m * m
            }).sum();
            ((en / BEAT_HOP as f64) + 1.0).ln() as f32
        })
        .collect();
    let mut o: Vec<f32> = (0..n).map(|i| if i == 0 { 0.0 } else { (e[i] - e[i - 1]).max(0.0) }).collect();
    // Remove the slow trend (local mean over ~0.5 s).
    let w = 48usize;
    let mut pre = vec![0f32; n + 1];
    for i in 0..n {
        pre[i + 1] = pre[i] + o[i];
    }
    for i in 0..n {
        let (lo, hi) = (i.saturating_sub(w), (i + w + 1).min(n));
        let mean = (pre[hi] - pre[lo]) / (hi - lo) as f32;
        o[i] = (o[i] - mean).max(0.0);
    }
    let energy: f32 = o.iter().map(|v| v * v).sum();
    if energy <= 1e-6 {
        return None;
    }
    let rate = RATE as f32 / BEAT_HOP as f32;
    let ac = |lag: usize| -> f32 {
        if lag >= n {
            return 0.0;
        }
        o[..n - lag].iter().zip(&o[lag..]).map(|(a, b)| a * b).sum::<f32>() / (n - lag) as f32
    };
    let (lo, hi) = ((60.0 * rate / 200.0) as usize, (60.0 * rate / 60.0).ceil() as usize);
    let acs: Vec<f32> = (0..=hi * 2 + 1).map(ac).collect();
    // Score each beat length: its own match plus the match two beats on, leaning towards
    // the 80..160 BPM range so a beat isn't taken for half or double its speed.
    let score = |lag: usize| -> f32 {
        let bpm = 60.0 * rate / lag as f32;
        let pref = (-0.5 * ((bpm / 120.0).log2() / 0.8).powi(2)).exp();
        (acs[lag] + 0.5 * acs[lag * 2]) * pref
    };
    let best = (lo..=hi).max_by(|a, b| score(*a).total_cmp(&score(*b)))?;
    let mean_ac = acs[lo..=hi].iter().sum::<f32>() / (hi - lo + 1) as f32;
    if acs[best] <= mean_ac * 1.05 {
        return None;
    }
    // Between envelope steps: a parabola through the peak and its neighbours.
    let (y0, y1, y2) = (acs[best - 1], acs[best], acs[best + 1]);
    let den = y0 - 2.0 * y1 + y2;
    let shift = if den.abs() > 1e-12 { (0.5 * (y0 - y2) / den).clamp(-0.5, 0.5) } else { 0.0 };
    Some(60.0 * rate / (best as f32 + shift))
}

/// `detect_bpm` of `len` frames of a file's sound from frame `from`, remembered.
fn bpm_of(m: &Arc<crate::model::MediaShared>, from: i64, len: i64) -> Option<f32> {
    let pcm = m.pcm.get()?;
    // Rounded to a quarter second so small trims don't analyse again.
    let q = RATE as i64 / 4;
    let (from, len) = ((from.max(0) / q) * q, len.max(q));
    if !pcm.has_all(from, from + len) {
        return None; // still being read
    }
    let key = (from, len);
    if let Some((_, v)) = m.bpm.lock().ok()?.iter().find(|(k, _)| *k == key) {
        return *v;
    }
    let mut buf = vec![0i16; (len * 2) as usize];
    pcm.read(from, &mut buf);
    let v = detect_bpm(&buf);
    let mut c = m.bpm.lock().ok()?;
    if c.len() > 16 {
        c.remove(0);
    }
    c.push((key, v));
    v
}

/// Tempo Match between outgoing clip `c` and incoming clip `nx` (which holds the
/// transition): the tempo of each (BPM, after clip speed; set by hand or detected
/// near the cut) and the playback rate `c` ramps to (a factor of 2 is folded away, so
/// 140 into 72 BPM slows by 72 / 70, not to half speed).
pub fn tempo_match(media: &[Arc<crate::model::MediaShared>], c: &Clip, nx: &Clip) -> Option<(f32, f32, f64)> {
    let tr = nx.tin.as_ref()?;
    let p = |i: usize| tr.params.get(i).copied().unwrap_or(0.0);
    let span = BEAT_SECS * RATE as i64;
    let out_bpm = if p(0) > 0.5 {
        p(0)
    } else {
        let end = to_frames(c.src_at(c.end()));
        bpm_of(media.get(c.media)?, end - span, span)? * c.speed
    };
    let in_bpm = if p(1) > 0.5 {
        p(1)
    } else {
        bpm_of(media.get(nx.media)?, to_frames(nx.src_in), span)? * nx.speed
    };
    let raw = in_bpm as f64 / out_bpm.max(1.0) as f64;
    let r = [raw * 0.5, raw, raw * 2.0].into_iter().min_by(|a, b| a.ln().abs().total_cmp(&b.ln().abs()))?.clamp(0.5, 2.0);
    Some((out_bpm, in_bpm, r))
}

/// Pitch-kept tempo change (WSOLA): overlapping 43 ms grains, each read at its place in
/// the source (`pos`, source frames for a timeline frame) and nudged so it lines up with
/// the grain before it, then cross-faded. Returns frames [s, e), stereo, without gain.
fn stretch(pcm: &crate::media::PcmCache, pos: &dyn Fn(i64) -> f64, speed: f64, s: i64, e: i64) -> Vec<f32> {
    const N: i64 = 2048;
    const H: i64 = N / 2;
    const SEARCH: i64 = 480;
    let count = (e - s).max(0) as usize;
    let mut out = vec![0f32; count * 2];
    let k_lo = (s - N / 2).div_euclid(H);
    let k_hi = (e + N / 2).div_euclid(H) + 1;
    let half = H as f64 * speed;
    let mut buf: Vec<i16> = Vec::new();
    for k in k_lo..=k_hi {
        let c_out = k * H;
        if c_out + N / 2 <= s || c_out - N / 2 >= e {
            continue;
        }
        let pk = pos(c_out) - half;
        let prev = pos(c_out - H);
        let lo = (pk.min(prev).floor() as i64) - SEARCH - 2;
        let hi = (pk.max(prev) + N as f64 * speed).ceil() as i64 + SEARCH + 2;
        buf.resize(((hi - lo).max(4) * 2) as usize, 0);
        pcm.read(lo, &mut buf);
        let len = buf.len() / 2;
        let at = |x: f64, ch: usize| -> f32 {
            let p = (x - lo as f64).clamp(0.0, (len - 2) as f64);
            let i = p as usize;
            let fr = (p - i as f64) as f32;
            let (v0, v1) = (buf[i * 2 + ch] as f32, buf[(i + 1) * 2 + ch] as f32);
            v0 + (v1 - v0) * fr
        };
        let mono = |x: f64| at(x, 0) + at(x, 1);
        // Line the grain's first half up with where the previous grain's second half was.
        let refv: Vec<f32> = (0..H).step_by(4).map(|n| mono(prev + n as f64 * speed)).collect();
        let corr = |d: i64| -> f32 {
            let (mut xy, mut yy) = (0f32, 1e-3f32);
            for (j, r) in refv.iter().enumerate() {
                let y = mono(pk + d as f64 + (j * 4) as f64 * speed);
                xy += r * y;
                yy += y * y;
            }
            xy / yy.sqrt()
        };
        let mut best = 0i64;
        let mut bv = corr(0);
        for d in (-SEARCH..=SEARCH).step_by(12) {
            let v = corr(d);
            if v > bv {
                bv = v;
                best = d;
            }
        }
        let c0 = best;
        for d in (c0 - 11)..=(c0 + 11) {
            let v = corr(d);
            if v > bv {
                bv = v;
                best = d;
            }
        }
        let start = pk + best as f64;
        for n in 0..N {
            let f = c_out - N / 2 + n;
            if f < s || f >= e {
                continue;
            }
            let w = 0.5 - 0.5 * (std::f32::consts::TAU * n as f32 / N as f32).cos();
            let o = ((f - s) * 2) as usize;
            let x = start + n as f64 * speed;
            out[o] += w * at(x, 0);
            out[o + 1] += w * at(x, 1);
        }
    }
    out
}


/// A second-order filter (RBJ cookbook), one state per channel.
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [[f32; 2]; 2],
}

impl Biquad {
    fn new(b0: f32, b1: f32, b2: f32, a0: f32, a1: f32, a2: f32) -> Self {
        Biquad { b: [b0 / a0, b1 / a0, b2 / a0], a: [a1 / a0, a2 / a0], z: [[0.0; 2]; 2] }
    }
    fn pass(kind: u8, hz: f32) -> Self {
        let w = std::f32::consts::TAU * hz.clamp(10.0, RATE as f32 * 0.45) / RATE as f32;
        let (sn, cs) = w.sin_cos();
        let al = sn / (2.0 * std::f32::consts::FRAC_1_SQRT_2);
        if kind == 0 {
            Biquad::new((1.0 - cs) / 2.0, 1.0 - cs, (1.0 - cs) / 2.0, 1.0 + al, -2.0 * cs, 1.0 - al)
        } else {
            Biquad::new((1.0 + cs) / 2.0, -(1.0 + cs), (1.0 + cs) / 2.0, 1.0 + al, -2.0 * cs, 1.0 - al)
        }
    }
    /// 0 = low shelf, 1 = peak (Q 0.9), 2 = high shelf.
    fn eq(kind: u8, hz: f32, db: f32) -> Self {
        let a = 10f32.powf(db / 40.0);
        let w = std::f32::consts::TAU * hz / RATE as f32;
        let (sn, cs) = w.sin_cos();
        match kind {
            1 => {
                let al = sn / (2.0 * 0.9);
                Biquad::new(1.0 + al * a, -2.0 * cs, 1.0 - al * a, 1.0 + al / a, -2.0 * cs, 1.0 - al / a)
            }
            _ => {
                let al = sn / 2.0 * std::f32::consts::SQRT_2;
                let sa = 2.0 * a.sqrt() * al;
                if kind == 0 {
                    Biquad::new(a * ((a + 1.0) - (a - 1.0) * cs + sa), 2.0 * a * ((a - 1.0) - (a + 1.0) * cs), a * ((a + 1.0) - (a - 1.0) * cs - sa), (a + 1.0) + (a - 1.0) * cs + sa, -2.0 * ((a - 1.0) + (a + 1.0) * cs), (a + 1.0) + (a - 1.0) * cs - sa)
                } else {
                    Biquad::new(a * ((a + 1.0) + (a - 1.0) * cs + sa), -2.0 * a * ((a - 1.0) + (a + 1.0) * cs), a * ((a + 1.0) + (a - 1.0) * cs - sa), (a + 1.0) - (a - 1.0) * cs + sa, 2.0 * ((a - 1.0) - (a + 1.0) * cs), (a + 1.0) - (a - 1.0) * cs - sa)
                }
            }
        }
    }
    fn run(&mut self, sig: &mut [f32]) {
        for fr in sig.chunks_exact_mut(2) {
            for (ch, x) in fr.iter_mut().enumerate() {
                let z = &mut self.z[ch];
                let y = self.b[0] * *x + z[0];
                z[0] = self.b[1] * *x - self.a[0] * y + z[1];
                z[1] = self.b[2] * *x - self.a[1] * y;
                *x = y;
            }
        }
    }
}

/// How much sound before a block a clip's audio effects need to settle: filters a
/// tenth of a second, echoes and reverbs their tail (capped, to keep the mixer quick).
fn warm_frames(c: &Clip) -> i64 {
    let mut w = 0i64;
    for f in c.fx.iter().filter(|f| f.on) {
        let p = |i: usize| f.params.get(i).map_or(0.0, |p| p.v.max(p.keys.iter().map(|k| k.v).fold(0.0, f32::max)));
        let need = match f.name.as_str() {
            "3-Band EQ" | "High-Pass" | "Low-Pass" | "Bass" | "Treble" | "Notch Filter" | "Bandpass" | "Parametric EQ" | "DeHummer" => 4800,
            "Delay" => {
                let d = p(0) as f64 / 1000.0;
                let fb = (p(1) as f64 / 100.0).clamp(0.0, 0.95);
                // Echoes until they've faded by 40 dB.
                let n = if fb > 0.01 { (0.01f64.ln() / fb.ln()).ceil() + 1.0 } else { 1.0 };
                (d * n * RATE as f64) as i64
            }
            "Reverb" => (p(0).min(10.0) as f64 * RATE as f64) as i64,
            "Chorus/Flanger" => RATE as i64 / 10,
            _ => 0,
        };
        w = w.max(need);
    }
    w.min(RATE as i64 * 3 / 2)
}

/// A second-order filter, fixed design (notch / band-pass / peak with a width).
fn biquad_q(kind: u8, hz: f32, q: f32, db: f32) -> Biquad {
    let w = std::f32::consts::TAU * hz.clamp(10.0, RATE as f32 * 0.45) / RATE as f32;
    let (sn, cs) = w.sin_cos();
    let al = sn / (2.0 * q.max(0.05));
    match kind {
        0 => Biquad::new(1.0, -2.0 * cs, 1.0, 1.0 + al, -2.0 * cs, 1.0 - al),
        1 => Biquad::new(al, 0.0, -al, 1.0 + al, -2.0 * cs, 1.0 - al),
        _ => {
            let a = 10f32.powf(db / 40.0);
            Biquad::new(1.0 + al * a, -2.0 * cs, 1.0 - al * a, 1.0 + al / a, -2.0 * cs, 1.0 - al / a)
        }
    }
}

/// Feedback comb with a low-pass in the loop, and an all-pass (for the reverb).
struct Comb {
    buf: Vec<f32>,
    i: usize,
    fb: f32,
    damp: f32,
    lp: f32,
}

impl Comb {
    fn new(len: usize, fb: f32, damp: f32) -> Self {
        Comb { buf: vec![0.0; len.max(1)], i: 0, fb, damp, lp: 0.0 }
    }
    fn run(&mut self, x: f32) -> f32 {
        let y = self.buf[self.i];
        self.lp = y * (1.0 - self.damp) + self.lp * self.damp;
        self.buf[self.i] = x + self.lp * self.fb;
        self.i = (self.i + 1) % self.buf.len();
        y
    }
}

struct Allpass {
    buf: Vec<f32>,
    i: usize,
}

impl Allpass {
    fn new(len: usize) -> Self {
        Allpass { buf: vec![0.0; len.max(1)], i: 0 }
    }
    fn run(&mut self, x: f32) -> f32 {
        let b = self.buf[self.i];
        let y = b - x;
        self.buf[self.i] = x + b * 0.5;
        self.i = (self.i + 1) % self.buf.len();
        y
    }
}

/// Apply a clip's audio effects, top to bottom, to its sound starting at frame `f0`.
fn audio_fx(c: &Clip, sig: &mut [f32], f0: i64) {
    const CHUNK: usize = 256;
    let src_at_frame = |f: i64| c.src_at((f as i128 * HNS as i128 / RATE as i128) as i64);
    for fx in c.fx.iter().filter(|f| f.on) {
        if !crate::effects::get(&fx.name).is_some_and(|d| d.kind == FxKind::AudioEffect) {
            continue;
        }
        let val = |i: usize, f: i64| fx.params.get(i).map_or(0.0, |p| p.at(src_at_frame(f)));
        match fx.name.as_str() {
            "Gain" | "Pan" => {
                for (k, chunk) in sig.chunks_mut(CHUNK * 2).enumerate() {
                    let f = f0 + (k * CHUNK) as i64;
                    let (l, r) = if fx.name == "Gain" {
                        let g = 10f32.powf(val(0, f) / 20.0);
                        (g, g)
                    } else {
                        let p = (val(0, f) / 100.0).clamp(-1.0, 1.0);
                        let ang = (p + 1.0) * std::f32::consts::FRAC_PI_4;
                        (ang.cos() * std::f32::consts::SQRT_2, ang.sin() * std::f32::consts::SQRT_2)
                    };
                    for fr in chunk.chunks_exact_mut(2) {
                        fr[0] *= l;
                        fr[1] *= r;
                    }
                }
            }
            "Mono" => {
                for fr in sig.chunks_exact_mut(2) {
                    let m = (fr[0] + fr[1]) * 0.5;
                    fr[0] = m;
                    fr[1] = m;
                }
            }
            "3-Band EQ" => {
                for (i, (kind, hz)) in [(0u8, 250.0f32), (1, 1000.0), (2, 4000.0)].into_iter().enumerate() {
                    let db = val(i, f0);
                    if db.abs() > 0.05 {
                        Biquad::eq(kind, hz, db).run(sig);
                    }
                }
            }
            "High-Pass" => Biquad::pass(1, val(0, f0)).run(sig),
            "Low-Pass" => Biquad::pass(0, val(0, f0)).run(sig),
            "Amplify" | "Channel Volume" | "Balance" => {
                for (k, chunk) in sig.chunks_mut(CHUNK * 2).enumerate() {
                    let f = f0 + (k * CHUNK) as i64;
                    let (l, r) = if fx.name == "Balance" {
                        let b = (val(0, f) / 100.0).clamp(-1.0, 1.0);
                        ((1.0 - b).min(1.0), (1.0 + b).min(1.0))
                    } else {
                        (10f32.powf(val(0, f) / 20.0), 10f32.powf(val(1, f) / 20.0))
                    };
                    for fr in chunk.chunks_exact_mut(2) {
                        fr[0] *= l;
                        fr[1] *= r;
                    }
                }
            }
            "Swap Channels" | "Invert Polarity" | "Fill Left with Right" | "Fill Right with Left" => {
                for fr in sig.chunks_exact_mut(2) {
                    match fx.name.as_str() {
                        "Swap Channels" => fr.swap(0, 1),
                        "Invert Polarity" => {
                            fr[0] = -fr[0];
                            fr[1] = -fr[1];
                        }
                        "Fill Left with Right" => fr[0] = fr[1],
                        _ => fr[1] = fr[0],
                    }
                }
            }
            "Bass" => Biquad::eq(0, 200.0, val(0, f0)).run(sig),
            "Treble" => Biquad::eq(2, 4000.0, val(0, f0)).run(sig),
            "Notch Filter" => biquad_q(0, val(0, f0), val(1, f0), 0.0).run(sig),
            "Bandpass" => biquad_q(1, val(0, f0), val(1, f0), 0.0).run(sig),
            "Parametric EQ" => {
                let q = val(6, f0);
                for b in 0..3 {
                    let db = val(b * 2 + 1, f0);
                    if db.abs() > 0.05 {
                        biquad_q(2, val(b * 2, f0), q, db).run(sig);
                    }
                }
            }
            "DeHummer" => {
                let base = if val(0, f0) > 0.5 { 60.0 } else { 50.0 };
                let n = val(1, f0).round().clamp(1.0, 8.0) as i32;
                for h in 1..=n {
                    biquad_q(0, base * h as f32, 30.0, 0.0).run(sig);
                }
            }
            "Hard Limiter" => {
                for (k, chunk) in sig.chunks_mut(CHUNK * 2).enumerate() {
                    let f = f0 + (k * CHUNK) as i64;
                    let ceil = 32767.0 * 10f32.powf(val(0, f) / 20.0);
                    let boost = 10f32.powf(val(1, f) / 20.0);
                    for v in chunk.iter_mut() {
                        let x = *v * boost / ceil;
                        // Straight up to 80% of the ceiling, then a smooth knee into it.
                        *v = if x.abs() <= 0.8 { x } else { x.signum() * (0.8 + 0.2 * ((x.abs() - 0.8) / 0.2).tanh()) } * ceil;
                    }
                }
            }
            "Distortion" => {
                for (k, chunk) in sig.chunks_mut(CHUNK * 2).enumerate() {
                    let f = f0 + (k * CHUNK) as i64;
                    let drive = 1.0 + val(0, f) / 10.0;
                    let mix = (val(1, f) / 100.0).clamp(0.0, 1.0);
                    for v in chunk.iter_mut() {
                        let x = *v / 32768.0;
                        let y = (x * drive).tanh() / drive.tanh();
                        *v = (x * (1.0 - mix) + y * mix) * 32768.0;
                    }
                }
            }
            "Stereo Expander" => {
                for (k, chunk) in sig.chunks_mut(CHUNK * 2).enumerate() {
                    let f = f0 + (k * CHUNK) as i64;
                    let w = val(0, f) / 100.0;
                    for fr in chunk.chunks_exact_mut(2) {
                        let (m, s) = ((fr[0] + fr[1]) * 0.5, (fr[0] - fr[1]) * 0.5 * w);
                        fr[0] = m + s;
                        fr[1] = m - s;
                    }
                }
            }
            "Delay" => {
                let d = ((val(0, f0) / 1000.0 * RATE as f32) as usize).max(1);
                let fb = (val(1, f0) / 100.0).clamp(0.0, 0.95);
                let mix = (val(2, f0) / 100.0).clamp(0.0, 1.0);
                // The echo line: what was played `d` frames ago, plus its own echoes.
                let n = sig.len() / 2;
                let mut echo = vec![0f32; n * 2];
                for i in d..n {
                    for ch in 0..2 {
                        echo[i * 2 + ch] = sig[(i - d) * 2 + ch] + fb * echo[(i - d) * 2 + ch];
                    }
                }
                for (v, e) in sig.iter_mut().zip(echo) {
                    *v += e * mix;
                }
            }
            "Reverb" => {
                let decay = val(0, f0).max(0.1);
                let mix = (val(1, f0) / 100.0).clamp(0.0, 1.0);
                let damp = (val(2, f0) / 100.0).clamp(0.0, 0.95);
                let size = val(3, f0).clamp(10.0, 200.0) / 100.0;
                for ch in 0..2 {
                    // Four combs in parallel, two all-passes in series (Schroeder); the
                    // right channel slightly longer for width.
                    let spread = if ch == 1 { 1.017 } else { 1.0 };
                    let mut combs: Vec<Comb> = [29.7f32, 37.1, 41.1, 43.7]
                        .iter()
                        .map(|ms| {
                            let len = ms * size * spread / 1000.0;
                            Comb::new((len * RATE as f32) as usize, 10f32.powf(-3.0 * len / decay), damp)
                        })
                        .collect();
                    let mut aps = [Allpass::new((5.0e-3 * spread * RATE as f32) as usize), Allpass::new((1.7e-3 * spread * RATE as f32) as usize)];
                    for i in 0..sig.len() / 2 {
                        let x = sig[i * 2 + ch];
                        let mut y = combs.iter_mut().map(|c| c.run(x)).sum::<f32>() * 0.25;
                        for ap in aps.iter_mut() {
                            y = ap.run(y);
                        }
                        sig[i * 2 + ch] = x * (1.0 - mix * 0.5) + y * mix;
                    }
                }
            }
            "Modulator" => {
                // Tremolo: the volume follows a slow wave (phase from the timeline position).
                let tri = val(0, f0) > 0.5;
                let rate = val(1, f0).max(0.01);
                let depth = (val(2, f0) / 100.0).clamp(0.0, 1.0);
                for (i, fr) in sig.chunks_exact_mut(2).enumerate() {
                    let ph = ((f0 + i as i64) as f64 / RATE as f64 * rate as f64).fract() as f32;
                    let w = if tri { 1.0 - (ph * 2.0 - 1.0).abs() } else { 0.5 + 0.5 * (ph * std::f32::consts::TAU).sin() };
                    let g = 1.0 - depth * (1.0 - w);
                    fr[0] *= g;
                    fr[1] *= g;
                }
            }
            "Chorus/Flanger" => {
                let flanger = val(0, f0) > 0.5;
                let rate = val(1, f0).max(0.01);
                let depth = val(2, f0) / 1000.0;
                let mix = (val(3, f0) / 100.0).clamp(0.0, 1.0);
                let fb = if flanger { (val(4, f0) / 100.0).clamp(0.0, 0.9) } else { 0.0 };
                let base = if flanger { 0.002 } else { 0.02 };
                let n = sig.len() / 2;
                let dry = sig.to_vec();
                let mut wet = vec![0f32; n * 2];
                for i in 0..n {
                    // A delay swinging with a slow sine (phase from the timeline position).
                    let t = (f0 + i as i64) as f32 / RATE as f32;
                    for ch in 0..2 {
                        let ph = if ch == 1 { 1.5708 } else { 0.0 };
                        let d = (base + depth * (0.5 + 0.5 * (std::f32::consts::TAU * rate * t + ph).sin())) * RATE as f32;
                        let p = i as f32 - d;
                        if p < 1.0 {
                            continue;
                        }
                        let j = p.floor() as usize;
                        let fr = p - j as f32;
                        let src = |k: usize| dry[k * 2 + ch] + fb * wet[k * 2 + ch];
                        wet[i * 2 + ch] = src(j) * (1.0 - fr) + src(j + 1) * fr;
                    }
                }
                for (v, w) in sig.iter_mut().zip(wet) {
                    *v = *v * (1.0 - mix * 0.5) + w * mix;
                }
            }
            _ => {}
        }
    }
}

/// Anything audible on the timeline?
pub fn has_sound(tl: &Arc<Timeline>) -> bool {
    tl.clips.iter().any(|c| tl.audible(c) && tl.media.get(c.media).is_some_and(|m| m.info.get().is_some_and(|i| i.has_audio)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::{Frame, MediaInfo};
    use crate::model::{MediaShared, TITLE, Trans, default_tracks};

    fn diff(a: &[u8], b: &[u8]) -> (f64, u8) {
        let mean = a.iter().zip(b).map(|(x, y)| (*x as f64 - *y as f64).abs()).sum::<f64>() / a.len() as f64;
        let max = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
        (mean, max)
    }

    /// A photo (with colour settings), a title with a fade over it: the GPU and CPU
    /// pictures must match, in BGRA and in NV12.
    #[test]
    fn gpu_matches_cpu() {
        crate::platform::init_thread_media();
        let Some(_) = crate::media::gpu_device() else {
            println!("no GPU: skipped");
            return;
        };
        let (iw, ih) = (320u32, 240u32);
        let mut data = vec![0u8; (iw * ih * 4) as usize];
        for y in 0..ih {
            for x in 0..iw {
                let o = ((y * iw + x) * 4) as usize;
                data[o..o + 4].copy_from_slice(&[(x * 255 / iw) as u8, (y * 255 / ih) as u8, ((x + y) % 256) as u8, 255]);
            }
        }
        let m = Arc::new(MediaShared::new("test.png".into()));
        let _ = m.info.set(MediaInfo { kind: MediaKind::Image, duration: 5 * HNS, width: iw, height: ih, fps: 0.0, has_audio: false });
        let _ = m.image.set(Frame { w: iw, h: ih, ts: 0, dur: 0, data });
        let mut img = Clip::new(1, 0, 0, 0, 0, 5 * HNS);
        img.bright.v = 0.1;
        img.contrast.v = 1.2;
        img.sat.v = 0.6;
        let mut title = Clip::new(2, 1, TITLE, 0, 0, 2 * HNS);
        title.text = "GPU test".into();
        title.style.size.v = 140.0;
        title.style.shadow = true;
        title.style.bg = true;
        title.text = "GPU test
second line".into();
        title.fade_in = 1.0;
        let tl = Timeline { clips: vec![img, title], media: vec![m], tracks: default_tracks(), fps: 30 };
        let (w, h) = (640, 360);
        let mut g = Compositor::with_gpu(w, h, true).unwrap();
        assert!(g.is_gpu());
        let mut c = Compositor::with_gpu(w, h, false).unwrap();
        for t in [HNS / 2, HNS * 3 / 2] {
            let a = g.render(&tl, t).to_vec();
            let b = c.render(&tl, t).to_vec();
            let (mean, max) = diff(&a, &b);
            println!("t={t}: BGRA mean {mean:.3} max {max}");
            assert!(g.is_gpu(), "GPU path fell back to the CPU");
            assert!(mean < 1.0 && max < 40, "BGRA differs: mean {mean} max {max}");
            let mut na = vec![0u8; (w * h * 3 / 2) as usize];
            let mut nb = na.clone();
            g.render_nv12(&tl, t, &mut na);
            c.render_nv12(&tl, t, &mut nb);
            let (mean, max) = diff(&na, &nb);
            println!("t={t}: NV12 mean {mean:.3} max {max}");
            assert!(mean < 1.0 && max < 40, "NV12 differs: mean {mean} max {max}");
        }
    }

    fn photo(iw: u32, ih: u32) -> Arc<MediaShared> {
        let mut data = vec![0u8; (iw * ih * 4) as usize];
        for y in 0..ih {
            for x in 0..iw {
                let o = ((y * iw + x) * 4) as usize;
                data[o..o + 4].copy_from_slice(&[(x * 255 / iw) as u8, (y * 255 / ih) as u8, ((x / 8 + y / 8) % 2 * 200) as u8, 255]);
            }
        }
        let m = Arc::new(MediaShared::new("test.png".into()));
        let _ = m.info.set(MediaInfo { kind: MediaKind::Image, duration: 5 * HNS, width: iw, height: ih, fps: 0.0, has_audio: false });
        let _ = m.image.set(Frame { w: iw, h: ih, ts: 0, dur: 0, data });
        m
    }

    fn com() -> bool {
        crate::platform::init_thread_media();
        crate::media::gpu_device().is_some()
    }

    /// A glow on a full-frame picture scaled down to half: it shows around the picture
    /// (the effect gets a margin past the frame), not cut at the picture's edge.
    #[test]
    fn effects_spill_past_a_scaled_down_layer() {
        if !com() {
            println!("no GPU: skipped");
            return;
        }
        let (w, h) = (320, 180);
        let def = crate::effects::get("Alpha Glow").expect("Alpha Glow");
        let mut c = Clip::new(1, 0, 0, 0, 0, 5 * HNS);
        let mut fx = crate::effects::FxInst::new(&def);
        fx.params[0].v = 100.0;
        c.fx.push(fx);
        c.motion.scale.v = 50.0;
        let tl = Timeline { clips: vec![c], media: vec![photo(w, h)], tracks: default_tracks(), fps: 30 };
        let mut g = Compositor::with_gpu(w, h, true).unwrap();
        let px = g.render(&tl, HNS).to_vec();
        assert!(g.is_gpu());
        // The picture covers x 80..240, y 45..135; just right of / below it: glow.
        let at = |x: u32, y: u32| {
            let o = ((y * w + x) * 4) as usize;
            px[o] as u32 + px[o + 1] as u32 + px[o + 2] as u32
        };
        assert!(at(242, 90) > 60, "no glow right of the picture: {}", at(242, 90));
        assert!(at(160, 137) > 60, "no glow below the picture: {}", at(160, 137));
        // Far from it: still black.
        assert!(at(310, 90) < 10);
    }

    /// Motion (move, scale, rotate), opacity, every blend mode and the dissolve / dip
    /// transitions: GPU and CPU agree (edges of rotated pictures may differ a little).
    #[test]
    fn gpu_matches_cpu_motion_blend_transitions() {
        if !com() {
            println!("no GPU: skipped");
            return;
        }
        let m = photo(320, 180);
        let (w, h) = (320, 180);
        for blend in 0..5u8 {
            let base = Clip::new(1, 0, 0, 0, 0, 5 * HNS);
            let mut top = Clip::new(2, 1, 0, 0, 0, 5 * HNS);
            top.motion.x.v = 0.1;
            top.motion.y.v = -0.05;
            top.motion.scale.v = 60.0;
            top.motion.rot.v = if blend == 0 { 30.0 } else { 0.0 };
            top.motion.opacity.v = 70.0;
            top.motion.blend = blend;
            let tl = Timeline { clips: vec![base, top], media: vec![m.clone()], tracks: default_tracks(), fps: 30 };
            let a = Compositor::with_gpu(w, h, true).unwrap().render(&tl, HNS).to_vec();
            let b = Compositor::with_gpu(w, h, false).unwrap().render(&tl, HNS).to_vec();
            let (mean, max) = diff(&a, &b);
            println!("blend {blend}: mean {mean:.3} max {max}");
            assert!(mean < 2.0, "blend {blend}: mean {mean}");
        }
        for name in ["Cross Dissolve", "Dip to Black", "Dip to White"] {
            let a = Clip::new(1, 0, 0, 0, 0, 2 * HNS);
            let mut b = Clip::new(2, 0, 0, 2 * HNS, HNS, 4 * HNS);
            b.bright.v = 0.4;
            b.tin = Some(Trans { name: name.into(), dur: HNS, align: 0, params: Vec::new() });
            let tl = Timeline { clips: vec![a, b], media: vec![m.clone()], tracks: default_tracks(), fps: 30 };
            for t in [HNS * 16 / 10, HNS * 2, HNS * 24 / 10] {
                let x = Compositor::with_gpu(w, h, true).unwrap().render(&tl, t).to_vec();
                let y = Compositor::with_gpu(w, h, false).unwrap().render(&tl, t).to_vec();
                let (mean, max) = diff(&x, &y);
                println!("{name} t={t}: mean {mean:.3} max {max}");
                assert!(mean < 1.5 && max < 40, "{name}: mean {mean} max {max}");
            }
        }
    }

    /// Every built-in effect and transition compiles and changes the picture (or, for
    /// transitions, gives A at the start and B at the end).
    #[test]
    fn builtin_shaders_run() {
        if !com() {
            println!("no GPU: skipped");
            return;
        }
        let m = photo(256, 144);
        let (w, h) = (256, 144);
        let plain = {
            let tl = Timeline { clips: vec![Clip::new(1, 0, 0, 0, 0, 5 * HNS)], media: vec![m.clone()], tracks: default_tracks(), fps: 30 };
            Compositor::with_gpu(w, h, true).unwrap().render(&tl, HNS).to_vec()
        };
        let mut idle: Vec<String> = Vec::new();
        for def in crate::effects::library(FxKind::Effect) {
            let mut c = Clip::new(1, 0, 0, 0, 0, 5 * HNS);
            let mut fx = crate::effects::FxInst::new(&def);
            // Push every number away from its default so the effect does something.
            for (p, d) in fx.params.iter_mut().zip(&def.params) {
                let (lo, hi) = d.range();
                if let crate::effects::PKind::Float { .. } = d.kind {
                    p.v = lo + (hi - lo) * 0.7;
                }
            }
            c.fx.push(fx);
            let tl = Timeline { clips: vec![c], media: vec![m.clone()], tracks: default_tracks(), fps: 30 };
            let mut comp = Compositor::with_gpu(w, h, true).unwrap();
            let px = comp.render(&tl, HNS).to_vec();
            assert!(comp.is_gpu());
            assert_eq!(crate::effects::error_of(&def.name), None, "{} failed to compile", def.name);
            let (mean, _) = diff(&px, &plain);
            println!("{}: changed {mean:.2}", def.name);
            // Effects that (with every number at 70%) leave a full-frame opaque photo as it
            // is: a shadow behind it, or a threshold set too high to touch anything.
            // (Shadows / glows behind or around the picture, thresholds above everything,
            // equal colour shifts that cancel out, a strobe between flashes.)
            const QUIET: &[&str] = &["Drop Shadow", "Unsharp Mask", "Color Balance", "Broadcast Colors", "Dust & Scratches", "Radial Shadow", "Alpha Glow", "Strobe Light", "Shift Channels", "Beam"];
            if mean <= 0.3 && !QUIET.contains(&def.name.as_str()) {
                idle.push(def.name.clone());
            }
        }
        assert!(idle.is_empty(), "effects that did nothing: {idle:?}");
        let other = photo(64, 64);
        for def in crate::effects::library(FxKind::Transition) {
            let a = Clip::new(1, 0, 0, 0, 0, 2 * HNS);
            let mut b = Clip::new(2, 0, 1, 2 * HNS, 0, 4 * HNS);
            b.tin = Some(crate::effects::Trans::new(&def, HNS));
            let tl = Timeline { clips: vec![a.clone(), b.clone()], media: vec![m.clone(), other.clone()], tracks: default_tracks(), fps: 30 };
            let solo_a = Timeline { clips: vec![a], media: vec![m.clone(), other.clone()], tracks: default_tracks(), fps: 30 };
            let mut bare = b;
            bare.tin = None;
            let solo_b = Timeline { clips: vec![bare], media: vec![m.clone(), other.clone()], tracks: default_tracks(), fps: 30 };
            let mut comp = Compositor::with_gpu(w, h, true).unwrap();
            let start = comp.render(&tl, HNS * 3 / 2).to_vec();
            let end = comp.render(&tl, HNS * 5 / 2 - 1).to_vec();
            let mid = comp.render(&tl, HNS * 2).to_vec();
            assert_eq!(crate::effects::error_of(&def.name), None, "{} failed to compile", def.name);
            let pa = comp.render(&solo_a, HNS * 3 / 2).to_vec();
            let pb = Compositor::with_gpu(w, h, true).unwrap().render(&solo_b, HNS * 5 / 2).to_vec();
            let (da, db) = (diff(&start, &pa).0, diff(&end, &pb).0);
            let dm = diff(&mid, &pa).0.min(diff(&mid, &pb).0);
            println!("{}: start-vs-A {da:.2}, end-vs-B {db:.2}, middle differs {dm:.2}", def.name);
            assert!(da < 6.0 && db < 6.0, "{}: wrong ends", def.name);
            assert!(dm > 1.0, "{}: middle shows just one clip", def.name);
        }
    }

    fn sound(samples: Vec<i16>) -> Arc<MediaShared> {
        let m = Arc::new(MediaShared::new("tone.wav".into()));
        let frames = (samples.len() / 2) as i64;
        let _ = m.info.set(MediaInfo { kind: MediaKind::Audio, duration: frames * HNS / RATE as i64, width: 0, height: 0, fps: 0.0, has_audio: true });
        let _ = m.pcm.set(crate::media::PcmCache::from_samples(&samples));
        m
    }

    fn level(tl: &Timeline, at: f64, ch: usize) -> f32 {
        let mut out = vec![0i16; 960 * 2];
        mix(tl, (at * RATE as f64) as i64, &mut out, &mut Vec::new());
        let peak = out.chunks(2).map(|f| (f[ch] as f32).abs()).fold(0.0, f32::max);
        peak
    }

    /// A drum-like click track: a 60 Hz thump and a noise tick on every beat.
    fn beats(bpm: f32, secs: f32) -> Vec<i16> {
        let n = (secs * RATE as f32) as usize;
        let period = 60.0 / bpm * RATE as f32;
        let mut seed = 12345u32;
        (0..n).flat_map(|i| {
            let ph = (i as f32 % period) / RATE as f32;
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let noise = ((seed >> 16) as f32 / 32768.0 - 1.0) * 2000.0 * (-ph * 60.0).exp();
            let thump = (ph * 60.0 * std::f32::consts::TAU).sin() * 12000.0 * (-ph * 12.0).exp();
            let v = (thump + noise + 300.0 * (i as f32 * 0.01).sin()) as i16;
            [v, v]
        }).collect()
    }

    #[test]
    fn tempo_detection_and_match() {
        for bpm in [72.0f32, 100.0, 120.0, 128.0, 140.0, 174.0] {
            let got = detect_bpm(&beats(bpm, 15.0)).unwrap();
            println!("{bpm} BPM -> {got:.2}");
            // Half / double tempo is the same beat (and matching folds it away).
            assert!((got - bpm).abs() < 1.5 || (got * 2.0 - bpm).abs() < 2.0, "{bpm} detected as {got}");
        }
        assert!(detect_bpm(&vec![0i16; RATE as usize * 10 * 2]).is_none());
        // 120 BPM into 100 BPM: the outgoing clip slows to 5/6 speed over the transition.
        let a_track = 2;
        let tm = crate::effects::get("Tempo Match").unwrap();
        for keep in [1.0f32, 0.0] {
            let a = Clip::new(1, a_track, 0, 0, 0, 10 * HNS);
            let mut b = Clip::new(2, a_track, 1, 10 * HNS, 0, 10 * HNS);
            let mut tr = crate::effects::Trans::new(&tm, 2 * HNS);
            tr.params[2] = keep;
            b.tin = Some(tr);
            let tl = Timeline { clips: vec![a, b], media: vec![sound(beats(120.0, 20.0)), sound(beats(100.0, 20.0))], tracks: default_tracks(), fps: 30 };
            let (o, i, r) = tempo_match(&tl.media, &tl.clips[0], &tl.clips[1]).unwrap();
            println!("match {o:.1} -> {i:.1}, rate {r:.3}");
            assert!((r - 100.0 / 120.0).abs() < 0.02, "rate {r}");
            // Sound all through the transition, nothing broken.
            let mut out = vec![0i16; RATE as usize * 2 * 2];
            mix(&tl, 9 * RATE as i64, &mut out, &mut Vec::new());
            let quiet = out.chunks(RATE as usize / 5).filter(|c| c.iter().all(|v| v.abs() < 50)).count();
            assert_eq!(quiet, 0, "silent stretches in the transition (keep pitch {keep})");
        }
        // A 440 Hz tone slowed to 3/4: Keep Pitch stays at 440 Hz, tape mode drops to 330 Hz
        // (measured by zero crossings near the end of the ramp, incoming clip silent).
        let tone: Vec<i16> = (0..RATE as usize * 20).flat_map(|i| {
            let v = ((i as f32 * 440.0 / RATE as f32 * std::f32::consts::TAU).sin() * 12000.0) as i16;
            [v, v]
        }).collect();
        for (keep, want) in [(1.0f32, 440.0f32), (0.0, 330.0)] {
            let a = Clip::new(1, a_track, 0, 0, 0, 10 * HNS);
            let mut b = Clip::new(2, a_track, 1, 10 * HNS, 0, 10 * HNS);
            let mut tr = crate::effects::Trans::new(&tm, 4 * HNS);
            tr.align = 2; // ends at the cut: the ramp is 6..10 s, the outgoing clip only
            tr.params = vec![120.0, 90.0, keep];
            b.tin = Some(tr);
            let tl = Timeline { clips: vec![a, b], media: vec![sound(tone.clone()), sound(vec![0i16; RATE as usize * 20 * 2])], tracks: default_tracks(), fps: 30 };
            let mut out = vec![0i16; (RATE as usize / 5) * 2];
            mix(&tl, (9.7 * RATE as f64) as i64, &mut out, &mut Vec::new());
            let left: Vec<i16> = out.iter().step_by(2).copied().collect();
            let zc = left.windows(2).filter(|w| (w[0] < 0) != (w[1] < 0)).count() as f32;
            let hz = zc / 2.0 / 0.2;
            println!("keep pitch {keep}: {hz:.0} Hz");
            // Near the end the rate is ~0.76 (it reaches 0.75 at the cut).
            assert!((hz - want).abs() < want * 0.06, "keep {keep}: {hz} Hz, want ~{want}");
        }
        // Hand-set tempos, folded by a factor of 2.
        let a = Clip::new(1, a_track, 0, 0, 0, 10 * HNS);
        let mut b = Clip::new(2, a_track, 0, 10 * HNS, 0, 10 * HNS);
        let mut tr = crate::effects::Trans::new(&tm, HNS);
        tr.params[0] = 140.0;
        tr.params[1] = 72.0;
        b.tin = Some(tr);
        let tl = Timeline { clips: vec![a, b], media: vec![sound(beats(120.0, 1.0))], tracks: default_tracks(), fps: 30 };
        let (_, _, r) = tempo_match(&tl.media, &tl.clips[0], &tl.clips[1]).unwrap();
        assert!((r - 72.0 / 70.0).abs() < 1e-3, "rate {r}");
    }

    /// A picture with transparency shows the track under it through its clear parts
    /// (GPU and CPU).
    #[test]
    fn transparent_pictures_show_what_is_under() {
        let (iw, ih) = (64u32, 36u32);
        // Left half fully transparent, right half opaque red (premultiplied BGRA).
        let mut data = vec![0u8; (iw * ih * 4) as usize];
        for y in 0..ih {
            for x in iw / 2..iw {
                let o = ((y * iw + x) * 4) as usize;
                data[o..o + 4].copy_from_slice(&[0, 0, 255, 255]);
            }
        }
        let top = Arc::new(MediaShared::new("logo.png".into()));
        let _ = top.info.set(MediaInfo { kind: MediaKind::Image, duration: 5 * HNS, width: iw, height: ih, fps: 0.0, has_audio: false });
        let _ = top.image.set(Frame { w: iw, h: ih, ts: 0, dur: 0, data });
        let under = photo(64, 36);
        let tracks = default_tracks();
        let v = crate::model::tracks_of(&tracks, crate::model::TrackKind::Video);
        let (v1, v2) = (v[0], v[1]);
        let tl = Timeline { clips: vec![Clip::new(1, v1, 1, 0, 0, 5 * HNS), Clip::new(2, v2, 0, 0, 0, 5 * HNS)], media: vec![top, under.clone()], tracks: tracks.clone(), fps: 30 };
        let alone = Timeline { clips: vec![Clip::new(1, v1, 0, 0, 0, 5 * HNS)], media: vec![under], tracks, fps: 30 };
        let (w, h) = (128u32, 72u32);
        for gpu in [true, false] {
            if gpu && !com() {
                continue;
            }
            let px = Compositor::with_gpu(w, h, gpu).unwrap().render(&tl, HNS).to_vec();
            let base = Compositor::with_gpu(w, h, gpu).unwrap().render(&alone, HNS).to_vec();
            let at = |b: &[u8], x: u32, y: u32| { let o = ((y * w + x) * 4) as usize; [b[o], b[o + 1], b[o + 2]] };
            // Left: the clip underneath, unchanged. Right: red.
            let (l, lb) = (at(&px, 20, 36), at(&base, 20, 36));
            assert!(l.iter().zip(lb).all(|(a, b)| a.abs_diff(b) <= 3), "gpu {gpu}: left {l:?} should be {lb:?}");
            let r = at(&px, 100, 36);
            assert!(r[2] > 240 && r[0] < 15 && r[1] < 15, "gpu {gpu}: right {r:?} should be red");
        }
    }

    /// Every audio effect runs (no blow-ups, no silence); the ones that change a
    /// signal with their default settings do.
    #[test]
    fn audio_effects_all_run() {
        let secs = 4;
        let src: Vec<i16> = (0..RATE as usize * secs)
            .flat_map(|i| {
                let t = i as f32 / RATE as f32;
                let l = (t * 1000.0 * std::f32::consts::TAU).sin() * 8000.0 + (t * 50.0 * std::f32::consts::TAU).sin() * 4000.0;
                let r = (t * 300.0 * std::f32::consts::TAU).sin() * 8000.0;
                [l as i16, r as i16]
            })
            .collect();
        let m = sound(src);
        let render = |fx: Option<&crate::effects::FxDef>| {
            let mut c = Clip::new(1, 2, 0, 0, 0, 3 * HNS);
            if let Some(d) = fx {
                c.fx.push(crate::effects::FxInst::new(d));
            }
            let tl = Timeline { clips: vec![c], media: vec![m.clone()], tracks: default_tracks(), fps: 30 };
            let mut out = vec![0i16; (RATE as usize / 2) * 2];
            mix(&tl, RATE as i64, &mut out, &mut Vec::new());
            out
        };
        let plain = render(None);
        let changes = ["Modulator", "Distortion", "Swap Channels", "Invert Polarity", "Fill Left with Right", "Fill Right with Left", "Stereo Expander", "Bass", "Treble", "Notch Filter", "Bandpass", "DeHummer", "Delay", "Reverb", "Chorus/Flanger"];
        for d in crate::effects::library(FxKind::AudioEffect) {
            let out = render(Some(&d));
            let loud = out.iter().map(|v| (*v as f32).abs()).fold(0.0, f32::max);
            let diff = out.iter().zip(&plain).map(|(a, b)| (*a as f32 - *b as f32).abs()).sum::<f32>() / out.len() as f32;
            println!("{}: peak {loud:.0}, change {diff:.1}", d.name);
            assert!(loud > 500.0, "{} went silent", d.name);
            if changes.contains(&d.name.as_str()) {
                assert!(diff > 20.0, "{} did nothing", d.name);
            }
        }
    }

    /// Gain, Pan, filters and crossfades in the mixer.
    #[test]
    fn audio_effects_and_crossfades() {
        let secs = 4;
        let dc = sound(vec![10000i16; RATE as usize * secs * 2]);
        // 5 kHz sine
        let sine: Vec<i16> = (0..RATE as usize * secs).flat_map(|i| {
            let v = ((i as f32 * 5000.0 / RATE as f32 * std::f32::consts::TAU).sin() * 10000.0) as i16;
            [v, v]
        }).collect();
        let hi = sound(sine);
        let a_track = 2; // A1 in default_tracks
        let get = |n: &str| crate::effects::get(n).unwrap();
        let clip = |fx: &[(&str, Vec<f32>)], media: usize| {
            let mut c = Clip::new(1, a_track, media, 0, 0, 3 * HNS);
            for (n, vals) in fx {
                let mut f = crate::effects::FxInst::new(&get(n));
                for (p, v) in f.params.iter_mut().zip(vals) {
                    p.v = *v;
                }
                c.fx.push(f);
            }
            c
        };
        let tl = |clips: Vec<Clip>| Timeline { clips, media: vec![dc.clone(), hi.clone()], tracks: default_tracks(), fps: 30 };
        let plain = level(&tl(vec![clip(&[], 0)]), 1.0, 0);
        assert!((plain - 10000.0).abs() < 2.0, "plain {plain}");
        let g = level(&tl(vec![clip(&[("Gain", vec![-6.0])], 0)]), 1.0, 0);
        assert!((g - 5012.0).abs() < 20.0, "gain {g}");
        let left = tl(vec![clip(&[("Pan", vec![-100.0])], 0)]);
        assert!(level(&left, 1.0, 1) < 2.0 && level(&left, 1.0, 0) > 14000.0);
        let lp = level(&tl(vec![clip(&[("Low-Pass", vec![500.0])], 1)]), 1.0, 0);
        let hp = level(&tl(vec![clip(&[("High-Pass", vec![500.0])], 1)]), 1.0, 0);
        println!("5 kHz through low-pass {lp}, high-pass {hp}");
        assert!(lp < 1000.0 && hp > 9000.0, "lp {lp} hp {hp}");
        let eq = level(&tl(vec![clip(&[("3-Band EQ", vec![0.0, 0.0, -12.0])], 1)]), 1.0, 0);
        assert!(eq < 4000.0, "eq {eq}");
        // Crossfade: A (0..2 s) into B (2..4 s) over 1 s centred on the cut.
        for (name, mid) in [("Constant Gain", 10000.0f32), ("Constant Power", 14142.0)] {
            let a = Clip::new(1, a_track, 0, 0, 0, 2 * HNS);
            let mut b = Clip::new(2, a_track, 0, 2 * HNS, 0, 2 * HNS);
            b.tin = Some(crate::effects::Trans::new(&get(name), HNS));
            let t = tl(vec![a, b]);
            let m = level(&t, 1.995, 0);
            println!("{name}: middle {m}, before {}, after {}", level(&t, 1.0, 0), level(&t, 3.0, 0));
            assert!((m - mid).abs() < 150.0, "{name} middle {m}");
            assert!((level(&t, 1.0, 0) - 10000.0).abs() < 2.0 && (level(&t, 3.0, 0) - 10000.0).abs() < 2.0);
        }
    }

    /// Time Remapping: the source follows the keyframed speed; a split keeps the picture.
    #[test]
    fn time_remap_maps_and_splits() {
        let mut c = Clip::new(1, 0, 0, 0, 0, 4 * HNS);
        assert_eq!(c.src_at(HNS), HNS);
        c.remap.v = 200.0;
        assert_eq!(c.src_at(HNS), 2 * HNS);
        c.remap.toggle_anim(0);
        c.remap.set_at(2 * HNS, 0.0, 0);
        // speed falls 200% -> 0% over 2 s: 2 s of source by then, then a freeze
        assert!((c.src_at(2 * HNS) - 2 * HNS).abs() < 1000);
        assert_eq!(c.src_at(3 * HNS), c.src_at(2 * HNS));
        let s = c.src_at(HNS);
        assert!((c.time_of_src(s) - HNS).abs() < 10);
        let mut clips = vec![c.clone()];
        let mut ids = crate::model::Ids(1);
        let r = crate::model::split(&mut clips, 1, HNS, &mut ids).unwrap();
        let right = clips.iter().find(|x| x.id == r).unwrap();
        for t in [HNS + HNS / 3, 2 * HNS, 3 * HNS] {
            assert!((right.src_at(t) - c.src_at(t)).abs() < 1000, "at {t}");
        }
    }

    /// An adjustment layer applies its effects to the tracks below it.
    #[test]
    fn adjustment_layer_affects_below() {
        if !com() {
            println!("no GPU: skipped");
            return;
        }
        let m = photo(256, 144);
        let get = |n: &str| crate::effects::get(n).unwrap();
        let photo_clip = Clip::new(1, 0, 0, 0, 0, 5 * HNS);
        let mut direct = photo_clip.clone();
        direct.fx.push(crate::effects::FxInst::new(&get("Invert")));
        let mut adj = Clip::new(2, 1, crate::model::ADJUST, 0, 0, 5 * HNS);
        adj.fx.push(crate::effects::FxInst::new(&get("Invert")));
        let r = |clips: Vec<Clip>| {
            let tl = Timeline { clips, media: vec![m.clone()], tracks: default_tracks(), fps: 30 };
            Compositor::with_gpu(256, 144, true).unwrap().render(&tl, HNS).to_vec()
        };
        let a = r(vec![direct]);
        let b = r(vec![photo_clip.clone(), adj.clone()]);
        let plain = r(vec![photo_clip.clone()]);
        let (mean, _) = diff(&a, &b);
        assert!(mean < 1.0, "adjustment layer differs from the effect itself: {mean}");
        assert!(diff(&b, &plain).0 > 20.0);
        // Half opacity: halfway between.
        adj.motion.opacity.v = 50.0;
        let half = r(vec![photo_clip, adj]);
        let mid: Vec<u8> = a.iter().zip(&plain).map(|(x, y)| ((*x as u16 + *y as u16) / 2) as u8).collect();
        assert!(diff(&half, &mid).0 < 2.0);
    }

    /// Solids and shapes: GPU and CPU draw the same picture.
    #[test]
    fn text_styles_draw_outline_shadow_and_box() {
        let mut tm = TitleMaker::default();
        let mut st = crate::model::TextStyle::default();
        st.outline = false;
        let plain = StyleAt::of(&st, 0);
        let (w, h) = (640, 360);
        let count = |b: &TitleBmp| b.data.chunks(4).filter(|p| p[3] > 128).count();
        let a = tm.make("Hello", &plain, 1, w, h).unwrap();
        st.outline = true;
        st.outline_w.v = 12.0;
        let b = tm.make("Hello", &StyleAt::of(&st, 0), 1, w, h).unwrap();
        assert!(count(&b) > count(&a) * 3 / 2, "outline should grow the letters: {} vs {}", count(&b), count(&a));
        // A box: solid red, opaque, around the text.
        st.outline = false;
        st.bg = true;
        st.bg_color = 0xFF0000;
        st.bg_opacity.v = 100.0;
        let c = tm.make("Hello", &StyleAt::of(&st, 0), 1, w, h).unwrap();
        let red = c.data.chunks(4).filter(|p| p[2] > 250 && p[1] < 5 && p[0] < 5 && p[3] > 250).count();
        assert!(red > count(&a), "box missing ({red} red pixels)");
        // Shadow adds pixels below / right of the letters.
        st.bg = false;
        st.shadow = true;
        st.shadow_opacity.v = 100.0;
        st.shadow_blur.v = 0.0;
        st.shadow_dist.v = 20.0;
        let d = tm.make("Hello", &StyleAt::of(&st, 0), 1, w, h).unwrap();
        assert!(count(&d) > count(&a) * 3 / 2);
        // Newlines and wrapping make more lines (taller block).
        let one = tm.make("Hello", &plain, 1, w, h).unwrap();
        let two = tm.make("Hello
world", &plain, 1, w, h).unwrap();
        let long = tm.make(&"word ".repeat(40), &plain, 1, w, h).unwrap();
        assert!(two.h > one.h + 20 && long.h > two.h, "{} {} {}", one.h, two.h, long.h);
        assert!(long.w <= w);
    }

    #[test]
    fn shapes_match_on_gpu_and_cpu() {
        if !com() {
            println!("no GPU: skipped");
            return;
        }
        for (shape, soft) in [(0u8, 0.0f32), (1, 0.0), (1, 15.0), (2, 0.0), (2, 25.0)] {
            let mut c = Clip::new(1, 0, crate::model::GEN, 0, 0, 5 * HNS);
            let mut g = crate::model::Gen::new(shape, soft);
            g.round.v = if shape == 1 { 30.0 } else { 0.0 };
            c.drawn = Some(g);
            let tl = Timeline { clips: vec![c], media: vec![], tracks: default_tracks(), fps: 30 };
            let a = Compositor::with_gpu(320, 180, true).unwrap().render(&tl, HNS).to_vec();
            let b = Compositor::with_gpu(320, 180, false).unwrap().render(&tl, HNS).to_vec();
            let (mean, max) = diff(&a, &b);
            println!("shape {shape} soft {soft}: mean {mean:.3} max {max}");
            assert!(mean < 1.0, "shape {shape}: mean {mean}");
            assert!(a.iter().any(|&v| v > 100), "shape {shape} drew nothing");
        }
    }

    /// A blur area blurs the picture under it inside its shape and leaves the rest alone.
    #[test]
    fn blur_area_blurs_only_inside() {
        if !com() {
            println!("no GPU: skipped");
            return;
        }
        let m = photo(320, 180);
        let base = Clip::new(1, 0, 0, 0, 0, 5 * HNS);
        let mut area = Clip::new(2, 1, crate::model::GEN, 0, 0, 5 * HNS);
        area.drawn = Some(crate::model::Gen::blur_area());
        let r = |clips: Vec<Clip>| {
            let tl = Timeline { clips, media: vec![m.clone()], tracks: default_tracks(), fps: 30 };
            Compositor::with_gpu(320, 180, true).unwrap().render(&tl, HNS).to_vec()
        };
        let plain = r(vec![base.clone()]);
        let blurred = r(vec![base, area]);
        let region = |img: &[u8], x0: u32, y0: u32, x1: u32, y1: u32| -> Vec<u8> {
            let mut v = Vec::new();
            for y in y0..y1 {
                v.extend_from_slice(&img[((y * 320 + x0) * 4) as usize..((y * 320 + x1) * 4) as usize]);
            }
            v
        };
        // middle (inside the 40% x 40% shape) changed, corner unchanged
        let (mid_a, mid_b) = (region(&plain, 140, 80, 180, 100), region(&blurred, 140, 80, 180, 100));
        let (cor_a, cor_b) = (region(&plain, 0, 0, 40, 30), region(&blurred, 0, 0, 40, 30));
        let (dm, _) = diff(&mid_a, &mid_b);
        let (dc, _) = diff(&cor_a, &cor_b);
        println!("inside changed {dm:.2}, outside changed {dc:.2}");
        assert!(dm > 3.0, "inside not blurred");
        assert!(dc < 0.5, "outside changed");
    }
}
