//! Digital video block codec: slots in, YCbCr planes out. A port of digitalrx's codec.c, full size only.

use super::modes::Mode;

const HEADER_SLOTS: usize = 11;

const ZIGZAG: [[u8; 2]; 32] = [
    [0, 0], [0, 1], [1, 0], [2, 0], [1, 1], [0, 2], [0, 3], [1, 2], [2, 1], [3, 0], [4, 0], [3, 1], [2, 2], [1, 3],
    [0, 4], [0, 5], [1, 4], [2, 3], [3, 2], [4, 1], [5, 0], [6, 0], [5, 1], [4, 2], [3, 3], [2, 4], [1, 5], [0, 6],
    [0, 7], [1, 6], [2, 5], [3, 4],
];

const HEAD: [[u8; 2]; 64] = [
    [0, 0], [1, 1], [2, 2], [3, 3], [4, 4], [5, 5], [6, 6], [1, 0], [2, 0], [2, 1], [3, 0], [3, 1], [3, 2], [4, 0],
    [4, 1], [4, 2], [4, 3], [5, 0], [5, 1], [5, 2], [5, 3], [5, 4], [6, 0], [6, 1], [6, 2], [6, 3], [6, 4], [6, 5],
    [1, 3], [2, 4], [3, 5], [4, 6], [7, 0], [7, 1], [7, 2], [7, 3], [7, 4], [7, 5], [7, 6], [7, 7], [8, 0], [8, 1],
    [8, 2], [8, 3], [8, 4], [8, 5], [8, 6], [8, 7], [8, 8], [0, 2], [0, 3], [0, 4], [1, 4], [1, 5], [1, 6], [2, 5],
    [2, 6], [3, 6], [3, 7], [4, 7], [4, 8], [5, 7], [5, 8], [6, 8],
];

const G3_PAIRS: [[u8; 2]; 16] = [
    [0, 0], [1, 1], [2, 2], [3, 3], [0, 3], [3, 0], [1, 3], [3, 1], [0, 4], [4, 0], [1, 4], [4, 1], [2, 4], [4, 2],
    [2, 0], [4, 4],
];

/// Quantiser steps times 4 (the IDCT takes Q2 coefficients) in Q8.
const fn step(x: f32) -> i32 {
    (x * 1024.0 + 0.5) as i32
}
const LUMA_STEP: [i32; 7] = [0, step(4.1), step(8.2), step(4.1), step(4.1), step(4.1 / 1.42), step(4.1 / 1.42)];
const CHROMA_STEP: [i32; 8] =
    [step(12.2), step(8.4), step(8.4), step(8.4), step(4.1), step(4.1), step(4.1), step(4.1)];

fn scaled(v: i32, step: i32, shift: u32) -> i32 {
    (v * step * (1 << shift) + 128) >> 8
}

/// A block's bits, MSB first in one word (at most 92 of them); bits past the block's end read as 0.
struct Bits {
    w: u128,
    n: usize,
    p: usize,
}

impl Bits {
    /// HP bits (b0, b1) of each slot, then LP bits (b2, b3), b0 and b2 first.
    fn new(slots: &[u8]) -> Self {
        let mut w = 0u128;
        let mut k = 0;
        for half in 0..2 {
            for &s in slots {
                let v = (s >> (2 * half)) & 3;
                w |= (((v & 1) << 1 | v >> 1) as u128) << (126 - k);
                k += 2;
            }
        }
        Bits { w, n: 4 * slots.len(), p: 0 }
    }

    fn rd(&mut self, w: usize) -> i32 {
        if w == 0 {
            return 0;
        }
        let v = if self.p >= 128 { 0 } else { ((self.w << self.p) >> (128 - w)) as i32 };
        self.p += w;
        v
    }

    /// n magnitudes of width w.
    fn same(&mut self, w: usize, vals: &mut [i32]) {
        for v in vals.iter_mut() {
            *v = self.rd(w);
        }
    }

    /// n values of one group with one width: the signs, then the magnitudes.
    fn group(&mut self, w: usize, vals: &mut [i32]) {
        let signs = self.rd(vals.len());
        self.same(w, vals);
        sign(signs, vals);
    }
}

fn sign(signs: i32, vals: &mut [i32]) {
    let n = vals.len();
    for (i, v) in vals.iter_mut().enumerate() {
        if signs >> (n - 1 - i) & 1 != 0 {
            *v = -*v;
        }
    }
}

type Block = [[i32; 8]; 8];

fn put(x: &mut Block, z0: usize, vals: &[i32], step: i32, shift: u32) {
    for (i, &v) in vals.iter().enumerate() {
        if v != 0 {
            let zz = ZIGZAG[z0 + i];
            x[zz[0] as usize][zz[1] as usize] = scaled(v, step, shift);
        }
    }
}

fn start_shift(p: usize, lo: usize) -> u32 {
    if p >= 65 { 2 } else if p >= lo { 1 } else { 0 }
}

fn luma_coeffs(r: &mut Bits, x: &mut Block) {
    *x = [[0; 8]; 8];
    let h = r.rd(6) as usize;
    let (d, w) = (HEAD[h][0] as usize, HEAD[h][1] as usize);
    let w2 = r.rd(3) as usize;
    let g3 = r.rd(4) as usize;
    let (wa, wb) = (G3_PAIRS[g3][0] as usize, G3_PAIRS[g3][1] as usize);
    let w4 = r.rd(3) as usize;
    let w5 = r.rd(3) as usize;
    let w6 = r.rd(2) as usize;
    let mut v = [0i32; 8];
    if d + w > 0 {
        let signs = r.rd(4);
        v[0] = r.rd(d);
        r.same(w, &mut v[1..4]);
        sign(signs, &mut v[..4]);
        put(x, 0, &v[..4], LUMA_STEP[1], 0);
    }
    if w2 > 0 {
        r.group(w2, &mut v[..4]);
        put(x, 4, &v[..4], LUMA_STEP[2], 0);
    }
    if wa + wb > 0 {
        let shift = start_shift(r.p, 39);
        let signs = r.rd(4);
        r.same(wa, &mut v[..2]);
        r.same(wb, &mut v[2..4]);
        sign(signs, &mut v[..4]);
        put(x, 8, &v[..4], LUMA_STEP[3], shift);
    }
    if w4 > 0 {
        let shift = start_shift(r.p, 39);
        r.group(w4, &mut v[..4]);
        put(x, 12, &v[..4], LUMA_STEP[4], shift);
    }
    if w5 > 0 {
        let shift = start_shift(r.p, 49);
        r.group(w5, &mut v[..8]);
        put(x, 16, &v[..8], LUMA_STEP[5], shift);
    }
    if w6 > 0 {
        r.group(w6, &mut v[..8]);
        put(x, 24, &v[..8], LUMA_STEP[6], 0);
    }
}

fn chroma_coeffs(r: &mut Bits, x: &mut Block) {
    *x = [[0; 8]; 8];
    let h = r.rd(5) as usize;
    let (d, w) = (HEAD[h][0] as usize, HEAD[h][1] as usize);
    let w2 = r.rd(3) as usize;
    r.rd(2); // bits 8-9: not needed to decode
    let mut v = [0i32; 8];
    let signs = r.rd(4);
    v[0] = r.rd(d);
    r.same(w, &mut v[1..4]);
    sign(signs, &mut v[..4]);
    let mut n = 4;
    if w2 > 0 && r.p < r.n {
        r.group(w2, &mut v[4..8]);
        n = 8;
    }
    for z in 0..n {
        x[ZIGZAG[z][0] as usize][ZIGZAG[z][1] as usize] = scaled(v[z], CHROMA_STEP[z], 0);
    }
}

// The orthonormal 8x8 IDCT in integers, libjpeg's jidctint: Q2 coefficients in, rounded output plus a bias.
const CB: u32 = 13;
const P1: u32 = 2;

/// The IDCT's lanes: NEON on aarch64 (Apple silicon, ARM Linux), plain arrays elsewhere (x86_64 Linux), with the
/// same integer results.
#[cfg(target_arch = "aarch64")]
use neon::{V, store, transpose};
#[cfg(not(target_arch = "aarch64"))]
use scalar::{V, store, transpose};

#[cfg(target_arch = "aarch64")]
mod neon {
    use std::arch::aarch64::*;

    /// Eight lanes of i32 in two NEON registers, one lane per column (first pass) or row (second pass); LLVM won't
    /// vectorise the plain-array version.
    #[derive(Clone, Copy)]
    pub struct V(int32x4_t, int32x4_t);

    impl std::ops::Add for V {
        type Output = V;
        #[inline(always)]
        fn add(self, o: V) -> V {
            unsafe { V(vaddq_s32(self.0, o.0), vaddq_s32(self.1, o.1)) }
        }
    }
    impl std::ops::Sub for V {
        type Output = V;
        #[inline(always)]
        fn sub(self, o: V) -> V {
            unsafe { V(vsubq_s32(self.0, o.0), vsubq_s32(self.1, o.1)) }
        }
    }
    impl std::ops::Mul<i32> for V {
        type Output = V;
        #[inline(always)]
        fn mul(self, c: i32) -> V {
            unsafe { V(vmulq_n_s32(self.0, c), vmulq_n_s32(self.1, c)) }
        }
    }
    impl V {
        #[inline(always)]
        pub fn load(r: &[i32; 8]) -> V {
            unsafe { V(vld1q_s32(r.as_ptr()), vld1q_s32(r.as_ptr().add(4))) }
        }
        /// descale(x, N): add half, shift right arithmetic.
        #[inline(always)]
        pub fn rshr<const N: i32>(self) -> V {
            unsafe { V(vrshrq_n_s32::<N>(self.0), vrshrq_n_s32::<N>(self.1)) }
        }
    }

    #[inline(always)]
    unsafe fn t4(a: int32x4_t, b: int32x4_t, c: int32x4_t, d: int32x4_t) -> [int32x4_t; 4] {
        unsafe {
            let (ab0, ab1) = (vtrn1q_s32(a, b), vtrn2q_s32(a, b));
            let (cd0, cd1) = (vtrn1q_s32(c, d), vtrn2q_s32(c, d));
            let f = |x: int32x4_t| vreinterpretq_s64_s32(x);
            let g = |x: int64x2_t| vreinterpretq_s32_s64(x);
            [
                g(vtrn1q_s64(f(ab0), f(cd0))),
                g(vtrn1q_s64(f(ab1), f(cd1))),
                g(vtrn2q_s64(f(ab0), f(cd0))),
                g(vtrn2q_s64(f(ab1), f(cd1))),
            ]
        }
    }

    #[inline(always)]
    pub fn transpose(m: [V; 8]) -> [V; 8] {
        unsafe {
            let a = t4(m[0].0, m[1].0, m[2].0, m[3].0);
            let b = t4(m[0].1, m[1].1, m[2].1, m[3].1);
            let c = t4(m[4].0, m[5].0, m[6].0, m[7].0);
            let d = t4(m[4].1, m[5].1, m[6].1, m[7].1);
            [V(a[0], c[0]), V(a[1], c[1]), V(a[2], c[2]), V(a[3], c[3]), V(b[0], d[0]), V(b[1], d[1]), V(b[2], d[2]), V(b[3], d[3])]
        }
    }

    /// Adds the bias to each lane, narrows to i16 and writes the eight.
    #[inline(always)]
    pub fn store(v: V, bias: i32, out: &mut [i16]) {
        unsafe {
            let b = vdupq_n_s32(bias);
            let r = vcombine_s16(vmovn_s32(vaddq_s32(v.0, b)), vmovn_s32(vaddq_s32(v.1, b)));
            vst1q_s16(out[..8].as_mut_ptr(), r);
        }
    }
}

/// The same lanes as eight plain i32s, wrapping as NEON does; the rounding shift is computed wide, as vrshrq is.
#[cfg(any(not(target_arch = "aarch64"), test))]
mod scalar {
    #[derive(Clone, Copy)]
    pub struct V(pub [i32; 8]);

    impl std::ops::Add for V {
        type Output = V;
        #[inline(always)]
        fn add(self, o: V) -> V {
            V(std::array::from_fn(|k| self.0[k].wrapping_add(o.0[k])))
        }
    }
    impl std::ops::Sub for V {
        type Output = V;
        #[inline(always)]
        fn sub(self, o: V) -> V {
            V(std::array::from_fn(|k| self.0[k].wrapping_sub(o.0[k])))
        }
    }
    impl std::ops::Mul<i32> for V {
        type Output = V;
        #[inline(always)]
        fn mul(self, c: i32) -> V {
            V(self.0.map(|x| x.wrapping_mul(c)))
        }
    }
    impl V {
        #[inline(always)]
        pub fn load(r: &[i32; 8]) -> V {
            V(*r)
        }
        /// descale(x, N): add half, shift right arithmetic.
        #[inline(always)]
        pub fn rshr<const N: i32>(self) -> V {
            V(self.0.map(|x| ((x as i64 + (1i64 << (N - 1))) >> N) as i32))
        }
    }

    #[inline(always)]
    pub fn transpose(m: [V; 8]) -> [V; 8] {
        std::array::from_fn(|r| V(std::array::from_fn(|c| m[c].0[r])))
    }

    #[inline(always)]
    pub fn store(v: V, bias: i32, out: &mut [i16]) {
        for k in 0..8 {
            out[k] = v.0[k].wrapping_add(bias) as i16;
        }
    }
}

/// One 8-point pass; returns the outputs 0..7 before descaling.
#[inline(always)]
fn idct_1d<T: Copy + std::ops::Add<Output = T> + std::ops::Sub<Output = T> + std::ops::Mul<i32, Output = T>>(
    i: [T; 8],
) -> [T; 8] {
    let z1 = (i[2] + i[6]) * 4433;
    let t2 = z1 - i[6] * 15137;
    let t3 = z1 + i[2] * 6270;
    let t0 = (i[0] + i[4]) * (1 << CB);
    let t1 = (i[0] - i[4]) * (1 << CB);
    let (a10, a13, a11, a12) = (t0 + t3, t0 - t3, t1 + t2, t1 - t2);
    let (o0, o1, o2, o3) = (i[7], i[5], i[3], i[1]);
    let (y1, y2, y3, y4) = (o0 + o3, o1 + o2, o0 + o2, o1 + o3);
    let y5 = (y3 + y4) * 9633;
    let (y1, y2) = (y1 * -7373, y2 * -20995);
    let y3 = y3 * -16069 + y5;
    let y4 = y4 * -3196 + y5;
    let o0 = o0 * 2446 + y1 + y3;
    let o1 = o1 * 16819 + y2 + y4;
    let o2 = o2 * 25172 + y2 + y3;
    let o3 = o3 * 12299 + y1 + y4;
    [a10 + o3, a11 + o2, a12 + o1, a13 + o0, a13 - o0, a12 - o1, a11 - o2, a10 - o3]
}

fn idct(x: &Block, out: &mut [i16], stride: usize, bias: i32) {
    let ws = idct_1d(std::array::from_fn(|r| V::load(&x[r]))).map(|v| v.rshr::<{ (CB - P1) as i32 }>());
    let o = transpose(idct_1d(transpose(ws)));
    for y in 0..8 {
        store(o[y].rshr::<{ (CB + P1 + 5) as i32 }>(), bias, &mut out[y * stride..y * stride + 8]);
    }
}

pub struct Picture {
    pub width: usize,
    pub height: usize,
    /// Luma around 128, chroma around 0, chroma at half width.
    pub y: Vec<i16>,
    pub cb: Vec<i16>,
    pub cr: Vec<i16>,
    pub missing: Vec<bool>,
}

/// A record that can't be decoded: a slot not sent (the gap rule), or with concealment a header slot on a noisy bin.
fn bad_record(m: &Mode, slots: &[u8], row: usize, col: usize, conceal: bool) -> bool {
    let l = m.luma;
    let rec = 2 * l + 2 * m.chroma;
    let s0 = rec * (m.cols * row + col);
    if s0 + rec > slots.len() {
        return true;
    }
    if slots[s0..s0 + rec].iter().any(|&s| s & 0x20 != 0) {
        return true;
    }
    conceal && (0..HEADER_SLOTS).any(|i| (slots[s0 + i] | slots[s0 + l + i]) & 0x10 != 0)
}

pub fn decode_picture(m: &Mode, slots: &[u8], conceal: bool) -> Picture {
    let (w, cw, h) = (16 * m.cols, 8 * m.cols, 8 * m.rows);
    let mut p = Picture {
        width: w,
        height: h,
        y: vec![128; w * h],
        cb: vec![0; cw * h],
        cr: vec![0; cw * h],
        missing: vec![false; m.rows * m.cols],
    };
    let (l, c) = (m.luma, m.chroma);
    let mut x: Block = [[0; 8]; 8];
    for row in 0..m.rows {
        for col in 0..m.cols {
            let yb = 8 * row * w + 16 * col;
            let cbb = 8 * row * cw + 8 * col;
            if bad_record(m, slots, row, col, conceal) {
                p.missing[row * m.cols + col] = true;
                continue;
            }
            let s0 = (2 * l + 2 * c) * (m.cols * row + col);
            for blk in 0..2 {
                let mut r = Bits::new(&slots[s0 + blk * l..s0 + (blk + 1) * l]);
                luma_coeffs(&mut r, &mut x);
                idct(&x, &mut p.y[yb + 8 * blk..], w, 128);
            }
            for k in 0..2 {
                let a = s0 + 2 * l + k * c;
                let mut r = Bits::new(&slots[a..a + c]);
                chroma_coeffs(&mut r, &mut x);
                let plane = if k == 0 { &mut p.cb } else { &mut p.cr };
                idct(&x, &mut plane[cbb..], cw, 0);
            }
        }
    }
    // Concealment: a missing record takes the one above it.
    for row in 1..m.rows {
        for col in 0..m.cols {
            if !p.missing[row * m.cols + col] {
                continue;
            }
            for yy in 0..8 {
                let d = (8 * row + yy) * w + 16 * col;
                p.y.copy_within(d - 8 * w..d - 8 * w + 16, d);
                let dc = (8 * row + yy) * cw + 8 * col;
                p.cb.copy_within(dc - 8 * cw..dc - 8 * cw + 8, dc);
                p.cr.copy_within(dc - 8 * cw..dc - 8 * cw + 8, dc);
            }
        }
    }
    p
}

/// The display stage for one row: range expansion, 4:2:2 upsample, 16:9 unsqueeze, BT.601 full range.
pub fn row_rgb(y: &[i16], cb: &[i16], cr: &[i16], coded: usize, rgb: &mut [u8], width: usize) {
    let clip = |v: f32| v.clamp(0.0, 255.0);
    for i in 0..width {
        let xs = (i as f32 + 0.5) * coded as f32 / width as f32 - 0.5;
        let fl = xs.floor();
        let f = xs - fl;
        let i0 = (fl as i32).clamp(0, coded as i32 - 1) as usize;
        let i1 = (i0 + 1).min(coded - 1);
        let mut out = [0f32; 3];
        for (x, wt) in [(i0, 1.0 - f), (i1, f)] {
            let yd = clip(1.14 * (y[x] as f32 - 128.0) + 129.0);
            let u = cb[x / 2] as f32 * 1.14;
            let v = cr[x / 2] as f32 * 1.14;
            out[0] += wt * clip(yd + 1.402 * v);
            out[1] += wt * clip(yd - 0.344136 * u - 0.714136 * v);
            out[2] += wt * clip(yd + 1.772 * u);
        }
        for ch in 0..3 {
            rgb[3 * i + ch] = out[ch] as u8;
        }
    }
}

/// The NEON IDCT and the plain one must agree to the bit, or Linux x86_64 and the Mac decode differently.
#[cfg(all(test, target_arch = "aarch64"))]
mod neon_matches_scalar {
    use super::*;

    fn idct_scalar(x: &Block, out: &mut [i16], stride: usize, bias: i32) {
        use scalar::{V, store, transpose};
        let ws = idct_1d(std::array::from_fn(|r| V::load(&x[r]))).map(|v| v.rshr::<{ (CB - P1) as i32 }>());
        let o = transpose(idct_1d(transpose(ws)));
        for y in 0..8 {
            store(o[y].rshr::<{ (CB + P1 + 5) as i32 }>(), bias, &mut out[y * stride..y * stride + 8]);
        }
    }

    #[test]
    fn random_blocks() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for n in 0..20_000 {
            // Mostly coefficients in a decoder's range, and some at the extremes so the wrapping paths are covered.
            let span = if n % 10 == 0 { 1u64 << 31 } else { 1 << 13 };
            let mut coef = || ((next() % (2 * span)) as i64 - span as i64) as i32;
            let x: Block = std::array::from_fn(|_| std::array::from_fn(|_| coef()));
            let bias = (next() % 512) as i32 - 128;
            let (mut a, mut b) = ([0i16; 64], [0i16; 64]);
            idct(&x, &mut a, 8, bias);
            idct_scalar(&x, &mut b, 8, bias);
            assert_eq!(a, b, "block {n}: {x:?}");
        }
    }
}
