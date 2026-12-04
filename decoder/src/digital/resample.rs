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
    let mut x = vec![C32::new(0.0, 0.0); n];
    let mut s = C32::new(0.0, 0.0);
    for k in -DC_HALF..DC_HALF {
        s += raw[refl(k)];
    }
    for k in 0..n {
        x[k] = raw[k] * 0.5 - s / 4096.0;
        let k = k as isize;
        s += raw[refl(k + DC_HALF)] - raw[refl(k - DC_HALF)];
    }
    let h = taps();
    let nout = (n * UP).div_ceil(DOWN);
    let mut y = Vec::with_capacity(nout);
    for m in 0..nout {
        let t = m * DOWN;
        let i0 = if t < HALF { 0 } else { (t - HALF).div_ceil(UP) };
        let i1 = ((t + HALF) / UP).min(n - 1);
        let mut acc = C32::new(0.0, 0.0);
        for i in i0..=i1 {
            acc += x[i] * h[t + HALF - UP * i];
        }
        y.push(acc);
    }
    y
}
