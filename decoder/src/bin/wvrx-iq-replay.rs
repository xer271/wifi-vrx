//! A stand-in for wvrx-iq: plays a capture as an AVIQ stream at its real rate, for testing wvrx-live without an
//! adapter. Each pass through a looped capture is a new generation, as a restarted stream would be.

use wvrx::aviq::{Header, write_frame};
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn main() {
    let mut args = std::env::args().skip(1);
    let mut path = None;
    let (mut fs, mut looped, mut fast) = (40e6, false, false);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--fs" => fs = args.next().and_then(|v| v.parse().ok()).expect("--fs HZ"),
            "--loop" => looped = true,
            "--fast" => fast = true,
            _ => path = Some(PathBuf::from(a)),
        }
    }
    let Some(path) = path else {
        eprintln!("usage: wvrx-iq-replay CAPTURE.cs16|CAPTURE.bin [--fs HZ] [--loop] [--fast]");
        std::process::exit(2);
    };
    let raw = wvrx::iq::read(&path).unwrap_or_else(|e| {
        eprintln!("{}: {e}", path.display());
        std::process::exit(1);
    });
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
