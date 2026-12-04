pub const FS: f64 = 27e6;
pub const N: usize = 1024;
pub const CP: usize = 32;
pub const SYM: usize = N + CP;
/// The FFT window starts this many samples into the cyclic prefix.
pub const FFT_BACK: usize = 8;
pub const MAX_RUNS: usize = 16;

pub const CONT: [i32; 24] = [
    -444, -400, -360, -312, -280, -240, -224, -200, -168, -136, -96, -56, 56, 104, 128, 160, 184, 216, 264, 280, 312,
    364, 404, 444,
];
pub const CONT_VALUE: [f32; 24] = [
    -1., 1., -1., -1., -1., 1., 1., 1., 1., 1., -1., -1., -1., 1., 1., 1., 1., -1., 1., 1., -1., -1., -1., 1.,
];

pub fn is_active(b: i32) -> bool {
    (-444..=444).contains(&b) && !(-7..=3).contains(&b)
}

/// Index of bin `b` in an fftshifted spectrum.
#[inline]
pub fn ix(b: i32) -> usize {
    (b + 512) as usize
}

/// |z| without hypot's overflow guard, which these magnitudes never need and which costs a libm call.
#[inline]
pub fn mag(z: num_complex::Complex32) -> f32 {
    z.norm_sqr().sqrt()
}
