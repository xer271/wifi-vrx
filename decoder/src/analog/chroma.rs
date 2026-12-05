//! NTSC colour and luma for one line. Luma is low-passed with a null at the subcarrier rather than taken as the
//! composite less re-modulated chroma: FM noise rises with frequency, so the band near the subcarrier is mostly
//! noise either way. Chroma is demodulated against the subcarrier and kept to about ±0.5 MHz, for the same reason.

use super::demod::{FS, kaiser_sinc};
use num_complex::Complex32 as C32;
use std::f64::consts::PI;

/// Chroma is computed every DEC samples (5 MS/s).
pub const DEC: usize = 4;
const TAPS: usize = 65;
pub const DELAY: usize = TAPS / 2;
const YTAPS: usize = 25;

pub struct Chroma {
    fsc: f64,
    /// e^(-jωk) for k past any segment's length.
    mix: Vec<C32>,
    h: Vec<f32>,
    /// The mixed segment split by phase: ph[p] holds samples p, p + DEC, ..., real then imaginary.
    ph: [(Vec<f32>, Vec<f32>); DEC],
    acc: (Vec<f32>, Vec<f32>),
    /// The burst, smoothed over lines, against the stream's own time base (the subcarrier runs on through each line).
    pub burst: C32,
}

pub struct Line {
    /// Luma for the segment's samples, valid from DELAY to the end less DELAY.
    pub y: Vec<f32>,
    /// U + jV in composite units, every DEC samples, the first at segment sample DELAY.
    pub uv: Vec<C32>,
}

/// About 3 dB down at 1.8 MHz and 17 dB at 3 MHz, with a null at fsc.
pub fn luma_filter(fsc: f64) -> Vec<f32> {
    let w = 2.0 * PI * fsc / FS;
    let notch = [1.0, -2.0 * w.cos(), 1.0];
    let g: f64 = notch.iter().sum();
    let lp = kaiser_sinc(YTAPS - 2, 3.0e6 / FS, 5.0);
    let mut h = vec![0f32; YTAPS];
    for (i, &a) in lp.iter().enumerate() {
        for (j, &b) in notch.iter().enumerate() {
            h[i + j] += a * (b / g) as f32;
        }
    }
    h
}

/// out[k] = Σ h[t] x[k + t - len/2], for k where that's inside x; the rest copied.
pub fn fir(x: &[f32], h: &[f32], out: &mut Vec<f32>) {
    let d = h.len() / 2;
    out.clear();
    out.extend_from_slice(x);
    if x.len() < h.len() {
        return;
    }
    // Tap by tap across all outputs, so the inner loop vectorises.
    let n = x.len() + 1 - h.len();
    let o = &mut out[d..d + n];
    o.fill(0.0);
    for (t, &c) in h.iter().enumerate() {
        for (v, &a) in o.iter_mut().zip(&x[t..t + n]) {
            *v += c * a;
        }
    }
}

impl Chroma {
    pub fn new(fsc: f64) -> Self {
        let w = 2.0 * PI * fsc / FS;
        let mix = (0..2048)
            .map(|k| {
                let p = -w * k as f64;
                C32::new(p.cos() as f32, p.sin() as f32)
            })
            .collect();
        Chroma { fsc, mix, h: kaiser_sinc(TAPS, 0.6e6 / FS, 5.0), ph: Default::default(), acc: (vec![], vec![]), burst: C32::new(0.0, 0.0) }
    }

    /// x: the segment, sign-corrected composite, whose first sample has stream index n0; burst: its range within x.
    /// Only uv is written: luma comes from luma_filter.
    pub fn line(&mut self, x: &[f32], n0: u64, burst: std::ops::Range<usize>, out: &mut Line) {
        let ph = -2.0 * PI * (self.fsc / FS * n0 as f64).fract();
        let r0 = C32::new(ph.cos() as f32, ph.sin() as f32);
        let n = x.len();
        for p in &mut self.ph {
            p.0.clear();
            p.1.clear();
        }
        let mut b = C32::new(0.0, 0.0);
        for (k, (&v, &m)) in x.iter().zip(&self.mix).enumerate() {
            let c = m * r0 * (2.0 * v);
            if burst.contains(&k) {
                b += c;
            }
            let p = &mut self.ph[k % DEC];
            p.0.push(c.re);
            p.1.push(c.im);
        }
        let b = b / burst.len() as f32;
        self.burst += (b - self.burst) * 0.3;
        // Burst sits on -U, so U + jV = -C conj(burst)/|burst|, C being V - jU.
        let rot = -self.burst.conj() / self.burst.norm().max(1e-9);
        let nd = (n - TAPS) / DEC + 1;
        // Output j is Σ h[t] x[DEC j + t]; tap t reads phase t % DEC from j + t / DEC, so each tap is a contiguous
        // run across all outputs and vectorises.
        let (ar, ai) = (&mut self.acc.0, &mut self.acc.1);
        ar.clear();
        ar.resize(nd, 0.0);
        ai.clear();
        ai.resize(nd, 0.0);
        for (t, &c) in self.h.iter().enumerate() {
            let (pr, pi) = &self.ph[t % DEC];
            let o = t / DEC;
            for ((r, i), (&xr, &xi)) in ar.iter_mut().zip(ai.iter_mut()).zip(pr[o..o + nd].iter().zip(&pi[o..o + nd])) {
                *r += c * xr;
                *i += c * xi;
            }
        }
        out.uv.clear();
        out.uv.extend(ar.iter().zip(ai.iter()).map(|(&r, &i)| C32::new(r, i) * rot));
    }
}
