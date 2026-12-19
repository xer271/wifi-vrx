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

/// A block's bits, MSB first in one word (at most 92 of them); bits past the block's end read as 0. With doubt flags,
/// it also adds up the damage the doubted bits are expected to do: `e2`, the squared coefficient error in pixel levels.
struct Bits {
    w: u128,
    /// Each bit's doubt level (0 to 3), its low and high bits.
    d: u128,
    dh: u128,
    n: usize,
    p: usize,
    e2: f32,
}

/// Packs 2-bit fields of each slot as the codec reads them: HP (b0, b1) of every slot, then LP (b2, b3), b0 and b2
/// first.
fn pack(slots: &[u8]) -> u128 {
    let mut w = 0u128;
    let mut k = 0;
    for half in 0..2 {
        for &s in slots {
            let v = (s >> (2 * half)) & 3;
            w |= (((v & 1) << 1 | v >> 1) as u128) << (126 - k);
            k += 2;
        }
    }
    w
}

/// A slot's doubt byte (2 bits per slot bit) split into the levels' low bits and high bits, a slot bit each.
const LEVEL_BITS: [(u8, u8); 256] = {
    let mut t = [(0u8, 0u8); 256];
    let mut v = 0usize;
    while v < 256 {
        let (mut lo, mut hi, mut b) = (0u8, 0u8, 0);
        while b < 4 {
            lo |= (((v >> (2 * b)) & 1) << b) as u8;
            hi |= (((v >> (2 * b + 1)) & 1) << b) as u8;
            b += 1;
        }
        t[v] = (lo, hi);
        v += 1;
    }
    t
};

impl Bits {
    fn new(slots: &[u8], doubt: Option<&[u8]>) -> Self {
        let (mut d, mut dh) = (0, 0);
        if let Some(doubt) = doubt.filter(|d| d.iter().any(|&v| v != 0)) {
            // Both halves of the levels in one pass, as pack lays out the data bits.
            let n = doubt.len();
            for (i, &v) in doubt.iter().enumerate() {
                let (lo, hi) = LEVEL_BITS[v as usize];
                let (a, b) = (126 - 2 * i, 126 - 2 * (n + i));
                let f = |x: u8, s: u32| -> u128 { ((x >> s & 1) << 1 | x >> (s + 1) & 1) as u128 };
                d |= f(lo, 0) << a | f(lo, 2) << b;
                dh |= f(hi, 0) << a | f(hi, 2) << b;
            }
        }
        Bits { w: pack(slots), d, dh, n: 4 * slots.len(), p: 0, e2: 0.0 }
    }

    fn take(word: u128, p: usize, w: usize) -> u128 {
        if w == 0 || p >= 128 { 0 } else { (word << p) >> (128 - w) }
    }

    /// The next w bits doubted at level 1, 2 and 3, LSB the last bit.
    #[inline]
    fn levels(&self, w: usize) -> Option<[u32; 3]> {
        if self.d | self.dh == 0 {
            return None;
        }
        let (lo, hi) = (Self::take(self.d, self.p, w) as u32, Self::take(self.dh, self.p, w) as u32);
        if lo | hi == 0 {
            return None;
        }
        Some([lo & !hi, hi & !lo, lo & hi])
    }

    fn rd(&mut self, w: usize) -> i32 {
        let v = Self::take(self.w, self.p, w) as i32;
        self.p += w;
        v
    }

    /// A header field: a wrong bit garbles the rest of the block, which costs HEADER_COST.
    fn hd(&mut self, w: usize) -> i32 {
        if let Some(m) = self.levels(w) {
            let e: f32 = (0..3).map(|i| P_WRONG[i + 1] * m[i].count_ones() as f32).sum();
            self.e2 += e * (8.0 * HEADER_COST) * (8.0 * HEADER_COST);
        }
        self.rd(w)
    }

    /// A magnitude, and the expected squared error of its doubted bits by place value.
    fn mag(&mut self, w: usize) -> (i32, f32) {
        let dv = self.levels(w).map_or(0.0, |m| (0..3).map(|i| P_WRONG[i + 1] * squares(m[i]) as f32).sum());
        (self.rd(w), dv)
    }

    /// n magnitudes of width w.
    fn same(&mut self, w: usize, vals: &mut [i32], dv: &mut [f32]) {
        for (v, d) in vals.iter_mut().zip(dv.iter_mut()) {
            (*v, *d) = self.mag(w);
        }
    }

    /// n signs: the values and each one's chance of being wrong (LSB is the last value).
    fn signs(&mut self, n: usize) -> (i32, [f32; 8]) {
        let mut p = [0f32; 8];
        if let Some(m) = self.levels(n) {
            for i in 0..3 {
                let mut b = m[i];
                while b != 0 {
                    p[b.trailing_zeros() as usize] = P_WRONG[i + 1];
                    b &= b - 1;
                }
            }
        }
        (self.rd(n), p)
    }

    /// n values of one group with one width: the signs, then the magnitudes.
    fn group(&mut self, w: usize, vals: &mut [i32], dv: &mut [f32]) {
        let s = self.signs(vals.len());
        self.same(w, vals, dv);
        sign(s, vals, dv);
    }
}

/// Sum of 4^j over the set bits j of m (m under 16 bits): the bits spread to every other place.
fn squares(m: u32) -> u32 {
    let mut x = m & 0xffff;
    x = (x | x << 8) & 0x00ff_00ff;
    x = (x | x << 4) & 0x0f0f_0f0f;
    x = (x | x << 2) & 0x3333_3333;
    (x | x << 1) & 0x5555_5555
}

/// Applies the signs; a wrong sign costs twice the value.
fn sign((signs, wrong): (i32, [f32; 8]), vals: &mut [i32], dv: &mut [f32]) {
    let n = vals.len();
    for (i, (v, d)) in vals.iter_mut().zip(dv.iter_mut()).enumerate() {
        *d += wrong[n - 1 - i] * 4.0 * (*v * *v) as f32;
        if signs >> (n - 1 - i) & 1 != 0 {
            *v = -*v;
        }
    }
}

type Block = [[i32; 8]; 8];

fn put(x: &mut Block, e2: &mut f32, z0: usize, vals: &[i32], dv: &[f32], step: i32, shift: u32) {
    let q = step as f32 * (1 << shift) as f32 / 1024.0;
    for (i, &v) in vals.iter().enumerate() {
        *e2 += dv[i] * q * q;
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
    r.e2 = 0.0;
    let h = r.hd(6) as usize;
    let (d, w) = (HEAD[h][0] as usize, HEAD[h][1] as usize);
    let w2 = r.hd(3) as usize;
    let g3 = r.hd(4) as usize;
    let (wa, wb) = (G3_PAIRS[g3][0] as usize, G3_PAIRS[g3][1] as usize);
    let w4 = r.hd(3) as usize;
    let w5 = r.hd(3) as usize;
    let w6 = r.hd(2) as usize;
    let (mut v, mut dv) = ([0i32; 8], [0f32; 8]);
    let mut e2 = 0f32;
    if d + w > 0 {
        let s = r.signs(4);
        (v[0], dv[0]) = r.mag(d);
        r.same(w, &mut v[1..4], &mut dv[1..4]);
        sign(s, &mut v[..4], &mut dv[..4]);
        put(x, &mut e2, 0, &v[..4], &dv[..4], LUMA_STEP[1], 0);
    }
    if w2 > 0 {
        r.group(w2, &mut v[..4], &mut dv[..4]);
        put(x, &mut e2, 4, &v[..4], &dv[..4], LUMA_STEP[2], 0);
    }
    if wa + wb > 0 {
        let shift = start_shift(r.p, 39);
        let s = r.signs(4);
        r.same(wa, &mut v[..2], &mut dv[..2]);
        r.same(wb, &mut v[2..4], &mut dv[2..4]);
        sign(s, &mut v[..4], &mut dv[..4]);
        put(x, &mut e2, 8, &v[..4], &dv[..4], LUMA_STEP[3], shift);
    }
    if w4 > 0 {
        let shift = start_shift(r.p, 39);
        r.group(w4, &mut v[..4], &mut dv[..4]);
        put(x, &mut e2, 12, &v[..4], &dv[..4], LUMA_STEP[4], shift);
    }
    if w5 > 0 {
        let shift = start_shift(r.p, 49);
        r.group(w5, &mut v[..8], &mut dv[..8]);
        put(x, &mut e2, 16, &v[..8], &dv[..8], LUMA_STEP[5], shift);
    }
    if w6 > 0 {
        r.group(w6, &mut v[..8], &mut dv[..8]);
        put(x, &mut e2, 24, &v[..8], &dv[..8], LUMA_STEP[6], 0);
    }
    r.e2 += e2;
}

fn chroma_coeffs(r: &mut Bits, x: &mut Block) {
    *x = [[0; 8]; 8];
    r.e2 = 0.0;
    let h = r.hd(5) as usize;
    let (d, w) = (HEAD[h][0] as usize, HEAD[h][1] as usize);
    let w2 = r.hd(3) as usize;
    r.rd(2); // bits 8-9: not needed to decode
    let (mut v, mut dv) = ([0i32; 8], [0f32; 8]);
    let s = r.signs(4);
    (v[0], dv[0]) = r.mag(d);
    r.same(w, &mut v[1..4], &mut dv[1..4]);
    sign(s, &mut v[..4], &mut dv[..4]);
    let mut n = 4;
    if w2 > 0 && r.p < r.n {
        r.group(w2, &mut v[4..8], &mut dv[4..8]);
        n = 8;
    }
    let mut e2 = 0f32;
    for z in 0..n {
        x[ZIGZAG[z][0] as usize][ZIGZAG[z][1] as usize] = scaled(v[z], CHROMA_STEP[z], 0);
        let q = CHROMA_STEP[z] as f32 / 1024.0;
        e2 += dv[z] * q * q;
    }
    r.e2 += e2;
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

#[derive(Clone)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    /// Luma around 128, chroma around 0, chroma at half width.
    pub y: Vec<i16>,
    pub cb: Vec<i16>,
    pub cr: Vec<i16>,
    /// Records that took the record above.
    pub missing: Vec<bool>,
    /// 8x8 blocks (luma and chroma) shown from the previous picture.
    pub held: usize,
    /// Per record (luma 0, luma 1, Cb, Cr) with Damage: each block's expected RMS damage in pixel levels; negated
    /// (and at most -0.001) if the block was held.
    pub damage: Vec<f32>,
}

impl Picture {
    fn blank(m: &Mode) -> Self {
        let (w, cw, h) = (16 * m.cols, 8 * m.cols, 8 * m.rows);
        Picture {
            width: w,
            height: h,
            y: vec![128; w * h],
            cb: vec![0; cw * h],
            cr: vec![0; cw * h],
            missing: vec![false; m.rows * m.cols],
            held: 0,
            damage: vec![],
        }
    }

    pub fn concealed(&self) -> usize {
        self.missing.iter().filter(|&&b| b).count()
    }
}

/// How a picture hides what didn't come through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conceal {
    /// Nothing: a record that wasn't sent stays grey.
    Off,
    /// digitalrx's rule: a record that wasn't sent, or whose header slots are on a noisy bin, takes the record above.
    Bin,
    /// Per 8x8 block, the damage its doubted bits would do; over a limit, the block is shown from the previous
    /// picture for a few pictures, and records that weren't sent are held longer. Falls back to `Bin` without a
    /// previous picture.
    Damage,
}

impl Conceal {
    /// WVRX_CONCEAL=off|bin|damage; damage by default. WVRX_DAMAGE_LIMIT sets its limit.
    pub fn from_env() -> Self {
        match std::env::var("WVRX_CONCEAL").as_deref() {
            Ok("off") => Conceal::Off,
            Ok("bin") => Conceal::Bin,
            _ => Conceal::Damage,
        }
    }
}

/// Chance a bit is wrong by its doubt level (LLR 2-3, 1-2, under 1).
const P_WRONG: [f32; 4] = [0.0, 0.08, 0.18, 0.38];
/// RMS damage in pixel levels of a block whose header is wrong.
const HEADER_COST: f32 = 16.0;
/// Expected RMS damage, in pixel levels, over which a block is held.
pub const DAMAGE_LIMIT: f32 = 3.0;
/// Pictures a block may be held in a row: luma, chroma, and either when it is ruined (or its record wasn't sent).
const HOLD_LUMA: u8 = 2;
const HOLD_CHROMA: u8 = 4;
const HOLD_RUINED: u8 = 6;
/// Change since the last picture (RMS pixel levels) of a neighbouring block over which the picture counts as moving
/// there, and nothing is held.
const MOTION: f32 = 10.0;
/// Expected damage over which a block counts as ruined.
const RUINED: f32 = 12.0;

/// A block-codec decoder that keeps the last picture for concealment, and decodes a picture a record row at a time.
pub struct Codec {
    pub conceal: Conceal,
    pub limit: f32,
    prev: Option<Picture>,
    /// Pictures in a row each 8x8 block has been held: per record, luma 0, luma 1, Cb, Cr.
    age: Vec<u8>,
    /// Per record of this picture, the most its freshly decoded, undamaged luma blocks changed since the last picture
    /// (RMS pixel levels; negative if none was).
    motion: Vec<f32>,
}

impl Codec {
    pub fn new(conceal: Conceal) -> Self {
        let limit = std::env::var("WVRX_DAMAGE_LIMIT").ok().and_then(|v| v.parse().ok()).unwrap_or(DAMAGE_LIMIT);
        Codec { conceal, limit, prev: None, age: vec![], motion: vec![] }
    }

    pub fn start(&mut self, m: &Mode) -> Picture {
        let p = Picture::blank(m);
        if self.prev.as_ref().is_some_and(|q| q.width != p.width || q.height != p.height) {
            self.prev = None;
        }
        self.age.resize(4 * m.rows * m.cols, 0);
        self.motion.clear();
        self.motion.resize(m.rows * m.cols, -1.0);
        if self.prev.is_none() {
            self.age.fill(0);
        }
        p
    }

    /// Slots (and doubt flags) of the whole picture so far must cover `row`; the rows above must be done.
    pub fn row(&mut self, m: &Mode, slots: &[u8], doubt: &[u8], row: usize, p: &mut Picture) {
        let (w, cw) = (p.width, p.width / 2);
        let (l, c) = (m.luma, m.chroma);
        let rec = 2 * l + 2 * c;
        let damage = self.conceal == Conceal::Damage && self.prev.is_some();
        let doubt = if damage && doubt.len() == slots.len() { Some(doubt) } else { None };
        let mut x: Block = [[0; 8]; 8];
        if damage && p.damage.is_empty() {
            p.damage = vec![0.0; 4 * m.rows * m.cols];
        }
        for col in 0..m.cols {
            let yb = 8 * row * w + 16 * col;
            let cbb = 8 * row * cw + 8 * col;
            let ri = m.cols * row + col;
            let s0 = rec * ri;
            let unsent = s0 + rec > slots.len() || slots[s0..s0 + rec].iter().any(|&s| s & 0x20 != 0);
            let age = &mut self.age[4 * ri..4 * ri + 4];
            if !damage {
                let noisy = self.conceal != Conceal::Off
                    && !unsent
                    && (0..HEADER_SLOTS).any(|i| (slots[s0 + i] | slots[s0 + l + i]) & 0x10 != 0);
                if unsent || noisy {
                    p.missing[ri] = true;
                    // A copy of the record above is no picture to hold.
                    age.fill(HOLD_RUINED);
                    continue;
                }
            }
            // A moving picture around the record: a held block would be out of place.
            let near = [(row > 0).then(|| ri - m.cols), (col > 0).then(|| ri - 1)];
            let moving = near.iter().flatten().any(|&n| self.motion[n] > MOTION);
            if unsent {
                // Without a picture to hold, or held too long: the record above, as Bin does.
                if !moving && age.iter().all(|&a| a < HOLD_RUINED) {
                    hold(self.prev.as_ref().unwrap(), p, row, col, [true; 4]);
                    age.iter_mut().for_each(|a| *a += 1);
                } else {
                    p.missing[ri] = true;
                    age.fill(HOLD_RUINED);
                }
                continue;
            }
            let (mut held, mut ruined) = ([false; 4], false);
            for blk in 0..4 {
                let a = if blk < 2 { s0 + blk * l } else { s0 + 2 * l + (blk - 2) * c };
                let n = if blk < 2 { l } else { c };
                let mut r = Bits::new(&slots[a..a + n], doubt.map(|d| &d[a..a + n]));
                if blk < 2 {
                    luma_coeffs(&mut r, &mut x);
                } else {
                    chroma_coeffs(&mut r, &mut x);
                }
                let dmg = r.e2.sqrt() / 8.0;
                if damage {
                    p.damage[4 * ri + blk] = dmg;
                }
                let max = if dmg > RUINED { HOLD_RUINED } else if blk < 2 { HOLD_LUMA } else { HOLD_CHROMA };
                if damage && dmg > self.limit && age[blk] < max && !moving {
                    held[blk] = true;
                    age[blk] += 1;
                    p.damage[4 * ri + blk] = -dmg.max(0.001);
                    continue;
                }
                age[blk] = 0;
                if damage && dmg > RUINED {
                    // Held as long as it may be, and still ruined (a dead carrier, every picture): the record above.
                    ruined = true;
                    break;
                }
                match blk {
                    0 | 1 => {
                        idct(&x, &mut p.y[yb + 8 * blk..], w, 128);
                        if damage && dmg <= self.limit {
                            let d = block_change(&p.y, &self.prev.as_ref().unwrap().y, yb + 8 * blk, w);
                            self.motion[ri] = self.motion[ri].max(d);
                        }
                    }
                    2 => idct(&x, &mut p.cb[cbb..], cw, 0),
                    _ => idct(&x, &mut p.cr[cbb..], cw, 0),
                }
            }
            if ruined {
                // The copy may be held next time, so a block that is ruined every picture is refreshed from above
                // every HOLD_RUINED + 1 pictures, and one that recovers shows as soon as it does.
                p.missing[ri] = true;
                age.fill(0);
            } else if held.iter().any(|&h| h) {
                hold(self.prev.as_ref().unwrap(), p, row, col, held);
            }
        }
        if row > 0 {
            above(m, p, row);
        }
    }

    pub fn finish(&mut self, p: &Picture) {
        if self.conceal == Conceal::Damage {
            self.prev = Some(p.clone());
        }
    }

    pub fn picture(&mut self, m: &Mode, slots: &[u8], doubt: &[u8]) -> Picture {
        let mut p = self.start(m);
        for row in 0..m.rows {
            self.row(m, slots, doubt, row, &mut p);
        }
        self.finish(&p);
        p
    }
}

/// RMS difference of the 8x8 block at `o` between two planes.
fn block_change(a: &[i16], b: &[i16], o: usize, stride: usize) -> f32 {
    let mut s = 0i32;
    for y in 0..8 {
        for x in 0..8 {
            let d = (a[o + y * stride + x] - b[o + y * stride + x]) as i32;
            s += d * d;
        }
    }
    (s as f32 / 64.0).sqrt()
}

/// Copies the chosen blocks of record (row, col) from the previous picture: luma 0, luma 1, Cb, Cr.
fn hold(prev: &Picture, p: &mut Picture, row: usize, col: usize, which: [bool; 4]) {
    let (w, cw) = (p.width, p.width / 2);
    for yy in 0..8 {
        for blk in 0..2 {
            if which[blk] {
                let d = (8 * row + yy) * w + 16 * col + 8 * blk;
                p.y[d..d + 8].copy_from_slice(&prev.y[d..d + 8]);
            }
        }
        let dc = (8 * row + yy) * cw + 8 * col;
        if which[2] {
            p.cb[dc..dc + 8].copy_from_slice(&prev.cb[dc..dc + 8]);
        }
        if which[3] {
            p.cr[dc..dc + 8].copy_from_slice(&prev.cr[dc..dc + 8]);
        }
    }
    p.held += which.iter().filter(|&&h| h).count();
}

/// Missing records in `row` take the record above.
fn above(m: &Mode, p: &mut Picture, row: usize) {
    let (w, cw) = (p.width, p.width / 2);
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

/// One picture without history: `conceal` picks `Bin` over `Off`.
pub fn decode_picture(m: &Mode, slots: &[u8], conceal: bool) -> Picture {
    Codec::new(if conceal { Conceal::Bin } else { Conceal::Off }).picture(m, slots, &[])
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::digital::modes::MODES;

    fn rng(seed: &mut u64) -> u64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *seed
    }

    #[test]
    fn squares_spreads_bits() {
        for m in 0..1u32 << 12 {
            let want: u32 = (0..12).filter(|j| m >> j & 1 != 0).map(|j| 1 << (2 * j)).sum();
            assert_eq!(squares(m), want);
        }
    }

    #[test]
    fn doubt_levels_line_up_with_the_bits() {
        let mut seed = 99u64;
        for _ in 0..1000 {
            let n = 22;
            let slots: Vec<u8> = (0..n).map(|_| (rng(&mut seed) & 15) as u8).collect();
            let doubt: Vec<u8> = (0..n).map(|_| rng(&mut seed) as u8).collect();
            let r = Bits::new(&slots, Some(&doubt));
            for pos in 0..4 * n {
                let (half, i, j) = (pos / (2 * n), pos % (2 * n) / 2, pos % 2);
                let lvl = doubt[i] >> (2 * (2 * half + j)) & 3;
                let got = (Bits::take(r.d, pos, 1) | Bits::take(r.dh, pos, 1) << 1) as u8;
                assert_eq!(got, lvl, "bit {pos}");
            }
        }
    }

    #[test]
    fn no_doubt_decodes_as_bin_and_damage_holds() {
        let m = &MODES[0];
        let rec = 2 * m.luma + 2 * m.chroma;
        let mut seed = 5u64;
        let slots: Vec<u8> = (0..rec * m.rows * m.cols).map(|_| (rng(&mut seed) & 15) as u8).collect();
        let quiet = vec![0u8; slots.len()];
        let bin = decode_picture(m, &slots, true);
        let mut c = Codec::new(Conceal::Damage);
        let p0 = c.picture(m, &slots, &quiet);
        assert!(p0.y == bin.y && p0.cb == bin.cb && p0.held == 0);
        // Every bit in doubt on a new picture: blocks come from the last one.
        let other: Vec<u8> = slots.iter().map(|s| s ^ 5).collect();
        let p1 = c.picture(m, &other, &vec![0xff; slots.len()]);
        assert_eq!(p1.held, 4 * m.rows * m.cols);
        assert!(p1.y == p0.y && p1.cr == p0.cr);
        // Held too long: shown as decoded once, then held again.
        let held: Vec<usize> = (0..HOLD_RUINED).map(|_| c.picture(m, &other, &vec![0xff; slots.len()]).held).collect();
        assert_eq!(held[..HOLD_RUINED as usize - 1].iter().filter(|&&h| h == p1.held).count(), HOLD_RUINED as usize - 1);
        assert_eq!(held[HOLD_RUINED as usize - 1], 0);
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
