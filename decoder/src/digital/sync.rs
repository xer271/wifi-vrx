//! Symbol timing, carrier offset and training runs, as digitalrx's cp_sync, whole_bin_cfo and
//! training_runs.

use super::consts::*;
use super::fft::Fft;
use num_complex::Complex32 as C32;
use std::f64::consts::PI;

/// CP timing and the fractional carrier offset: fold the CP correlation of every sample position onto
/// one symbol period and take the peak.
pub struct CpSync {
    /// Offset in the buffer of a CP start.
    pub start: usize,
    pub cfo: f64,
    /// The peak over the mean of the fold; near 1 with no signal.
    pub ratio: f32,
}

pub fn cp_sync(y: &[C32]) -> CpSync {
    let n = y.len() - CP + 1 - N;
    let mut fold = vec![0f32; SYM];
    let mut cnt = vec![0u32; SYM];
    let (mut s, mut e0, mut e1) = (C32::new(0.0, 0.0), 0f32, 0f32);
    for i in 0..n {
        if i % 1024 == 0 {
            s = C32::new(0.0, 0.0);
            e0 = 0.0;
            e1 = 0.0;
            for k in 0..CP {
                s += y[i + k] * y[i + k + N].conj();
                e0 += y[i + k].norm_sqr();
                e1 += y[i + k + N].norm_sqr();
            }
        } else {
            let (a, b) = (i - 1, i + CP - 1);
            s += y[b] * y[b + N].conj() - y[a] * y[a + N].conj();
            e0 += y[b].norm_sqr() - y[a].norm_sqr();
            e1 += y[b + N].norm_sqr() - y[a + N].norm_sqr();
        }
        fold[i % SYM] += mag(s) / (0.5 * (e0 + e1) + 1e-9);
        cnt[i % SYM] += 1;
    }
    let mut best = 0;
    let mut mean = 0f32;
    for k in 0..SYM {
        fold[k] /= cnt[k].max(1) as f32;
        mean += fold[k];
        if fold[k] > fold[best] {
            best = k;
        }
    }
    mean /= SYM as f32;
    let mut acc = C32::new(0.0, 0.0);
    for i in (best..n).step_by(SYM) {
        acc += cp_corr(&y[i..]);
    }
    CpSync { start: best, cfo: cfo_of(acc), ratio: fold[best] / mean }
}

/// The CP against its copy one FFT length on, for the symbol starting at w[0].
pub fn cp_corr(w: &[C32]) -> C32 {
    let mut acc = C32::new(0.0, 0.0);
    for k in 0..CP {
        acc += w[k] * w[k + N].conj();
    }
    acc
}

/// The fractional carrier offset that turns the CP by arg(acc) over one FFT length.
pub fn cfo_of(acc: C32) -> f64 {
    -(acc.im.atan2(acc.re) as f64) / (2.0 * PI) * FS / N as f64
}

/// Symbols to spectra at a given carrier offset.
pub struct Demod {
    pub cfo: f64,
    rot: Vec<C32>,
    back: Vec<C32>,
    fft: Fft,
}

impl Demod {
    pub fn new(cfo: f64) -> Self {
        let back = (0..N)
            .map(|i| {
                let a = 2.0 * PI * (i as f64 - 512.0) * FFT_BACK as f64 / N as f64;
                C32::new(a.cos() as f32, a.sin() as f32)
            })
            .collect();
        let mut d = Demod { cfo: 0.0, rot: vec![], back, fft: Fft::new() };
        d.set_cfo(cfo);
        d
    }

    pub fn set_cfo(&mut self, cfo: f64) {
        self.cfo = cfo;
        self.rot = (0..N)
            .map(|m| {
                let ph = -2.0 * PI * cfo * m as f64 / FS;
                C32::new(ph.cos() as f32, ph.sin() as f32)
            })
            .collect();
    }

    /// The fftshifted spectrum (index b + 512 is bin b) of the symbol whose CP starts at w[0]; s is that sample's
    /// stream index, for the carrier phase.
    pub fn symbol(&self, w: &[C32], s: u64, out: &mut [C32; N]) {
        let s0 = s + (CP - FFT_BACK) as u64;
        let ph = (-2.0 * PI * self.cfo * s0 as f64 / FS) % (2.0 * PI);
        let r0 = C32::new(ph.cos() as f32, ph.sin() as f32);
        let w = &w[CP - FFT_BACK..CP - FFT_BACK + N];
        let mut buf = [C32::new(0.0, 0.0); N];
        for m in 0..N {
            buf[m] = w[m] * (r0 * self.rot[m]);
        }
        self.fft.run(&mut buf);
        for i in 0..N {
            out[i] = buf[(i + 512) % N] * self.back[i];
        }
    }

    /// A whole-bin shift only moves the spectrum and turns every symbol by the same step, so one set of FFTs scores
    /// all seven candidates on the continual pilots. y[0] is a CP start at stream index s; returns the bins, and
    /// moves the carrier offset by them.
    pub fn whole_bins(&mut self, y: &[C32], s: u64) -> i32 {
        let nsym = (y.len().min(400 * SYM)) / SYM - 1;
        let mut cur = [C32::new(0.0, 0.0); N];
        let mut prev = [C32::new(0.0, 0.0); N];
        let mut acc = [C32::new(0.0, 0.0); 7];
        for t in 0..nsym {
            self.symbol(&y[t * SYM..], s + (t * SYM) as u64, &mut cur);
            if t > 0 {
                for k in -3..=3i32 {
                    for &p in &CONT {
                        acc[(k + 3) as usize] += cur[ix(p + k)] * prev[ix(p + k)].conj();
                    }
                }
            }
            prev = cur;
        }
        let best = (0..7).fold(0, |b, k| if acc[k].norm_sqr() > acc[b].norm_sqr() { k } else { b });
        let bins = best as i32 - 3;
        self.set_cfo(self.cfo + bins as f64 * FS / N as f64);
        bins
    }
}

/// A whole capture at once, as digitalrx.
pub struct Sync<'a> {
    pub y: &'a [C32],
    pub start: usize,
    pub cp_ratio: f32,
    pub whole_bins: i32,
    pub demod: Demod,
}

impl<'a> Sync<'a> {
    pub fn new(y: &'a [C32]) -> Self {
        let c = cp_sync(y);
        let mut demod = Demod::new(c.cfo);
        let whole_bins = demod.whole_bins(&y[c.start..], c.start as u64);
        Sync { y, start: c.start, cp_ratio: c.ratio, whole_bins, demod }
    }

    pub fn cfo(&self) -> f64 {
        self.demod.cfo
    }

    pub fn nsym(&self) -> usize {
        (self.y.len() - self.start) / SYM - 1
    }

    pub fn symbol(&self, k: usize, out: &mut [C32; N]) {
        let s = self.start + k * SYM;
        self.demod.symbol(&self.y[s..], s as u64, out);
    }

    /// Every symbol's spectrum, with the final carrier offset.
    pub fn spectra(&self) -> Vec<[C32; N]> {
        let mut out = vec![[C32::new(0.0, 0.0); N]; self.nsym()];
        for (k, sp) in out.iter_mut().enumerate() {
            self.symbol(k, sp);
        }
        out
    }
}

/// Training symbols repeat, so consecutive ones correlate across the active bins; data symbols don't.
pub fn coherence(prev: &[C32; N], cur: &[C32; N]) -> f32 {
    let (mut c, mut ea, mut eb) = (C32::new(0.0, 0.0), 0f32, 0f32);
    for b in -444..=444 {
        if !is_active(b) {
            continue;
        }
        let (a, bb) = (prev[ix(b)], cur[ix(b)]);
        c += bb * a.conj();
        ea += a.norm_sqr();
        eb += bb.norm_sqr();
    }
    mag(c) / (ea * eb).sqrt()
}

/// Runs of coherent training symbols as (first symbol, first symbol after): digitalrx's rule, coherence over 0.6 for at
/// least 10 symbols.
pub fn training_runs(spec: &[[C32; N]]) -> Vec<(usize, usize)> {
    let nsym = spec.len();
    let mut cs = vec![0f32; nsym.max(1)];
    for t in 1..nsym {
        cs[t - 1] = coherence(&spec[t - 1], &spec[t]);
    }
    let nc = nsym - 1;
    let mut runs = vec![];
    let mut t = 0;
    while t < nc && runs.len() < MAX_RUNS {
        if !(cs[t] > 0.6) {
            t += 1;
            continue;
        }
        let mut j = t;
        while j < nc && cs[j] > 0.6 {
            j += 1;
        }
        if j - t >= 10 {
            runs.push((t, j + 1));
        }
        t = j;
    }
    runs
}
