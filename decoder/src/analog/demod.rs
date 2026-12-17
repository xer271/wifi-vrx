//! IQ to composite video: DC removal, a halfband to 20 MS/s when the input is 40, the FM discriminator, and a
//! low-pass that keeps the video and drops the audio subcarriers (6.0-6.5 MHz).

use num_complex::Complex32 as C32;
use std::f64::consts::PI;

const FS_IQ: f64 = 20e6;
const HB: usize = 23;
const LP: usize = 25;
/// Video stops at 4.2 MHz (NTSC) to 5 MHz (PAL); the sound carriers start at 6 MHz.
const LP_CUT: f64 = 4.6e6;

/// The video rate: the discriminator runs on 20 MS/s, and the video after its low-pass keeps every decim-th sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rate {
    pub decim: usize,
}

impl Rate {
    pub const MS10: Rate = Rate { decim: 2 };
    pub const MS20: Rate = Rate { decim: 1 };

    pub fn fs(self) -> f64 {
        FS_IQ / self.decim as f64
    }

    pub fn msps(self) -> u32 {
        20 / self.decim as u32
    }

    /// WVRX_VIDEO_RATE=20 for 20 MS/s; anything else keeps 10.
    pub fn from_env() -> Rate {
        if std::env::var("WVRX_VIDEO_RATE").is_ok_and(|v| v == "20") { Rate::MS20 } else { Rate::MS10 }
    }
}

impl Default for Rate {
    fn default() -> Self {
        Rate::MS10
    }
}

pub fn kaiser_sinc(n: usize, fc: f64, beta: f64) -> Vec<f32> {
    let i0 = |x: f64| {
        let (mut s, mut t) = (1.0, 1.0);
        for k in 1..40 {
            t *= (x / (2.0 * k as f64)).powi(2);
            s += t;
        }
        s
    };
    let h: Vec<f64> = (0..n)
        .map(|i| {
            let m = i as f64 - (n - 1) as f64 / 2.0;
            let sinc = if m == 0.0 { 2.0 * fc } else { (2.0 * PI * fc * m).sin() / (PI * m) };
            let r = 2.0 * i as f64 / (n - 1) as f64 - 1.0;
            sinc * i0(beta * (1.0 - r * r).sqrt()) / i0(beta)
        })
        .collect();
    let s: f64 = h.iter().sum();
    h.iter().map(|v| (v / s) as f32).collect()
}

/// atan2 to about 1e-5 rad, branch-free so the loop vectorises.
#[inline(always)]
fn atan2(y: f32, x: f32) -> f32 {
    let (ax, ay) = (x.abs(), y.abs());
    let swap = ay > ax;
    let (n, d) = if swap { (ax, ay) } else { (ay, ax) };
    let t = n / d.max(1e-30);
    let t2 = t * t;
    let p = t * (0.99997726 + t2 * (-0.33262347 + t2 * (0.19354346 + t2 * (-0.11643287 + t2 * (0.05265332 + t2 * -0.01172120)))));
    let p = if swap { std::f32::consts::FRAC_PI_2 - p } else { p };
    let p = if x < 0.0 { std::f32::consts::PI - p } else { p };
    if y < 0.0 { -p } else { p }
}

/// 40 to 20 MS/s, for captures taken at 40 (the adapter can stream at 20 directly).
pub struct Halfband {
    h: Vec<f32>,
    x: Vec<C32>,
}

impl Default for Halfband {
    fn default() -> Self {
        Self::new()
    }
}

impl Halfband {
    pub fn new() -> Self {
        Halfband { h: kaiser_sinc(HB, 0.25, 7.0), x: vec![] }
    }

    pub fn push(&mut self, raw: &[C32], out: &mut Vec<C32>) {
        self.x.extend_from_slice(raw);
        if self.x.len() < HB {
            return;
        }
        let n = (self.x.len() - (HB - 1)) / 2;
        let h = &self.h;
        out.extend((0..n).map(|m| {
            let w = &self.x[2 * m..2 * m + HB];
            // Even offsets from the centre (but the centre) are zero in a halfband.
            let mut acc = w[HB / 2] * h[HB / 2];
            for k in (0..HB / 2).step_by(2) {
                acc += (w[k] + w[HB - 1 - k]) * h[k];
            }
            acc
        }));
        self.x.drain(..2 * n);
    }
}

pub struct Demod {
    lp: Vec<f32>,
    dc: C32,
    prev: C32,
    /// Discriminator output with LP - 1 samples of history in front.
    f: Vec<f32>,
    dr: Vec<f32>,
    di: Vec<f32>,
    decim: usize,
    /// Samples since the last kept one, mod decim.
    phase: usize,
    ph: Vec<Vec<f32>>,
}

impl Default for Demod {
    fn default() -> Self {
        Self::new(Rate::default())
    }
}

impl Demod {
    pub fn new(rate: Rate) -> Self {
        Demod {
            decim: rate.decim,
            lp: kaiser_sinc(LP, LP_CUT / FS_IQ, 6.0),
            dc: C32::new(0.0, 0.0),
            prev: C32::new(1.0, 0.0),
            f: vec![0.0; LP - 1],
            dr: vec![],
            di: vec![],
            phase: 0,
            ph: vec![vec![]; rate.decim],
        }
    }

    /// Appends the discriminator output, in MHz, at the video rate, for 20 MS/s IQ.
    pub fn push(&mut self, z: &[C32], out: &mut Vec<f32>) {
        let n = z.len();
        if n == 0 {
            return;
        }
        // The front end's DC offset moves slowly; follow it block by block.
        let mean = z.iter().sum::<C32>() / n as f32;
        self.dc += (mean - self.dc) * (n as f32 / 65536.0).min(1.0);
        let dc = self.dc;
        // Each step as one complex product, then the angles in a separate pass that vectorises.
        self.dr.resize(n, 0.0);
        self.di.resize(n, 0.0);
        let mut prev = self.prev;
        for (k, &v) in z.iter().enumerate() {
            let v = v - dc;
            let d = v * prev.conj();
            self.dr[k] = d.re;
            self.di[k] = d.im;
            prev = v;
        }
        self.prev = prev;
        let base = self.f.len();
        self.f.resize(base + n, 0.0);
        let k = (FS_IQ / 1e6) as f32 / (2.0 * std::f32::consts::PI);
        for ((o, &y), &x) in self.f[base..].iter_mut().zip(&self.di).zip(&self.dr) {
            *o = atan2(y, x) * k;
        }
        // The low-pass at the kept samples only. With f split by phase, each tap reads a contiguous run of one phase
        // across all outputs, so the inner loop vectorises.
        let decim = self.decim;
        let first = (decim - self.phase) % decim;
        let nd = n.saturating_sub(first).div_ceil(decim);
        self.phase = (self.phase + n) % decim;
        for (p, ph) in self.ph.iter_mut().enumerate() {
            ph.clear();
            ph.extend(self.f.iter().skip(p).step_by(decim));
        }
        let o0 = out.len();
        out.resize(o0 + nd, 0.0);
        let dst = &mut out[o0..];
        for (t, &c) in self.lp.iter().enumerate() {
            let i = first + t;
            let src = &self.ph[i % decim][i / decim..][..nd];
            for (o, &x) in dst.iter_mut().zip(src) {
                *o = x.mul_add(c, *o);
            }
        }
        self.f.drain(..n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atan2_matches_std() {
        for i in 0..1000 {
            let a = i as f32 * 0.0123 - 6.0;
            let (y, x) = (a.sin() * 3.0, a.cos() * 3.0);
            assert!((atan2(y, x) - y.atan2(x)).abs() < 2e-5, "{a}");
        }
    }

    #[test]
    fn tone_reads_its_frequency() {
        for rate in [Rate::MS10, Rate::MS20] {
            tone_at(rate);
        }
    }

    fn tone_at(rate: Rate) {
        let f0 = 1.5e6;
        let raw: Vec<C32> = (0..40_000)
            .map(|n| {
                let p = 2.0 * PI * f0 * n as f64 / 40e6;
                C32::new(p.cos() as f32 * 50.0, p.sin() as f32 * 50.0)
            })
            .collect();
        let (mut hb, mut d) = (Halfband::new(), Demod::new(rate));
        let (mut z, mut out) = (vec![], vec![]);
        for c in raw.chunks(4096) {
            z.clear();
            hb.push(c, &mut z);
            d.push(&z, &mut out);
        }
        assert!(out.len() > 19_000 / rate.decim);
        assert!(out[1000..].iter().all(|v| (v - 1.5).abs() < 1e-3), "{}", out[1000]);
    }
}
