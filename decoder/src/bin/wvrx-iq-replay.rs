//! A stand-in for wvrx-iq: plays captures as an AVIQ stream at their real rate, for testing wvrx-live and the
//! server without an adapter. Each pass through a looped capture is a new generation, as a restarted stream would be.
//!
//! Captures are 40 MS/s (--fs to say otherwise). `synth:ntsc` in place of a capture is FM NTSC colour bars made up here
//! at 40 MS/s, for testing analog timing without a capture; it loops without a new generation. --half starts at 20 MS/s, as the adapter runs for analog; like
//! wvrx-iq, it takes `mode digital|analog` and `rate 20|40` on stdin, and ignores `freq`. --switch S plays the next
//! capture every S seconds, as if the VTX changed. --snr DB adds noise and --cfo HZ a carrier offset, to imitate a
//! weaker signal or another crystal. --seconds stops after that much signal. --digital-rate 20 keeps `mode digital` at
//! 20 MS/s; every mode command is a retune, a new generation. Each frame carries the host time it was written at, as
//! wvrx-iq stamps a bank's arrival. --drop-every N leaves out every Nth bank, its seq skipped, as a lost USB bank;
//! --stamp-jitter MS makes each stamp up to that much late, as USB delivery would.

use wvrx::analog::demod::Halfband;
use wvrx::aviq::{Header, host_now_us, write_frame};
use num_complex::Complex32 as C32;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

static HALF: AtomicBool = AtomicBool::new(false);
static DIGITAL20: AtomicBool = AtomicBool::new(false);
static RETUNES: AtomicU32 = AtomicU32::new(0);

fn main() {
    let mut args = std::env::args().skip(1);
    let mut paths = vec![];
    let (mut fs, mut looped, mut fast, mut seconds) = (40e6, false, false, f64::INFINITY);
    let (mut switch, mut snr, mut cfo) = (None::<f64>, None::<f32>, 0f64);
    let (mut drop_every, mut dropped, mut jitter_us) = (0u64, false, 0f64);
    let num = |v: Option<String>, what: &str| -> f64 { v.and_then(|v| v.parse().ok()).unwrap_or_else(|| panic!("{what}")) };
    while let Some(a) = args.next() {
        match a.as_str() {
            "--fs" => fs = num(args.next(), "--fs HZ"),
            "--loop" => looped = true,
            "--fast" => fast = true,
            "--half" => HALF.store(true, Ordering::Relaxed),
            "--seconds" => seconds = num(args.next(), "--seconds S"),
            "--switch" => switch = Some(num(args.next(), "--switch S")),
            "--snr" => snr = Some(num(args.next(), "--snr DB") as f32),
            "--cfo" => cfo = num(args.next(), "--cfo HZ"),
            "--drop-every" => drop_every = num(args.next(), "--drop-every N") as u64,
            "--stamp-jitter" => jitter_us = num(args.next(), "--stamp-jitter MS") * 1e3,
            "--digital-rate" => DIGITAL20.store(num(args.next(), "--digital-rate 20|40") < 30.0, Ordering::Relaxed),
            _ => paths.push(PathBuf::from(a)),
        }
    }
    if paths.is_empty() {
        eprintln!(
            "usage: wvrx-iq-replay CAPTURE.cs16|.bin|.aviq... [--fs HZ] [--half] [--loop] [--switch S] [--snr DB] [--cfo HZ] [--digital-rate 20|40] [--drop-every N] [--stamp-jitter MS] [--fast] [--seconds S]"
        );
        std::process::exit(2);
    }
    let caps: Vec<Vec<C32>> = paths
        .iter()
        .map(|p| {
            if p.as_os_str() == "synth:ntsc" {
                return synth_ntsc(fs);
            }
            wvrx::iq::read(p).unwrap_or_else(|e| {
                eprintln!("{}: {e}", p.display());
                std::process::exit(1);
            })
        })
        .collect();
    // Made-up signal joins up seamlessly with itself, so looping it is no restart.
    let seamless = paths.iter().all(|p| p.as_os_str() == "synth:ntsc");
    std::thread::spawn(commands);
    let mut out = std::io::BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    let t0 = Instant::now();
    // Signal time at 40 MS/s samples, the clock for pacing and switching.
    let (mut sent, mut seq, mut generation) = (0u64, 0u64, 0u32);
    let mut cur = 0;
    let mut half = HALF.load(Ordering::Relaxed);
    let mut retunes = 0;
    let (mut hb, mut z) = (Halfband::new(), vec![]);
    let mut noise = Noise::new(snr, &caps[0]);
    let mut phase = 0f64;
    let mut next_switch = switch.map(|s| (s * fs) as u64);
    loop {
        for c in caps[cur].chunks(8192) {
            let h_now = HALF.load(Ordering::Relaxed);
            let r_now = RETUNES.load(Ordering::Relaxed);
            if h_now != half || r_now != retunes {
                (half, retunes) = (h_now, r_now);
                generation += 1;
                hb = Halfband::new();
            }
            let mut x = c.to_vec();
            noise.add(&mut x);
            if cfo != 0.0 {
                let w = 2.0 * std::f64::consts::PI * cfo / fs;
                for v in &mut x {
                    *v *= C32::new(phase.cos() as f32, phase.sin() as f32);
                    phase = (phase + w) % (2.0 * std::f64::consts::PI);
                }
            }
            let (data, rate) = if half {
                z.clear();
                hb.push(&x, &mut z);
                (&z[..], fs / 2.0)
            } else {
                (&x[..], fs)
            };
            let late = if jitter_us > 0.0 { (noise.uniform() * jitter_us) as u64 } else { 0 };
            let h = Header { flags: dropped as u16, generation, seq, fs: rate, host_us: host_now_us() + late, ..Default::default() };
            dropped = drop_every > 0 && seq % drop_every == drop_every - 1;
            if !dropped && write_frame(&mut out, &h, data).is_err() {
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
            if next_switch.is_some_and(|n| sent >= n) {
                next_switch = next_switch.map(|n| n + (switch.unwrap() * fs) as u64);
                cur = (cur + 1) % caps.len();
                noise = Noise::new(snr, &caps[cur]);
                generation += !seamless as u32;
                break;
            }
        }
        generation += !seamless as u32;
        if !looped && switch.is_none() && cur + 1 == caps.len() {
            break;
        }
        if switch.is_none() {
            cur = (cur + 1) % caps.len();
        }
    }
}

/// wvrx-iq's stdin commands that change what a replay sends: the rate. Others are accepted and ignored.
fn commands() {
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { return };
        let mut w = line.split_whitespace();
        match (w.next(), w.next()) {
            (Some("mode"), Some("digital")) => {
                HALF.store(DIGITAL20.load(Ordering::Relaxed), Ordering::Relaxed);
                RETUNES.fetch_add(1, Ordering::Relaxed);
            }
            (Some("mode"), Some("analog")) => {
                HALF.store(true, Ordering::Relaxed);
                RETUNES.fetch_add(1, Ordering::Relaxed);
            }
            (Some("rate"), Some("40")) => HALF.store(false, Ordering::Relaxed),
            (Some("rate"), Some("20")) => HALF.store(true, Ordering::Relaxed),
            _ => {}
        }
    }
}

/// Gaussian noise at a fixed power below the capture's own.
struct Noise {
    sd: f32,
    seed: u64,
}

impl Noise {
    fn new(snr: Option<f32>, cap: &[C32]) -> Self {
        let sd = snr.map_or(0.0, |db| {
            let p = cap.iter().map(|v| v.norm_sqr()).sum::<f32>() / cap.len() as f32;
            (p / 10f32.powf(db / 10.0) / 2.0).sqrt()
        });
        Noise { sd, seed: 0x9e3779b97f4a7c15 }
    }

    fn add(&mut self, x: &mut [C32]) {
        if self.sd == 0.0 {
            return;
        }
        for v in x {
            let (a, b) = (self.uniform(), self.uniform());
            let r = (-2.0 * a.ln()).sqrt() as f32 * self.sd;
            let t = (2.0 * std::f64::consts::PI * b) as f32;
            *v += C32::new(r * t.cos(), r * t.sin());
        }
    }

    fn uniform(&mut self) -> f64 {
        self.seed = self.seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.seed >> 11) as f64 / (1u64 << 53) as f64).max(1e-12)
    }
}

/// Six frames of FM NTSC colour bars at fs, which repeat seamlessly: white is 3 MHz above blanking and the sync tip
/// 1.2 MHz below, near an analog VTX's deviation, at an amplitude like the adapter's.
fn synth_ntsc(fs: f64) -> Vec<C32> {
    let (h, fsc) = (63.555_556e-6, 3_579_545.45);
    let rgb = [(0.75, 0.75, 0.75), (0.75, 0.75, 0.0), (0.0, 0.75, 0.75), (0.0, 0.75, 0.0), (0.75, 0.0, 0.75), (0.75, 0.0, 0.0), (0.0, 0.0, 0.75)];
    let n = (6.0 * 525.0 * h * fs).round() as usize;
    let mut phase = 0f64;
    (0..n)
        .map(|k| {
            let t = k as f64 / fs;
            let half = (t / (h / 2.0)) as usize % 1050;
            let (tl, w) = (t % h, 2.0 * std::f64::consts::PI * fsc * t);
            let ire = if (6..12).contains(&half) || (531..537).contains(&half) {
                if t % (h / 2.0) < h / 2.0 - 4.7e-6 { -40.0 } else { 0.0 }
            } else if tl < 4.7e-6 {
                -40.0
            } else if (5.3e-6..7.8e-6).contains(&tl) {
                -20.0 * w.sin()
            } else if (9.4e-6..62e-6).contains(&tl) {
                let (r, g, b) = rgb[((tl - 9.4e-6) / 52.6e-6 * 7.0) as usize];
                let y = 0.299 * r + 0.587 * g + 0.114 * b;
                7.5 + 92.5 * y + 92.5 * (0.492 * (b - y) * w.sin() + 0.877 * (r - y) * w.cos())
            } else {
                0.0
            };
            phase = (phase + 2.0 * std::f64::consts::PI * 0.03e6 * ire / fs) % (2.0 * std::f64::consts::PI);
            C32::new(40.0 * phase.cos() as f32, 40.0 * phase.sin() as f32)
        })
        .collect()
}
