//! Rewrites an `.aviq` capture to compare capture rates: `--up` doubles a 10 MS/s capture to 20 MS/s so the 20 MS/s
//! demod can take it, and `--window LO,HI` keeps only LO to HI MHz about the carrier of a 20 MS/s capture, as an ideal
//! 10 MS/s capture there would.
use std::f64::consts::PI;
use std::io::{BufWriter, Write};
use wvrx::aviq::{read_frame, write_frame};

type C32 = num_complex::Complex32;

/// A Blackman-windowed sinc low-pass with its cutoff in cycles per sample, at unity gain.
fn lowpass(taps: usize, cutoff: f64) -> Vec<f32> {
    let m = (taps - 1) as f64;
    let h: Vec<f64> = (0..taps)
        .map(|i| {
            let x = i as f64 - m / 2.0;
            let sinc = if x == 0.0 { 2.0 * cutoff } else { (2.0 * PI * cutoff * x).sin() / (PI * x) };
            let w = 0.42 - 0.5 * (2.0 * PI * i as f64 / m).cos() + 0.08 * (4.0 * PI * i as f64 / m).cos();
            sinc * w
        })
        .collect();
    let sum: f64 = h.iter().sum();
    h.iter().map(|v| (v / sum) as f32).collect()
}

fn filter(x: &[C32], h: &[f32]) -> Vec<C32> {
    let d = h.len() / 2;
    (0..x.len())
        .map(|n| {
            let mut acc = C32::new(0.0, 0.0);
            for (k, &c) in h.iter().enumerate() {
                if let Some(v) = (n + d).checked_sub(k).and_then(|i| x.get(i)) {
                    acc += v * c;
                }
            }
            acc
        })
        .collect()
}

fn mix(x: &mut [C32], hz: f64, fs: f64) {
    for (n, v) in x.iter_mut().enumerate() {
        let p = -2.0 * PI * hz * n as f64 / fs;
        *v *= C32::new(p.cos() as f32, p.sin() as f32);
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let usage = || -> ! {
        eprintln!("usage: wvrx-aviq-rate IN.aviq OUT.aviq --up | --window LO,HI");
        std::process::exit(2)
    };
    if a.len() < 3 {
        usage();
    }
    let bytes = std::fs::read(&a[0]).unwrap();
    let (mut rd, mut iq, mut raw) = (&bytes[..], vec![], vec![]);
    let (mut heads, mut all) = (vec![], vec![]);
    while let Some(h) = read_frame(&mut rd, &mut iq, &mut raw).unwrap() {
        all.extend_from_slice(&iq);
        heads.push(h);
    }
    let fs = heads[0].fs;
    let shift = heads[0].shift_hz;
    let (out, up) = match a[2].as_str() {
        "--up" => {
            let mut z = vec![C32::new(0.0, 0.0); 2 * all.len()];
            for (i, v) in all.iter().enumerate() {
                z[2 * i] = v * 2.0;
            }
            // The chip's own filter already holds the band inside ±5 MHz; this only removes the zero-stuffing image.
            (filter(&z, &lowpass(127, 0.24)), 2)
        }
        "--window" => {
            let w: Vec<f64> = a.get(3).unwrap_or_else(|| usage()).split(',').map(|v| v.parse().unwrap()).collect();
            // The carrier sits at shift_hz in the raw samples, whose 0 Hz is the hardware centre.
            let mid = shift + (w[0] + w[1]) / 2.0 * 1e6;
            let half = (w[1] - w[0]) / 2.0 * 1e6;
            mix(&mut all, mid, fs);
            let mut y = filter(&all, &lowpass(255, 0.92 * half / fs));
            mix(&mut y, -mid, fs);
            (y, 1)
        }
        _ => usage(),
    };
    let mut w = BufWriter::new(std::fs::File::create(&a[1]).unwrap());
    let mut at = 0;
    for h in &heads {
        let n = h.samples as usize * up;
        let mut h2 = *h;
        h2.fs = fs * up as f64;
        write_frame(&mut w, &h2, &out[at..at + n]).unwrap();
        at += n;
    }
    w.flush().unwrap();
}
