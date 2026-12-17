//! NTSC colour for one line, from the line comb's chroma (half the difference from the line before, where luma
//! cancels and chroma adds): demodulated against the subcarrier, then kept to about ±0.5 MHz for the picture, since
//! FM noise rises with frequency, and to ±1.3 MHz re-modulated for taking chroma out of luma.

use super::demod::{Rate, kaiser_sinc};
use num_complex::Complex32 as C32;
use std::f64::consts::PI;

/// Chroma is computed every dec samples (5 MS/s). Filter lengths keep their span in time at any rate.
pub fn dec(r: Rate) -> usize {
    4 / r.decim
}

fn taps(r: Rate) -> usize {
    64 / r.decim | 1
}

pub fn delay(r: Rate) -> usize {
    taps(r) / 2
}

fn wtaps(r: Rate) -> usize {
    32 / r.decim | 1
}

fn ytaps(r: Rate) -> usize {
    24 / r.decim | 1
}

pub struct Chroma {
    fsc: f64,
    fs: f64,
    dec: usize,
    taps: usize,
    wtaps: usize,
    /// e^(-jωk) for k past any segment's length.
    mix: Vec<C32>,
    h: Vec<f32>,
    hw: Vec<f32>,
    /// The mixed segment split by phase: ph[p] holds samples p, p + dec, ..., real then imaginary.
    ph: Vec<(Vec<f32>, Vec<f32>)>,
    acc: (Vec<f32>, Vec<f32>),
    wide: Vec<C32>,
    /// The burst, smoothed over lines, against the stream's own time base (the subcarrier runs on through each line).
    pub burst: C32,
}

pub struct Line {
    /// Luma for the segment's samples, valid from delay to the end less delay.
    pub y: Vec<f32>,
    /// U + jV in composite units, every dec samples, the first at segment sample delay.
    pub uv: Vec<C32>,
    /// The chroma band (±1.3 MHz around the subcarrier) of each segment sample, zero outside wdelay..len - wdelay.
    pub band: Vec<f32>,
}

/// About 3 dB down at 1.8 MHz and 17 dB at 3 MHz, with a null at fsc: what the comb leaves of chroma, and the FM
/// noise that rises toward it.
pub fn luma_filter(fsc: f64, r: Rate) -> Vec<f32> {
    let fs = r.fs();
    let w = 2.0 * PI * fsc / fs;
    let notch = [1.0, -2.0 * w.cos(), 1.0];
    let g: f64 = notch.iter().sum();
    let lp = kaiser_sinc(ytaps(r) - 2, 3.0e6 / fs, 5.0);
    let mut h = vec![0f32; ytaps(r)];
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
    pub fn new(fsc: f64, r: Rate) -> Self {
        let fs = r.fs();
        let w = 2.0 * PI * fsc / fs;
        let mix = (0..2048)
            .map(|k| {
                let p = -w * k as f64;
                C32::new(p.cos() as f32, p.sin() as f32)
            })
            .collect();
        let (dec, taps, wtaps) = (dec(r), taps(r), wtaps(r));
        Chroma {
            fsc,
            fs,
            dec,
            taps,
            wtaps,
            mix,
            h: kaiser_sinc(taps, 0.6e6 / fs, 5.0),
            hw: kaiser_sinc(wtaps, 1.3e6 / fs, 5.0),
            wide: vec![],
            ph: vec![(vec![], vec![]); dec],
            acc: (vec![], vec![]),
            burst: C32::new(0.0, 0.0),
        }
    }

    /// x: the comb's chroma for a segment whose first sample has stream index n0; burst: its range within x. Writes
    /// out.uv and out.band.
    pub fn line(&mut self, x: &[f32], n0: u64, burst: std::ops::Range<usize>, out: &mut Line) {
        let (dec, wdelay) = (self.dec, self.wtaps / 2);
        let ph = -2.0 * PI * (self.fsc / self.fs * n0 as f64).fract();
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
            let p = &mut self.ph[k % dec];
            p.0.push(c.re);
            p.1.push(c.im);
        }
        let b = b / burst.len() as f32;
        self.burst += (b - self.burst) * 0.3;
        // Burst sits on -U, so U + jV = -C conj(burst)/|burst|, C being V - jU.
        let rot = -self.burst.conj() / self.burst.norm().max(1e-9);
        let nd = (n - self.taps) / dec + 1;
        decimate(&self.ph, &self.h, nd, &mut self.acc);
        out.uv.clear();
        out.uv.extend(self.acc.0.iter().zip(&self.acc.1).map(|(&r, &i)| C32::new(r, i) * rot));
        // The wide band, re-modulated: chroma = Re(C e^(jωk)), C interpolated between grid points.
        let nw = (n - self.wtaps) / dec + 1;
        decimate(&self.ph, &self.hw, nw, &mut self.acc);
        self.wide.clear();
        self.wide.extend(self.acc.0.iter().zip(&self.acc.1).map(|(&r, &i)| C32::new(r, i)));
        out.band.clear();
        out.band.resize(n, 0.0);
        for k in wdelay..wdelay + dec * (nw - 1) {
            let j = (k - wdelay) / dec;
            let f = ((k - wdelay) % dec) as f32 / dec as f32;
            let c = self.wide[j] * (1.0 - f) + self.wide[j + 1] * f;
            out.band[k] = (c * (self.mix[k] * r0).conj()).re;
        }
    }
}

/// Output j is Σ h[t] x[dec j + t], with x split by phase into ph.len() = dec; tap t reads phase t % dec from j + t / dec,
/// so each tap is a contiguous run across all outputs and vectorises.
fn decimate(ph: &[(Vec<f32>, Vec<f32>)], h: &[f32], nd: usize, acc: &mut (Vec<f32>, Vec<f32>)) {
    let dec = ph.len();
    let (ar, ai) = (&mut acc.0, &mut acc.1);
    ar.clear();
    ar.resize(nd, 0.0);
    ai.clear();
    ai.resize(nd, 0.0);
    for (t, &c) in h.iter().enumerate() {
        let (pr, pi) = &ph[t % dec];
        let o = t / dec;
        for ((r, i), (&xr, &xi)) in ar.iter_mut().zip(ai.iter_mut()).zip(pr[o..o + nd].iter().zip(&pi[o..o + nd])) {
            *r += c * xr;
            *i += c * xi;
        }
    }
}
