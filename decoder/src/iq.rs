//! Readers for the IQ captures we have: wifi-sdr/kepyur `.cs16` and the C5's 8-bit `.bin` words.

use std::io;
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct C32 {
    pub re: f32,
    pub im: f32,
}

/// int16 I, Q interleaved; wifi-sdr stores its 12-bit samples shifted left by 4.
pub fn parse_cs16(bytes: &[u8]) -> Vec<C32> {
    bytes
        .chunks_exact(4)
        .map(|b| C32 {
            re: i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0,
            im: i16::from_le_bytes([b[2], b[3]]) as f32 / 32768.0,
        })
        .collect()
}

/// C5 / p4vrx captures: u16 words, I = int8(word & 0xff), Q = int8(word >> 8).
pub fn parse_c5(bytes: &[u8]) -> Vec<C32> {
    bytes
        .chunks_exact(2)
        .map(|b| C32 {
            re: b[0] as i8 as f32 / 128.0,
            im: b[1] as i8 as f32 / 128.0,
        })
        .collect()
}

pub fn read(path: &Path) -> io::Result<Vec<C32>> {
    let bytes = std::fs::read(path)?;
    match path.extension().and_then(|e| e.to_str()) {
        Some("cs16") => Ok(parse_cs16(&bytes)),
        Some("bin") => Ok(parse_c5(&bytes)),
        _ => Err(io::Error::new(io::ErrorKind::InvalidInput, "expected .cs16 or .bin")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cs16_scales_and_signs() {
        let s = parse_cs16(&[0x00, 0x40, 0x00, 0xc0]);
        assert_eq!(s, vec![C32 { re: 0.5, im: -0.5 }]);
    }

    #[test]
    fn c5_reads_low_byte_as_i() {
        let s = parse_c5(&[0x40, 0xc0]);
        assert_eq!(s, vec![C32 { re: 0.5, im: -0.5 }]);
    }
}
