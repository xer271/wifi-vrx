//! 40 → 27 MS/s, as digitalrx: remove a 2048-sample running mean, halve, then scipy's resample_poly(x, 27, 40). The
//! streaming Resampler also takes 20 MS/s (27/20), where the outer carriers past ±10 MHz are lost.

use num_complex::Complex32 as C32;
use std::f64::consts::PI;

const UP: usize = 27;
const DOWN: usize = 40;
const HALF: usize = 400;
const DC_HALF: isize = 1024;

fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    for k in 1..60 {
        let q = x / (2.0 * k as f64);
        term *= q * q;
        sum += term;
    }
    sum
}

/// firwin(801, 1/max(27, down), kaiser 5.0), unit DC gain, times 27.
fn taps(down: usize) -> Vec<f32> {
    let n = 2 * HALF + 1;
    let fc = 1.0 / UP.max(down) as f64;
    let b0 = bessel_i0(5.0);
    let h: Vec<f64> = (0..n)
        .map(|i| {
            let m = i as f64 - HALF as f64;
            let x = fc * m;
            let sinc = if m == 0.0 { 1.0 } else { (PI * x).sin() / (PI * x) };
            let r = 2.0 * i as f64 / (n - 1) as f64 - 1.0;
            fc * sinc * bessel_i0(5.0 * (1.0 - r * r).sqrt()) / b0
        })
        .collect();
    let sum: f64 = h.iter().sum();
    h.iter().map(|v| (v / sum * UP as f64) as f32).collect()
}

const L: usize = 8;

fn hsum(a: [f32; L]) -> f32 {
    let h: [f32; 4] = std::array::from_fn(|i| a[i] + a[i + 4]);
    (h[0] + h[2]) + (h[1] + h[3])
}

// Per phase p = (t + HALF) % UP, the taps in the order of ascending input index, zero-padded at the front to
// TAPS, a multiple of L.
const TAPS: usize = ((2 * HALF) / UP + 1).next_multiple_of(L);

fn phases(h: &[f32]) -> Vec<[f32; TAPS]> {
    (0..UP)
        .map(|p| {
            let np = (2 * HALF - p) / UP + 1;
            let mut tp = [0f32; TAPS];
            for q in 0..np {
                tp[TAPS - np + q] = h[p + UP * (np - 1 - q)];
            }
            tp
        })
        .collect()
}

/// One output: eight independent sums per component keep the FMA pipes busy instead of waiting on one chain.
#[inline(always)]
fn dot(sr: &[f32], si: &[f32], tp: &[f32; TAPS]) -> C32 {
    let (sr, si) = (&sr[..TAPS], &si[..TAPS]);
    let (mut ar, mut ai) = ([0f32; L], [0f32; L]);
    for c in 0..TAPS / L {
        for l in 0..L {
            ar[l] = sr[L * c + l].mul_add(tp[L * c + l], ar[l]);
            ai[l] = si[L * c + l].mul_add(tp[L * c + l], ai[l]);
        }
    }
    C32::new(hsum(ar), hsum(ai))
}

/// The same filter on a stream: raw samples in as they arrive, 27 MS/s out. The first DC_HALF inputs only prime the
/// running mean, so the output starts where the batch version stops reflecting at the start.
pub struct Resampler {
    phases: Vec<[f32; TAPS]>,
    down: usize,
    dc_half: usize,
    raw: Vec<C32>,
    /// Global index of raw[0], and of xr[0] and xi[0].
    r0: usize,
    x0: usize,
    xr: Vec<f32>,
    xi: Vec<f32>,
    /// The running sum of raw[k - DC_HALF..k + DC_HALF] for the next x index k; f64 keeps it exact indefinitely.
    dc: (f64, f64),
    k: usize,
    /// Next output index.
    pub m: usize,
}

impl Default for Resampler {
    fn default() -> Self {
        Self::new(40e6)
    }
}

impl Resampler {
    /// From `fs` = 40 or 20 MS/s.
    pub fn new(fs: f64) -> Self {
        let down = (fs / 1e6).round() as usize;
        assert!(down == 40 || down == 20, "Digital video input must be 40 or 20 MS/s, not {fs}");
        // The DC window keeps its 51 µs.
        let dc = DC_HALF as usize * down / DOWN;
        let m = (dc + TAPS - 1) * UP;
        Resampler {
            down,
            dc_half: dc,
            phases: phases(&taps(down)),
            raw: vec![],
            r0: 0,
            x0: dc,
            xr: vec![],
            xi: vec![],
            dc: (0.0, 0.0),
            k: 0,
            m: (m - HALF).div_ceil(down),
        }
    }

    /// Appends the outputs that `raw` completes to `out`.
    pub fn push(&mut self, raw: &[C32], out: &mut Vec<C32>) {
        let (dc, down) = (self.dc_half, self.down);
        let norm = (4 * dc) as f64;
        self.raw.extend_from_slice(raw);
        let end = self.r0 + self.raw.len();
        if self.k == 0 {
            if end < 2 * dc {
                return;
            }
            for v in &self.raw[..2 * dc] {
                self.dc.0 += v.re as f64;
                self.dc.1 += v.im as f64;
            }
            self.k = dc;
        }
        let todo = (end - dc).saturating_sub(self.k);
        let (raw, base) = (&self.raw[..], self.k - self.r0);
        let (mut sr, mut si) = self.dc;
        let n0 = self.xr.len();
        self.xr.resize(n0 + todo, 0.0);
        self.xi.resize(n0 + todo, 0.0);
        let (xr, xi) = (&mut self.xr[n0..], &mut self.xi[n0..]);
        let (lo, mid, hi) = (&raw[base - dc..base - dc + todo], &raw[base..base + todo], &raw[base + dc..base + dc + todo]);
        for j in 0..todo {
            xr[j] = mid[j].re * 0.5 - (sr / norm) as f32;
            xi[j] = mid[j].im * 0.5 - (si / norm) as f32;
            sr += hi[j].re as f64 - lo[j].re as f64;
            si += hi[j].im as f64 - lo[j].im as f64;
        }
        self.dc = (sr, si);
        self.k += todo;
        let xend = self.x0 + self.xr.len();
        let (xr, xi, x0) = (&self.xr[..], &self.xi[..], self.x0);
        let m0 = self.m;
        let mut m1 = m0;
        while (m1 * down + HALF) / UP < xend {
            m1 += 1;
        }
        let o0 = out.len();
        out.resize(o0 + (m1 - m0), C32::new(0.0, 0.0));
        for (m, o) in (m0..m1).zip(&mut out[o0..]) {
            let t = m * down;
            let i0 = (t + HALF) / UP + 1 - TAPS - x0;
            *o = dot(&xr[i0..i0 + TAPS], &xi[i0..i0 + TAPS], &self.phases[(t + HALF) % UP]);
        }
        let m = m1;
        self.m = m;
        // Compact only now and then: each drain moves what's kept.
        let keep_r = self.k - dc;
        if keep_r - self.r0 > 1 << 16 {
            self.raw.drain(..keep_r - self.r0);
            self.r0 = keep_r;
        }
        let keep_x = ((self.m * down + HALF) / UP + 1 - TAPS).min(xend);
        if keep_x - self.x0 > 1 << 16 {
            self.xr.drain(..keep_x - self.x0);
            self.xi.drain(..keep_x - self.x0);
            self.x0 = keep_x;
        }
    }
}

pub fn resample(raw: &[C32]) -> Vec<C32> {
    let n = raw.len();
    let refl = |k: isize| -> usize {
        if k < 0 {
            (-k - 1) as usize
        } else if k >= n as isize {
            2 * n - 1 - k as usize
        } else {
            k as usize
        }
    };
    let (mut xr, mut xi) = (vec![0f32; n], vec![0f32; n]);
    let mut s = C32::new(0.0, 0.0);
    for k in -DC_HALF..DC_HALF {
        s += raw[refl(k)];
    }
    let dc = DC_HALF as usize;
    for k in 0..n {
        xr[k] = raw[k].re * 0.5 - s.re / 4096.0;
        xi[k] = raw[k].im * 0.5 - s.im / 4096.0;
        // Only the ends reflect; the bounds checks and branches in refl cost more than the sum itself.
        s += if k >= dc && k + dc < n {
            raw[k + dc] - raw[k - dc]
        } else {
            let k = k as isize;
            raw[refl(k + DC_HALF)] - raw[refl(k - DC_HALF)]
        };
    }
    let h = taps(DOWN);
    let phases = phases(&h);
    let nout = (n * UP).div_ceil(DOWN);
    let mut y = vec![C32::new(0.0, 0.0); nout];
    let slow = |m: usize| -> C32 {
        let t = m * DOWN;
        let i1 = (t + HALF) / UP;
        let i0 = if t < HALF { 0 } else { (t - HALF).div_ceil(UP) };
        let mut acc = C32::new(0.0, 0.0);
        for i in i0..=i1.min(n - 1) {
            let tap = h[t + HALF - UP * i];
            acc.re += xr[i] * tap;
            acc.im += xi[i] * tap;
        }
        acc
    };
    // Outputs whose whole span lies inside the input run L lanes wide; the few at each end one by one.
    let first = ((TAPS - 1) * UP).saturating_sub(HALF).div_ceil(DOWN).max(HALF.div_ceil(DOWN));
    let mut last = first;
    while last < nout && (last * DOWN + HALF) / UP < n {
        last += 1;
    }
    for m in (0..first).chain(last..nout) {
        y[m] = slow(m);
    }
    for m in first..last {
        let t = m * DOWN;
        let i0 = (t + HALF) / UP + 1 - TAPS;
        y[m] = dot(&xr[i0..i0 + TAPS], &xi[i0..i0 + TAPS], &phases[(t + HALF) % UP]);
    }
    y
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_matches_batch() {
        let mut seed = 1u32;
        let mut rnd = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            ((seed >> 16) as i32 - 32768) as f32 / 256.0
        };
        let raw: Vec<C32> = (0..200_000).map(|_| C32::new(rnd(), rnd())).collect();
        let batch = resample(&raw);
        let mut rs = Resampler::new(40e6);
        let m0 = rs.m;
        let mut out = vec![];
        for chunk in raw.chunks(8191) {
            rs.push(chunk, &mut out);
        }
        assert!(out.len() > 100_000);
        for (i, v) in out.iter().enumerate() {
            let d = (*v - batch[m0 + i]).norm();
            assert!(d < 1e-3, "output {}: {} vs {}", m0 + i, v, batch[m0 + i]);
        }
    }
}
