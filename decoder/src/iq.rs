//! Readers for the IQ captures we have: wifi-sdr/kepyur `.cs16`, the C5's 8-bit `.bin` words, and wvrx-iq's own
//! AVIQ stream saved as `.aviq`.

use num_complex::Complex32 as C32;
use std::io;
use std::path::Path;

/// int16 I, Q interleaved; wifi-sdr stores its 12-bit samples shifted left by 4. Scaled so the C5's int8 and
/// this share units (one int8 step = 1.0).
pub fn parse_cs16(bytes: &[u8]) -> Vec<C32> {
    bytes
        .chunks_exact(4)
        .map(|b| {
            C32::new(
                i16::from_le_bytes([b[0], b[1]]) as f32 / 256.0,
                i16::from_le_bytes([b[2], b[3]]) as f32 / 256.0,
            )
        })
        .collect()
}

/// C5 / p4vrx captures: u16 words, I = int8(word & 0xff), Q = int8(word >> 8).
pub fn parse_c5(bytes: &[u8]) -> Vec<C32> {
    bytes
        .chunks_exact(2)
        .map(|b| C32::new(b[0] as i8 as f32, b[1] as i8 as f32))
        .collect()
}

/// Every frame's samples, joined, after the DC removal and mix by -shift_hz that wvrx-live applies, so the carrier
/// sits at 0 Hz whatever centre offset the capture was tuned with. Drops and retunes are otherwise ignored.
pub fn parse_aviq(mut bytes: &[u8]) -> io::Result<Vec<C32>> {
    let (mut all, mut iq, mut raw) = (vec![], vec![], vec![]);
    let mut bb = crate::aviq::Baseband::new();
    while let Some(h) = crate::aviq::read_frame(&mut bytes, &mut iq, &mut raw)? {
        bb.push(&h, &mut iq);
        all.extend_from_slice(&iq);
    }
    Ok(all)
}

pub fn read(path: &Path) -> io::Result<Vec<C32>> {
    let bytes = std::fs::read(path)?;
    match path.extension().and_then(|e| e.to_str()) {
        Some("cs16") => Ok(parse_cs16(&bytes)),
        Some("bin") => Ok(parse_c5(&bytes)),
        Some("aviq") => parse_aviq(&bytes),
        _ => Err(io::Error::new(io::ErrorKind::InvalidInput, "expected .cs16, .bin or .aviq")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cs16_scales_and_signs() {
        let s = parse_cs16(&[0x00, 0x40, 0x00, 0xc0]);
        assert_eq!(s, vec![C32::new(64.0, -64.0)]);
    }

    #[test]
    fn c5_reads_low_byte_as_i() {
        let s = parse_c5(&[0x40, 0xc0]);
        assert_eq!(s, vec![C32::new(64.0, -64.0)]);
    }
}
