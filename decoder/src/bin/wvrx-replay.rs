use wvrx::digital::{frame::decode_frame, modes, resample::resample, sync::Sync};
use std::path::PathBuf;
use std::time::Instant;

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next().map(PathBuf::from) else {
        eprintln!("usage: wvrx-replay CAPTURE.cs16|CAPTURE.bin [SKIP_SAMPLES [OUTDIR]]");
        std::process::exit(2);
    };
    let skip: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let out = args.next().map(PathBuf::from);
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
        "samples {} start {} cfo {:.3} Hz ({:+} whole bins) cp {:.4} nsym {} runs {}",
        raw.len(),
        s.start,
        s.cfo,
        s.whole_bins,
        s.cp_ratio,
        s.nsym(),
        runs.len()
    );
    let mut frames = 0;
    for (i, &(a, b)) in runs.iter().enumerate() {
        let nxt = runs.get(i + 1).map(|r| r.0);
        let m = modes::detect(b - a, nxt.map(|n| n - a));
        if b + m.ndata > s.nsym() {
            break;
        }
        let f = decode_frame(&s, a, b, nxt, m);
        let noisy = f.slots.iter().filter(|&&v| v & 0x10 != 0).count();
        println!(
            "frame {frames}: {} o0 {} rot {} hp0 {:.3} specials {:?} gap {} slots {} noisy {}",
            m.name,
            f.o0,
            f.rot,
            f.hp_zero_fraction,
            f.specials,
            f.gap,
            f.slots.len(),
            noisy
        );
        if let Some(dir) = &out {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join(format!("f{frames}.slots.bin")), &f.slots).unwrap();
        }
        frames += 1;
    }
    let t3 = Instant::now();
    println!(
        "ms: resample {:.1} sync+runs {:.1} frames {:.1}",
        (t1 - t0).as_secs_f64() * 1e3,
        (t2 - t1).as_secs_f64() * 1e3,
        (t3 - t2).as_secs_f64() * 1e3
    );
}
