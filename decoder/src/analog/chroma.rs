//! NTSC colour for one line: demodulate against the subcarrier, take the burst's phase and amplitude, low-pass to
//! U and V, and subtract the re-modulated chroma from the composite to leave luma.

use super::demod::{FS, kaiser_sinc};
use num_complex::Complex32 as C32;
use std::f64::consts::PI;

/// Chroma is computed every DEC samples (5 MS/s); its band is about ±1.3 MHz.
pub const DEC: usize = 4;
const TAPS: usize = 33;
pub const DELAY: usize = TAPS / 2;

pub struct Chroma {
    fsc: f64,
    /// e^(-jωk) for k past any segment's length.
    mix: Vec<C32>,
    h: Vec<f32>,
    b: Vec<C32>,
    /// The burst, smoothed over lines, against the stream's own time base (the subcarrier runs on through each line).
    pub burst: C32,
}

pub struct Line {
    /// Composite less chroma, for the segment's samples.
    pub y: Vec<f32>,
    /// U + jV in composite units, every DEC samples, the first at segment sample DELAY.
    pub uv: Vec<C32>,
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
        Chroma { fsc, mix, h: kaiser_sinc(TAPS, 1.3e6 / FS, 5.0), b: vec![], burst: C32::new(0.0, 0.0) }
    }

    /// x: the segment, sign-corrected composite, whose first sample has stream index n0; burst: its range within x.
    pub fn line(&mut self, x: &[f32], n0: u64, burst: std::ops::Range<usize>, out: &mut Line) {
        let ph = -2.0 * PI * (self.fsc / FS * n0 as f64).fract();
        let r0 = C32::new(ph.cos() as f32, ph.sin() as f32);
        let n = x.len();
        self.b.clear();
        self.b.extend(x.iter().zip(&self.mix).map(|(&v, &m)| m * r0 * (2.0 * v)));
        let bl = burst.len() as f32;
        let b: C32 = self.b[burst].iter().sum::<C32>() / bl;
        self.burst += (b - self.burst) * 0.3;
        // Burst sits on -U, so U + jV = -C conj(burst)/|burst|, C being V - jU.
        let rot = -self.burst.conj() / self.burst.norm().max(1e-9);
        let nd = (n - TAPS) / DEC + 1;
        out.uv.clear();
        out.uv.extend((0..nd).map(|j| {
            let w = &self.b[DEC * j..DEC * j + TAPS];
            let c: C32 = w.iter().zip(&self.h).map(|(v, &t)| v * t).sum();
            c * rot
        }));
        // Back to C (undo rot) and re-modulate: chroma = Re(C e^(jωk)).
        let unrot = rot.conj() / rot.norm_sqr();
        out.y.clear();
        out.y.extend_from_slice(x);
        let last = DELAY + DEC * (nd - 1);
        for k in DELAY..last {
            let j = (k - DELAY) / DEC;
            let f = ((k - DELAY) % DEC) as f32 / DEC as f32;
            let c = (out.uv[j] * (1.0 - f) + out.uv[j + 1] * f) * unrot;
            out.y[k] -= (c * (self.mix[k] * r0).conj()).re;
        }
    }
}
