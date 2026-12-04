use super::consts::N;
use num_complex::Complex32 as C32;
use std::f64::consts::PI;

/// Forward 1024-point DFT, numpy's sign convention. Plain radix-2 for now.
pub struct Fft {
    tw: Vec<C32>,
    rev: Vec<u16>,
}

impl Fft {
    pub fn new() -> Self {
        let tw = (0..N / 2)
            .map(|k| {
                let a = -2.0 * PI * k as f64 / N as f64;
                C32::new(a.cos() as f32, a.sin() as f32)
            })
            .collect();
        let bits = N.trailing_zeros();
        let rev = (0..N).map(|i| (i.reverse_bits() >> (usize::BITS - bits)) as u16).collect();
        Fft { tw, rev }
    }

    pub fn run(&self, x: &mut [C32; N]) {
        for i in 0..N {
            let r = self.rev[i] as usize;
            if i < r {
                x.swap(i, r);
            }
        }
        let mut len = 2;
        while len <= N {
            let half = len / 2;
            let step = N / len;
            for i in (0..N).step_by(len) {
                for j in 0..half {
                    let t = x[i + j + half] * self.tw[j * step];
                    x[i + j + half] = x[i + j] - t;
                    x[i + j] += t;
                }
            }
            len <<= 1;
        }
    }
}

impl Default for Fft {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tone_lands_in_its_bin() {
        let mut x = [C32::new(0.0, 0.0); N];
        for (m, v) in x.iter_mut().enumerate() {
            let a = 2.0 * PI * 5.0 * m as f64 / N as f64;
            *v = C32::new(a.cos() as f32, a.sin() as f32);
        }
        Fft::new().run(&mut x);
        assert!((x[5].re - N as f32).abs() < 1e-2);
        assert!(x.iter().enumerate().filter(|(i, _)| *i != 5).all(|(_, v)| v.norm() < 1e-2));
    }
}
