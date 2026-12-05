//! Fields to frames: temporal noise reduction against the same field one frame back, then a median deinterlace.

use super::video::{Field, WIDTH};

/// A frame, yuv422p: Y at WIDTH x height, then Cb and Cr at half width.
pub struct Frame {
    pub height: usize,
    pub data: Vec<u8>,
}

#[derive(Default)]
pub struct Post {
    /// Each parity's last field, after noise reduction.
    last: [Option<Field>; 2],
    /// The parity of the field before this one.
    prev: Option<u8>,
    /// Off for comparisons.
    pub tnr: bool,
}

/// Each sample moves halfway toward its value a frame ago while the two are within t levels, and by less up to 2t,
/// past which the difference reads as motion.
fn tnr(cur: &mut [u8], old: &[u8], t: i32) {
    let step: Vec<i16> = (-255..=255)
        .map(|d: i32| {
            let a = d.abs();
            (if a < t { d / 2 } else if a < 2 * t { d * (2 * t - a) / (2 * t) } else { 0 }) as i16
        })
        .collect();
    for (c, &o) in cur.iter_mut().zip(old) {
        *c = (*c as i16 + step[(o as i16 - *c as i16 + 255) as usize]) as u8;
    }
}

fn median(a: u8, b: u8, c: u8) -> u8 {
    a.max(b).min(a.min(b).max(c))
}

impl Post {
    pub fn new() -> Self {
        Post { tnr: true, ..Default::default() }
    }

    pub fn frame(&mut self, mut f: Field) -> Frame {
        let p = f.parity as usize & 1;
        // The threshold follows the noise: high enough that a weak signal's grain isn't taken for motion, and low
        // on a clean one, where anything more blends real motion into trails.
        let t = (3.0 * f.noise).round().clamp(0.0, 64.0) as i32;
        // Snow without sync is left alone: blended, it smears into slow blotches.
        if self.tnr
            && t >= 2
            && 2 * f.locked > f.std.lines
            && let Some(old) = &self.last[p]
            && old.y.len() == f.y.len()
        {
            tnr(&mut f.y, &old.y, t);
            tnr(&mut f.cb, &old.cb, t);
            tnr(&mut f.cr, &old.cr, t);
        }
        let lines = f.std.lines;
        let height = 2 * lines;
        let cw = WIDTH / 2;
        let mut data = vec![0u8; 2 * WIDTH * height];
        let (ys, cs) = data.split_at_mut(WIDTH * height);
        let (cbs, crs) = cs.split_at_mut(cw * height);
        // The other field, if it came just before and has the same shape, fills still areas exactly.
        let other = self.last[1 - p].as_ref().filter(|o| self.prev == Some(1 - p as u8) && o.y.len() == f.y.len());
        for row in 0..height {
            let y = &mut ys[row * WIDTH..(row + 1) * WIDTH];
            let (cb, cr) = (&mut cbs[row * cw..(row + 1) * cw], &mut crs[row * cw..(row + 1) * cw]);
            if row % 2 == p {
                let r = row / 2;
                y.copy_from_slice(&f.y[r * WIDTH..(r + 1) * WIDTH]);
                cb.copy_from_slice(&f.cb[r * cw..(r + 1) * cw]);
                cr.copy_from_slice(&f.cr[r * cw..(r + 1) * cw]);
                continue;
            }
            // The field's rows above and below this missing one.
            let above = if row > 0 { (row - 1) / 2 } else { 0 };
            let below = ((row + 1) / 2).min(lines - 1);
            let (ya, yb) = (&f.y[above * WIDTH..][..WIDTH], &f.y[below * WIDTH..][..WIDTH]);
            match other {
                // Where the picture is still, the median is the other field's sample; where it moves, a neighbour.
                Some(o) => {
                    let r = row / 2;
                    for (k, v) in y.iter_mut().enumerate() {
                        *v = median(ya[k], yb[k], o.y[r * WIDTH + k]);
                    }
                }
                None => {
                    for (k, v) in y.iter_mut().enumerate() {
                        *v = ((ya[k] as u16 + yb[k] as u16 + 1) / 2) as u8;
                    }
                }
            }
            for (dst, src) in [(cb, &f.cb), (cr, &f.cr)] {
                let (a, b) = (&src[above * cw..][..cw], &src[below * cw..][..cw]);
                for (k, v) in dst.iter_mut().enumerate() {
                    *v = ((a[k] as u16 + b[k] as u16 + 1) / 2) as u8;
                }
            }
        }
        self.prev = Some(p as u8);
        self.last[p] = Some(f);
        Frame { height, data }
    }
}
