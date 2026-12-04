use wvrx::digital::{resample::resample, sync::Sync};
use std::path::PathBuf;
use std::time::Instant;

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next().map(PathBuf::from) else {
        eprintln!("usage: wvrx-replay CAPTURE.cs16|CAPTURE.bin [SKIP_SAMPLES]");
        std::process::exit(2);
    };
    let skip: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let raw = wvrx::iq::read(&path).unwrap_or_else(|e| {
        eprintln!("{}: {e}", path.display());
        std::process::exit(1);
    });
    let raw = &raw[skip.min(raw.len())..];
    let t0 = Instant::now();
    let y = resample(raw);
    let t1 = Instant::now();
    let s = Sync::new(&y);
    let runs = s.training_runs();
    let t2 = Instant::now();
    println!(
        "samples {} start {} cfo {:.3} Hz ({:+} whole bins) cp {:.4} nsym {} runs {:?}",
        raw.len(),
        s.start,
        s.cfo,
        s.whole_bins,
        s.cp_ratio,
        s.nsym(),
        runs
    );
    println!(
        "ms: resample {:.1} sync+runs {:.1}",
        (t1 - t0).as_secs_f64() * 1e3,
        (t2 - t1).as_secs_f64() * 1e3
    );
}
