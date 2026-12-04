use wvrx::digital::{codec, frame::decode_frame, modes, resample::resample, sync::{training_runs, Sync}};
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
    let spec = s.spectra();
    let runs = training_runs(&spec);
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
    let mut stages = [std::time::Duration::ZERO; 4];
    let mut t_codec = std::time::Duration::ZERO;
    for (i, &(a, b)) in runs.iter().enumerate() {
        let nxt = runs.get(i + 1).map(|r| r.0);
        let m = modes::detect(b - a, nxt.map(|n| n - a));
        if b + m.ndata > s.nsym() {
            break;
        }
        let f = decode_frame(&spec, a, b, nxt, m);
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
        for (a, b) in stages.iter_mut().zip(f.stages) {
            *a += b;
        }
        let tc = Instant::now();
        let pic = codec::decode_picture(m, &f.slots, true);
        t_codec += tc.elapsed();
        if let Some(dir) = &out {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join(format!("f{frames}.slots.bin")), &f.slots).unwrap();
            let le = |v: &[i16]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
            std::fs::write(dir.join(format!("f{frames}.Y.bin")), le(&pic.y)).unwrap();
            std::fs::write(dir.join(format!("f{frames}.Cb.bin")), le(&pic.cb)).unwrap();
            std::fs::write(dir.join(format!("f{frames}.Cr.bin")), le(&pic.cr)).unwrap();
            write_ppm(&dir.join(format!("f{frames}.ppm")), &pic, if m.wide { pic.width * 16 / 12 } else { pic.width });
        }
        frames += 1;
    }
    let t3 = Instant::now();
    let ms = |d: std::time::Duration| d.as_secs_f64() * 1e3 / frames.max(1) as f64;
    println!(
        "ms a frame: fft {:.2} channel+equalize {:.2} trim {:.2} slots {:.2} codec {:.2}",
        ms(stages[0]),
        ms(stages[1]),
        ms(stages[2]),
        ms(stages[3]),
        ms(t_codec)
    );
    println!(
        "ms: resample {:.1} sync+runs {:.1} frames {:.1}",
        (t1 - t0).as_secs_f64() * 1e3,
        (t2 - t1).as_secs_f64() * 1e3,
        (t3 - t2).as_secs_f64() * 1e3
    );
}

fn write_ppm(path: &std::path::Path, p: &codec::Picture, width: usize) {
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
