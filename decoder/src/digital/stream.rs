//! The receiver on a stream: raw 40 MS/s samples in as they arrive, decoded frames out. Timing and the carrier
//! offset are found once (on ACQ_SYMBOLS symbols) and then tracked from the CP, so no stage searches the whole
//! buffer.

use super::codec::{Codec, Conceal, Picture};
use super::consts::*;
use super::frame::{FrameSlots, decode_frame};
use super::modes;
use super::rows::{Carry, FrameStream};
use super::resample::Resampler;
use super::sync::{Demod, cfo_of, coherence, cp_corr, cp_sync};
use num_complex::Complex32 as C32;
use std::time::{Duration, Instant};

type Spec = [C32; N];

const ACQ_SYMBOLS: usize = 400;
/// cp_sync's peak over mean: about 3 on a locked digital video signal, near 1 on noise.
const MIN_CP_RATIO: f32 = 1.5;
const TRACK_EVERY: usize = 64;
const INIT_TRACKS: usize = 6;
/// Alpha-beta gains of the timing tracker, per track (2.5 ms).
const TRACK_A: f32 = 0.1;
const TRACK_B: f32 = 0.005;
/// Data symbols at a frame's end, before the next training run, in which the clock stays put.
const SHIFT_GUARD: u64 = 24;
/// Symbols without a training run before the lock counts as lost (two 1080p30 frames).
const LOST_AFTER: u64 = 1800;
/// A frame whose successor's training run never came is decoded without its X symbol after this many symbols.
const STALE_AFTER: u64 = 1800;

pub struct Frame {
    pub slots: FrameSlots,
    pub picture: Picture,
    /// The frame's first training symbol, counted from the start of the stream's symbols.
    pub symbol: u64,
    /// The last symbol the frame needed (its X symbol, or its last data symbol without one), and the symbols received
    /// when its picture was ready.
    pub last: u64,
    pub ready: u64,
    /// Time from starting the picture's decode, once its symbols were all in, to the picture.
    pub latency: Duration,
}

struct Lock {
    demod: Demod,
    whole_bins: i32,
    /// Stream index (27 MS/s) of the next symbol's CP start.
    next: u64,
    last_run: u64,
    /// The adapter's sample clock can be 13 ppm off the VTX's (6 samples a 720p60 frame), so the CP peak is followed
    /// against the uncorrected clock (tau, in samples) with its drift per track, and the clock moved to hold it at
    /// target.
    tau: f32,
    rate: f32,
    target: f32,
    first: Vec<f32>,
    /// Whole samples the clock has moved, and the symbol before which it may move again (none inside a frame's
    /// training run, whose symbols must stay coherent).
    moved: i64,
    open_until: u64,
    /// Start of each symbol since the last track, and the sum of `moved` over them.
    starts: Vec<u64>,
    moved_sum: i64,
    /// Tracks in a row whose CP peak barely beat the correlation half a symbol away.
    weak: u32,
}

pub struct Decoder {
    rs: Resampler,
    y: Vec<C32>,
    /// Stream index of y[0].
    y0: u64,
    lock: Option<Lock>,
    spec: Vec<Spec>,
    /// Symbol number of spec[0], and of the next symbol.
    spec0: u64,
    nsym: u64,
    run_start: Option<u64>,
    /// The last training run, waiting for the next one (its frame needs the X symbol just before it).
    pending: Option<(u64, u64)>,
    pub codec: Codec,
    /// Decode each frame as its symbols arrive (rows::FrameStream) instead of all at once when the next training run
    /// is complete; WVRX_ROWS=0 for the whole-frame path.
    pub rows: bool,
    cur: Option<FrameStream>,
    carry: Carry,
    /// Time in resample, sync (acquire and track), spectra, runs, then decode_frame's four stages, then the codec.
    pub stages: [Duration; 9],
    pub locks: u32,
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Decoder {
    pub fn new() -> Self {
        Self::at(40e6)
    }

    /// For raw samples at `fs`, 40 or 20 MS/s.
    pub fn at(fs: f64) -> Self {
        Decoder {
            rs: Resampler::new(fs),
            y: vec![],
            y0: 0,
            lock: None,
            spec: vec![],
            spec0: 0,
            nsym: 0,
            run_start: None,
            pending: None,
            codec: Codec::new(Conceal::from_env()),
            rows: std::env::var("WVRX_ROWS").map_or(true, |v| v != "0"),
            cur: None,
            carry: Carry::default(),
            stages: [Duration::ZERO; 9],
            locks: 0,
        }
    }

    pub fn locked(&self) -> Option<(f64, i32)> {
        self.lock.as_ref().map(|l| (l.demod.cfo, l.whole_bins))
    }

    /// Feeds raw samples; appends the frames they complete to `out`.
    pub fn push(&mut self, raw: &[C32], out: &mut Vec<Frame>) {
        let mut tm = Instant::now();
        if self.y.is_empty() {
            self.y0 = self.rs.m as u64;
        }
        self.rs.push(raw, &mut self.y);
        self.lap(0, &mut tm);
        loop {
            if self.lock.is_none() && !self.acquire() {
                break;
            }
            self.lap(1, &mut tm);
            self.symbols(out, &mut tm);
            if self.lock.is_some() {
                break;
            }
        }
        let keep = match &self.lock {
            Some(l) => {
                l.starts.first().map_or(l.next, |&s| s.min(l.next)).saturating_sub(self.y0 + SYM as u64) as usize
            }
            None => 0,
        };
        if keep > 1 << 18 {
            self.y.drain(..keep);
            self.y0 += keep as u64;
        }
    }

    /// At the end of the stream: the last frame, without its X symbol.
    pub fn finish(&mut self, out: &mut Vec<Frame>) {
        let mut tm = Instant::now();
        if self.rows {
            self.finish_cur(None, out);
            return;
        }
        if let Some(p) = self.pending.take() {
            self.decode(p, None, out, &mut tm);
        }
    }

    fn lap(&mut self, i: usize, tm: &mut Instant) {
        let now = Instant::now();
        self.stages[i] += now - *tm;
        *tm = now;
    }

    /// CP timing and carrier offset from the first ACQ_SYMBOLS symbols in the buffer. Without a signal, drops half
    /// of them and waits for more.
    fn acquire(&mut self) -> bool {
        let need = ACQ_SYMBOLS * SYM + SYM;
        let c = loop {
            if self.y.len() < need {
                return false;
            }
            let c = cp_sync(&self.y[..need]);
            if c.ratio >= MIN_CP_RATIO {
                break c;
            }
            self.y.drain(..need / 2);
            self.y0 += (need / 2) as u64;
        };
        let s = self.y0 + c.start as u64;
        let mut demod = Demod::new(c.cfo);
        let whole_bins = demod.whole_bins(&self.y[c.start..], s);
        self.lock = Some(Lock {
            demod,
            whole_bins,
            next: s,
            last_run: self.nsym,
            tau: 0.0,
            rate: 0.0,
            target: 0.0,
            first: vec![],
            moved: 0,
            open_until: 0,
            starts: vec![],
            moved_sum: 0,
            weak: 0,
        });
        self.spec.clear();
        self.spec0 = self.nsym;
        self.run_start = None;
        self.pending = None;
        self.cur = None;
        self.carry = Carry::default();
        self.locks += 1;
        true
    }

    fn symbols(&mut self, out: &mut Vec<Frame>, tm: &mut Instant) {
        loop {
            let in_run = self.run_start.is_some();
            let Some(l) = &mut self.lock else { return };
            if l.first.len() == INIT_TRACKS && self.nsym < l.open_until && !in_run {
                let d = (l.tau - l.target).round() as i64 - l.moved;
                if d != 0 {
                    l.next = l.next.wrapping_add_signed(d);
                    l.moved += d;
                }
            }
            l.starts.push(l.next);
            l.moved_sum += l.moved;
            let off = (l.next - self.y0) as usize;
            if off + SYM + 2 > self.y.len() {
                return;
            }
            let mut sp = [C32::new(0.0, 0.0); N];
            l.demod.symbol(&self.y[off..], l.next, &mut sp);
            self.spec.push(sp);
            self.lock.as_mut().unwrap().next += SYM as u64;
            self.nsym += 1;
            self.lap(2, tm);
            if self.spec.len() >= 2 {
                let k = self.spec.len();
                let cs = coherence(&self.spec[k - 2], &self.spec[k - 1]);
                let was = self.run_start;
                self.run_step(self.nsym - 2, cs, out, tm);
                if self.rows
                    && was.is_none()
                    && let Some(rs) = self.run_start
                {
                    self.run_begins(rs, out);
                    *tm = Instant::now();
                }
            }
            if self.rows {
                self.lap(3, tm);
                self.feed();
                if self.cur.as_ref().is_some_and(|c| self.nsym > c.a + STALE_AFTER) {
                    self.finish_cur(None, out);
                }
                // feed and finish_cur keep their own time
                *tm = Instant::now();
            } else if let Some(p) = self.pending
                && self.nsym > p.0 + STALE_AFTER
            {
                self.pending = None;
                self.decode(p, None, out, tm);
            }
            self.compact();
            self.lap(3, tm);
            if self.nsym % TRACK_EVERY as u64 == 0 {
                self.track();
                self.lap(1, tm);
            }
            if self.lock.as_ref().is_none_or(|l| self.nsym > l.last_run + LOST_AFTER) {
                self.lock = None;
                return;
            }
        }
    }

    /// digitalrx's run rule, one symbol at a time: cs is the coherence of symbols t and t + 1.
    fn run_step(&mut self, t: u64, cs: f32, out: &mut Vec<Frame>, tm: &mut Instant) {
        if cs > 0.6 {
            self.run_start.get_or_insert(t);
            return;
        }
        let Some(rs) = self.run_start.take() else {
            return;
        };
        if t - rs < 10 {
            return;
        }
        let run = (rs, t + 1);
        let l = self.lock.as_mut().unwrap();
        l.last_run = self.nsym;
        // Until a frame's length is known the clock moves only at its first data symbol.
        let open = self.pending.map_or(1, |p| (run.0 - p.0).saturating_sub(SHIFT_GUARD + (run.1 - run.0)));
        l.open_until = self.nsym + open.max(1);
        let prev = self.pending.replace(run);
        if self.rows {
            // X was taken when this run began, unless the frame's length looked wrong then.
            if self.cur.is_some() {
                self.lap(3, tm);
                let x = run.0.checked_sub(2).filter(|&x| x >= self.spec0);
                self.finish_cur(x, out);
                *tm = Instant::now();
            }
            let m = modes::detect((run.1 - run.0) as usize, None);
            if run.0 >= self.spec0 + 1 {
                self.lap(3, tm);
                let r = |s: u64| (s - self.spec0) as usize;
                let train = &self.spec[r(run.0) + 1..r(run.1) - 1];
                let doubt = self.codec.conceal == Conceal::Damage;
                let c = FrameStream::new(train, run.0, run.1, m, doubt, &mut self.codec);
                self.stages[5] += c.started;
                *tm = Instant::now();
                self.cur = Some(c);
            }
            return;
        }
        if let Some(p) = prev {
            self.decode(p, Some(run.0), out, tm);
        }
    }

    /// A training run may be starting at symbol rs: if the open frame has all its data and is about the mode's length,
    /// its X is rs - 2 and the frame can finish now, not when the run ends.
    fn run_begins(&mut self, rs: u64, out: &mut Vec<Frame>) {
        let Some(c) = &self.cur else { return };
        let m = c.mode;
        let len = (rs - c.a) as f32;
        if c.received() == m.ndata && rs >= c.b + m.ndata as u64 + 2 && (len - m.frame_symbols).abs() < 3.0 {
            let x = rs - 2;
            self.finish_cur((x >= self.spec0).then_some(x), out);
        }
    }

    /// Hands the open frame its data symbols as they arrive.
    fn feed(&mut self) {
        let Some(c) = &mut self.cur else { return };
        let s = c.b + c.received() as u64;
        if c.received() < c.mode.ndata && s < self.nsym && s >= self.spec0 {
            let t0 = Instant::now();
            c.push(&self.spec[(s - self.spec0) as usize], &mut self.carry, &mut self.codec);
            self.stages[8] += t0.elapsed();
        }
    }

    fn finish_cur(&mut self, x: Option<u64>, out: &mut Vec<Frame>) {
        let Some(c) = self.cur.take() else { return };
        // As the whole-frame path: a frame whose data didn't all arrive (lock lost, stream ended) is dropped.
        if c.received() < c.mode.ndata {
            return;
        }
        let t0 = Instant::now();
        let (a, last) = (c.a, x.unwrap_or(c.b + c.received() as u64 - 1));
        let xs = x.map(|x| self.spec[(x - self.spec0) as usize]);
        let (slots, picture) = c.finish(xs.as_ref(), &mut self.carry, &mut self.codec);
        let latency = t0.elapsed();
        self.stages[8] += latency;
        for k in 0..4 {
            self.stages[4 + k] += slots.stages[k];
            self.stages[8] = self.stages[8].saturating_sub(slots.stages[k]);
        }
        out.push(Frame { slots, picture, symbol: a, last, ready: self.nsym, latency });
    }

    fn decode(&mut self, (a, b): (u64, u64), nxt: Option<u64>, out: &mut Vec<Frame>, tm: &mut Instant) {
        let m = modes::detect((b - a) as usize, nxt.map(|n| (n - a) as usize));
        if a < self.spec0 || b + m.ndata as u64 > self.nsym {
            return;
        }
        let t0 = Instant::now();
        let r = |s: u64| (s - self.spec0) as usize;
        let f = decode_frame(&self.spec, r(a), r(b), nxt.map(r), m, self.codec.conceal == Conceal::Damage);
        for k in 0..4 {
            self.stages[4 + k] += f.stages[k];
        }
        *tm = Instant::now();
        let picture = self.codec.picture(m, &f.slots, &f.doubt);
        self.lap(8, tm);
        let last = nxt.map_or(b + m.ndata as u64 - 1, |n| n - 2);
        out.push(Frame { slots: f, picture, symbol: a, last, ready: self.nsym, latency: t0.elapsed() });
    }

    /// Spectra before the pending run (or the current one, or the last symbol) are done with.
    fn compact(&mut self) {
        let keep = [self.pending.map(|p| p.0), self.run_start, Some(self.nsym - 1)].into_iter().flatten().min();
        let drop = (keep.unwrap() - self.spec0) as usize;
        if drop >= 64 {
            self.spec.drain(..drop);
            self.spec0 += drop as u64;
        }
    }

    /// Over the symbols since the last track: follow the CP correlation's peak, and pull the fractional carrier
    /// offset toward the CP's phase.
    fn track(&mut self) {
        let l = self.lock.as_mut().unwrap();
        let starts = std::mem::take(&mut l.starts);
        let moved = std::mem::take(&mut l.moved_sum) as f32 / starts.len().max(1) as f32;
        if starts.is_empty() || starts[0] < self.y0 + (SYM / 2) as u64 {
            return;
        }
        let mut score = [0f32; 5];
        let mut off = 0f32;
        let mut acc = C32::new(0.0, 0.0);
        for &st in &starts {
            off += mag(cp_corr(&self.y[(st - self.y0) as usize - SYM / 2..]));
            let y = &self.y[(st - self.y0) as usize - 2..];
            for (d, sc) in score.iter_mut().enumerate() {
                let c = cp_corr(&y[d..]);
                *sc += mag(c);
                if d == 2 {
                    acc += c;
                }
            }
        }
        let best = (1..4).fold(2, |b, d| if score[d] > score[b] { d } else { b });
        // A gap in the samples (a USB drop) moves the symbols far outside the search; find them again.
        l.weak = if score[best] < MIN_CP_RATIO * off { l.weak + 1 } else { 0 };
        if l.weak >= 2 {
            self.lock = None;
            return;
        }
        let (l0, c0, r0) = (score[best - 1], score[best], score[best + 1]);
        let den = l0 - 2.0 * c0 + r0;
        let pos = best as f32 - 2.0 + if den < 0.0 { (0.5 * (l0 - r0) / den).clamp(-0.5, 0.5) } else { 0.0 };
        let abs = pos + moved;
        // The CP peak is flat and noisy (the C5's front end smears it): fit a line to the first tracks, then follow it.
        if l.first.len() < INIT_TRACKS {
            l.first.push(abs);
            if l.first.len() == INIT_TRACKS {
                let n = INIT_TRACKS as f32;
                let xm = (n - 1.0) / 2.0;
                let ym = l.first.iter().sum::<f32>() / n;
                let (sxy, sxx) = l.first.iter().enumerate().fold((0f32, 0f32), |(a, b), (i, &y)| {
                    let x = i as f32 - xm;
                    (a + x * (y - ym), b + x * x)
                });
                l.rate = sxy / sxx;
                l.target = ym - l.rate * xm;
                l.tau = ym + l.rate * xm;
            }
        } else {
            l.tau += l.rate;
            let e = abs - l.tau;
            l.tau += TRACK_A * e;
            l.rate += TRACK_B * e;
        }
        let bin = FS / N as f64;
        let cur = l.demod.cfo - l.whole_bins as f64 * bin;
        let d = (cfo_of(acc) - cur + 1.5 * bin).rem_euclid(bin) - 0.5 * bin;
        // Data makes the CP's phase noisy; the carrier only drifts with temperature, so follow it slowly and ignore
        // outliers.
        if d.abs() > 5.0 && d.abs() < 300.0 {
            l.demod.set_cfo(l.demod.cfo + 0.03 * d);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Random OFDM at 27 MS/s that loses a sample every `every` symbols, as a slow adapter clock would, and the true
    /// start of each symbol.
    fn drifting(symbols: usize, every: usize) -> (Vec<C32>, Vec<u64>) {
        let mut seed = 7u32;
        let mut rnd = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / (1 << 24) as f32 - 0.5
        };
        let (mut x, mut starts) = (vec![], vec![]);
        for k in 0..symbols {
            starts.push(x.len() as u64);
            let body: Vec<C32> = (0..N).map(|_| C32::new(rnd(), rnd())).collect();
            x.extend_from_slice(&body[N - CP..]);
            x.extend_from_slice(&body[..if k % every == every - 1 { N - 1 } else { N }]);
        }
        (x, starts)
    }

    #[test]
    fn symbol_clock_follows_a_drifting_sample_clock() {
        let (y, starts) = drifting(1600, 60);
        let mut d = Decoder::new();
        d.y = y;
        assert!(d.acquire());
        d.lock.as_mut().unwrap().open_until = u64::MAX;
        d.symbols(&mut vec![], &mut Instant::now());
        let l = d.lock.as_ref().expect("still locked");
        let err = starts.iter().map(|&s| s as i64 - l.next as i64).min_by_key(|e| e.abs()).unwrap();
        assert!(err.abs() <= 3, "clock {err} samples off after {} samples of drift", 1600 / 60);
    }

    /// On a real capture (WVRX_TEST_CAPTURE, a C5 .bin or Wi-Fi .aviq at 40 MS/s; skipped without one): the row path
    /// finds the same frames, offsets and rotations as the whole-frame path, over 90 % of the same slots, and has each
    /// picture within a few symbols of its X symbol.
    #[test]
    fn rows_match_the_whole_frame_path() {
        let Ok(path) = std::env::var("WVRX_TEST_CAPTURE") else { return };
        let raw = crate::iq::read(std::path::Path::new(&path)).unwrap();
        let run = |rows: bool| {
            let mut d = Decoder::new();
            d.rows = rows;
            let mut out = vec![];
            for c in raw.chunks(8192) {
                d.push(c, &mut out);
            }
            d.finish(&mut out);
            out
        };
        let (whole, rows) = (run(false), run(true));
        assert_eq!(whole.len(), rows.len());
        let (mut diff, mut n) = (0usize, 0usize);
        for (w, r) in whole.iter().zip(&rows) {
            assert_eq!((w.symbol, w.slots.o0, w.slots.rot), (r.symbol, r.slots.o0, r.slots.rot));
            assert!(r.ready - r.last <= 4, "picture {} symbols after X", r.ready - r.last);
            diff += w.slots.slots.iter().zip(&r.slots.slots).filter(|(a, b)| (*a ^ *b) & 15 != 0).count();
            n += w.slots.slots.len();
        }
        assert!(diff * 10 < n, "{diff} of {n} slots differ");
    }

    #[test]
    fn a_gap_in_the_samples_drops_the_lock() {
        let (mut y, _) = drifting(1200, 1000);
        y.drain(600 * SYM..600 * SYM + 350);
        let mut d = Decoder::new();
        d.y = y;
        assert!(d.acquire());
        d.symbols(&mut vec![], &mut Instant::now());
        assert!(d.lock.is_none());
    }
}
