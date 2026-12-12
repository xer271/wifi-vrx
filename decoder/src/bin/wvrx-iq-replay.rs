//! A stand-in for wvrx-iq: plays a capture as an AVIQ stream at its real rate, for testing wvrx-live without an
//! adapter. Each pass through a looped capture is a new generation, as a restarted stream would be. --half plays
//! a 40 MS/s capture at 20 MS/s, as the adapter runs for analog; --seconds stops after that much signal.

use wvrx::analog::demod::Halfband;
use wvrx::aviq::{Header, write_frame};
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn main() {
    let mut args = std::env::args().skip(1);
    let mut path = None;
    let (mut fs, mut looped, mut fast, mut half, mut seconds) = (40e6, false, false, false, f64::INFINITY);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--fs" => fs = args.next().and_then(|v| v.parse().ok()).expect("--fs HZ"),
            "--loop" => looped = true,
            "--fast" => fast = true,
            "--half" => half = true,
            "--seconds" => seconds = args.next().and_then(|v| v.parse().ok()).expect("--seconds S"),
            _ => path = Some(PathBuf::from(a)),
        }
    }
    let Some(path) = path else {
        eprintln!("usage: wvrx-iq-replay CAPTURE.cs16|.bin|.aviq [--fs HZ] [--half] [--loop] [--fast] [--seconds S]");
        std::process::exit(2);
    };
    let mut raw = wvrx::iq::read(&path).unwrap_or_else(|e| {
        eprintln!("{}: {e}", path.display());
        std::process::exit(1);
    });
    if half {
        let mut z = vec![];
        Halfband::new().push(&raw, &mut z);
        raw = z;
        fs /= 2.0;
    }
    let mut out = std::io::BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    let t0 = Instant::now();
    let (mut sent, mut seq) = (0u64, 0u64);
    for generation in 0.. {
        for c in raw.chunks(8192) {
            let h = Header { generation, seq, fs, ..Default::default() };
            if write_frame(&mut out, &h, c).is_err() {
                return;
            }
            seq += 1;
            sent += c.len() as u64;
            if sent as f64 >= seconds * fs {
                let _ = out.flush();
                return;
            }
            if !fast {
                let due = t0 + Duration::from_secs_f64(sent as f64 / fs);
                let _ = out.flush();
                if let Some(d) = due.checked_duration_since(Instant::now()) {
                    std::thread::sleep(d);
                }
            }
        }
        if !looped {
            break;
        }
    }
}
