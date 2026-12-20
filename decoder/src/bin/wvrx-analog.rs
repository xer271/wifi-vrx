//! Decode an analog capture to fields. WVRX_BENCH=N repeats the decode N times and prints the best time of each
//! stage as a share of one core.

use wvrx::analog::{
    demod::{Demod, Halfband},
    video,
};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Times the halfband (only for 40 MS/s captures), the demod and the video decoder.
fn decode(raw: &[num_complex::Complex32], fs: f64, out: Option<&Path>, verbose: bool) -> [Duration; 3] {
    let (mut hb, mut dm, mut dec) = (Halfband::new(), Demod::default(), video::Decoder::default());
    let (mut z, mut f, mut fields) = (vec![], vec![], vec![]);
    let mut t = [Duration::ZERO; 3];
    let mut n = 0;
    for c in raw.chunks(8192) {
        let t0 = Instant::now();
        let z: &[_] = if fs > 30e6 {
            z.clear();
            hb.push(c, &mut z);
            &z
        } else {
            c
        };
        let t1 = Instant::now();
        f.clear();
        dm.push(z, &mut f);
        let t2 = Instant::now();
        dec.push(&f, &mut fields);
        t[0] += t1 - t0;
        t[1] += t2 - t1;
        t[2] += t2.elapsed();
        for fl in fields.drain(..) {
            if verbose {
                println!(
                    "field {n}: {} parity {} locked {}/{} clicks {} noise {:.2}",
                    fl.std.name, fl.parity, fl.locked, fl.std.lines, fl.clicks, fl.noise
                );
            }
            if let Some(dir) = out {
                std::fs::create_dir_all(dir).unwrap();
                std::fs::write(dir.join(format!("field{n}.ppm")), ppm(&fl)).unwrap();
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
    println!(
        "% of a core: halfband {:.1}, demod {:.1}, video {:.1} | at 20 MS/s {:.1}",
        pct(best[0]),
        pct(best[1]),
        pct(best[2]),
        pct(best[1] + best[2])
    );
}

/// BT.601 limited range to RGB, each field line twice.
fn ppm(f: &video::Field) -> Vec<u8> {
    let w = video::WIDTH;
    let mut data = format!("P6\n{} {}\n255\n", w, 2 * f.std.lines).into_bytes();
    let mut row = vec![0u8; 3 * w];
    for y in 0..f.std.lines {
        for x in 0..w {
            let l = 1.164 * (f.y[y * w + x] as f32 - 16.0);
            let (u, v) = (f.cb[y * w / 2 + x / 2] as f32 - 128.0, f.cr[y * w / 2 + x / 2] as f32 - 128.0);
            let rgb = [l + 1.596 * v, l - 0.392 * u - 0.813 * v, l + 2.017 * u];
            for c in 0..3 {
                row[3 * x + c] = rgb[c].clamp(0.0, 255.0) as u8;
            }
        }
        data.extend_from_slice(&row);
        data.extend_from_slice(&row);
    }
    data
}
