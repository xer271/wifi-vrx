//! IQ to composite video: DC removal, a halfband to 20 MS/s when the input is 40, the FM discriminator, and a
//! low-pass that keeps the video and drops the audio subcarriers (6.0-6.5 MHz).

use num_complex::Complex32 as C32;
use std::f64::consts::PI;

pub const FS: f64 = 20e6;
const HB: usize = 23;
const LP: usize = 25;
/// Video stops at 4.2 MHz (NTSC) to 5 MHz (PAL); the sound carriers start at 6 MHz.
const LP_CUT: f64 = 4.6e6;

fn kaiser_sinc(n: usize, fc: f64, beta: f64) -> Vec<f32> {
    let i0 = |x: f64| {
        let (mut s, mut t) = (1.0, 1.0);
        for k in 1..40 {
            t *= (x / (2.0 * k as f64)).powi(2);
            s += t;
        }
        s
    };
    let h: Vec<f64> = (0..n)
        .map(|i| {
            let m = i as f64 - (n - 1) as f64 / 2.0;
            let sinc = if m == 0.0 { 2.0 * fc } else { (2.0 * PI * fc * m).sin() / (PI * m) };
            let r = 2.0 * i as f64 / (n - 1) as f64 - 1.0;
            sinc * i0(beta * (1.0 - r * r).sqrt()) / i0(beta)
        })
        .collect();
    let s: f64 = h.iter().sum();
    h.iter().map(|v| (v / s) as f32).collect()
}

/// atan2 to about 1e-5 rad, branch-free so the loop vectorises.
#[inline(always)]
fn atan2(y: f32, x: f32) -> f32 {
    let (ax, ay) = (x.abs(), y.abs());
    let swap = ay > ax;
    let (n, d) = if swap { (ax, ay) } else { (ay, ax) };
    let t = n / d.max(1e-30);
    let t2 = t * t;
    let p = t * (0.99997726 + t2 * (-0.33262347 + t2 * (0.19354346 + t2 * (-0.11643287 + t2 * (0.05265332 + t2 * -0.01172120)))));
    let p = if swap { std::f32::consts::FRAC_PI_2 - p } else { p };
    let p = if x < 0.0 { std::f32::consts::PI - p } else { p };
    if y < 0.0 { -p } else { p }
}

pub struct Demod {
    decimate: bool,
    hb: Vec<f32>,
    lp: Vec<f32>,
    dc: C32,
    /// Input not yet through the halfband, and its parity; discriminator output not yet through the low-pass.
    x: Vec<C32>,
    f: Vec<f32>,
    prev: C32,
}

impl Demod {
    /// fs_in: 20e6, or 40e6 (halved first).
    pub fn new(fs_in: f64) -> Self {
        Demod {
            decimate: fs_in > 30e6,
            hb: kaiser_sinc(HB, 0.25, 7.0),
            lp: kaiser_sinc(LP, LP_CUT / FS, 6.0),
            dc: C32::new(0.0, 0.0),
            x: vec![],
            f: vec![0.0; LP - 1],
            prev: C32::new(1.0, 0.0),
        }
    }

    /// Appends the discriminator output, in MHz at 20 MS/s, for the samples `raw` completes.
    pub fn push(&mut self, raw: &[C32], out: &mut Vec<f32>) {
        if raw.is_empty() {
            return;
        }
        // The front end's DC offset moves slowly; follow it block by block.
        let mean = raw.iter().sum::<C32>() / raw.len() as f32;
        let a = (raw.len() as f32 / 65536.0).min(1.0);
        self.dc += (mean - self.dc) * a;
        let dc = self.dc;
        let z: Vec<C32> = if self.decimate {
            self.x.extend(raw.iter().map(|v| v - dc));
            let n = (self.x.len() - (HB - 1)) / 2;
            let h = &self.hb;
            let y = (0..n)
                .map(|m| {
                    let w = &self.x[2 * m..2 * m + HB];
                    // Odd taps (but the centre) are zero in a halfband.
                    let mut acc = w[HB / 2] * h[HB / 2];
                    for k in (0..HB / 2).step_by(2) {
                        acc += (w[k] + w[HB - 1 - k]) * h[k];
                    }
                    acc
                })
                .collect();
            self.x.drain(..2 * n);
            y
        } else {
            raw.iter().map(|v| v - dc).collect()
        };
        let base = self.f.len();
        self.f.reserve(z.len());
        let k = 1.0 / (2.0 * std::f32::consts::PI) * (FS / 1e6) as f32;
        let mut prev = self.prev;
        for &v in &z {
            let d = v * prev.conj();
            self.f.push(atan2(d.im, d.re) * k);
            prev = v;
        }
        self.prev = prev;
        let n = self.f.len() - base;
        out.reserve(n);
        let lp = &self.lp;
        for m in 0..n {
            let w = &self.f[m..m + LP];
            let mut acc = [0f32; 4];
            for c in 0..LP / 4 {
                for l in 0..4 {
                    acc[l] = w[4 * c + l].mul_add(lp[4 * c + l], acc[l]);
                }
            }
            let mut s = (acc[0] + acc[1]) + (acc[2] + acc[3]);
            for j in LP / 4 * 4..LP {
                s = w[j].mul_add(lp[j], s);
            }
            out.push(s);
        }
        self.f.drain(..n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atan2_matches_std() {
        for i in 0..1000 {
            let a = i as f32 * 0.0123 - 6.0;
            let (y, x) = (a.sin() * 3.0, a.cos() * 3.0);
            assert!((atan2(y, x) - y.atan2(x)).abs() < 2e-5, "{a}");
        }
    }

    #[test]
    fn tone_reads_its_frequency() {
        let f0 = 1.5e6;
        let raw: Vec<C32> = (0..40_000)
            .map(|n| {
                let p = 2.0 * PI * f0 * n as f64 / 40e6;
                C32::new(p.cos() as f32 * 50.0, p.sin() as f32 * 50.0)
            })
            .collect();
        let mut d = Demod::new(40e6);
        let mut out = vec![];
        for c in raw.chunks(4096) {
            d.push(c, &mut out);
        }
        assert!(out.len() > 19_000);
        assert!(out[1000..].iter().all(|v| (v - 1.5).abs() < 1e-3), "{}", out[1000]);
    }
}
