//! The byte stream wvrx-iq writes: frames of a header (40 bytes in version 1, 48 in version 2) and int16 I, Q samples
//! (12-bit values).

use num_complex::Complex32 as C32;
use std::f64::consts::PI;
use std::io::{self, Read, Write};

pub const MAGIC: &[u8; 4] = b"AVIQ";

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Header {
    /// Bit 0: a bank was dropped before this one.
    pub flags: u16,
    /// Changes when the source restarts its stream.
    pub generation: u32,
    pub samples: u32,
    pub seq: u64,
    pub fs: f64,
    /// Requested frequency less the hardware centre: mix by -shift_hz to bring the signal to 0 Hz.
    pub shift_hz: f64,
    /// Version 2: when the bank's last sample reached the host, CLOCK_UPTIME_RAW in µs; 0 when unknown.
    pub host_us: u64,
}

pub const VERSION: u16 = 2;

impl Header {
    pub fn dropped(&self) -> bool {
        self.flags & 1 != 0
    }
}

/// Reads the next frame into `iq`, in the units of the `.cs16` reader (12-bit value / 16); None at the end.
pub fn read_frame(r: &mut impl Read, iq: &mut Vec<C32>, raw: &mut Vec<u8>) -> io::Result<Option<Header>> {
    let mut h = [0u8; 40];
    match r.read_exact(&mut h) {
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        r => r?,
    }
    let version = u16::from_le_bytes([h[4], h[5]]);
    if &h[..4] != MAGIC || !(1..=VERSION).contains(&version) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "not an AVIQ v1 or v2 stream"));
    }
    let mut host = [0u8; 8];
    if version >= 2 {
        match r.read_exact(&mut host) {
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
            r => r?,
        }
    }
    let u32_at = |o: usize| u32::from_le_bytes(h[o..o + 4].try_into().unwrap());
    let u64_at = |o: usize| u64::from_le_bytes(h[o..o + 8].try_into().unwrap());
    let hd = Header {
        flags: u16::from_le_bytes([h[6], h[7]]),
        generation: u32_at(8),
        samples: u32_at(12),
        seq: u64_at(16),
        fs: f64::from_bits(u64_at(24)),
        shift_hz: f64::from_bits(u64_at(32)),
        host_us: u64::from_le_bytes(host),
    };
    raw.resize(hd.samples as usize * 4, 0);
    // A source that stops mid-frame has just ended.
    match r.read_exact(raw) {
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        r => r?,
    }
    iq.clear();
    iq.extend(raw.chunks_exact(4).map(|b| {
        C32::new(i16::from_le_bytes([b[0], b[1]]) as f32 / 16.0, i16::from_le_bytes([b[2], b[3]]) as f32 / 16.0)
    }));
    Ok(Some(hd))
}

/// Writes one frame; `iq` in the `.cs16` reader's units.
pub fn write_frame(w: &mut impl Write, h: &Header, iq: &[C32]) -> io::Result<()> {
    let mut b = Vec::with_capacity(48 + 4 * iq.len());
    b.extend_from_slice(MAGIC);
    b.extend_from_slice(&VERSION.to_le_bytes());
    b.extend_from_slice(&h.flags.to_le_bytes());
    b.extend_from_slice(&h.generation.to_le_bytes());
    b.extend_from_slice(&(iq.len() as u32).to_le_bytes());
    b.extend_from_slice(&h.seq.to_le_bytes());
    b.extend_from_slice(&h.fs.to_le_bytes());
    b.extend_from_slice(&h.shift_hz.to_le_bytes());
    b.extend_from_slice(&h.host_us.to_le_bytes());
    for v in iq {
        let q = |x: f32| ((x * 16.0).round().clamp(-2048.0, 2047.0) as i16).to_le_bytes();
        b.extend_from_slice(&q(v.re));
        b.extend_from_slice(&q(v.im));
    }
    w.write_all(&b)
}

/// The host clock wvrx-iq stamps banks with: CLOCK_UPTIME_RAW on macOS (the clock AVFoundation and the lap timer use),
/// QueryPerformanceCounter on Windows, CLOCK_MONOTONIC_RAW elsewhere, in µs.
pub fn host_now_us() -> u64 {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn clock_gettime_nsec_np(clock: u32) -> u64;
        }
        const CLOCK_UPTIME_RAW: u32 = 8;
        // SAFETY: a plain libc call.
        unsafe { clock_gettime_nsec_np(CLOCK_UPTIME_RAW) / 1000 }
    }
    #[cfg(windows)]
    {
        unsafe extern "system" {
            fn QueryPerformanceCounter(count: *mut i64) -> i32;
            fn QueryPerformanceFrequency(freq: *mut i64) -> i32;
        }
        let (mut c, mut f) = (0i64, 0i64);
        // SAFETY: both are valid out pointers.
        unsafe {
            QueryPerformanceCounter(&mut c);
            QueryPerformanceFrequency(&mut f);
        }
        if f <= 0 {
            return 0;
        }
        // Split so the product stays inside i64 for any uptime.
        (c / f) as u64 * 1_000_000 + ((c % f) as u64 * 1_000_000) / f as u64
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        #[repr(C)]
        struct Timespec {
            sec: i64,
            nsec: i64,
        }
        unsafe extern "C" {
            fn clock_gettime(clock: i32, ts: *mut Timespec) -> i32;
        }
        const CLOCK_MONOTONIC_RAW: i32 = 4;
        let mut ts = Timespec { sec: 0, nsec: 0 };
        // SAFETY: ts is a valid out pointer.
        unsafe { clock_gettime(CLOCK_MONOTONIC_RAW, &mut ts) };
        ts.sec as u64 * 1_000_000 + ts.nsec as u64 / 1000
    }
}

/// Mixes the requested frequency to 0 Hz: a rotating phasor, renormalised each block.
pub struct Nco {
    pub hz: f64,
    pub fs: f64,
    rot: C32,
}

impl Nco {
    pub fn new(hz: f64, fs: f64) -> Self {
        Nco { hz, fs, rot: C32::new(1.0, 0.0) }
    }

    /// x[k] = (x[k] - dc) e^(-jωk), continuing the phase from the last call.
    pub fn mix(&mut self, x: &mut [C32], dc: C32) {
        if self.hz == 0.0 {
            x.iter_mut().for_each(|v| *v -= dc);
            return;
        }
        let w = -2.0 * PI * self.hz / self.fs;
        let step = C32::new(w.cos() as f32, w.sin() as f32);
        // Eight phasors a sample apart, each advanced by eight samples: independent multiplies that vectorise.
        let mut r = [C32::new(0.0, 0.0); 8];
        r[0] = self.rot;
        for k in 1..8 {
            r[k] = r[k - 1] * step;
        }
        let step8 = r[7] * step / self.rot;
        let mut chunks = x.chunks_exact_mut(8);
        for c in &mut chunks {
            for k in 0..8 {
                c[k] = (c[k] - dc) * r[k];
                r[k] *= step8;
            }
        }
        let mut next = r[0];
        for (k, v) in chunks.into_remainder().iter_mut().enumerate() {
            *v = (*v - dc) * r[k];
            next = r[k] * step;
        }
        self.rot = next / next.norm();
    }
}

/// wvrx-iq's frames brought to 0 Hz, the same for live and offline decoding: the adapter's own DC offset (about 12
/// counts, a running mean over frames) taken out, then a mix by -shift_hz with the phase carried from frame to frame
/// and restarted with each new generation. Without the DC step, an empty channel's DC would become a steady tone
/// after the mix, which analog reads as a constant dark level instead of snow.
pub struct Baseband {
    nco: Nco,
    dc: C32,
    generation: Option<u32>,
}

impl Default for Baseband {
    fn default() -> Self {
        Self::new()
    }
}

impl Baseband {
    pub fn new() -> Self {
        Baseband { nco: Nco::new(0.0, 20e6), dc: C32::new(0.0, 0.0), generation: None }
    }

    pub fn push(&mut self, h: &Header, iq: &mut [C32]) {
        if self.generation != Some(h.generation) {
            self.generation = Some(h.generation);
            self.nco = Nco::new(h.shift_hz, h.fs);
        }
        if !iq.is_empty() {
            let mean = iq.iter().sum::<C32>() / iq.len() as f32;
            self.dc += (mean - self.dc) * 0.05;
        }
        self.nco.hz = h.shift_hz;
        self.nco.mix(iq, self.dc);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let h = Header { flags: 1, generation: 3, samples: 2, seq: 9, fs: 20e6, shift_hz: -2.5e6, host_us: 1_234_567 };
        let iq = vec![C32::new(1.0, -2.0), C32::new(127.9375, -128.0)];
        let mut b = vec![];
        write_frame(&mut b, &h, &iq).unwrap();
        let (mut got, mut raw) = (vec![], vec![]);
        assert_eq!(read_frame(&mut &b[..], &mut got, &mut raw).unwrap(), Some(h));
        assert_eq!(got, iq);
    }

    #[test]
    fn reads_version_1() {
        let mut b = vec![];
        write_frame(&mut b, &Header { samples: 1, seq: 4, fs: 20e6, ..Default::default() }, &[C32::new(1.0, 2.0)]).unwrap();
        // A version 1 frame is the same less the host time.
        b.drain(40..48);
        b[4..6].copy_from_slice(&1u16.to_le_bytes());
        let (mut got, mut raw) = (vec![], vec![]);
        let h = read_frame(&mut &b[..], &mut got, &mut raw).unwrap().unwrap();
        assert_eq!((h.seq, h.host_us), (4, 0));
        assert_eq!(got, vec![C32::new(1.0, 2.0)]);
    }

    #[test]
    fn baseband_mixes_shift_to_zero() {
        // A tone at shift_hz (the requested frequency less the hardware centre) lands on 0 Hz.
        let (fs, shift) = (40e6, 3e6);
        let n = 4096;
        let tone: Vec<C32> = (0..n)
            .map(|k| {
                let p = 2.0 * std::f64::consts::PI * shift * k as f64 / fs;
                C32::new(100.0 * p.cos() as f32, 100.0 * p.sin() as f32)
            })
            .collect();
        let mut bb = Baseband::new();
        let mut out = vec![];
        for (i, c) in tone.chunks(1000).enumerate() {
            let h = Header { samples: c.len() as u32, seq: i as u64, fs, shift_hz: shift, ..Default::default() };
            let mut x = c.to_vec();
            bb.push(&h, &mut x);
            out.extend(x);
        }
        // Constant phase across frame boundaries, less the small DC estimate.
        let mean = out.iter().sum::<C32>() / n as f32;
        assert!((mean.norm() - 100.0).abs() < 5.0, "{mean}");
        assert!(out.iter().all(|v| (v - mean).norm() < 5.0));
    }
}
