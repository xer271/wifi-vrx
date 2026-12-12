//! Is there a digital video signal? Each OFDM symbol's cyclic prefix repeats its tail, so x[n]·conj(x[n + N]) summed over
//! a CP window and folded by the symbol period peaks at the CP's position. Works at any sample rate, including
//! 20 MS/s where most of the 23.4 MHz signal is filtered off, so a receiver can look for digital video before paying for
//! 40 MS/s.

use super::consts::{CP, FS, N, SYM};
use num_complex::Complex32 as C32;

/// The folded CP correlation's peak over its mean: about 1 on noise, an FM carrier or a tone.
pub fn cp_score(x: &[C32], fs: f64) -> f32 {
    let r = fs / FS;
    let lag = (N as f64 * r).round() as usize;
    let win = ((CP as f64 * r).round() as usize).max(1);
    let period = SYM as f64 * r;
    let width = period.ceil() as usize;
    if x.len() < lag + win + 2 * width {
        return 0.0;
    }
    let n = x.len() - lag;
    // Windowed sums of the lag product, as a running sum.
    let mut q = Vec::with_capacity(n - win);
    let mut s = C32::new(0.0, 0.0);
    for k in 0..n {
        s += x[k] * x[k + lag].conj();
        if k >= win {
            s -= x[k - win] * x[k - win + lag].conj();
        }
        if k + 1 >= win {
            q.push(s);
        }
    }
    let mut fold = vec![C32::new(0.0, 0.0); width];
    let mut k = 0;
    loop {
        let start = (k as f64 * period).round() as usize;
        if start + width > q.len() {
            break;
        }
        for (f, v) in fold.iter_mut().zip(&q[start..start + width]) {
            *f += v;
        }
        k += 1;
    }
    let mags: Vec<f32> = fold.iter().map(|v| v.norm()).collect();
    let mean = mags.iter().sum::<f32>() / width as f32;
    let peak = mags.iter().cloned().fold(0.0, f32::max);
    if mean > 0.0 { peak / mean } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pseudo-random OFDM-like signal: noise symbols, each with its tail copied in front as a CP.
    fn ofdm(symbols: usize, seed: &mut u32) -> Vec<C32> {
        let mut rnd = || {
            *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (*seed >> 8) as f32 / (1 << 24) as f32 - 0.5
        };
        let mut x = vec![];
        for _ in 0..symbols {
            let body: Vec<C32> = (0..N).map(|_| C32::new(rnd(), rnd())).collect();
            x.extend_from_slice(&body[N - CP..]);
            x.extend_from_slice(&body);
        }
        x
    }

    #[test]
    fn ofdm_scores_high_and_noise_low() {
        let mut seed = 1;
        let sig = ofdm(200, &mut seed);
        let noise: Vec<C32> = ofdm(200, &mut seed).chunks(SYM).flat_map(|c| c[CP..].to_vec()).collect();
        assert!(cp_score(&sig, FS) > 5.0);
        assert!(cp_score(&noise, FS) < 3.5);
    }
}
