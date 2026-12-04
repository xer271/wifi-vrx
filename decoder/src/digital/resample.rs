//! 40 → 27 MS/s, as digitalrx: remove a 2048-sample running mean, halve, then scipy's resample_poly(x, 27, 40).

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

/// firwin(801, 1/40, kaiser 5.0), unit DC gain, times 27.
fn taps() -> Vec<f32> {
    let n = 2 * HALF + 1;
    let fc = 1.0 / DOWN as f64;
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
    for k in 0..n {
        xr[k] = raw[k].re * 0.5 - s.re / 4096.0;
        xi[k] = raw[k].im * 0.5 - s.im / 4096.0;
        let k = k as isize;
        s += raw[refl(k + DC_HALF)] - raw[refl(k - DC_HALF)];
    }
    let h = taps();
    // Per phase p = (t + HALF) % UP, the taps in the order of ascending input index, zero-padded at the front to
    // TAPS, a multiple of 4, so each sum runs four lanes wide.
    const TAPS: usize = ((2 * HALF) / UP + 1).next_multiple_of(4);
    let phases: Vec<[f32; TAPS]> = (0..UP)
        .map(|p| {
            let np = (2 * HALF - p) / UP + 1;
            let mut tp = [0f32; TAPS];
            for q in 0..np {
                tp[TAPS - np + q] = h[p + UP * (np - 1 - q)];
            }
            tp
        })
        .collect();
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
    // Outputs whose whole span lies inside the input go four at a time; the few at each end one by one.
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
        let tp = &phases[(t + HALF) % UP];
        let (sr, si) = (&xr[i0..i0 + TAPS], &xi[i0..i0 + TAPS]);
        let (mut ar, mut ai) = ([0f32; 4], [0f32; 4]);
        for c in 0..TAPS / 4 {
            for l in 0..4 {
                ar[l] += sr[4 * c + l] * tp[4 * c + l];
                ai[l] += si[4 * c + l] * tp[4 * c + l];
            }
        }
        y[m] = C32::new((ar[0] + ar[1]) + (ar[2] + ar[3]), (ai[0] + ai[1]) + (ai[2] + ai[3]));
    }
    let m = last;
    for mm in m..last {
        y[mm] = slow(mm);
    }
    y
}
