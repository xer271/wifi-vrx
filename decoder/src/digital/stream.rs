//! The receiver on a stream: raw 40 MS/s samples in as they arrive, decoded frames out. Timing and the carrier
//! offset are found once (on ACQ_SYMBOLS symbols) and then tracked from the CP, so no stage searches the whole
//! buffer.

use super::codec::{self, Picture};
use super::consts::*;
use super::frame::{FrameSlots, decode_frame};
use super::modes;
use super::resample::Resampler;
use super::sync::{Demod, cfo_of, coherence, cp_corr, cp_sync};
use num_complex::Complex32 as C32;
use std::time::{Duration, Instant};

type Spec = [C32; N];

const ACQ_SYMBOLS: usize = 400;
/// cp_sync's peak over mean: about 3 on a locked digital video signal, near 1 on noise.
const MIN_CP_RATIO: f32 = 1.5;
const TRACK_EVERY: usize = 64;
/// Symbols without a training run before the lock counts as lost (two 1080p30 frames).
const LOST_AFTER: u64 = 1800;
/// A frame whose successor's training run never came is decoded without its X symbol after this many symbols.
const STALE_AFTER: u64 = 1800;

pub struct Frame {
    pub slots: FrameSlots,
    pub picture: Picture,
    /// The frame's first training symbol, counted from the start of the stream's symbols.
    pub symbol: u64,
}

struct Lock {
    demod: Demod,
    whole_bins: i32,
    /// Stream index (27 MS/s) of the next symbol's CP start.
    next: u64,
    last_run: u64,
    /// Smoothed CP peak position against the symbol clock, in samples, and its value just after locking.
    peak: f32,
    peak0: f32,
    tracks: u32,
    /// Samples to move the symbol clock by at the next frame's first data symbol.
    shift: i64,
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
    pub conceal: bool,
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
            conceal: true,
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
            Some(l) => (l.next - self.y0).saturating_sub((TRACK_EVERY * SYM + 4) as u64) as usize,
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
        self.lock = Some(Lock { demod, whole_bins, next: s, last_run: self.nsym, peak: 0.0, peak0: 0.0, tracks: 0, shift: 0 });
        self.spec.clear();
        self.spec0 = self.nsym;
        self.run_start = None;
        self.pending = None;
        self.locks += 1;
        true
    }

    fn symbols(&mut self, out: &mut Vec<Frame>, tm: &mut Instant) {
        loop {
            let Some(l) = &self.lock else { return };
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
                self.run_step(self.nsym - 2, cs, out, tm);
            }
            if let Some(p) = self.pending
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
            if self.nsym > self.lock.as_ref().unwrap().last_run + LOST_AFTER {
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
        let Some(rs) = self.run_start.take() else { return };
        if t - rs < 10 {
            return;
        }
        let run = (rs, t + 1);
        let l = self.lock.as_mut().unwrap();
        l.last_run = self.nsym;
        // A clock step inside a training run would break its coherence; here, at the first data symbols, every symbol
        // of the frame the equalizer compares sits on the same side of it.
        if l.shift != 0 {
            l.next = l.next.wrapping_add_signed(l.shift);
            l.peak -= l.shift as f32;
            l.shift = 0;
        }
        if let Some(p) = self.pending.replace(run) {
            self.decode(p, Some(run.0), out, tm);
        }
    }

    fn decode(&mut self, (a, b): (u64, u64), nxt: Option<u64>, out: &mut Vec<Frame>, tm: &mut Instant) {
        let m = modes::detect((b - a) as usize, nxt.map(|n| (n - a) as usize));
        if a < self.spec0 || b + m.ndata as u64 > self.nsym {
            return;
        }
        let r = |s: u64| (s - self.spec0) as usize;
        let f = decode_frame(&self.spec, r(a), r(b), nxt.map(r), m);
        for k in 0..4 {
            self.stages[4 + k] += f.stages[k];
        }
        *tm = Instant::now();
        let picture = codec::decode_picture(m, &f.slots, self.conceal);
        self.lap(8, tm);
        out.push(Frame { slots: f, picture, symbol: a });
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

    /// Over the last TRACK_EVERY symbols: move the symbol clock a sample toward the CP correlation's peak, and pull
    /// the fractional carrier offset toward the CP's phase.
    fn track(&mut self) {
        let l = self.lock.as_mut().unwrap();
        let first = l.next - (TRACK_EVERY * SYM) as u64;
        if first < self.y0 + 2 {
            return;
        }
        let y = &self.y[(first - self.y0) as usize - 2..];
        let mut score = [0f32; 5];
        let mut acc = C32::new(0.0, 0.0);
        for k in 0..TRACK_EVERY {
            for (d, sc) in score.iter_mut().enumerate() {
                let c = cp_corr(&y[k * SYM + d..]);
                *sc += mag(c);
                if d == 2 {
                    acc += c;
                }
            }
        }
        let best = (1..4).fold(2, |b, d| if score[d] > score[b] { d } else { b });
        let (l0, c0, r0) = (score[best - 1], score[best], score[best + 1]);
        let den = l0 - 2.0 * c0 + r0;
        let pos = best as f32 - 2.0 + if den < 0.0 { (0.5 * (l0 - r0) / den).clamp(-0.5, 0.5) } else { 0.0 };
        // The CP peak is flat and noisy (the C5's front end smears it), so steer by a slow average against where it
        // sat over the first tracks, and only for a whole sample of drift.
        l.tracks += 1;
        if l.tracks <= 8 {
            l.peak += (pos - l.peak) / l.tracks as f32;
            l.peak0 = l.peak;
        } else {
            l.peak += 0.05 * (pos - l.peak);
            let drift = l.peak - l.peak0;
            if l.shift == 0 && drift.abs() > 1.0 {
                l.shift = drift.signum() as i64;
            }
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
