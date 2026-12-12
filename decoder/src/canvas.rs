//! The one picture size every receiver sends, whichever decoder made it, so ffmpeg and the streams after it never
//! restart: 1280x720 yuv420p, limited range. Pictures are scaled to fit at their display aspect, centred on black.

use crate::digital::codec::Picture;

pub const WIDTH: usize = 1280;
pub const HEIGHT: usize = 720;
pub const RATE: f64 = 60.0;

pub struct Canvas {
    pub data: Vec<u8>,
}

impl Default for Canvas {
    fn default() -> Self {
        Self::new()
    }
}

impl Canvas {
    pub fn new() -> Self {
        let mut data = vec![16u8; WIDTH * HEIGHT];
        data.resize(WIDTH * HEIGHT * 3 / 2, 128);
        Canvas { data }
    }

    fn planes(&mut self) -> (&mut [u8], &mut [u8], &mut [u8]) {
        let (y, c) = self.data.split_at_mut(WIDTH * HEIGHT);
        let (cb, cr) = c.split_at_mut(WIDTH * HEIGHT / 4);
        (y, cb, cr)
    }

    /// A yuv422p picture (limited range, as wvrx-live's analog frames) shown at 4:3.
    pub fn analog(&mut self, data: &[u8], width: usize, height: usize) {
        let (ys, cs) = data.split_at(width * height);
        let (cbs, crs) = cs.split_at(width / 2 * height);
        self.draw(Src { y: ys, cb: cbs, cr: crs, width, height, cw: width / 2, ch: height }, 4.0 / 3.0);
    }

    /// A digital video picture: luma around 128 and chroma around 0 at full range, stretched 1.14 as digitalrx displays it;
    /// 4:2:2 chroma; wide modes are anamorphic 16:9.
    pub fn digital(&mut self, p: &Picture, wide: bool, scratch: &mut Vec<u8>) {
        let (w, h, cw) = (p.width, p.height, p.width / 2);
        scratch.clear();
        let full_y = |v: i16| (1.14 * (v as f32 - 128.0) + 129.0).clamp(0.0, 255.0);
        scratch.extend(p.y.iter().map(|&v| (16.0 + full_y(v) * 219.0 / 255.0).round() as u8));
        for plane in [&p.cb, &p.cr] {
            scratch.extend(plane.iter().map(|&v| (128.0 + v as f32 * 1.14 * 224.0 / 255.0).round().clamp(16.0, 240.0) as u8));
        }
        let (ys, cs) = scratch.split_at(w * h);
        let (cbs, crs) = cs.split_at(cw * h);
        let aspect = if wide { 16.0 / 9.0 } else { w as f64 / h as f64 };
        self.draw(Src { y: ys, cb: cbs, cr: crs, width: w, height: h, cw, ch: h }, aspect);
    }

    fn draw(&mut self, s: Src, aspect: f64) {
        let dw = ((HEIGHT as f64 * aspect).round() as usize).min(WIDTH) & !1;
        let dh = ((dw as f64 / aspect).round() as usize).min(HEIGHT) & !1;
        let (x0, y0) = ((WIDTH - dw) / 2 & !1, (HEIGHT - dh) / 2 & !1);
        let (yp, cbp, crp) = self.planes();
        if dw < WIDTH || dh < HEIGHT {
            yp.fill(16);
            cbp.fill(128);
            crp.fill(128);
        }
        scale(s.y, s.width, s.height, yp, WIDTH, x0, y0, dw, dh);
        scale(s.cb, s.cw, s.ch, cbp, WIDTH / 2, x0 / 2, y0 / 2, dw / 2, dh / 2);
        scale(s.cr, s.cw, s.ch, crp, WIDTH / 2, x0 / 2, y0 / 2, dw / 2, dh / 2);
    }
}

struct Src<'a> {
    y: &'a [u8],
    cb: &'a [u8],
    cr: &'a [u8],
    width: usize,
    height: usize,
    cw: usize,
    ch: usize,
}

/// Bilinear, in 8-bit fixed point: src (sw x sh) into the dw x dh rectangle at (x0, y0) of dst.
#[allow(clippy::too_many_arguments)]
fn scale(src: &[u8], sw: usize, sh: usize, dst: &mut [u8], stride: usize, x0: usize, y0: usize, dw: usize, dh: usize) {
    let taps = |n_out: usize, n_in: usize| -> Vec<(usize, u16)> {
        (0..n_out)
            .map(|i| {
                let x = ((i as f64 + 0.5) * n_in as f64 / n_out as f64 - 0.5).clamp(0.0, (n_in - 1) as f64);
                let i0 = (x.floor() as usize).min(n_in.saturating_sub(2));
                (i0, ((x - i0 as f64) * 256.0).round().min(256.0) as u16)
            })
            .collect()
    };
    let (xs, ys) = (taps(dw, sw), taps(dh, sh));
    let mut row = vec![0u16; sw];
    for (oy, &(sy, fy)) in ys.iter().enumerate() {
        let (a, b) = (&src[sy * sw..][..sw], &src[(sy + 1).min(sh - 1) * sw..][..sw]);
        for ((r, &p), &q) in row.iter_mut().zip(a).zip(b) {
            *r = p as u16 * (256 - fy) + q as u16 * fy;
        }
        let out = &mut dst[(y0 + oy) * stride + x0..][..dw];
        for (o, &(sx, fx)) in out.iter_mut().zip(&xs) {
            let (p, q) = (row[sx] as u32, row[(sx + 1).min(sw - 1)] as u32);
            *o = ((p * (256 - fx as u32) + q * fx as u32 + (1 << 15)) >> 16) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analog_is_pillarboxed_at_four_thirds() {
        let (w, h) = (720, 480);
        let mut data = vec![200u8; w * h];
        data.resize(2 * w * h, 100);
        let mut c = Canvas::new();
        c.analog(&data, w, h);
        let row = &c.data[360 * WIDTH..361 * WIDTH];
        assert_eq!(row[100], 16);
        assert_eq!(row[640], 200);
        assert_eq!(row[1200], 16);
        assert_eq!(c.data[WIDTH * HEIGHT + 180 * WIDTH / 2 + 320], 100);
    }
}
