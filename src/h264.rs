//! A small H.264 encoder for proxies, made for speed: Windows' own one takes several times
//! as long and can't be told to hurry. Constrained Baseline, one reference frame, whole
//! 16 x 16 blocks (moved, or predicted from their neighbours), no deblocking.
//!
//! A `Gop` (a key frame and the frames after it) depends on nothing outside it, so each
//! processor core can work on its own.

#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

/// Border around the reference picture, for motion that points outside.
const PAD: usize = 32;

// ---------------------------------------------------------------- bits

#[derive(Default)]
struct Bits {
    out: Vec<u8>,
    acc: u64,
    n: u32,
}

impl Bits {
    #[inline(always)]
    fn put(&mut self, v: u32, len: u32) {
        debug_assert!(len <= 32 && (len == 32 || v >> len == 0));
        self.acc = (self.acc << len) | v as u64;
        self.n += len;
        if self.n >= 32 {
            self.n -= 32;
            self.out.extend_from_slice(&((self.acc >> self.n) as u32).to_be_bytes());
        }
    }

    #[inline(always)]
    fn ue(&mut self, v: u32) {
        let len = 32 - (v + 1).leading_zeros();
        self.put(0, len - 1);
        self.put(v + 1, len);
    }

    fn se(&mut self, v: i32) {
        self.ue(if v > 0 { v as u32 * 2 - 1 } else { v.unsigned_abs() * 2 });
    }

    /// The end of a NAL unit: the stop bit, filled up to a byte.
    fn finish(mut self) -> Vec<u8> {
        self.put(1, 1);
        self.put(0, (8 - self.n % 8) % 8);
        while self.n > 0 {
            self.n -= 8;
            self.out.push((self.acc >> self.n) as u8);
        }
        self.out
    }
}

/// A NAL unit with its start code; `raw` gets the bytes that keep it from looking like one.
fn nal(kind: u8, raw: &[u8], out: &mut Vec<u8>) {
    out.extend_from_slice(&[0, 0, 0, 1, kind]);
    let mut zeros = 0;
    for &b in raw {
        if zeros >= 2 && b <= 3 {
            out.push(3);
            zeros = 0;
        }
        out.push(b);
        zeros = if b == 0 { zeros + 1 } else { 0 };
    }
}

/// The sequence and picture parameters of a `w` x `h` video.
pub fn header(w: u32, h: u32, fps: f64) -> Vec<u8> {
    let (mw, mh) = (w.div_ceil(16), h.div_ceil(16));
    let (size, rate) = (mw * mh, (mw * mh) as f64 * fps.max(1.0));
    // (blocks per frame, blocks per second)
    let level = [(1620, 40_500.0, 30), (3600, 108_000.0, 31), (5120, 216_000.0, 32), (8192, 245_760.0, 40), (8704, 522_240.0, 42), (36_864, 983_040.0, 51)]
        .into_iter()
        .find(|l| size <= l.0 && rate <= l.1)
        .map_or(52, |l| l.2);
    let mut b = Bits::default();
    b.put(66, 8);
    b.put(0b1100_0000, 8);
    b.put(level, 8);
    b.ue(0);
    b.ue(4); // frame numbers have 8 bits
    b.ue(2); // shown in the order they come
    b.ue(1);
    b.put(0, 1);
    b.ue(mw - 1);
    b.ue(mh - 1);
    b.put(0b11, 2);
    let (cx, cy) = ((mw * 16 - w) / 2, (mh * 16 - h) / 2);
    b.put((cx + cy > 0) as u32, 1);
    if cx + cy > 0 {
        [0, cx, 0, cy].into_iter().for_each(|v| b.ue(v));
    }
    // Only: no frame has to wait for a later one.
    b.put(1, 1);
    b.put(0b0000_0000_1, 9);
    b.put(1, 1);
    [0, 0, 11, 11, 0, 1].into_iter().for_each(|v| b.ue(v));
    let mut out = Vec::new();
    nal(0x67, &b.finish(), &mut out);
    let mut b = Bits::default();
    b.ue(0);
    b.ue(0);
    b.put(0, 2);
    b.ue(0);
    b.ue(0);
    b.ue(0);
    b.put(0, 3);
    b.se(0);
    b.se(0);
    b.se(0);
    b.put(0b100, 3);
    nal(0x68, &b.finish(), &mut out);
    out
}

// ---------------------------------------------------------------- tables of the standard

/// (length, bits) of `coeff_token` by context, then 4 x coefficients + trailing ones.
#[rustfmt::skip]
const TOKEN_LEN: [[u8; 68]; 3] = [
    [1,0,0,0, 6,2,0,0, 8,6,3,0, 9,8,7,5, 10,9,8,6, 11,10,9,7, 13,11,10,8, 13,13,11,9, 13,13,13,10,
     14,14,13,11, 14,14,14,13, 15,15,14,14, 15,15,15,14, 16,15,15,15, 16,16,16,15, 16,16,16,16, 16,16,16,16],
    [2,0,0,0, 6,2,0,0, 6,5,3,0, 7,6,6,4, 8,6,6,4, 8,7,7,5, 9,8,8,6, 11,9,9,6, 11,11,11,7,
     12,11,11,9, 12,12,12,11, 12,12,12,11, 13,13,13,12, 13,13,13,13, 13,14,13,13, 14,14,14,13, 14,14,14,14],
    [4,0,0,0, 6,4,0,0, 6,5,4,0, 6,5,5,4, 7,5,5,4, 7,5,5,4, 7,6,6,4, 7,6,6,4, 8,7,7,5,
     8,8,7,6, 9,8,8,7, 9,9,8,8, 9,9,9,8, 10,9,9,9, 10,10,10,10, 10,10,10,10, 10,10,10,10],
];
#[rustfmt::skip]
const TOKEN_BITS: [[u8; 68]; 3] = [
    [1,0,0,0, 5,1,0,0, 7,4,1,0, 7,6,5,3, 7,6,5,3, 7,6,5,4, 15,6,5,4, 11,14,5,4, 8,10,13,4,
     15,14,9,4, 11,10,13,12, 15,14,9,12, 11,10,13,8, 15,1,9,12, 11,14,13,8, 7,10,9,12, 4,6,5,8],
    [3,0,0,0, 11,2,0,0, 7,7,3,0, 7,10,9,5, 7,6,5,4, 4,6,5,6, 7,6,5,8, 15,6,5,4, 11,14,13,4,
     15,10,9,4, 11,14,13,12, 8,10,9,8, 15,14,13,12, 11,10,9,12, 7,11,6,8, 9,8,10,1, 7,6,5,4],
    [15,0,0,0, 15,14,0,0, 11,15,13,0, 8,12,14,12, 15,10,11,11, 11,8,9,10, 9,14,13,9, 8,10,9,8, 15,14,13,13,
     11,14,10,12, 15,10,13,12, 11,14,9,12, 8,10,13,8, 13,7,9,12, 9,12,11,10, 5,8,7,6, 1,4,3,2],
];
const TOKEN_DC_LEN: [u8; 20] = [2, 0, 0, 0, 6, 1, 0, 0, 6, 6, 3, 0, 6, 7, 7, 6, 6, 8, 8, 7];
const TOKEN_DC_BITS: [u8; 20] = [1, 0, 0, 0, 7, 1, 0, 0, 4, 6, 1, 0, 3, 3, 2, 5, 2, 3, 2, 0];
#[rustfmt::skip]
const ZEROS_LEN: [[u8; 16]; 15] = [
    [1,3,3,4,4,5,5,6,6,7,7,8,8,9,9,9], [3,3,3,3,3,4,4,4,4,5,5,6,6,6,6,0], [4,3,3,3,4,4,3,3,4,5,5,6,5,6,0,0],
    [5,3,4,4,3,3,3,4,3,4,5,5,5,0,0,0], [4,4,4,3,3,3,3,3,4,5,4,5,0,0,0,0], [6,5,3,3,3,3,3,3,4,3,6,0,0,0,0,0],
    [6,5,3,3,3,2,3,4,3,6,0,0,0,0,0,0], [6,4,5,3,2,2,3,3,6,0,0,0,0,0,0,0], [6,6,4,2,2,3,2,5,0,0,0,0,0,0,0,0],
    [5,5,3,2,2,2,4,0,0,0,0,0,0,0,0,0], [4,4,3,3,1,3,0,0,0,0,0,0,0,0,0,0], [4,4,2,1,3,0,0,0,0,0,0,0,0,0,0,0],
    [3,3,1,2,0,0,0,0,0,0,0,0,0,0,0,0], [2,2,1,0,0,0,0,0,0,0,0,0,0,0,0,0], [1,1,0,0,0,0,0,0,0,0,0,0,0,0,0,0],
];
#[rustfmt::skip]
const ZEROS_BITS: [[u8; 16]; 15] = [
    [1,3,2,3,2,3,2,3,2,3,2,3,2,3,2,1], [7,6,5,4,3,5,4,3,2,3,2,3,2,1,0,0], [5,7,6,5,4,3,4,3,2,3,2,1,1,0,0,0],
    [3,7,5,4,6,5,4,3,3,2,2,1,0,0,0,0], [5,4,3,7,6,5,4,3,2,1,1,0,0,0,0,0], [1,1,7,6,5,4,3,2,1,1,0,0,0,0,0,0],
    [1,1,5,4,3,3,2,1,1,0,0,0,0,0,0,0], [1,1,1,3,3,2,2,1,0,0,0,0,0,0,0,0], [1,0,1,3,2,1,1,1,0,0,0,0,0,0,0,0],
    [1,0,1,3,2,1,1,0,0,0,0,0,0,0,0,0], [0,1,1,2,1,3,0,0,0,0,0,0,0,0,0,0], [0,1,1,1,1,0,0,0,0,0,0,0,0,0,0,0],
    [0,1,1,1,0,0,0,0,0,0,0,0,0,0,0,0], [0,1,1,0,0,0,0,0,0,0,0,0,0,0,0,0], [0,1,0,0,0,0,0,0,0,0,0,0,0,0,0,0],
];
const ZEROS_DC_LEN: [[u8; 4]; 3] = [[1, 2, 3, 3], [1, 2, 2, 0], [1, 1, 0, 0]];
const ZEROS_DC_BITS: [[u8; 4]; 3] = [[1, 1, 1, 0], [1, 1, 0, 0], [1, 0, 0, 0]];
#[rustfmt::skip]
const RUN_LEN: [[u8; 15]; 7] = [
    [1,1,0,0,0,0,0,0,0,0,0,0,0,0,0], [1,2,2,0,0,0,0,0,0,0,0,0,0,0,0], [2,2,2,2,0,0,0,0,0,0,0,0,0,0,0], [2,2,2,3,3,0,0,0,0,0,0,0,0,0,0],
    [2,2,3,3,3,3,0,0,0,0,0,0,0,0,0], [2,3,3,3,3,3,3,0,0,0,0,0,0,0,0], [3,3,3,3,3,3,3,4,5,6,7,8,9,10,11],
];
#[rustfmt::skip]
const RUN_BITS: [[u8; 15]; 7] = [
    [1,0,0,0,0,0,0,0,0,0,0,0,0,0,0], [1,1,0,0,0,0,0,0,0,0,0,0,0,0,0], [3,2,1,0,0,0,0,0,0,0,0,0,0,0,0], [3,2,1,1,0,0,0,0,0,0,0,0,0,0,0],
    [3,2,3,2,1,0,0,0,0,0,0,0,0,0,0], [3,0,1,3,2,5,4,0,0,0,0,0,0,0,0], [7,6,5,4,3,2,1,1,1,1,1,1,1,1,1],
];
/// Which blocks have something, by its code (for moved blocks).
#[rustfmt::skip]
const CBP: [u8; 48] = [
    0,16,1,2,4,8,32,3,5,10,12,15,47,7,11,13,14,6,9,31,35,37,42,44,33,34,36,40,39,43,45,46,
    17,18,20,24,19,21,26,28,23,27,29,30,22,25,38,41,
];
const CHROMA_QP: [u8; 22] = [29, 30, 31, 32, 32, 33, 34, 34, 35, 35, 36, 36, 37, 37, 37, 38, 38, 38, 39, 39, 39, 39];
/// Coefficients from low to high; ours are stored column by column.
const ZIGZAG: [usize; 16] = [0, 4, 1, 2, 5, 8, 12, 9, 6, 3, 7, 10, 13, 14, 11, 15];
/// 4 x 4 blocks (row * 4 + column) in the order they're written.
const ORDER: [usize; 16] = [0, 1, 4, 5, 2, 3, 6, 7, 8, 9, 12, 13, 10, 11, 14, 15];
const MF: [[u32; 3]; 6] = [[13107, 5243, 8066], [11916, 4660, 7490], [10082, 4194, 6554], [9362, 3647, 5825], [8192, 3355, 5243], [7282, 2893, 4559]];
const V: [[u32; 3]; 6] = [[10, 16, 13], [11, 18, 14], [13, 20, 16], [14, 23, 18], [16, 25, 20], [18, 29, 23]];

// ---------------------------------------------------------------- transform

#[repr(align(16))]
#[derive(Clone, Copy, Default)]
struct Block([i16; 16]);

/// What quantising at one strength needs.
struct Quant {
    qp: u32,
    mf: Block,
    /// Rounding: `intra` keeps more small values than `inter`.
    intra: Block,
    inter: Block,
    dq: Block,
    /// Differences adding up to less than this leave (nearly) nothing: in two 4 x 4 blocks,
    /// and for colours in an 8 x 8 one.
    zero: u32,
    zero_dc: u32,
}

impl Quant {
    fn new(qp: u32) -> Quant {
        let mut q = Quant { qp, mf: Block::default(), intra: Block::default(), inter: Block::default(), dq: Block::default(), zero: 0, zero_dc: 0 };
        // (at worst a coefficient is the sum, or 4 x where they count least, but
        // differences that are spread out give about a third of that)
        let m = MF[qp as usize % 6];
        let most = m[0].max(m[1] * 4).max(m[2] * 2) as u64;
        q.zero = ((1u64 << (15 + qp / 6)) * 2 / most) as u32;
        q.zero_dc = q.zero.min(((1u64 << (16 + qp / 6)) * 2 / 3 / m[0] as u64) as u32);
        for i in 0..16 {
            let kind = match (i % 4 % 2, i / 4 % 2) {
                (0, 0) => 0,
                (1, 1) => 1,
                _ => 2,
            };
            let mf = (MF[qp as usize % 6][kind] * 2) >> (qp / 6);
            q.mf.0[i] = mf as i16;
            q.intra.0[i] = (65536 / 3 / mf) as i16;
            q.inter.0[i] = (65536 / 6 / mf) as i16;
            q.dq.0[i] = (V[qp as usize % 6][kind] << (qp / 6)) as i16;
        }
        q
    }

    /// A DC value of DC values (`shift` more bits than a plain one).
    fn dc(&self, v: i32) -> i32 {
        let mf = MF[self.qp as usize % 6][0] as i64;
        let s = 16 + self.qp / 6;
        let l = ((v.unsigned_abs() as i64 * mf + (1i64 << s) / 3) >> s).min(2000) as i32;
        if v < 0 { -l } else { l }
    }
}

#[cfg(target_arch = "x86_64")]
macro_rules! transpose {
    ($r:ident) => {{
        let (a, b) = (_mm_unpacklo_epi16($r[0], $r[1]), _mm_unpacklo_epi16($r[2], $r[3]));
        let (c, d) = (_mm_unpackhi_epi16($r[0], $r[1]), _mm_unpackhi_epi16($r[2], $r[3]));
        let (a01, a23) = (_mm_unpacklo_epi32(a, b), _mm_unpackhi_epi32(a, b));
        let (b01, b23) = (_mm_unpacklo_epi32(c, d), _mm_unpackhi_epi32(c, d));
        [_mm_unpacklo_epi64(a01, b01), _mm_unpackhi_epi64(a01, b01), _mm_unpacklo_epi64(a23, b23), _mm_unpackhi_epi64(a23, b23)]
    }};
}

/// The difference of two 4 x 4 blocks side by side to the prediction, transformed.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn forward(src: *const u8, ss: usize, pred: *const u8, ps: usize, out: &mut [Block]) {
    unsafe {
        let z = _mm_setzero_si128();
        let row = |y: usize| {
            let a = _mm_unpacklo_epi8(_mm_loadl_epi64(src.add(y * ss) as _), z);
            _mm_sub_epi16(a, _mm_unpacklo_epi8(_mm_loadl_epi64(pred.add(y * ps) as _), z))
        };
        let step = |r: [__m128i; 4]| {
            let (s03, s12) = (_mm_add_epi16(r[0], r[3]), _mm_add_epi16(r[1], r[2]));
            let (d03, d12) = (_mm_sub_epi16(r[0], r[3]), _mm_sub_epi16(r[1], r[2]));
            [_mm_add_epi16(s03, s12), _mm_add_epi16(_mm_add_epi16(d03, d03), d12), _mm_sub_epi16(s03, s12), _mm_sub_epi16(d03, _mm_add_epi16(d12, d12))]
        };
        let r = step([row(0), row(1), row(2), row(3)]);
        let r = step(transpose!(r));
        let (a, b) = (out[0].0.as_mut_ptr() as *mut __m128i, out[1].0.as_mut_ptr() as *mut __m128i);
        _mm_store_si128(a, _mm_unpacklo_epi64(r[0], r[1]));
        _mm_store_si128(a.add(1), _mm_unpacklo_epi64(r[2], r[3]));
        _mm_store_si128(b, _mm_unpackhi_epi64(r[0], r[1]));
        _mm_store_si128(b.add(1), _mm_unpackhi_epi64(r[2], r[3]));
    }
}

/// The difference of two 4 x 4 blocks side by side to the prediction, transformed.
#[cfg(not(target_arch = "x86_64"))]
#[inline(always)]
unsafe fn forward(src: *const u8, ss: usize, pred: *const u8, ps: usize, out: &mut [Block]) {
    unsafe {
        let mut r = [[0i16; 8]; 4];
        for y in 0..4 {
            for x in 0..8 {
                r[y][x] = *src.add(y * ss + x) as i16 - *pred.add(y * ps + x) as i16;
            }
        }
        let step = |m: [[i16; 8]; 4]| -> [[i16; 8]; 4] {
            let mut o = [[0i16; 8]; 4];
            for x in 0..8 {
                let s03 = m[0][x].wrapping_add(m[3][x]);
                let s12 = m[1][x].wrapping_add(m[2][x]);
                let d03 = m[0][x].wrapping_sub(m[3][x]);
                let d12 = m[1][x].wrapping_sub(m[2][x]);
                o[0][x] = s03.wrapping_add(s12);
                o[1][x] = d03.wrapping_add(d03).wrapping_add(d12);
                o[2][x] = s03.wrapping_sub(s12);
                o[3][x] = d03.wrapping_sub(d12.wrapping_add(d12));
            }
            o
        };
        let r = step(r);
        let mut t = [[0i16; 8]; 4];
        for y in 0..4 {
            for x in 0..4 {
                t[x][y] = r[y][x];
                t[x][4 + y] = r[y][4 + x];
            }
        }
        let r = step(t);
        for y in 0..4 {
            for x in 0..4 {
                out[0].0[y * 4 + x] = r[y][x];
                out[1].0[y * 4 + x] = r[y][4 + x];
            }
        }
    }
}

/// Quantise in place. What's left: a bit for each coefficient that isn't zero, and bit 16
/// if one is more than 1. With `DC` the first one is taken out and returned.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn quantise<const DC: bool>(b: &mut Block, q: &Quant, bias: &Block) -> (u32, i16) {
    unsafe {
        let p = b.0.as_mut_ptr() as *mut __m128i;
        let (b0, b1) = (bias.0.as_ptr() as *const __m128i, q.mf.0.as_ptr() as *const __m128i);
        let one = |i: usize, v: __m128i| {
            let s = _mm_srai_epi16(v, 15);
            let a = _mm_sub_epi16(_mm_xor_si128(v, s), s);
            let l = _mm_mulhi_epu16(_mm_adds_epu16(a, _mm_load_si128(b0.add(i))), _mm_load_si128(b1.add(i)));
            _mm_store_si128(p.add(i), _mm_sub_epi16(_mm_xor_si128(l, s), s));
            l
        };
        let mut v = _mm_load_si128(p);
        let mut dc = 0;
        if DC {
            dc = _mm_extract_epi16(v, 0) as i16;
            v = _mm_insert_epi16(v, 0, 0);
        }
        let (l, h) = (one(0, v), one(1, _mm_load_si128(p.add(1))));
        // (small enough: the values are under 32768)
        let l = _mm_packs_epi16(l, h);
        let left = _mm_movemask_epi8(_mm_cmpgt_epi8(l, _mm_setzero_si128())) as u32;
        let big = _mm_movemask_epi8(_mm_cmpgt_epi8(l, _mm_set1_epi8(1))) != 0;
        (left | (big as u32) << 16, dc)
    }
}

/// Quantise in place. What's left: a bit for each coefficient that isn't zero, and bit 16
/// if one is more than 1. With `DC` the first one is taken out and returned.
#[cfg(not(target_arch = "x86_64"))]
#[inline(always)]
fn quantise<const DC: bool>(b: &mut Block, q: &Quant, bias: &Block) -> (u32, i16) {
    let mut dc = 0;
    if DC {
        dc = b.0[0];
        b.0[0] = 0;
    }
    let mut left = 0u32;
    let mut big = false;
    for i in 0..16 {
        let v = b.0[i];
        let a = v.unsigned_abs();
        let sum = a.saturating_add(bias.0[i] as u16);
        let l = ((sum as u32 * (q.mf.0[i] as u16) as u32) >> 16) as u16;
        b.0[i] = if v < 0 { (l as i16).wrapping_neg() } else { l as i16 };
        if l > 0 {
            left |= 1u32 << i;
            if l > 1 {
                big = true;
            }
        }
    }
    (left | (big as u32) << 16, dc)
}

#[inline(always)]
fn dequantise(b: &Block, q: &Quant) -> Block {
    let mut o = Block::default();
    for i in 0..16 {
        o.0[i] = b.0[i].wrapping_mul(q.dq.0[i]);
    }
    o
}

/// Two blocks side by side back to pixels, on top of the prediction.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn inverse(d: &[Block], pred: *const u8, ps: usize, dst: *mut u8, ds: usize) {
    unsafe {
        let (a, b) = (d[0].0.as_ptr() as *const __m128i, d[1].0.as_ptr() as *const __m128i);
        let (a0, a1, b0, b1) = (_mm_load_si128(a), _mm_load_si128(a.add(1)), _mm_load_si128(b), _mm_load_si128(b.add(1)));
        let step = |w: [__m128i; 4]| {
            let (e0, e1) = (_mm_add_epi16(w[0], w[2]), _mm_sub_epi16(w[0], w[2]));
            let e2 = _mm_sub_epi16(_mm_srai_epi16(w[1], 1), w[3]);
            let e3 = _mm_add_epi16(w[1], _mm_srai_epi16(w[3], 1));
            [_mm_add_epi16(e0, e3), _mm_add_epi16(e1, e2), _mm_sub_epi16(e1, e2), _mm_sub_epi16(e0, e3)]
        };
        let r = step([_mm_unpacklo_epi64(a0, b0), _mm_unpackhi_epi64(a0, b0), _mm_unpacklo_epi64(a1, b1), _mm_unpackhi_epi64(a1, b1)]);
        let r = step(transpose!(r));
        let (z, half) = (_mm_setzero_si128(), _mm_set1_epi16(32));
        for (y, r) in r.into_iter().enumerate() {
            let p = _mm_unpacklo_epi8(_mm_loadl_epi64(pred.add(y * ps) as _), z);
            let v = _mm_add_epi16(p, _mm_srai_epi16(_mm_add_epi16(r, half), 6));
            _mm_storel_epi64(dst.add(y * ds) as _, _mm_packus_epi16(v, v));
        }
    }
}

/// Two blocks side by side back to pixels, on top of the prediction.
#[cfg(not(target_arch = "x86_64"))]
#[inline(always)]
unsafe fn inverse(d: &[Block], pred: *const u8, ps: usize, dst: *mut u8, ds: usize) {
    unsafe {
        let mut r = [[0i16; 8]; 4];
        for y in 0..4 {
            for x in 0..4 {
                r[y][x] = d[0].0[y * 4 + x];
                r[y][4 + x] = d[1].0[y * 4 + x];
            }
        }
        let step = |w: [[i16; 8]; 4]| -> [[i16; 8]; 4] {
            let mut o = [[0i16; 8]; 4];
            for x in 0..8 {
                let e0 = w[0][x].wrapping_add(w[2][x]);
                let e1 = w[0][x].wrapping_sub(w[2][x]);
                let e2 = (w[1][x] >> 1).wrapping_sub(w[3][x]);
                let e3 = w[1][x].wrapping_add(w[3][x] >> 1);
                o[0][x] = e0.wrapping_add(e3);
                o[1][x] = e1.wrapping_add(e2);
                o[2][x] = e1.wrapping_sub(e2);
                o[3][x] = e0.wrapping_sub(e3);
            }
            o
        };
        let r = step(r);
        let mut t = [[0i16; 8]; 4];
        for y in 0..4 {
            for x in 0..4 {
                t[x][y] = r[y][x];
                t[x][4 + y] = r[y][4 + x];
            }
        }
        let r = step(t);
        for y in 0..4 {
            for x in 0..8 {
                let p = *pred.add(y * ps + x) as i16;
                let v = p.wrapping_add((r[y][x].wrapping_add(32)) >> 6);
                *dst.add(y * ds + x) = v.clamp(0, 255) as u8;
            }
        }
    }
}

/// Sum of differences of 8 pixels in each of `rows` (an even number).
#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn sad8(a: *const u8, sa: usize, b: *const u8, sb: usize, rows: usize) -> u32 {
    unsafe {
        let two = |p: *const u8, s: usize| _mm_unpacklo_epi64(_mm_loadl_epi64(p as _), _mm_loadl_epi64(p.add(s) as _));
        let mut t = _mm_setzero_si128();
        for y in (0..rows).step_by(2) {
            t = _mm_add_epi32(t, _mm_sad_epu8(two(a.add(y * sa), sa), two(b.add(y * sb), sb)));
        }
        (_mm_cvtsi128_si32(t) + _mm_extract_epi16(t, 4)) as u32
    }
}

/// Sum of differences of 8 pixels in each of `rows` (an even number).
#[cfg(not(target_arch = "x86_64"))]
#[inline(always)]
unsafe fn sad8(a: *const u8, sa: usize, b: *const u8, sb: usize, rows: usize) -> u32 {
    unsafe {
        let mut sum = 0u32;
        for y in 0..rows {
            let pa = a.add(y * sa);
            let pb = b.add(y * sb);
            for x in 0..8 {
                sum += (*pa.add(x)).abs_diff(*pb.add(x)) as u32;
            }
        }
        sum
    }
}

/// Sum of differences of a 16 x 16 block.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn sad(a: *const u8, sa: usize, b: *const u8, sb: usize) -> u32 {
    unsafe {
        let mut t = _mm_setzero_si128();
        for y in 0..16 {
            t = _mm_add_epi32(t, _mm_sad_epu8(_mm_loadu_si128(a.add(y * sa) as _), _mm_loadu_si128(b.add(y * sb) as _)));
        }
        (_mm_cvtsi128_si32(t) + _mm_extract_epi16(t, 4)) as u32
    }
}

/// Sum of differences of a 16 x 16 block.
#[cfg(not(target_arch = "x86_64"))]
#[inline(always)]
unsafe fn sad(a: *const u8, sa: usize, b: *const u8, sb: usize) -> u32 {
    unsafe {
        let mut sum = 0u32;
        for y in 0..16 {
            let pa = a.add(y * sa);
            let pb = b.add(y * sb);
            for x in 0..16 {
                sum += (*pa.add(x)).abs_diff(*pb.add(x)) as u32;
            }
        }
        sum
    }
}

/// Is a 16 x 16 block nearly even, like sky? There one sees every step between blocks,
/// and doing it finely costs little.
#[inline(always)]
unsafe fn smooth(s: *const u8, ss: usize) -> bool {
    unsafe {
        let zero = [0u8; 16];
        let mean = (sad(s, ss, zero.as_ptr(), 0) + 128) >> 8;
        let mean = [mean as u8; 16];
        sad(s, ss, mean.as_ptr(), 0) < 256 * 5
    }
}

// ---------------------------------------------------------------- coefficients to bits

/// `residual` of zeros only.
#[inline(always)]
fn nothing_there(b: &mut Bits, nc: i32) {
    let (v, len) = match nc {
        ..2 => (1, 1),
        2..4 => (3, 2),
        4..8 => (15, 4),
        _ => (3, 6),
    };
    b.put(v, len);
}

/// Write up to `max` values (low to high); `nc` is the context (-1: the DC of colours).
/// Returns how many weren't zero.
#[inline]
fn residual(b: &mut Bits, v: &[i16], nc: i32) -> u8 {
    let max = v.len();
    let (mut lv, mut run) = ([0i32; 16], [0u8; 16]);
    let (mut n, mut last) = (0usize, 0usize);
    for i in (0..max).rev() {
        if v[i] != 0 {
            if n > 0 {
                run[n - 1] = (last - i - 1) as u8;
            }
            lv[n] = v[i] as i32;
            last = i;
            n += 1;
        }
    }
    let ones = lv[..n.min(3)].iter().take_while(|l| l.abs() == 1).count();
    let i = n * 4 + ones;
    match nc {
        -1 => b.put(TOKEN_DC_BITS[i] as u32, TOKEN_DC_LEN[i] as u32),
        8.. => b.put(if n == 0 { 3 } else { ((n - 1) * 4 + ones) as u32 }, 6),
        _ => {
            let t = if nc < 2 { 0 } else if nc < 4 { 1 } else { 2 };
            b.put(TOKEN_BITS[t][i] as u32, TOKEN_LEN[t][i] as u32);
        }
    }
    if n == 0 {
        return 0;
    }
    for l in &lv[..ones] {
        b.put((*l < 0) as u32, 1);
    }
    let mut size = (n > 10 && ones < 3) as u32;
    for (i, &l) in lv[..n].iter().enumerate().skip(ones) {
        let mut code = if l > 0 { 2 * l - 2 } else { -2 * l - 1 } as u32;
        if i == ones && ones < 3 {
            code -= 2;
        }
        if size == 0 && code < 14 {
            b.put(1, code + 1);
        } else if size == 0 && code < 30 {
            b.put(1, 15);
            b.put(code - 14, 4);
        } else if size > 0 && code < 15 << size {
            b.put(1, (code >> size) + 1);
            b.put(code & ((1 << size) - 1), size);
        } else {
            b.put(1, 16);
            b.put((code - if size == 0 { 30 } else { 15 << size }).min(4095), 12);
        }
        size = size.max(1);
        if l.unsigned_abs() > 3 << (size - 1) && size < 6 {
            size += 1;
        }
    }
    // Zeros before the highest one, then between them.
    let first = v.iter().rposition(|x| *x != 0).unwrap();
    let mut left = first + 1 - n;
    if n < max {
        if nc == -1 {
            b.put(ZEROS_DC_BITS[n - 1][left] as u32, ZEROS_DC_LEN[n - 1][left] as u32);
        } else {
            b.put(ZEROS_BITS[n - 1][left] as u32, ZEROS_LEN[n - 1][left] as u32);
        }
    }
    for r in &run[..n - 1] {
        if left == 0 {
            break;
        }
        let t = left.min(7) - 1;
        b.put(RUN_BITS[t][*r as usize] as u32, RUN_LEN[t][*r as usize] as u32);
        left -= *r as usize;
    }
    n as u8
}

// ---------------------------------------------------------------- pictures

/// Three planes with a border.
struct Pic {
    p: [Vec<u8>; 3],
    /// Bytes per row: brightness, colours.
    s: [usize; 2],
}

impl Pic {
    fn new(mw: usize, mh: usize) -> Pic {
        let s = [mw * 16 + 2 * PAD, mw * 8 + PAD];
        Pic { p: [vec![0; s[0] * (mh * 16 + 2 * PAD)], vec![0; s[1] * (mh * 8 + PAD)], vec![0; s[1] * (mh * 8 + PAD)]], s }
    }

    /// The first pixel of block (`x`, `y`) of plane `i`.
    fn at(&self, i: usize, x: usize, y: usize) -> usize {
        if i == 0 { (y * 16 + PAD) * self.s[0] + x * 16 + PAD } else { (y * 8 + PAD / 2) * self.s[1] + x * 8 + PAD / 2 }
    }

    /// Repeat the edges outwards.
    fn border(&mut self) {
        for (i, p) in self.p.iter_mut().enumerate() {
            let (s, pad) = if i == 0 { (self.s[0], PAD) } else { (self.s[1], PAD / 2) };
            let rows = p.len() / s;
            for r in p[pad * s..(rows - pad) * s].chunks_exact_mut(s) {
                let (a, b) = (r[pad], r[s - pad - 1]);
                r[..pad].fill(a);
                r[s - pad..].fill(b);
            }
            for y in 0..pad {
                p.copy_within(pad * s..(pad + 1) * s, y * s);
                p.copy_within((rows - pad - 1) * s..(rows - pad) * s, (rows - 1 - y) * s);
            }
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Mv {
    x: i32,
    y: i32,
}

/// How a block was coded, for its neighbours.
#[derive(Clone, Copy, PartialEq)]
enum Done {
    Outside,
    Intra,
    Moved(Mv),
}

/// The strength a stream of frames needs, learned from the ones before.
#[derive(Clone, Copy)]
pub struct Rate {
    /// Bits x step size of a key frame and of the others.
    x: [f64; 2],
    /// Bits a second of frames may take.
    per_frame: f64,
}

impl Rate {
    pub fn new(bits_per_second: f64, fps: f64, w: u32, h: u32) -> Rate {
        let px = (w * h) as f64;
        Rate { x: [px * 12.0, px * 2.5], per_frame: bits_per_second / fps.max(1.0) }
    }
}

fn step_of(qp: f64) -> f64 {
    0.625 * 2f64.powf(qp / 6.0)
}

/// Encodes a key frame and the frames after it.
pub struct Gop {
    w: usize,
    h: usize,
    mw: usize,
    mh: usize,
    src: Pic,
    rec: Pic,
    old: Pic,
    /// How the blocks of the row above and this one were coded, one more on each side.
    row: [Vec<Done>; 2],
    /// Motion in the frame before.
    before: Vec<Mv>,
    /// Coefficient counts of the 4 x 4 blocks above (all planes) and to the left.
    top: [Vec<u8>; 3],
    left: [[u8; 4]; 3],
    n: u32,
    id: u32,
    qp: i32,
    /// The strength of the block coded last.
    last_qp: i32,
    rate: Rate,
    spent: f64,
    len: u32,
}

/// Block being coded.
struct Mb {
    pred: [[u8; 256]; 3],
    y: [Block; 16],
    c: [[Block; 4]; 2],
    dc: [i16; 16],
    cdc: [[i16; 4]; 2],
}

impl Gop {
    /// `id`: key frames that follow each other need different ones; `len`: frames to come.
    pub fn new(w: u32, h: u32, id: u32, len: u32, rate: Rate) -> Gop {
        let (w, h) = (w as usize, h as usize);
        let (mw, mh) = (w.div_ceil(16), h.div_ceil(16));
        Gop {
            w,
            h,
            mw,
            mh,
            src: Pic::new(mw, mh),
            rec: Pic::new(mw, mh),
            old: Pic::new(mw, mh),
            row: [vec![Done::Outside; mw + 2], vec![Done::Outside; mw + 2]],
            before: vec![Mv::default(); mw * mh],
            top: [vec![0; mw * 4], vec![0; mw * 2], vec![0; mw * 2]],
            left: [[0; 4]; 3],
            n: 0,
            id,
            qp: 0,
            last_qp: 0,
            rate,
            spent: 0.0,
            len: len.max(1),
        }
    }

    /// What was learned, for a later one.
    pub fn rate(&self) -> Rate {
        self.rate
    }

    /// The next frame (NV12, rows without gaps); returns it with start codes.
    pub fn frame(&mut self, nv12: &[u8]) -> Vec<u8> {
        let key = self.n == 0;
        self.choose(key);
        let mut b = Bits::default();
        b.out.reserve(self.w * self.h / 8);
        b.ue(0);
        b.ue(if key { 7 } else { 5 });
        b.ue(0);
        b.put(self.n & 255, 8);
        if key {
            b.ue(self.id & 1);
            b.put(0, 2);
        } else {
            b.put(0, 3);
        }
        b.se(self.qp - 26);
        b.ue(1);
        // For most blocks, and for smooth ones.
        let q = [self.qp, (self.qp - 6).max(20)].map(|qp| {
            let qc = if qp < 30 { qp as u32 } else { CHROMA_QP[qp as usize - 30] as u32 };
            (Quant::new(qp as u32), Quant::new(qc))
        });
        self.last_qp = self.qp;
        self.row.iter_mut().for_each(|r| r.fill(Done::Outside));
        let mut skipped = 0;
        let mut m = Mb { pred: [[0; 256]; 3], y: [Block::default(); 16], c: [[Block::default(); 4]; 2], dc: [0; 16], cdc: [[0; 4]; 2] };
        for y in 0..self.mh {
            self.row.swap(0, 1);
            self.row[1].fill(Done::Outside);
            self.left = [[0; 4]; 3];
            self.load(nv12, y);
            for x in 0..self.mw {
                self.block(&mut b, &mut m, x, y, key, &q, &mut skipped);
            }
        }
        if skipped > 0 {
            b.ue(skipped);
        }
        let raw = b.finish();
        let mut out = Vec::with_capacity(raw.len() + raw.len() / 64 + 8);
        nal(if key { 0x65 } else { 0x61 }, &raw, &mut out);
        // What it cost, for the next one.
        let bits = out.len() as f64 * 8.0;
        self.spent += bits;
        let x = bits * step_of(self.qp as f64);
        let old = &mut self.rate.x[!key as usize];
        *old = if key { x } else { *old * 0.5 + x * 0.5 };
        self.rec.border();
        std::mem::swap(&mut self.rec, &mut self.old);
        self.n += 1;
        out
    }

    /// Pick the strength (`qp`) so the frames together take what they may.
    fn choose(&mut self, key: bool) {
        let whole = self.rate.per_frame * self.len as f64;
        let left = (self.len.saturating_sub(self.n)).max(1) as f64;
        let [xi, xp] = self.rate.x;
        let q = if key {
            // The same strength for all; the key frame a little finer, as others build on it.
            (xi * 1.25 + xp * (left - 1.0)) / whole
        } else {
            xp * left / (whole - self.spent).max(whole / self.len as f64 * left * 0.25)
        };
        let qp = 6.0 * (q / 0.625).max(1e-3).log2() - if key { 1.9 } else { 0.0 };
        let qp = qp.round() as i32;
        let qp = if key { qp } else { qp.clamp(self.qp - 1 - (self.n > 1) as i32, self.qp + if self.n == 1 { 4 } else { 2 }) };
        self.qp = qp.clamp(20, 44);
    }

    /// Split a row of blocks of the picture into planes, filled up to whole blocks. (Just
    /// before it's coded, while it's still in the processor's cache.)
    fn load(&mut self, nv12: &[u8], row: usize) {
        let (w, h) = (self.w, self.h);
        for y in row * 16..row * 16 + 16 {
            let a = self.src.at(0, 0, 0) + y * self.src.s[0];
            let s = &nv12[y.min(h - 1) * w..][..w];
            let d = &mut self.src.p[0][a..a + self.mw * 16];
            d[..w].copy_from_slice(s);
            d[w..].fill(s[w - 1]);
        }
        let (cw, ch) = (w / 2, h / 2);
        let [_, u, v] = &mut self.src.p;
        for y in row * 8..row * 8 + 8 {
            let a = (y + PAD / 2) * self.src.s[1] + PAD / 2;
            let s = &nv12[w * h + y.min(ch - 1) * w..][..cw * 2];
            let (du, dv) = (&mut u[a..a + self.mw * 8], &mut v[a..a + self.mw * 8]);
            #[cfg(target_arch = "x86_64")]
            {
                let fast = cw / 16 * 16;
                for i in (0..fast).step_by(16) {
                    // (in bounds: `fast` is at most the length of each)
                    unsafe {
                        let low = _mm_set1_epi16(255);
                        let (a, b) = (_mm_loadu_si128(s.as_ptr().add(i * 2) as _), _mm_loadu_si128(s.as_ptr().add(i * 2 + 16) as _));
                        _mm_storeu_si128(du.as_mut_ptr().add(i) as _, _mm_packus_epi16(_mm_and_si128(a, low), _mm_and_si128(b, low)));
                        _mm_storeu_si128(dv.as_mut_ptr().add(i) as _, _mm_packus_epi16(_mm_srli_epi16(a, 8), _mm_srli_epi16(b, 8)));
                    }
                }
                for i in fast..cw {
                    (du[i], dv[i]) = (s[i * 2], s[i * 2 + 1]);
                }
            }
            #[cfg(not(target_arch = "x86_64"))]
            for i in 0..cw {
                (du[i], dv[i]) = (s[i * 2], s[i * 2 + 1]);
            }
            let (eu, ev) = (du[cw - 1], dv[cw - 1]);
            du[cw..].fill(eu);
            dv[cw..].fill(ev);
        }
    }

    /// The motion expected from the neighbours, and that of a skipped block.
    fn expected(&self, x: usize) -> (Mv, Mv) {
        let (a, b) = (self.row[1][x], self.row[0][x + 1]);
        let mut c = self.row[0][x + 2];
        if c == Done::Outside {
            c = self.row[0][x];
        }
        let mv = |d| if let Done::Moved(v) = d { v } else { Mv::default() };
        let moved = [a, b, c].into_iter().filter(|d| matches!(d, Done::Moved(_))).count();
        let p = if b == Done::Outside && c == Done::Outside && a != Done::Outside {
            mv(a)
        } else if moved == 1 {
            [a, b, c].into_iter().find(|d| matches!(d, Done::Moved(_))).map(mv).unwrap()
        } else {
            let mid = |a: i32, b: i32, c: i32| a.max(b).min(a.min(b).max(c));
            let (a, b, c) = (mv(a), mv(b), mv(c));
            Mv { x: mid(a.x, b.x, c.x), y: mid(a.y, b.y, c.y) }
        };
        let still = Done::Moved(Mv::default());
        let skip = if a == Done::Outside || b == Done::Outside || a == still || b == still { Mv::default() } else { p };
        (p, skip)
    }

    #[allow(clippy::too_many_arguments)]
    fn block(&mut self, b: &mut Bits, m: &mut Mb, x: usize, y: usize, key: bool, q: &[(Quant, Quant); 2], skipped: &mut u32) {
        let (ss, rs) = (self.src.s, self.rec.s);
        let sy = unsafe { self.src.p[0].as_ptr().add(self.src.at(0, x, y)) };
        let (qy, qc) = &q[unsafe { smooth(sy, ss[0]) } as usize];
        let lambda = step_of(qy.qp as f64) * 0.55;
        let mut intra = key;
        let (mut mv, mut pmv, mut smv) = (Mv::default(), Mv::default(), Mv::default());
        if !key {
            (pmv, smv) = self.expected(x);
            let (cost, best) = self.search(sy, x, y, pmv, smv, lambda);
            mv = best;
            // Is it easier from what's around it?
            if cost > 256 * 5 {
                let i = self.predict_luma(m, x, y, sy);
                intra = (i.1 as f64 + lambda * 12.0) < cost as f64;
            }
        }
        let mode = if intra { self.predict_luma(m, x, y, sy).0 } else { 0 };
        if !intra {
            self.moved(m, x, y, mv);
        }
        let cmode = if intra { self.predict_chroma(m, x, y) } else { 0 };
        // Brightness.
        let bias = if intra { qy.intra } else { qy.inter };
        let mut has = 0u32;
        let mut left = [0u32; 16];
        for i in 0..8 {
            let (bx, by) = (i % 2 * 8, i / 2 * 4);
            let k = i / 2 * 4 + i % 2 * 2;
            unsafe {
                let (s, p) = (sy.add(by * ss[0] + bx), m.pred[0].as_ptr().add(by * 16 + bx));
                if !intra && sad8(s, ss[0], p, 16, 4) < qy.zero {
                    continue;
                }
                forward(s, ss[0], p, 16, &mut m.y[k..k + 2]);
            }
            for k in k..k + 2 {
                if intra {
                    (left[k], m.dc[k]) = quantise::<true>(&mut m.y[k], qy, &bias);
                } else {
                    left[k] = quantise::<false>(&mut m.y[k], qy, &bias).0;
                }
                has |= ((left[k] != 0) as u32) << k;
            }
        }
        let mut cbp = 0;
        for q in 0..4 {
            let blocks = [0, 1, 4, 5].map(|k| k + q % 2 * 2 + q / 2 * 8);
            let mask = blocks.iter().fold(0, |a, k| a | 1u32 << k);
            if has & mask != 0 {
                if !intra && !worth(&blocks.map(|k| left[k])) {
                    blocks.iter().for_each(|k| m.y[*k] = Block::default());
                    has &= !mask;
                } else {
                    cbp |= 1 << q;
                }
            }
        }
        if intra && cbp != 0 {
            cbp = 15;
        }
        // Colours.
        let (mut cac, mut cdc) = (false, false);
        let mut nothing = [false; 2];
        let cbias = if intra { qc.intra } else { qc.inter };
        for p in 0..2 {
            let s = unsafe { self.src.p[p + 1].as_ptr().add(self.src.at(p + 1, x, y)) };
            m.cdc[p] = [0; 4];
            nothing[p] = unsafe { sad8(s, ss[1], m.pred[p + 1].as_ptr(), 8, 8) } < qc.zero_dc;
            if nothing[p] {
                m.c[p] = [Block::default(); 4];
                continue;
            }
            let mut dc = [0i32; 4];
            for i in 0..2 {
                unsafe { forward(s.add(i * 4 * ss[1]), ss[1], m.pred[p + 1].as_ptr().add(i * 32), 8, &mut m.c[p][i * 2..i * 2 + 2]) };
            }
            let mut left = [0u32; 4];
            for k in 0..4 {
                let r = quantise::<true>(&mut m.c[p][k], qc, &cbias);
                (left[k], dc[k]) = (r.0, r.1 as i32);
            }
            let any = left != [0; 4];
            if any && !intra && !worth(&left) {
                m.c[p] = [Block::default(); 4];
            } else {
                cac |= any;
            }
            let [a, b, c, d] = dc;
            m.cdc[p] = [a + b + c + d, a - b + c - d, a + b - c - d, a - b - c + d].map(|v| qc.dc(v) as i16);
            cdc |= m.cdc[p] != [0; 4];
        }
        let cc = if cac { 2 } else { cdc as u32 };
        let done = if intra { Done::Intra } else { Done::Moved(mv) };
        self.row[1][x + 1] = done;
        self.before[y * self.mw + x] = mv;
        // The bits.
        if !intra && cbp == 0 && cc == 0 && mv == smv {
            *skipped += 1;
        } else {
            if !key {
                b.ue(*skipped);
                *skipped = 0;
            }
            if intra {
                b.ue(if key { 0 } else { 5 } + 1 + mode + 4 * cc + if cbp != 0 { 12 } else { 0 });
                b.ue(cmode);
                b.se(qy.qp as i32 - self.last_qp);
                self.last_qp = qy.qp as i32;
            } else {
                b.ue(0);
                b.se(mv.x - pmv.x);
                b.se(mv.y - pmv.y);
                let want = (cbp | cc << 4) as u8;
                b.ue(CBP.iter().position(|c| *c == want).unwrap() as u32);
                if want != 0 {
                    b.se(qy.qp as i32 - self.last_qp);
                    self.last_qp = qy.qp as i32;
                }
            }
        }
        self.write(b, m, x, intra, cbp, cc, qy, has);
        // The picture as the player will see it.
        let ry = unsafe { self.rec.p[0].as_mut_ptr().add(self.rec.at(0, x, y)) };
        let dcs = if intra { luma_dc_back(&m.dc, qy) } else { [0; 16] };
        for i in 0..8 {
            let (bx, by) = (i % 2 * 8, i / 2 * 4);
            let k = i / 2 * 4 + i % 2 * 2;
            unsafe {
                let (p, d) = (m.pred[0].as_ptr().add(by * 16 + bx), ry.add(by * rs[0] + bx));
                if has >> k & 3 == 0 && dcs[k] == 0 && dcs[k + 1] == 0 {
                    copy8(p, 16, d, rs[0], 4);
                } else {
                    let mut t = [dequantise(&m.y[k], qy), dequantise(&m.y[k + 1], qy)];
                    if intra {
                        (t[0].0[0], t[1].0[0]) = (dcs[k], dcs[k + 1]);
                    }
                    inverse(&t, p, 16, d, rs[0]);
                }
            }
        }
        for p in 0..2 {
            let d = unsafe { self.rec.p[p + 1].as_mut_ptr().add(self.rec.at(p + 1, x, y)) };
            let from = m.pred[p + 1].as_ptr();
            if cc == 0 || nothing[p] {
                unsafe { copy8(from, 8, d, rs[1], 8) };
                continue;
            }
            let [a, b, c, e] = m.cdc[p].map(|v| v as i32);
            let back = |v: i32| (((v * 16 * V[qc.qp as usize % 6][0] as i32) << (qc.qp / 6)) >> 5) as i16;
            let dc = [a + b + c + e, a - b + c - e, a + b - c - e, a - b - c + e].map(back);
            let mut t: [Block; 4] = std::array::from_fn(|k| dequantise(&m.c[p][k], qc));
            for k in 0..4 {
                t[k].0[0] = dc[k];
            }
            for i in 0..2 {
                unsafe { inverse(&t[i * 2..i * 2 + 2], from.add(i * 32), 8, d.add(i * 4 * rs[1]), rs[1]) };
            }
        }
    }

    /// Write the coefficients and note their counts.
    #[allow(clippy::too_many_arguments)]
    fn write(&mut self, b: &mut Bits, m: &mut Mb, x: usize, intra: bool, cbp: u32, cc: u32, qy: &Quant, has: u32) {
        // (a neighbour outside the picture doesn't count)
        let above = self.row[0][x + 1] != Done::Outside;
        let beside = x > 0;
        let context = |l: u8, t: u8, la: bool, ta: bool| match (la, ta) {
            (true, true) => (l as i32 + t as i32 + 1) >> 1,
            (true, false) => l as i32,
            (false, true) => t as i32,
            _ => 0,
        };
        if intra {
            // The 16 averages, transformed once more.
            let mut d: [i32; 16] = std::array::from_fn(|k| m.dc[k] as i32);
            hadamard(&mut d);
            // (as rows, like the other coefficients: columns first)
            for i in 0..16 {
                m.dc[i] = qy.dc(d[i] >> 1) as i16;
            }
            let v: [i16; 16] = std::array::from_fn(|i| m.dc[ZIGZAG[i] % 4 * 4 + ZIGZAG[i] / 4]);
            let nc = context(self.left[0][0], self.top[0][x * 4], beside, above);
            residual(b, &v, nc);
        }
        let mut n = [0u8; 16];
        for k in ORDER {
            let (bx, by) = (k % 4, k / 4);
            if cbp >> (by / 2 * 2 + bx / 2) & 1 != 0 {
                let l = if bx > 0 { n[k - 1] } else { self.left[0][by] };
                let t = if by > 0 { n[k - 4] } else { self.top[0][x * 4 + bx] };
                let nc = context(l, t, bx > 0 || beside, by > 0 || above);
                if has >> k & 1 == 0 {
                    nothing_there(b, nc);
                    continue;
                }
                let v: [i16; 16] = std::array::from_fn(|i| m.y[k].0[ZIGZAG[i]]);
                n[k] = residual(b, &v[intra as usize..], nc);
            }
        }
        for i in 0..4 {
            self.left[0][i] = n[i * 4 + 3];
            self.top[0][x * 4 + i] = n[12 + i];
        }
        if cc > 0 {
            for p in 0..2 {
                residual(b, &m.cdc[p], -1);
            }
        }
        for p in 0..2 {
            let mut n = [0u8; 4];
            if cc == 2 {
                for k in 0..4 {
                    let (bx, by) = (k % 2, k / 2);
                    let l = if bx > 0 { n[k - 1] } else { self.left[p + 1][by] };
                    let t = if by > 0 { n[k - 2] } else { self.top[p + 1][x * 2 + bx] };
                    let nc = context(l, t, bx > 0 || beside, by > 0 || above);
                    let v: [i16; 15] = std::array::from_fn(|i| m.c[p][k].0[ZIGZAG[i + 1]]);
                    n[k] = residual(b, &v, nc);
                }
            }
            for i in 0..2 {
                self.left[p + 1][i] = n[i * 2 + 1];
                self.top[p + 1][x * 2 + i] = n[2 + i];
            }
        }
    }

    /// The best 16 x 16 prediction from the pixels around: (mode, difference).
    fn predict_luma(&self, m: &mut Mb, x: usize, y: usize, src: *const u8) -> (u32, u32) {
        let (r, s, at) = (&self.rec.p[0], self.rec.s[0], self.rec.at(0, x, y));
        let top: Option<&[u8]> = (y > 0).then(|| &r[at - s..at - s + 16]);
        let left: Option<[u8; 16]> = (x > 0).then(|| std::array::from_fn(|i| r[at + i * s - 1]));
        let sum = |v: &[u8]| v.iter().map(|x| *x as u32).sum::<u32>();
        let dc = match (top, &left) {
            (Some(t), Some(l)) => (sum(t) + sum(l) + 16) >> 5,
            (Some(t), None) => (sum(t) + 8) >> 4,
            (None, Some(l)) => (sum(l) + 8) >> 4,
            _ => 128,
        };
        let mut p = [dc as u8; 256];
        let test = |p: &[u8; 256]| unsafe { sad(src, self.src.s[0], p.as_ptr(), 16) };
        let mut best = (2, test(&p));
        m.pred[0] = p;
        if let Some(t) = top {
            p.chunks_exact_mut(16).for_each(|r| r.copy_from_slice(t));
            let d = test(&p);
            if d < best.1 {
                best = (0, d);
                m.pred[0] = p;
            }
        }
        if let Some(l) = left {
            p.chunks_exact_mut(16).zip(l).for_each(|(r, l)| r.fill(l));
            let d = test(&p);
            if d < best.1 {
                best = (1, d);
                m.pred[0] = p;
            }
        }
        best
    }

    /// The same for both colours; returns the mode (0 average, 1 from the left, 2 from above).
    fn predict_chroma(&self, m: &mut Mb, x: usize, y: usize) -> u32 {
        let (s, at) = (self.rec.s[1], self.rec.at(1, x, y));
        let mut all = [[[0u8; 64]; 2]; 3];
        let mut cost = [0u32, if x > 0 { 0 } else { u32::MAX }, if y > 0 { 0 } else { u32::MAX }];
        for p in 0..2 {
            let r = &self.rec.p[p + 1];
            let top: [u8; 8] = if y > 0 { std::array::from_fn(|i| r[at - s + i]) } else { [0; 8] };
            let left: [u8; 8] = if x > 0 { std::array::from_fn(|i| r[at + i * s - 1]) } else { [0; 8] };
            let sum = |v: &[u8]| v.iter().map(|x| *x as u32).sum::<u32>();
            for k in 0..4 {
                let (bx, by) = (k % 2, k / 2);
                let (t, l) = (sum(&top[bx * 4..bx * 4 + 4]), sum(&left[by * 4..by * 4 + 4]));
                let dc = match (y > 0, x > 0) {
                    (true, true) if bx == by => (t + l + 4) >> 3,
                    (true, true) => (if bx > 0 { t } else { l } + 2) >> 2,
                    (true, false) => (t + 2) >> 2,
                    (false, true) => (l + 2) >> 2,
                    _ => 128,
                };
                for i in 0..4 {
                    all[0][p][(by * 4 + i) * 8 + bx * 4..][..4].fill(dc as u8);
                }
            }
            for i in 0..8 {
                all[1][p][i * 8..i * 8 + 8].fill(left[i]);
                all[2][p][i * 8..i * 8 + 8].copy_from_slice(&top);
            }
            let from = self.src.at(p + 1, x, y);
            for (c, a) in cost.iter_mut().zip(&all).filter(|c| *c.0 != u32::MAX) {
                for i in 0..8 {
                    let line = &self.src.p[p + 1][from + i * self.src.s[1]..][..8];
                    *c += line.iter().zip(&a[p][i * 8..i * 8 + 8]).map(|(a, b)| a.abs_diff(*b) as u32).sum::<u32>();
                }
            }
        }
        let best = (0..3).min_by_key(|i| cost[*i]).unwrap();
        for p in 0..2 {
            m.pred[p + 1][..64].copy_from_slice(&all[best][p]);
        }
        best as u32
    }

    /// Where did this block come from? Whole pixels only (`Mv` counts quarters).
    fn search(&self, src: *const u8, x: usize, y: usize, pmv: Mv, smv: Mv, lambda: f64) -> (u32, Mv) {
        let (s, at) = (self.old.s[0], self.old.at(0, x, y) as isize);
        let old = self.old.p[0].as_ptr();
        // (the block may leave the picture by its border)
        let far = PAD as i32 - 1;
        let lo = Mv { x: -(x as i32 * 16) - far + 8, y: -(y as i32 * 16) - far + 8 };
        let hi = Mv { x: (self.mw - 1 - x) as i32 * 16 + far - 8, y: (self.mh - 1 - y) as i32 * 16 + far - 8 };
        let inside = |v: Mv| v.x >= lo.x && v.x <= hi.x && v.y >= lo.y && v.y <= hi.y;
        let look = |v: Mv| unsafe { sad(src, self.src.s[0], old.offset(at + v.y as isize * s as isize + v.x as isize), s) };
        let l16 = (lambda * 16.0) as u32;
        let size = |d: i32| 63 - 2 * (d.unsigned_abs() * 8 + 1).leading_zeros();
        let cost = |v: Mv| look(v) + (l16 * (size(v.x - pmv.x / 4) + size(v.y - pmv.y / 4)) >> 4);
        let whole = |v: Mv| Mv { x: v.x >> 2, y: v.y >> 2 };
        let start = whole(smv);
        let mut best = (u32::MAX, start);
        if inside(start) {
            let c = look(start);
            if c < (lambda * 24.0) as u32 + 128 {
                return (c, smv);
            }
            best.0 = c;
        }
        let mut tried = [Some(start), None, None, None, None, None];
        let near = |d: Done| if let Done::Moved(v) = d { Some(whole(v)) } else { None };
        let more = [Some(Mv::default()), Some(whole(pmv)), Some(whole(self.before[y * self.mw + x])), near(self.row[1][x]), near(self.row[0][x + 1])];
        for (i, v) in more.into_iter().enumerate() {
            if let Some(v) = v.filter(|v| inside(*v) && !tried.contains(&Some(*v))) {
                tried[i + 1] = Some(v);
                best = [best, (cost(v), v)].into_iter().min_by_key(|b| b.0).unwrap();
            }
        }
        // Downhill from there, in smaller and smaller steps.
        let close = best.0 < (lambda * 40.0) as u32 + 512;
        for (step, times) in [(4, 4), (2, 3), (1, 6)].into_iter().skip(close as usize * 2) {
            for _ in 0..times {
                let c = best.1;
                for (dx, dy) in [(-step, 0), (step, 0), (0, -step), (0, step)] {
                    let v = Mv { x: c.x + dx, y: c.y + dy };
                    if inside(v) {
                        let k = cost(v);
                        if k < best.0 {
                            best = (k, v);
                        }
                    }
                }
                if best.1 == c {
                    break;
                }
            }
        }
        (best.0, Mv { x: best.1.x * 4, y: best.1.y * 4 })
    }

    /// The block from the frame before, moved by `mv`.
    fn moved(&self, m: &mut Mb, x: usize, y: usize, mv: Mv) {
        let s = self.old.s;
        unsafe {
            let p = self.old.p[0].as_ptr().add(self.old.at(0, x, y)).offset((mv.y >> 2) as isize * s[0] as isize + (mv.x >> 2) as isize);
            #[cfg(target_arch = "x86_64")]
            for i in 0..16 {
                _mm_storeu_si128(m.pred[0].as_mut_ptr().add(i * 16) as _, _mm_loadu_si128(p.add(i * s[0]) as _));
            }
            #[cfg(not(target_arch = "x86_64"))]
            for i in 0..16 {
                std::ptr::copy_nonoverlapping(p.add(i * s[0]), m.pred[0].as_mut_ptr().add(i * 16), 16);
            }
            // Colours have half the pixels, so odd ones fall between two.
            let (right, down) = ((mv.x >> 2 & 1) as usize, (mv.y >> 2 & 1) as usize * s[1]);
            for i in 1..3 {
                let p = self.old.p[i].as_ptr().add(self.old.at(i, x, y)).offset((mv.y >> 3) as isize * s[1] as isize + (mv.x >> 3) as isize);
                #[cfg(target_arch = "x86_64")]
                {
                    let (z, two) = (_mm_setzero_si128(), _mm_set1_epi16(2));
                    for r in 0..8 {
                        let q = p.add(r * s[1]);
                        let get = |o: usize| _mm_unpacklo_epi8(_mm_loadl_epi64(q.add(o) as _), z);
                        let sum = _mm_add_epi16(_mm_add_epi16(get(0), get(right)), _mm_add_epi16(get(down), get(down + right)));
                        let v = _mm_srli_epi16(_mm_add_epi16(sum, two), 2);
                        _mm_storel_epi64(m.pred[i].as_mut_ptr().add(r * 8) as _, _mm_packus_epi16(v, v));
                    }
                }
                #[cfg(not(target_arch = "x86_64"))]
                for r in 0..8 {
                    let q = p.add(r * s[1]);
                    for c in 0..8 {
                        let sum = *q.add(c) as u16 + *q.add(c + right) as u16 + *q.add(c + down) as u16 + *q.add(c + down + right) as u16;
                        m.pred[i][r * 8 + c] = ((sum + 2) >> 2) as u8;
                    }
                }
            }
        }
    }
}

/// Is what's left of these blocks (see `quantise`) more than a stray speck?
#[inline(always)]
fn worth(left: &[u32]) -> bool {
    // (more than 1, or one of the three lowest)
    left.iter().fold(0, |a, l| a | l) & 0b1_0000_0000_0001_0011 != 0 || left.iter().map(|l| l.count_ones()).sum::<u32>() > 2
}

#[inline(always)]
unsafe fn copy8(s: *const u8, ss: usize, d: *mut u8, ds: usize, rows: usize) {
    unsafe {
        for y in 0..rows {
            #[cfg(target_arch = "x86_64")]
            _mm_storel_epi64(d.add(y * ds) as _, _mm_loadl_epi64(s.add(y * ss) as _));
            #[cfg(not(target_arch = "x86_64"))]
            std::ptr::copy_nonoverlapping(s.add(y * ss), d.add(y * ds), 8);
        }
    }
}

fn hadamard(d: &mut [i32; 16]) {
    for (a, b) in [(1, 4), (4, 1)] {
        for i in 0..4 {
            let v: [i32; 4] = std::array::from_fn(|k| d[i * b + k * a]);
            let (s, t, u, w) = (v[0] + v[1], v[2] + v[3], v[0] - v[1], v[2] - v[3]);
            for (k, r) in [s + t, s - t, u - w, u + w].into_iter().enumerate() {
                d[i * b + k * a] = r;
            }
        }
    }
}

/// The averages of a block's 4 x 4 blocks, from their coefficients.
fn luma_dc_back(c: &[i16; 16], q: &Quant) -> [i16; 16] {
    let mut d: [i32; 16] = std::array::from_fn(|k| c[k] as i32);
    hadamard(&mut d);
    let (v, e) = (16 * V[q.qp as usize % 6][0] as i32, q.qp / 6);
    d.map(|f| if e >= 6 { (f * v) << (e - 6) } else { (f * v + (1 << (5 - e))) >> (6 - e) } as i16)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every code of a table must be told apart from the others.
    #[test]
    fn codes_are_prefix_free() {
        let check = |c: Vec<(u32, u32)>| {
            for (i, a) in c.iter().enumerate() {
                for b in &c[i + 1..] {
                    let n = a.1.min(b.1);
                    assert_ne!(a.0 >> (a.1 - n), b.0 >> (b.1 - n), "{a:?} {b:?}");
                }
            }
        };
        let zip = |b: &[u8], l: &[u8]| b.iter().zip(l).filter(|x| *x.1 > 0).map(|(b, l)| (*b as u32, *l as u32)).collect::<Vec<_>>();
        (0..3).for_each(|i| check(zip(&TOKEN_BITS[i], &TOKEN_LEN[i])));
        check(zip(&TOKEN_DC_BITS, &TOKEN_DC_LEN));
        (0..15).for_each(|i| check(zip(&ZEROS_BITS[i], &ZEROS_LEN[i])));
        (0..3).for_each(|i| check(zip(&ZEROS_DC_BITS[i], &ZEROS_DC_LEN[i])));
        (0..7).for_each(|i| check(zip(&RUN_BITS[i], &RUN_LEN[i])));
        let mut c = CBP;
        c.sort();
        assert!(c.iter().enumerate().all(|(i, c)| i == *c as usize));
    }

    /// Writes a stream and what a player should make of it (for `MCUT_TEST_OUT`):
    /// decode `t.h264` and compare it with `t.yuv`.
    #[test]
    #[ignore]
    fn write_a_test_stream() {
        let dir = std::path::PathBuf::from(std::env::var("MCUT_TEST_OUT").unwrap());
        let mut seed = 1u32;
        let mut rnd = move || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed >> 16
        };
        for (name, w, h) in [("a", 160, 96), ("b", 178, 102)] {
            let (mut h264, mut yuv) = (header(w, h, 30.0), Vec::new());
            for g in 0..24u32 {
                let mut e = Gop::new(w, h, g, 8, Rate { x: [1.0; 2], per_frame: 1e9 });
                let noise = [0, 3, 40, 255][g as usize % 4];
                for f in 0..8 {
                    let mut px = vec![0u8; (w * h * 3 / 2) as usize];
                    for (i, p) in px.iter_mut().enumerate() {
                        let (x, y) = (i as u32 % w + f * 3, i as u32 / w + f * (g % 3));
                        *p = ((x * x / 40 + y * 3 + (x / 11 * 60) ^ (y / 7 * 30)) % 256) as u8;
                        if x % 96 < 40 {
                            *p = (100 + (x + y) / 9) as u8;
                        }
                        if noise > 0 && x % 96 > 20 {
                            *p = (*p as i32 + (rnd() % noise) as i32 - noise as i32 / 2).clamp(0, 255) as u8;
                        }
                    }
                    e.fixed(20 + (g as i32 * 7 + f as i32) % 25);
                    h264.extend(e.frame(&px));
                    for i in 0..3 {
                        let (w, h) = if i == 0 { (w, h) } else { (w / 2, h / 2) };
                        for y in 0..h as usize {
                            let at = e.old.at(i, 0, 0) + y * e.old.s[(i > 0) as usize];
                            yuv.extend_from_slice(&e.old.p[i][at..at + w as usize]);
                        }
                    }
                }
            }
            std::fs::write(dir.join(format!("{name}.h264")), h264).unwrap();
            std::fs::write(dir.join(format!("{name}.yuv")), yuv).unwrap();
        }
    }

    impl Gop {
        /// The next frame at this strength.
        fn fixed(&mut self, qp: i32) {
            let q = step_of(qp as f64);
            self.qp = qp;
            let whole = self.rate.per_frame * self.len as f64;
            self.spent = 0.0;
            let left = (self.len - self.n) as f64;
            // (turned around from `choose`)
            self.rate.x = if self.n == 0 { [q * whole / 1.25 * 2f64.powf(1.9 / 6.0), 0.0] } else { [0.0, q * whole / left] };
        }
    }
}
