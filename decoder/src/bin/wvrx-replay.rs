use std::path::PathBuf;

fn main() {
    let Some(path) = std::env::args().nth(1).map(PathBuf::from) else {
        eprintln!("usage: wvrx-replay CAPTURE.cs16|CAPTURE.bin");
        std::process::exit(2);
    };
    let samples = wvrx::iq::read(&path).unwrap_or_else(|e| {
        eprintln!("{}: {e}", path.display());
        std::process::exit(1);
    });
    let n = samples.len().max(1) as f64;
    let (mut sr, mut si, mut p) = (0f64, 0f64, 0f64);
    for s in &samples {
        sr += s.re as f64;
        si += s.im as f64;
        p += (s.re * s.re + s.im * s.im) as f64;
    }
    println!(
        "samples {} dc {:+.4} {:+.4} rms {:.4} ({:.1} ms at 40 MS/s)",
        samples.len(),
        sr / n,
        si / n,
        (p / n).sqrt(),
        samples.len() as f64 / 40e3
    );
}
