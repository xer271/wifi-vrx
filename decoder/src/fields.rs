//! The recording output: one picture per decoded analog field, 720x480 NV12, each with the host time of the samples
//! where its field ended and whether the decoder had lock. A frame is a 32-byte header and its picture:
//!
//! `WVRF`, u16 version 1, u16 flags (bit 0 locked, bit 1 the field spans filler for lost banks), u16 width,
//! u16 height, u32 field number, u64 host µs (CLOCK_UPTIME_RAW on macOS), u32 payload bytes, u32 zero; little-endian.

use crate::analog::post::Frame;
use crate::analog::video::WIDTH;
use std::collections::VecDeque;

pub const MAGIC: &[u8; 4] = b"WVRF";
pub const HEADER: usize = 32;
pub const HEIGHT: usize = 480;
pub const FLAG_LOCKED: u16 = 1;
pub const FLAG_FILLED: u16 = 2;

/// Writes the header and an NV12 copy of a deinterlaced frame (yuv422p, WIDTH wide). Taller frames (PAL) lose their
/// bottom rows, shorter ones are padded with black.
pub fn encode(frame: &Frame, flags: u16, number: u32, host_us: u64, out: &mut Vec<u8>) {
    let size = WIDTH * HEIGHT * 3 / 2;
    out.clear();
    out.reserve(HEADER + size);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&(WIDTH as u16).to_le_bytes());
    out.extend_from_slice(&(HEIGHT as u16).to_le_bytes());
    out.extend_from_slice(&number.to_le_bytes());
    out.extend_from_slice(&host_us.to_le_bytes());
    out.extend_from_slice(&(size as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    let h = frame.height;
    let rows = h.min(HEIGHT);
    let (ys, cs) = frame.data.split_at(WIDTH * h);
    let (cb, cr) = cs.split_at(WIDTH / 2 * h);
    out.extend_from_slice(&ys[..WIDTH * rows]);
    out.resize(HEADER + WIDTH * HEIGHT, 16);
    // 4:2:2 to 4:2:0: each chroma row is the mean of two.
    let cw = WIDTH / 2;
    for r in 0..HEIGHT / 2 {
        let (a, b) = ((2 * r).min(h - 1), (2 * r + 1).min(h - 1));
        for k in 0..cw {
            let avg = |p: &[u8]| ((p[a * cw + k] as u16 + p[b * cw + k] as u16 + 1) / 2) as u8;
            out.push(avg(cb));
            out.push(avg(cr));
        }
    }
}

/// Maps a sample index of the video decoder's input to host time. Banks reach the host late by a varying amount (USB
/// delivery, scheduling), never early, so the offset between host time and sample time is the least seen over the last
/// second: arrival jitter drops out, and the adapter's clock drift (about 13 ppm) moves it by microseconds.
pub struct Clock {
    fs: f64,
    /// (sample index, host µs less sample time in µs) at block ends, increasing in offset: a sliding minimum.
    offsets: VecDeque<(u64, f64)>,
    total: u64,
}

impl Clock {
    pub fn new(fs: f64) -> Self {
        Clock { fs, offsets: VecDeque::new(), total: 0 }
    }

    pub fn fs(&self) -> f64 {
        self.fs
    }

    /// Notes `n` more samples, the last of which reached the host at `host_us`.
    pub fn push(&mut self, n: usize, host_us: f64) {
        if n == 0 {
            return;
        }
        self.total += n as u64;
        let off = host_us - self.total as f64 / self.fs * 1e6;
        while self.offsets.back().is_some_and(|b| b.1 >= off) {
            self.offsets.pop_back();
        }
        self.offsets.push_back((self.total, off));
        while self.offsets.len() > 1 && self.total - self.offsets[0].0 > self.fs as u64 {
            self.offsets.pop_front();
        }
    }

    /// Forgets the offsets, for a stream that restarted: its samples no longer follow on in time.
    pub fn reset(&mut self) {
        self.offsets.clear();
    }

    /// Host time of sample `at`.
    pub fn host(&self, at: f64) -> Option<f64> {
        let off = self.offsets.front()?.1;
        Some(at / self.fs * 1e6 + off)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_takes_the_earliest_arrival() {
        let mut c = Clock::new(10e6);
        c.push(1000, 1000.0); // samples 0..1000, the last at 1000 µs: on time
        c.push(1000, 1300.0); // 200 µs late
        assert_eq!(c.host(1500.0), Some(1050.0));
        c.push(1000, 1250.0); // on time again, 50 µs later than the first
        assert_eq!(c.host(1500.0), Some(1050.0));
        // A second on, the first block has left the window.
        c.push(10_000_000, 1_000_000.0 + 1250.0);
        assert_eq!(c.host(3000.0), Some(1250.0));
        c.reset();
        assert_eq!(c.host(0.0), None);
    }

    #[test]
    fn encodes_nv12() {
        let h = 480;
        let mut data = vec![50u8; WIDTH * h];
        data.extend(vec![100u8; WIDTH / 2 * h]);
        data.extend(vec![200u8; WIDTH / 2 * h]);
        let mut out = vec![];
        encode(&Frame { height: h, data }, FLAG_LOCKED, 7, 123, &mut out);
        assert_eq!(out.len(), HEADER + WIDTH * HEIGHT * 3 / 2);
        assert_eq!(&out[..4], MAGIC);
        assert_eq!(u16::from_le_bytes([out[6], out[7]]), FLAG_LOCKED);
        assert_eq!(u64::from_le_bytes(out[16..24].try_into().unwrap()), 123);
        assert_eq!(out[HEADER], 50);
        assert_eq!(&out[HEADER + WIDTH * HEIGHT..][..2], &[100, 200]);
    }
}
