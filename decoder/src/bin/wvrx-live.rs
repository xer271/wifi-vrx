//! Live video, analog or digital video: an AVIQ stream (wvrx-iq, or wvrx-iq-replay) on stdin, 1280x720 yuv420p frames at
//! 60 a second on stdout, a status line a second on stderr.
//!
//! Analog decodes at 20 or 40 MS/s. While analog has no lock, a cyclic-prefix detector looks for digital video (it works
//! at 20 MS/s too); on finding it, the status asks for 40 MS/s (`"want":"digital"`), which the server passes to
//! wvrx-iq, and the digital video decoder takes over until its lock is lost.
//!
//!   wvrx-iq --freq 5800 | wvrx-live | ffplay -f rawvideo -pixel_format yuv420p -video_size 1280x720 -framerate 60 -

use wvrx::analog::{
    demod::{Demod, Halfband},
    post::Post,
    video::{self, NTSC, Standard},
};
use wvrx::aviq::{Header, read_frame};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, channel, sync_channel};
use std::sync::atomic::{AtomicBool, Ordering};
use wvrx::canvas::{self, Canvas};
use wvrx::digital::{self, detect::cp_score};
use num_complex::Complex32 as C32;
use std::f64::consts::PI;
use std::io::{IsTerminal, Write};
use std::time::{Duration, Instant};

/// A detector block scoring this or more is digital video; analog captures never passed 3.4, noise sits near 2.5.
const DIGITAL_SCORE: f32 = 4.5;
/// Symbols per detector block: about 12 ms.
const DETECT_SYMBOLS: f64 = 300.0;
/// Seconds of signal at 40 MS/s for the digital video decoder to produce a frame before giving the channel back to analog.
const DIGITAL_GRACE: f64 = 2.0;
/// Seconds without a digital video frame before its lock counts as lost.
const DIGITAL_LOST: f64 = 0.5;
/// After digital video was asked for and never decoded, seconds before the detector may ask again.
const DIGITAL_BACKOFF: f64 = 10.0;

/// Mixes the requested frequency to 0 Hz: a rotating phasor, renormalised each block.
struct Nco {
    hz: f64,
    fs: f64,
    rot: C32,
}

impl Nco {
    /// x[k] = (x[k] - dc) e^(-jωk), continuing the phase from the last call.
    fn mix(&mut self, x: &mut [C32], dc: C32) {
        if self.hz == 0.0 {
            x.iter_mut().for_each(|v| *v -= dc);
            return;
        }
        let w = -2.0 * PI * self.hz / self.fs;
        let step = C32::new(w.cos() as f32, w.sin() as f32);
        // Eight phasors a sample apart, each advanced by eight samples: independent multiplies that vectorise.
        let mut r = [C32::new(0.0, 0.0); 8];
        r[0] = self.rot;
        for k in 1..8 {
            r[k] = r[k - 1] * step;
        }
        let step8 = r[7] * step / self.rot;
        let mut chunks = x.chunks_exact_mut(8);
        for c in &mut chunks {
            for k in 0..8 {
                c[k] = (c[k] - dc) * r[k];
                r[k] *= step8;
            }
        }
        let mut next = r[0];
        for (k, v) in chunks.into_remainder().iter_mut().enumerate() {
            *v = (*v - dc) * r[k];
            next = r[k] * step;
        }
        self.rot = next / next.norm();
    }
}

struct Analog {
    dec: video::Decoder,
    post: Post,
    std: &'static Standard,
}

#[derive(Default)]
struct Second {
    fields: u32,
    clicks: usize,
    noise: f32,
    digital_frames: u32,
    // From a new picture being ready to the frame that carries it going out, summed, and how many.
    wait: Duration,
    waited: u32,
}

/// One AVIQ frame after the front end: mixed to 0 Hz, with its discriminator output while analog runs.
struct Block {
    h: Header,
    iq: Vec<C32>,
    f: Vec<f32>,
    cpu: Duration,
}

/// Reading, DC, NCO and the FM discriminator, on a thread of their own so a stream can spread over two efficiency
/// cores. Blocks come back on `free` for reuse.
fn front_end(tx: SyncSender<Block>, free: Receiver<Block>, analog: Arc<AtomicBool>) {
    wvrx::qos::from_env();
    let mut stdin = std::io::stdin().lock();
    let (mut raw, mut z) = (vec![], vec![]);
    let (mut hb, mut dm) = (Halfband::new(), Demod::new());
    let mut nco = Nco { hz: 0.0, fs: 20e6, rot: C32::new(1.0, 0.0) };
    // The adapter's own DC offset, about 12 counts: without a signal it outweighs the noise, and after the NCO it is
    // a steady tone the discriminator reads as a constant dark level instead of snow.
    let mut dc = C32::new(0.0, 0.0);
    let mut generation = None;
    loop {
        let mut b = free.try_recv().unwrap_or_else(|_| Block { h: Header::default(), iq: vec![], f: vec![], cpu: Duration::ZERO });
        let h = match read_frame(&mut stdin, &mut b.iq, &mut raw) {
            Ok(Some(h)) => h,
            Ok(None) => return,
            Err(e) => {
                eprintln!("wvrx-live: {e}");
                std::process::exit(1);
            }
        };
        let t0 = Instant::now();
        if generation != Some(h.generation) {
            generation = Some(h.generation);
            (hb, dm) = (Halfband::new(), Demod::new());
            nco = Nco { hz: h.shift_hz, fs: h.fs, rot: C32::new(1.0, 0.0) };
        }
        if !b.iq.is_empty() {
            let mean = b.iq.iter().sum::<C32>() / b.iq.len() as f32;
            dc += (mean - dc) * 0.05;
        }
        nco.hz = h.shift_hz;
        nco.mix(&mut b.iq, dc);
        b.f.clear();
        if analog.load(Ordering::Relaxed) {
            let x: &[C32] = if h.fs > 30e6 {
                z.clear();
                hb.push(&b.iq, &mut z);
                &z
            } else {
                &b.iq
            };
            dm.push(x, &mut b.f);
        }
        (b.h, b.cpu) = (h, t0.elapsed());
        if tx.send(b).is_err() {
            return;
        }
    }
}

fn main() {
    wvrx::qos::from_env();
    STAMP.store(std::env::var("WVRX_STAMP").is_ok_and(|v| v == "1"), Ordering::Relaxed);
    let stdout = std::io::stdout();
    let video_out = !stdout.is_terminal();
    let mut out = stdout.lock();
    let (mut fields, mut frames) = (vec![], vec![]);
    let mut an = Analog { dec: video::Decoder::new(), post: Post::new(), std: &NTSC };
    an.post.tnr = std::env::var("WVRX_TNR").map_or(true, |v| v != "0");
    let mut digital: Option<digital::stream::Decoder> = None;
    let mut generation = None;
    // Digital video at 20 MS/s (WVRX_DIGITAL_RATE=20) keeps the rate, so the retune after asking is what says it's tuned.
    let digital20 = std::env::var("WVRX_DIGITAL_RATE").is_ok_and(|v| v == "20");
    let mut digital_tuned = false;
    let (mut analog_pic, mut digital_pic, mut scratch) = (Canvas::new(), Canvas::new(), vec![]);
    // Signal time in seconds, which paces the output and the digital video timers.
    let mut t = 0f64;
    let mut next_out = 0f64;
    let (mut want_digital, mut digital_asked, mut digital_last, mut backoff_until) = (false, 0f64, f64::NEG_INFINITY, 0f64);
    let (mut det_buf, mut det_hits, mut score) = (Vec::<C32>::new(), 0u32, 0f32);
    let (mut digital_mode, mut sec, mut drops) = ("", Second::default(), 0u64);
    let mut cpu = Duration::ZERO;
    let mut next_status = Instant::now();
    // When the analog and digital video pictures last became new and haven't gone out yet.
    let (mut ready_an, mut ready_digital): (Option<Instant>, Option<Instant>) = (None, None);
    let analog_on = Arc::new(AtomicBool::new(true));
    // About 13 ms of blocks at 20 MS/s: room for jitter between the threads, not for latency.
    let (tx, rx) = sync_channel::<Block>(32);
    let (free_tx, free_rx) = channel();
    std::thread::spawn({
        let a = analog_on.clone();
        move || front_end(tx, free_rx, a)
    });
    while let Ok(b) = rx.recv() {
        let (h, iq) = (b.h, &b.iq);
        let t0 = Instant::now();
        cpu += b.cpu;
        if generation != Some(h.generation) {
            generation = Some(h.generation);
            digital_tuned = want_digital;
            // The video decoder carries on: its flywheel rides over the gap, so a retune shows snow, not black.
            digital = None;
            det_buf.clear();
        }
        drops += h.dropped() as u64;
        let dt = iq.len() as f64 / h.fs;
        t += dt;
        let digital_live = t - digital_last < DIGITAL_LOST;
        let tuned = if digital20 { digital_tuned } else { h.fs > 30e6 };

        if tuned && want_digital {
            let d = digital.get_or_insert_with(|| digital::stream::Decoder::at(h.fs));
            d.push(&iq, &mut frames);
            for fr in frames.drain(..) {
                digital_last = t;
                digital_mode = fr.slots.mode.name;
                sec.digital_frames += 1;
                digital_pic.digital(&fr.picture, fr.slots.mode.wide, &mut scratch);
                ready_digital.get_or_insert_with(Instant::now);
            }
            // Never decoded since asking, or lost for long enough: give the channel back to analog for a while.
            let since = if digital_last > digital_asked { t - digital_last } else { t - digital_asked };
            if since > DIGITAL_GRACE {
                want_digital = false;
                digital = None;
                if digital_last < digital_asked {
                    backoff_until = t + DIGITAL_BACKOFF;
                }
            }
        }

        // Analog runs unless digital video is showing pictures.
        if !(want_digital && digital_live) {
            an.dec.push(&b.f, &mut fields);
            for fl in fields.drain(..) {
                an.std = fl.std;
                sec.fields += 1;
                sec.clicks += fl.clicks;
                sec.noise = fl.noise;
                let frame = an.post.frame(fl);
                analog_pic.analog(&frame.data, video::WIDTH, frame.height);
                ready_an.get_or_insert_with(Instant::now);
            }
            if an.dec.locked() {
                want_digital = false;
            }
            // The detector looks while analog has no lock and the decoder isn't at 40 MS/s trying digital video. Two blocks
            // in a row decide either way, so one noisy block doesn't flip the rate.
            if !an.dec.locked() && !(want_digital && tuned) && t >= backoff_until {
                det_buf.extend_from_slice(&iq);
                let block = (DETECT_SYMBOLS * digital::consts::SYM as f64 * h.fs / digital::consts::FS) as usize;
                if det_buf.len() >= block {
                    score = cp_score(&det_buf[..block], h.fs);
                    det_buf.clear();
                    det_hits = if (score >= DIGITAL_SCORE) != want_digital { det_hits + 1 } else { 0 };
                    if det_hits >= 2 {
                        want_digital = !want_digital;
                        digital_asked = t;
                        digital_tuned = false;
                        det_hits = 0;
                    }
                }
            } else {
                det_buf.clear();
                det_hits = 0;
            }
        }
        cpu += t0.elapsed();
        analog_on.store(!(want_digital && t - digital_last < DIGITAL_LOST), Ordering::Relaxed);

        let mode = if want_digital && digital_live {
            "digital"
        } else if an.dec.locked() {
            "analog"
        } else {
            "none"
        };
        let (pic, ready) = if mode == "digital" { (&digital_pic, &mut ready_digital) } else { (&analog_pic, &mut ready_an) };
        while t >= next_out {
            next_out += 1.0 / canvas::RATE;
            if video_out && write_frame(&mut out, &pic.data).is_err() {
                return;
            }
            if let Some(r) = ready.take() {
                sec.wait += r.elapsed();
                sec.waited += 1;
            }
        }
        if Instant::now() >= next_status {
            let want = if want_digital { "digital" } else { "analog" };
            status(&an, mode, want, score, digital_mode, &sec, drops, cpu);
            sec = Second::default();
            cpu = Duration::ZERO;
            next_status += Duration::from_secs(1);
        }
        let _ = free_tx.send(b);
    }
}

fn write_frame(out: &mut impl Write, data: &[u8]) -> std::io::Result<()> {
    if STAMP.load(Ordering::Relaxed) {
        let mut d = data.to_vec();
        stamp(&mut d);
        out.write_all(&d)?;
    } else {
        out.write_all(data)?;
    }
    out.flush()
}

static STAMP: AtomicBool = AtomicBool::new(false);

/// Writes the wall-clock milliseconds (mod 2^32) as 32 black and white bars, 40 pixels each, across the bottom 16
/// rows, so a viewer can measure the delay from here to its screen.
fn stamp(d: &mut [u8]) {
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u32;
    let w = canvas::WIDTH;
    for y in canvas::HEIGHT - 16..canvas::HEIGHT {
        for b in 0..32 {
            let v = if ms >> (31 - b) & 1 == 1 { 235 } else { 16 };
            d[y * w + b * 40..y * w + b * 40 + 40].fill(v);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn status(an: &Analog, mode: &str, want: &str, score: f32, digital_mode: &str, sec: &Second, drops: u64, cpu: Duration) {
    let s = &an.dec.stats;
    eprintln!(
        "{{\"mode\":\"{mode}\",\"want\":\"{want}\",\"locked\":{},\"std\":\"{}\",\"fields\":{},\"clicks\":{},\"noise\":{:.1},\"acquisitions\":{},\"losses\":{},\"digital_score\":{score:.2},\"digital_mode\":\"{digital_mode}\",\"digital_frames\":{},\"drops\":{drops},\"cpu\":{:.3},\"wait_ms\":{:.1}}}",
        mode != "none",
        an.std.name,
        sec.fields,
        sec.clicks,
        sec.noise,
        s.acquisitions,
        s.losses,
        sec.digital_frames,
        cpu.as_secs_f64(),
        sec.wait.as_secs_f64() * 1e3 / sec.waited.max(1) as f64
    );
}
