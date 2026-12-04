use super::consts::N;
use num_complex::Complex32 as C32;
use rustfft::{Fft as _, FftPlanner};
use std::cell::RefCell;
use std::sync::Arc;

/// Forward 1024-point DFT, numpy's sign convention (rustfft, NEON on Apple silicon).
pub struct Fft {
    plan: Arc<dyn rustfft::Fft<f32>>,
}

thread_local! {
    static SCRATCH: RefCell<Vec<C32>> = const { RefCell::new(Vec::new()) };
}

impl Fft {
    pub fn new() -> Self {
        Fft { plan: FftPlanner::new().plan_fft_forward(N) }
    }

    pub fn run(&self, x: &mut [C32; N]) {
        SCRATCH.with_borrow_mut(|s| {
            s.resize(self.plan.get_inplace_scratch_len(), C32::new(0.0, 0.0));
            self.plan.process_with_scratch(x, s);
        });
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
    use std::f64::consts::PI;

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
