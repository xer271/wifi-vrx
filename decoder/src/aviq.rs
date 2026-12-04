//! The byte stream wvrx-iq writes: frames of a 40-byte header and int16 I, Q samples (12-bit values).

use num_complex::Complex32 as C32;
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
}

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
    if &h[..4] != MAGIC || u16::from_le_bytes([h[4], h[5]]) != 1 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "not an AVIQ v1 stream"));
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
    let mut b = Vec::with_capacity(40 + 4 * iq.len());
    b.extend_from_slice(MAGIC);
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&h.flags.to_le_bytes());
    b.extend_from_slice(&h.generation.to_le_bytes());
    b.extend_from_slice(&(iq.len() as u32).to_le_bytes());
    b.extend_from_slice(&h.seq.to_le_bytes());
    b.extend_from_slice(&h.fs.to_le_bytes());
    b.extend_from_slice(&h.shift_hz.to_le_bytes());
    for v in iq {
        let q = |x: f32| ((x * 16.0).round().clamp(-2048.0, 2047.0) as i16).to_le_bytes();
        b.extend_from_slice(&q(v.re));
        b.extend_from_slice(&q(v.im));
    }
    w.write_all(&b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let h = Header { flags: 1, generation: 3, samples: 2, seq: 9, fs: 20e6, shift_hz: -2.5e6 };
        let iq = vec![C32::new(1.0, -2.0), C32::new(127.9375, -128.0)];
        let mut b = vec![];
        write_frame(&mut b, &h, &iq).unwrap();
        let (mut got, mut raw) = (vec![], vec![]);
        assert_eq!(read_frame(&mut &b[..], &mut got, &mut raw).unwrap(), Some(h));
        assert_eq!(got, iq);
    }
}
