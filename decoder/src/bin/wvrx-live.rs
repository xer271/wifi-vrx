//! Live video, analog or digital video: an AVIQ stream (wvrx-iq, or wvrx-iq-replay) on stdin, 1280x720 yuv420p frames at
//! 60 a second on stdout, a status line a second on stderr.
//!
//! Analog decodes at 20 or 40 MS/s. While analog has no lock, a cyclic-prefix detector looks for digital video (it works
//! at 20 MS/s too); on finding it, the status asks for 40 MS/s (`"want":"digital"`), which the server passes to
//! wvrx-iq, and the digital video decoder takes over until its lock is lost. WVRX_VIDEO_RATE=20 runs the analog video after
//! the discriminator at 20 MS/s instead of 10.
//!
//! WVRX_FIELD_FD=N (WVRX_FIELD_HANDLE=N on Windows, an inherited pipe handle) also writes every analog field on that
//! file descriptor, for recording: 720x480 NV12 with the host time
//! where the field ended and its lock (see wvrx::fields). Banks lost before a bank (a gap in AVIQ seq) are filled with
//! flat signal there, so the line clock runs on through them and the field count follows the signal's time.
//!
//!   wvrx-iq --freq 5800 | wvrx-live | ffplay -f rawvideo -pixel_format yuv420p -video_size 1280x720 -framerate 60 -

use wvrx::analog::{
    demod::{Demod, Halfband, Rate},
    post::Post,
    video::{self, NTSC, Standard},
};
use wvrx::aviq::{Baseband, Header, host_now_us, read_frame};
use wvrx::fields::{self, Clock};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, channel, sync_channel};
use std::sync::atomic::{AtomicBool, Ordering};
use wvrx::canvas::{self, Canvas};
use wvrx::digital::{self, detect::cp_score};
use num_complex::Complex32 as C32;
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

struct Analog {
    rate: Rate,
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
fn front_end(tx: SyncSender<Block>, free: Receiver<Block>, analog: Arc<AtomicBool>, rate: Rate) {
    wvrx::qos::from_env();
    let mut stdin = std::io::stdin().lock();
    let (mut raw, mut z) = (vec![], vec![]);
    let (mut hb, mut dm) = (Halfband::new(), Demod::new(rate));
    let mut bb = Baseband::new();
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
        let mut h = h;
        if h.host_us == 0 {
            h.host_us = host_now_us();
        }
        if generation != Some(h.generation) {
            generation = Some(h.generation);
            (hb, dm) = (Halfband::new(), Demod::new(rate));
        }
        bb.push(&h, &mut b.iq);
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
    let rate = Rate::from_env();
    let mut an = Analog { rate, dec: video::Decoder::new(rate), post: Post::new(), std: &NTSC };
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
    let mut rec = FieldOut::from_env(rate.fs());
    // About 13 ms of blocks at 20 MS/s: room for jitter between the threads, not for latency.
    let (tx, rx) = sync_channel::<Block>(32);
    let (free_tx, free_rx) = channel();
    std::thread::spawn({
        let a = analog_on.clone();
        move || front_end(tx, free_rx, a, rate)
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
        let filled = rec.as_mut().map_or(false, |r| r.before_block(&h, b.f.len(), &mut an.dec, &mut fields));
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
            if let Some(r) = rec.as_mut() {
                r.clock.push(b.f.len(), h.host_us as f64);
            }
            for fl in fields.drain(..) {
                an.std = fl.std;
                sec.fields += 1;
                sec.clicks += fl.clicks;
                sec.noise = fl.noise;
                let (end, locked) = (fl.end, an.dec.locked() && 2 * fl.locked > fl.std.lines);
                let frame = an.post.frame(fl);
                if let Some(r) = rec.as_mut() {
                    r.send(&frame, end, locked, filled);
                }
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
        // A new digital picture goes out now rather than on the next tick, and the ticks follow it: the VTX's 60 frames
        // a second then pace the output, a frame's wait drops from up to 17 ms to the decode, and the rate holds as
        // long as pictures keep coming (a quarter frame of jitter is allowed).
        if mode == "digital" && ready.is_some() && t >= next_out - 0.75 / canvas::RATE {
            next_out = t;
        }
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
            status(&an, mode, want, score, digital_mode, &sec, drops, cpu, rec.as_mut().map(|r| r.second()));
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
fn status(an: &Analog, mode: &str, want: &str, score: f32, digital_mode: &str, sec: &Second, drops: u64, cpu: Duration, rec: Option<(u32, u64, u64)>) {
    let s = &an.dec.stats;
    let rec = rec.map_or(String::new(), |(n, dropped, filled)| format!(",\"rec_fields\":{n},\"rec_dropped\":{dropped},\"rec_filled\":{filled}"));
    eprintln!(
        "{{\"mode\":\"{mode}\",\"want\":\"{want}\",\"locked\":{},\"std\":\"{}\",\"fields\":{},\"clicks\":{},\"noise\":{:.1},\"acquisitions\":{},\"losses\":{},\"digital_score\":{score:.2},\"digital_mode\":\"{digital_mode}\",\"digital_frames\":{},\"drops\":{drops},\"cpu\":{:.3},\"wait_ms\":{:.1},\"video_rate\":{}{rec}}}",
        mode != "none",
        an.std.name,
        sec.fields,
        sec.clicks,
        sec.noise,
        s.acquisitions,
        s.losses,
        sec.digital_frames,
        cpu.as_secs_f64(),
        sec.wait.as_secs_f64() * 1e3 / sec.waited.max(1) as f64,
        an.rate.msps()
    );
}

/// The recording output: fields with host times, written on a thread of their own so a slow reader costs fields, never
/// the live picture.
struct FieldOut {
    clock: Clock,
    tx: SyncSender<Vec<u8>>,
    free: Receiver<Vec<u8>>,
    number: u32,
    /// The last bank's seq and video samples, within one generation.
    last: Option<(u32, u64, usize)>,
    /// This second's fields written and dropped (the writer was behind); all filler samples since start.
    sent: u32,
    dropped: u64,
    filled: u64,
}

impl FieldOut {
    fn from_env(video_fs: f64) -> Option<Self> {
        let mut file = field_file()?;
        let (tx, rx) = sync_channel::<Vec<u8>>(8);
        let (free_tx, free) = channel();
        std::thread::spawn(move || {
            for b in &rx {
                if file.write_all(&b).is_err() {
                    // The reader went away: keep draining so the decoder never waits.
                    for _ in rx.iter() {}
                    return;
                }
                let _ = free_tx.send(b);
            }
        });
        Some(FieldOut { clock: Clock::new(video_fs), tx, free, number: 0, last: None, sent: 0, dropped: 0, filled: 0 })
    }

    /// Before a block's samples go to the decoder: banks missing before it (a gap in seq) become flat signal of
    /// their length, so the line clock flywheels through them. Returns whether any was filled.
    fn before_block(&mut self, h: &Header, n: usize, dec: &mut video::Decoder, fields: &mut Vec<video::Field>) -> bool {
        let last = self.last.replace((h.generation, h.seq, n));
        let Some((_, seq, per_bank)) = last.filter(|l| l.0 == h.generation) else {
            self.clock.reset();
            return false;
        };
        let missing = h.seq.saturating_sub(seq + 1);
        if missing == 0 || n == 0 {
            return false;
        }
        // wvrx-iq restarts after a 200 ms stall, so a longer gap is an outage, which the timestamps already show;
        // capping the fill keeps one gap from costing the decoder a second's work at once.
        let fill = (missing as usize * per_bank).min((self.clock_fs() * 0.25) as usize);
        let bank_us = n as f64 / self.clock_fs() * 1e6;
        dec.push(&vec![0.0; fill], fields);
        self.clock.push(fill, h.host_us as f64 - bank_us);
        self.filled += fill as u64;
        true
    }

    fn clock_fs(&self) -> f64 {
        self.clock.fs()
    }

    fn send(&mut self, frame: &wvrx::analog::post::Frame, end: f64, locked: bool, filled: bool) {
        let Some(host) = self.clock.host(end) else { return };
        let mut b = self.free.try_recv().unwrap_or_default();
        let flags = if locked { fields::FLAG_LOCKED } else { 0 } | if filled { fields::FLAG_FILLED } else { 0 };
        fields::encode(frame, flags, self.number, host.round() as u64, &mut b);
        self.number = self.number.wrapping_add(1);
        match self.tx.try_send(b) {
            Ok(()) => self.sent += 1,
            Err(_) => self.dropped += 1,
        }
    }

    /// This second's (fields sent, dropped so far, filler samples so far).
    fn second(&mut self) -> (u32, u64, u64) {
        let n = std::mem::take(&mut self.sent);
        (n, self.dropped, self.filled)
    }
}

/// The recording stream's file: a descriptor from WVRX_FIELD_FD, or on Windows an inherited handle from
/// WVRX_FIELD_HANDLE (Windows passes no descriptors past 2 to a child).
#[cfg(unix)]
fn field_file() -> Option<std::fs::File> {
    use std::os::fd::FromRawFd;
    let fd: i32 = std::env::var("WVRX_FIELD_FD").ok()?.parse().ok()?;
    // SAFETY: the parent opened this descriptor for us and nothing else here uses it.
    Some(unsafe { std::fs::File::from_raw_fd(fd) })
}

#[cfg(windows)]
fn field_file() -> Option<std::fs::File> {
    use std::os::windows::io::{FromRawHandle, RawHandle};
    let h: usize = std::env::var("WVRX_FIELD_HANDLE").ok()?.parse().ok()?;
    // SAFETY: the parent made this handle inheritable for us and nothing else here uses it.
    Some(unsafe { std::fs::File::from_raw_handle(h as RawHandle) })
}
