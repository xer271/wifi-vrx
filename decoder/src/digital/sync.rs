//! Symbol timing, carrier offset and training runs, as digitalrx's cp_sync, whole_bin_cfo and
//! training_runs.

use super::consts::*;
use super::fft::Fft;
use num_complex::Complex32 as C32;
use std::f64::consts::PI;

pub struct Sync<'a> {
    pub y: &'a [C32],
    pub start: usize,
    pub cfo: f64,
    pub cp_ratio: f32,
    pub whole_bins: i32,
    rot: Vec<C32>,
    back: Vec<C32>,
    fft: Fft,
}

impl<'a> Sync<'a> {
    pub fn new(y: &'a [C32]) -> Self {
        let back = (0..N)
            .map(|i| {
                let a = 2.0 * PI * (i as f64 - 512.0) * FFT_BACK as f64 / N as f64;
                C32::new(a.cos() as f32, a.sin() as f32)
            })
            .collect();
        let mut s = Sync { y, start: 0, cfo: 0.0, cp_ratio: 0.0, whole_bins: 0, rot: vec![], back, fft: Fft::new() };
        s.cp_sync();
        s.set_cfo(s.cfo);
        s.whole_bin_cfo();
        s
    }

    pub fn nsym(&self) -> usize {
        (self.y.len() - self.start) / SYM - 1
    }

    fn cp_sync(&mut self) {
        let y = self.y;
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
            fold[i % SYM] += s.norm() / (0.5 * (e0 + e1) + 1e-9);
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
            for k in 0..CP {
                acc += y[i + k] * y[i + k + N].conj();
            }
        }
        self.start = best;
        self.cfo = -(acc.im.atan2(acc.re) as f64) / (2.0 * PI) * FS / N as f64;
        self.cp_ratio = fold[best] / mean;
    }

    fn set_cfo(&mut self, cfo: f64) {
        self.cfo = cfo;
        self.rot = (0..N)
            .map(|m| {
                let ph = -2.0 * PI * cfo * m as f64 / FS;
                C32::new(ph.cos() as f32, ph.sin() as f32)
            })
            .collect();
    }

    /// Symbol k's spectrum, fftshifted (index b + 512 is bin b).
    pub fn symbol(&self, k: usize, out: &mut [C32; N]) {
        let s = self.start + k * SYM + CP - FFT_BACK;
        let ph = (-2.0 * PI * self.cfo * s as f64 / FS) % (2.0 * PI);
        let r0 = C32::new(ph.cos() as f32, ph.sin() as f32);
        let mut buf = [C32::new(0.0, 0.0); N];
        for m in 0..N {
            buf[m] = self.y[s + m] * (r0 * self.rot[m]);
        }
        self.fft.run(&mut buf);
        for i in 0..N {
            out[i] = buf[(i + 512) % N] * self.back[i];
        }
    }

    /// A whole-bin shift only moves the spectrum and turns every symbol by the same step, so one set of FFTs
    /// scores all seven candidates on the continual pilots.
    fn whole_bin_cfo(&mut self) {
        let l = self.y.len().min(400 * SYM);
        let nsym = (l - self.start) / SYM - 1;
        let mut cur = [C32::new(0.0, 0.0); N];
        let mut prev = [C32::new(0.0, 0.0); N];
        let mut acc = [C32::new(0.0, 0.0); 7];
        for t in 0..nsym {
            self.symbol(t, &mut cur);
            if t > 0 {
                for k in -3..=3i32 {
                    for &p in &CONT {
                        acc[(k + 3) as usize] += cur[ix(p + k)] * prev[ix(p + k)].conj();
                    }
                }
            }
            prev = cur;
        }
        let best = (0..7).fold(0, |b, k| if acc[k].norm() > acc[b].norm() { k } else { b });
        self.whole_bins = best as i32 - 3;
        self.set_cfo(self.cfo + self.whole_bins as f64 * FS / N as f64);
    }

    /// Runs of coherent training symbols as (first symbol, first symbol after): digitalrx's rule, coherence over 0.6
    /// for at least 10 symbols.
    pub fn training_runs(&self) -> Vec<(usize, usize)> {
        let nsym = self.nsym();
        let mut cs = vec![0f32; nsym.max(1)];
        let mut cur = [C32::new(0.0, 0.0); N];
        let mut prev = [C32::new(0.0, 0.0); N];
        for t in 0..nsym {
            self.symbol(t, &mut cur);
            if t > 0 {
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
                cs[t - 1] = c.norm() / (ea * eb).sqrt();
            }
            prev = cur;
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
}
