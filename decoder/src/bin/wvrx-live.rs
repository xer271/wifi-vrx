//! Live analog video: an AVIQ stream (wvrx-iq, or wvrx-iq-replay) on stdin, raw yuv422p frames (one per field,
//! deinterlaced) on stdout, a status line a second on stderr.
//!
//!   wvrx-iq --freq 5800 | wvrx-live | ffplay -f rawvideo -pixel_format yuv422p -video_size 720x480 -framerate 59.94 -

use wvrx::analog::{
    post::Post,
    demod::{Demod, Halfband},
    video::{self, NTSC, Standard},
};
use wvrx::aviq::read_frame;
use num_complex::Complex32 as C32;
use std::f64::consts::PI;
use std::io::{IsTerminal, Write};
use std::time::Instant;

/// Mixes the requested frequency to 0 Hz: a rotating phasor, renormalised each block.
struct Nco {
    hz: f64,
    fs: f64,
    rot: C32,
}

impl Nco {
    fn mix(&mut self, x: &mut [C32]) {
        if self.hz == 0.0 {
            return;
        }
        let w = -2.0 * PI * self.hz / self.fs;
        let step = C32::new(w.cos() as f32, w.sin() as f32);
        let mut r = self.rot;
        for v in x.iter_mut() {
            *v *= r;
            r *= step;
        }
        self.rot = r / r.norm();
    }
}

fn write_frame(out: &mut impl Write, data: &[u8]) -> std::io::Result<()> {
    out.write_all(data)?;
    out.flush()
}

fn blank(std: &Standard) -> Vec<u8> {
    let n = video::WIDTH * 2 * std.lines;
    let mut b = vec![16u8; n];
    b.resize(2 * n, 128);
    b
}

fn main() {
    if std::env::var("WVRX_QOS").map_or(true, |v| v != "0") {
        wvrx::qos::interactive();
    }
    let mut stdin = std::io::stdin().lock();
    let stdout = std::io::stdout();
    let video_out = !stdout.is_terminal();
    let mut out = stdout.lock();
    let (mut iq, mut raw, mut z, mut f, mut fields) = (vec![], vec![], vec![], vec![], vec![]);
    let (mut hb, mut dm, mut dec) = (Halfband::new(), Demod::new(), video::Decoder::new());
    let mut nco = Nco { hz: 0.0, fs: 20e6, rot: C32::new(1.0, 0.0) };
    // The adapter's own DC offset, about 12 counts: without a signal it outweighs the noise, and after the NCO it is
    // a steady tone the discriminator reads as a constant dark level instead of snow.
    let mut dc = C32::new(0.0, 0.0);
    let mut generation = None;
    let mut std: &'static Standard = &NTSC;
    let mut post = Post::new();
    post.tnr = std::env::var("WVRX_TNR").map_or(true, |v| v != "0");
    // Input time, in fields' worth, since the last field went out: past two, send a blank one to keep players going.
    let (mut since_field, mut fields_s, mut drops) = (0.0f64, Second::default(), 0u64);
    let mut cpu = std::time::Duration::ZERO;
    let mut next_status = Instant::now();
    loop {
        let h = match read_frame(&mut stdin, &mut iq, &mut raw) {
            Ok(Some(h)) => h,
            Ok(None) => break,
            Err(e) => {
                eprintln!("wvrx-live: {e}");
                std::process::exit(1);
            }
        };
        let t0 = Instant::now();
        if generation != Some(h.generation) {
            generation = Some(h.generation);
            // The video decoder carries on: its flywheel rides over the gap, so a retune shows snow, not black.
            (hb, dm) = (Halfband::new(), Demod::new());
            nco = Nco { hz: h.shift_hz, fs: h.fs, rot: C32::new(1.0, 0.0) };
        }
        drops += h.dropped() as u64;
        if !iq.is_empty() {
            let mean = iq.iter().sum::<C32>() / iq.len() as f32;
            dc += (mean - dc) * 0.05;
            iq.iter_mut().for_each(|v| *v -= dc);
        }
        nco.hz = h.shift_hz;
        nco.mix(&mut iq);
        let z: &[C32] = if h.fs > 30e6 {
            z.clear();
            hb.push(&iq, &mut z);
            &z
        } else {
            &iq
        };
        f.clear();
        dm.push(z, &mut f);
        dec.push(&f, &mut fields);
        cpu += t0.elapsed();
        since_field += iq.len() as f64 / h.fs * std.field_rate();
        for fl in fields.drain(..) {
            std = fl.std;
            since_field = 0.0;
            fields_s.fields += 1;
            fields_s.clicks += fl.clicks;
            fields_s.noise = fl.noise;
            let frame = post.frame(fl);
            if video_out && write_frame(&mut out, &frame.data).is_err() {
                return;
            }
        }
        if since_field > 2.0 {
            since_field -= 1.0;
            if video_out && write_frame(&mut out, &blank(std)).is_err() {
                return;
            }
        }
        if Instant::now() >= next_status {
            status(&dec, std, fields_s, drops, cpu);
            fields_s = Second::default();
            cpu = std::time::Duration::ZERO;
            next_status += std::time::Duration::from_secs(1);
        }
    }
    status(&dec, std, fields_s, drops, cpu);
}

#[derive(Default)]
struct Second {
    fields: u32,
    clicks: usize,
    noise: f32,
}

fn status(dec: &video::Decoder, std: &Standard, sec: Second, drops: u64, cpu: std::time::Duration) {
    let s = &dec.stats;
    eprintln!(
        "{{\"locked\":{},\"std\":\"{}\",\"fields\":{},\"clicks\":{},\"noise\":{:.1},\"acquisitions\":{},\"losses\":{},\"drops\":{drops},\"cpu\":{:.3}}}",
        dec.locked(),
        std.name,
        sec.fields,
        sec.clicks,
        sec.noise,
        s.acquisitions,
        s.losses,
        cpu.as_secs_f64()
    );
}
