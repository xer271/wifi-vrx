//! Decode a digital video capture. WVRX_BENCH=N repeats the decode N times and prints each stage's best time as a share
//! of one core (ms of CPU per second of signal / 10). WVRX_STREAM=N runs the streaming decoder, N samples at a
//! time. WVRX_RATE=20 first cuts a 40 MS/s capture to 20 MS/s, low-passed at WVRX_BW MHz (default 9.5) as the
//! adapter's own filter would, and streams that. WVRX_CONCEAL=off|bin|damage picks the concealment (damage by default);
//! with damage, OUTDIR also gets each frame's per-block expected damage (f*.damage.bin, f32).

use wvrx::digital::{
    codec,
    frame::{FrameSlots, decode_frame},
    stream::Decoder,
    modes,
    resample::resample,
    sync::{Sync, training_runs},
};
use num_complex::Complex32 as C32;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const STAGES: [&str; 9] = ["resample", "sync", "spectra", "runs", "copy", "equalize", "trim", "slots", "codec"];

fn decode(raw: &[C32], out: Option<&Path>, verbose: bool) -> [Duration; 9] {
    let mut t = [Duration::ZERO; 9];
    let mut tm = Instant::now();
    let lap = |t: &mut [Duration; 9], i: usize, tm: &mut Instant| {
        let now = Instant::now();
        t[i] += now - *tm;
        *tm = now;
    };
    let y = resample(raw);
    lap(&mut t, 0, &mut tm);
    let s = Sync::new(&y);
    lap(&mut t, 1, &mut tm);
    let spec = s.spectra();
    lap(&mut t, 2, &mut tm);
    let runs = training_runs(&spec);
    lap(&mut t, 3, &mut tm);
    if verbose {
        println!(
            "samples {} start {} cfo {:.3} Hz ({:+} whole bins) cp {:.4} nsym {} runs {}",
            raw.len(),
            s.start,
            s.cfo(),
            s.whole_bins,
            s.cp_ratio,
            s.nsym(),
            runs.len()
        );
    }
    let mut frames = 0;
    let mut codec = codec::Codec::new(codec::Conceal::from_env());
    for (i, &(a, b)) in runs.iter().enumerate() {
        let nxt = runs.get(i + 1).map(|r| r.0);
        let m = modes::detect(b - a, nxt.map(|n| n - a));
        if b + m.ndata > s.nsym() {
            break;
        }
        let f = decode_frame(&spec, a, b, nxt, m, codec.conceal == codec::Conceal::Damage);
        for k in 0..4 {
            t[4 + k] += f.stages[k];
        }
        tm = Instant::now();
        let pic = codec.picture(m, &f.slots, &f.doubt);
        lap(&mut t, 8, &mut tm);
        emit(frames, &f, &pic, out, verbose);
        frames += 1;
    }
    t
}

fn emit(frames: usize, f: &FrameSlots, pic: &codec::Picture, out: Option<&Path>, verbose: bool) {
    let m = f.mode;
    if verbose {
        let noisy = f.slots.iter().filter(|&&v| v & 0x10 != 0).count();
        let doubted = f.doubt.iter().filter(|&&v| v != 0).count();
        println!(
            "frame {frames}: {} o0 {} rot {} hp0 {:.3} specials {:?} gap {} slots {} noisy {} doubted {} concealed {} held {}",
            m.name,
            f.o0,
            f.rot,
            f.hp_zero_fraction,
            f.specials,
            f.gap,
            f.slots.len(),
            noisy,
            doubted,
            pic.concealed(),
            pic.held
        );
    }
    if let Some(dir) = out {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(format!("f{frames}.slots.bin")), &f.slots).unwrap();
        let le = |v: &[i16]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        std::fs::write(dir.join(format!("f{frames}.Y.bin")), le(&pic.y)).unwrap();
        std::fs::write(dir.join(format!("f{frames}.Cb.bin")), le(&pic.cb)).unwrap();
        std::fs::write(dir.join(format!("f{frames}.Cr.bin")), le(&pic.cr)).unwrap();
        if !pic.damage.is_empty() {
            let b: Vec<u8> = pic.damage.iter().flat_map(|x| x.to_le_bytes()).collect();
            std::fs::write(dir.join(format!("f{frames}.damage.bin")), b).unwrap();
        }
        let width = if m.wide { pic.width * 16 / 12 } else { pic.width };
        write_ppm(&dir.join(format!("f{frames}.ppm")), pic, width);
    }
}

/// The same through the streaming decoder, fed `chunk` raw samples at a time.
fn decode_stream(raw: &[C32], fs: f64, chunk: usize, out: Option<&Path>, verbose: bool) -> [Duration; 9] {
    let mut d = Decoder::at(fs);
    let mut frames = vec![];
    let mut n = 0;
    let (mut lag, mut burst, mut worst) = (0u64, Duration::ZERO, Duration::ZERO);
    for c in raw.chunks(chunk).map(Some).chain([None]) {
        match c {
            Some(c) => d.push(c, &mut frames),
            None => d.finish(&mut frames),
        }
        for f in frames.drain(..) {
            lag += f.ready - f.last;
            burst += f.latency;
            worst = worst.max(f.latency);
            emit(n, &f.slots, &f.picture, out, verbose);
            n += 1;
        }
    }
    if verbose {
        let (cfo, whole) = d.locked().unwrap_or((0.0, 0));
        println!("stream: chunk {chunk} locks {} cfo {cfo:.3} Hz ({whole:+} whole bins) frames {n}", d.locks);
        let sym = wvrx::digital::consts::SYM as f64 / wvrx::digital::consts::FS * 1e3;
        let k = n.max(1) as f64;
        println!(
            "latency: last needed symbol to picture {:.1} symbols ({:.2} ms of signal) plus a decode burst of {:.2} ms (worst {:.2} ms)",
            lag as f64 / k,
            lag as f64 / k * sym,
            burst.as_secs_f64() * 1e3 / k,
            worst.as_secs_f64() * 1e3
        );
    }
    d.stages
}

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
    let fs = std::env::var("WVRX_RATE").map_or(40e6, |v| v.parse::<f64>().unwrap() * 1e6);
    let halved;
    let raw = if fs < 30e6 {
        let bw: f64 = std::env::var("WVRX_BW").map_or(9.5, |v| v.parse().unwrap());
        halved = halve(raw, bw * 1e6 / 40e6);
        &halved[..]
    } else {
        raw
    };
    let reps: usize = std::env::var("WVRX_BENCH").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let chunk: usize = std::env::var("WVRX_STREAM").ok().and_then(|v| v.parse().ok()).unwrap_or(if fs < 30e6 { 65536 } else { 0 });
    let run = |out: Option<&Path>, verbose: bool| {
        if chunk > 0 { decode_stream(raw, fs, chunk, out, verbose) } else { decode(raw, out, verbose) }
    };
    let mut best = run(out.as_deref(), true);
    for _ in 0..reps {
        let t = run(None, false);
        for (b, v) in best.iter_mut().zip(t) {
            *b = (*b).min(v);
        }
    }
    let secs = raw.len() as f64 / fs;
    let pct = |d: Duration| d.as_secs_f64() / secs * 100.0;
    let total: Duration = best.iter().sum();
    let parts: Vec<String> = STAGES.iter().zip(best).map(|(n, d)| format!("{n} {:.1}", pct(d))).collect();
    println!("% of a core: {} | total {:.1}", parts.join(", "), pct(total));
}

/// Every second sample after a low-pass at `fc` of the input rate.
fn halve(raw: &[C32], fc: f64) -> Vec<C32> {
    let h = wvrx::analog::demod::kaiser_sinc(127, fc, 7.0);
    raw.windows(h.len()).step_by(2).map(|w| w.iter().zip(&h).map(|(x, &c)| x * c).sum()).collect()
}

fn write_ppm(path: &Path, p: &codec::Picture, width: usize) {
    let cw = p.width / 2;
    let mut data = format!("P6\n{} {}\n255\n", width, p.height).into_bytes();
    let mut row = vec![0u8; 3 * width];
    for y in 0..p.height {
        codec::row_rgb(
            &p.y[y * p.width..(y + 1) * p.width],
            &p.cb[y * cw..(y + 1) * cw],
            &p.cr[y * cw..(y + 1) * cw],
            p.width,
            &mut row,
            width,
        );
        data.extend_from_slice(&row);
    }
    std::fs::write(path, data).unwrap();
}
