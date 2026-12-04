//! Decode an analog capture to fields. WVRX_BENCH=N repeats the decode N times and prints the best time of each
//! stage as a share of one core.

use wvrx::analog::{demod::Demod, video};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn decode(raw: &[num_complex::Complex32], fs: f64, out: Option<&Path>, verbose: bool) -> [Duration; 2] {
    let (mut dm, mut dec) = (Demod::new(fs), video::Decoder::new());
    let (mut f, mut fields) = (vec![], vec![]);
    let mut t = [Duration::ZERO; 2];
    let mut n = 0;
    for c in raw.chunks(8192) {
        let t0 = Instant::now();
        f.clear();
        dm.push(c, &mut f);
        let t1 = Instant::now();
        dec.push(&f, &mut fields);
        t[0] += t1 - t0;
        t[1] += t1.elapsed();
        for fl in fields.drain(..) {
            if verbose {
                println!("field {n}: {} parity {} locked {}/{}", fl.std.name, fl.parity, fl.locked, fl.std.lines);
            }
            if let Some(dir) = out {
                std::fs::create_dir_all(dir).unwrap();
                let mut data = format!("P5\n{} {}\n255\n", video::WIDTH, 2 * fl.std.lines).into_bytes();
                for row in fl.y.chunks(video::WIDTH) {
                    data.extend_from_slice(row);
                    data.extend_from_slice(row);
                }
                std::fs::write(dir.join(format!("field{n}.pgm")), data).unwrap();
            }
            n += 1;
        }
    }
    if verbose {
        println!("{:?}", dec.stats);
    }
    t
}

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next().map(PathBuf::from) else {
        eprintln!("usage: wvrx-analog CAPTURE.cs16|CAPTURE.bin [OUTDIR]");
        std::process::exit(2);
    };
    let out = args.next().map(PathBuf::from);
    let raw = wvrx::iq::read(&path).unwrap_or_else(|e| {
        eprintln!("{}: {e}", path.display());
        std::process::exit(1);
    });
    let fs = std::env::var("WVRX_FS").ok().and_then(|v| v.parse().ok()).unwrap_or(40e6);
    let reps: usize = std::env::var("WVRX_BENCH").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut best = decode(&raw, fs, out.as_deref(), true);
    for _ in 0..reps {
        let t = decode(&raw, fs, None, false);
        for (b, v) in best.iter_mut().zip(t) {
            *b = (*b).min(v);
        }
    }
    let pct = |d: Duration| d.as_secs_f64() / (raw.len() as f64 / fs) * 100.0;
    println!("% of a core: demod {:.1}, video {:.1} | total {:.1}", pct(best[0]), pct(best[1]), pct(best[0] + best[1]));
}
