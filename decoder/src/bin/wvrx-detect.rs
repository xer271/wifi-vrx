//! Digital video detector scores for captures, at 40 MS/s and halved to 20 MS/s as the adapter would run for analog.
//!
//!   wvrx-detect CAPTURE.bin ... [--snr DB]

use wvrx::analog::demod::Halfband;
use wvrx::digital::detect::cp_score;
use num_complex::Complex32 as C32;

/// Symbols per score: about 12 ms of signal, what the live decoder looks at each time.
const SYMBOLS: f64 = 300.0;

fn main() {
    let mut paths = vec![];
    let mut snr = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--snr" {
            snr = args.next().and_then(|v| v.parse::<f32>().ok());
        } else {
            paths.push(a);
        }
    }
    for p in paths {
        let mut raw = wvrx::iq::read(std::path::Path::new(&p)).unwrap_or_else(|e| panic!("{p}: {e}"));
        if let Some(db) = snr {
            add_noise(&mut raw, db);
        }
        let mut half = vec![];
        Halfband::new().push(&raw, &mut half);
        let block = |fs: f64| (SYMBOLS * wvrx::digital::consts::SYM as f64 * fs / wvrx::digital::consts::FS) as usize;
        let scores = |x: &[C32], fs: f64| -> Vec<f32> { x.chunks(block(fs)).map(|c| cp_score(c, fs)).collect() };
        let s40 = scores(&raw, 40e6);
        let s20 = scores(&half, 20e6);
        let stat = |s: &[f32]| {
            let mut v = s.to_vec();
            v.sort_by(f32::total_cmp);
            (v[0], v[v.len() / 2], v[v.len() - 1])
        };
        let (a, b, c) = stat(&s40);
        let (d, e, f) = stat(&s20);
        println!("{p}: 40 MS/s min {a:.2} median {b:.2} max {c:.2} | 20 MS/s min {d:.2} median {e:.2} max {f:.2}");
    }
}

/// Gaussian noise at `db` below the capture's own power.
fn add_noise(x: &mut [C32], db: f32) {
    let p = x.iter().map(|v| v.norm_sqr()).sum::<f32>() / x.len() as f32;
    let sd = (p / 10f32.powf(db / 10.0) / 2.0).sqrt();
    let mut seed = 12345u64;
    let mut u = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((seed >> 11) as f64 / (1u64 << 53) as f64).max(1e-12)
    };
    for v in x {
        let (a, b) = (u(), u());
        let r = (-2.0 * a.ln()).sqrt() as f32 * sd;
        let t = (2.0 * std::f64::consts::PI * b) as f32;
        *v += C32::new(r * t.cos(), r * t.sin());
    }
}
