//! One frame decoded as its symbols arrive, where `frame::decode_frame` waits for the whole frame. Each data symbol is
//! equalised on arrival; once LAG are in, the scattered-pilot offset and the 0/180 choice are made on them, and from
//! then on each symbol becomes slots, and records become picture rows, as soon as it arrives. Trim is causal (sums over
//! the frame so far), as are the noisy-bin statistics (recent errors, the frame before's included). Only the records
//! that need X wait for it.

use super::codec::{Codec, Picture};
use super::consts::*;
use super::frame::*;
use super::modes::Mode;
use num_complex::Complex32 as C32;
use std::f32::consts::FRAC_PI_2;
use std::io::Write;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

/// WVRX_DUMP_EQ=FILE: per frame its mean equalised training (tag 0, all bins), then each equalised data symbol on the
/// bins b = 4 mod 8 (tag 1, b = -444, -436, .. 444), each record a u32 tag, u32 symbol and f32 pairs; for recovering
/// the pilots from captures (docs/experiments/2026-12-19-pilot-recovery.md).
static DUMP: LazyLock<Option<Mutex<std::io::BufWriter<std::fs::File>>>> = LazyLock::new(|| {
    let path = std::env::var_os("WVRX_DUMP_EQ")?;
    Some(Mutex::new(std::io::BufWriter::new(std::fs::File::create(path).expect("WVRX_DUMP_EQ"))))
});

fn dump(tag: u32, j: usize, bins: impl Iterator<Item = C32>) {
    if let Some(d) = DUMP.as_ref() {
        let mut d = d.lock().unwrap();
        let mut buf: Vec<u8> = [tag, j as u32].iter().flat_map(|v| v.to_le_bytes()).collect();
        bins.for_each(|z| buf.extend(z.re.to_le_bytes().into_iter().chain(z.im.to_le_bytes())));
        d.write_all(&buf).and_then(|_| d.flush()).expect("WVRX_DUMP_EQ");
    }
}

/// Data symbols that decide the scattered-pilot offset, the 0/180 choice and the first trim.
pub const LAG: usize = 32;
/// Data symbols between trim updates, and between noisy-bin updates.
const TRIM_EVERY: usize = 32;
const NOISE_EVERY: usize = 128;
/// Nearest-level errors kept per bin (about a frame's worth at one in four symbols).
const ECAP: usize = 104;

/// What one frame leaves the next: recent nearest-level errors per bin. Trim is not carried: on the Wi-Fi adapter it
/// moves between frames, and carrying it made 4x more slots disagree with the whole-frame decode.
pub struct Carry {
    err: Vec<f32>,
    errn: Vec<u16>,
    errh: Vec<u16>,
}

impl Default for Carry {
    fn default() -> Self {
        Carry {
            err: vec![0.0; N * ECAP],
            errn: vec![0; N],
            errh: vec![0; N],
        }
    }
}

impl Carry {
    fn push_err(&mut self, k: usize, e: f32) {
        let h = self.errh[k] as usize;
        self.err[k * ECAP + h] = e;
        self.errh[k] = ((h + 1) % ECAP) as u16;
        self.errn[k] = (self.errn[k] + 1).min(ECAP as u16);
    }
}

pub struct FrameStream {
    pub mode: &'static Mode,
    /// Time spent in `new` (channel and training).
    pub started: Duration,
    /// Training run's first symbol and the first data symbol, in stream symbols.
    pub a: u64,
    pub b: u64,
    h: Box<Spec>,
    hinv: Box<Spec>,
    t2: Box<Spec>,
    /// The equalised training symbols.
    tr: Vec<Spec>,
    /// Equalised data symbols not yet turned into slots.
    wait: Vec<Spec>,
    received: usize,
    o0: Option<i32>,
    q: i32,
    rot: C32,
    hp0: f32,
    trim: Box<Spec>,
    p4: Box<Spec>,
    p2: Box<[f32; N]>,
    w: Box<[f32; N]>,
    /// Data symbols turned into slots (specials included), and slot entries for the 1-in-4 error sampling.
    slotted: usize,
    entry: usize,
    med: Box<[f32; N]>,
    frame_med: f32,
    nf: Box<[f32; N]>,
    doubt: bool,
    pts: Vec<C32>,
    slots: FrameSlots,
    pic: Picture,
    rows: usize,
}

impl FrameStream {
    /// From the training run's spectra (symbols a + 1 .. b - 1).
    pub fn new(train: &[Spec], a: u64, b: u64, mode: &'static Mode, doubt: bool, codec: &mut Codec) -> Self {
        let t0 = Instant::now();
        let mut h = Box::new([ZERO; N]);
        channel_from_training(train, &mut h);
        let hinv = inverse(&h);
        let mut t2 = Box::new([ZERO; N]);
        let mut tr = vec![[ZERO; N]; train.len()];
        for (ts, x) in train.iter().zip(tr.iter_mut()) {
            equalize(ts, &h, &hinv, x);
            for k in 0..N {
                t2[k] += x[k] * x[k];
            }
        }
        t2.iter_mut().for_each(|v| *v /= train.len() as f32);
        if DUMP.is_some() {
            dump(0, 0, (0..N).map(|k| tr.iter().map(|x| x[k]).sum::<C32>() / tr.len() as f32));
        }
        let pic = codec.start(mode);
        let mut f = FrameStream {
            mode,
            started: Duration::ZERO,
            a,
            b,
            h,
            hinv,
            t2,
            tr,
            wait: Vec::with_capacity(LAG),
            received: 0,
            o0: None,
            q: 0,
            rot: C32::new(1.0, 0.0),
            hp0: 0.0,
            trim: Box::new([C32::new(1.0, 0.0); N]),
            p4: Box::new([ZERO; N]),
            p2: Box::new([0.0; N]),
            w: Box::new([0.0; N]),
            slotted: 0,
            entry: 0,
            med: Box::new([0.0; N]),
            frame_med: 0.0,
            nf: Box::new([1.0; N]),
            doubt,
            pts: Vec::with_capacity(MAX_PTS),
            slots: FrameSlots {
                mode,
                o0: 0,
                rot: 0,
                hp_zero_fraction: 0.0,
                specials: vec![],
                gap: 0,
                slots: Vec::with_capacity((mode.ndata + 1) * MAX_PTS),
                doubt: Vec::with_capacity(if doubt { (mode.ndata + 1) * MAX_PTS } else { 0 }),
                stages: [Duration::ZERO; 4],
            },
            pic,
            rows: 0,
        };
        f.started = t0.elapsed();
        f
    }

    pub fn received(&self) -> usize {
        self.received
    }

    fn offset(&self, j: usize) -> i32 {
        pymod(self.o0.unwrap() - 8 * j as i32, 32)
    }

    /// Data symbol `received()` of the frame.
    pub fn push(&mut self, spec: &Spec, carry: &mut Carry, codec: &mut Codec) {
        let t0 = Instant::now();
        let mut e = [ZERO; N];
        equalize(spec, &self.h, &self.hinv, &mut e);
        if DUMP.is_some() {
            dump(1, self.received, (-444..=444).step_by(8).map(|b| e[ix(b)]));
        }
        self.received += 1;
        self.slots.stages[1] += t0.elapsed();
        if self.o0.is_none() {
            self.wait.push(e);
            if self.wait.len() == LAG {
                self.start(carry, codec);
            }
            return;
        }
        let j = self.received - 1;
        self.add(&e, j);
        if j % TRIM_EVERY == 0 {
            self.update_trim();
        }
        self.slot(&e, j, carry, codec);
    }

    /// The first LAG symbols decide the offset, trim and rotation, then become slots.
    fn start(&mut self, carry: &mut Carry, codec: &mut Codec) {
        let t0 = Instant::now();
        let wait = std::mem::take(&mut self.wait);
        self.o0 = Some(scattered_offset_d0(&wait));
        for (j, e) in wait.iter().enumerate() {
            self.add(e, j);
        }
        self.update_trim();
        // As decode_frame: T is real (0 or 90), then descrambled HP bits favour 0 (0 or 180).
        let (mut sre, mut sim) = (0f64, 0f64);
        for ts in &self.tr {
            for k in 0..N {
                if is_active(k as i32 - 512) {
                    let z = ts[k] * self.trim[k];
                    sre += z.re.abs() as f64;
                    sim += z.im.abs() as f64;
                }
            }
        }
        let q0 = if sre >= sim { 0 } else { 1 };
        let (mut bestq, mut bestz) = (q0, -1f32);
        for q in [q0, q0 + 2] {
            let (mut zeros, mut total) = (0u64, 0u64);
            for (j, e) in wait.iter().enumerate().skip(5) {
                let z: Spec = std::array::from_fn(|k| e[k] * self.trim[k]);
                points(&z, self.offset(j), jpow(q), &mut self.pts);
                for (&p, &scr) in self.pts.iter().zip(&tables().scr) {
                    let sb = slot_bits(p, scr);
                    zeros += (sb & 1 == 0) as u64 + (sb & 2 == 0) as u64;
                }
                total += 2 * self.pts.len() as u64;
            }
            let z = zeros as f32 / total.max(1) as f32;
            if z > bestz {
                (bestz, bestq) = (z, q);
            }
        }
        (self.q, self.rot, self.hp0) = (bestq & 3, jpow(bestq), bestz);
        // Errors of the waiting symbols first, so the first noisy-bin decision has this frame in it.
        for (j, e) in wait.iter().enumerate() {
            if j % 4 == 0 {
                let z: Spec = std::array::from_fn(|k| e[k] * self.trim[k]);
                let bins = points(&z, self.offset(j), self.rot, &mut self.pts);
                if !is_special(&self.pts) {
                    for (p, &b) in self.pts.iter().zip(bins) {
                        carry.push_err(ix(b as i32), near_err(*p));
                    }
                }
            }
        }
        self.update_noise(carry);
        self.slots.stages[2] += t0.elapsed();
        for (j, e) in wait.iter().enumerate() {
            self.slot(e, j, carry, codec);
        }
    }

    fn add(&mut self, e: &Spec, j: usize) {
        let o = self.offset(j);
        for k in 0..N {
            if pymod(k as i32 - 512, 32) == o {
                continue;
            }
            let x = e[k];
            let x2 = x * x;
            self.p4[k] += x2 * x2;
            self.p2[k] += x.norm_sqr();
            self.w[k] += 1.0;
        }
    }

    /// Per-bin trim from the sums so far, as decode_frame's per_bin_trim does from the whole frame.
    fn update_trim(&mut self) {
        let t0 = Instant::now();
        let mut pw = [0f32; N];
        let (p2, ws) = (&self.p2, &self.w);
        for k in 0..N {
            let w = ws[k].max(1.0);
            let p4 = self.p4[k] / w;
            pw[k] = p2[k] / w;
            let coarse = self.t2[k].im.atan2(self.t2[k].re) / 2.0;
            let fine = (-p4.im).atan2(-p4.re) / 4.0;
            let ph = fine + FRAC_PI_2 * ((coarse - fine) / FRAC_PI_2).round_ties_even();
            self.trim[k] = C32::new(ph.cos(), -ph.sin());
        }
        let mut mid = pw[312..712].to_vec();
        let med = median(&mut mid);
        let (mut p, mut wn) = (0f64, 0f64);
        for k in 0..N {
            let amp = (pw[k] / med).sqrt();
            self.trim[k] /= if amp > 1e-3 { amp } else { 1e-3 };
            if (312..712).contains(&k) {
                p += (p2[k] * self.trim[k].norm_sqr()) as f64;
                wn += ws[k] as f64;
            }
        }
        let norm = (p / wn.max(1.0)).sqrt() as f32;
        self.trim.iter_mut().for_each(|v| *v /= norm);
        if self.doubt {
            self.update_nf();
        }
        self.slots.stages[2] += t0.elapsed();
    }

    fn update_noise(&mut self, carry: &mut Carry) {
        let mut meds = Vec::with_capacity(N);
        let mut v = Vec::with_capacity(ECAP);
        for k in 0..N {
            let n = carry.errn[k] as usize;
            self.med[k] = if n > 0 {
                v.clear();
                v.extend_from_slice(&carry.err[k * ECAP..k * ECAP + n]);
                let m = median(&mut v);
                meds.push(m);
                m
            } else {
                0.0
            };
        }
        self.frame_med = if meds.is_empty() { 0.0 } else { median(&mut meds) };
        if self.doubt {
            self.update_nf();
        }
    }

    /// Bin noise factors for the doubts: the channel's, or the measured one where larger (as decode_frame).
    fn update_nf(&mut self) {
        let base = noise_factors(&self.h, &self.trim);
        let tv = |m: f32| true_variance(m / (2.0 * std::f32::consts::LN_2));
        let fm = tv(self.frame_med).max(1e-9);
        for k in 0..N {
            self.nf[k] = if self.med[k] > 0.0 { base[k].max(tv(self.med[k]) / fm) } else { base[k] };
        }
    }

    /// Data symbol j (or X, with j = ndata and its own offset) to slots, then any rows that are complete.
    fn slot(&mut self, e: &Spec, j: usize, carry: &mut Carry, codec: &mut Codec) {
        let t0 = Instant::now();
        let z: Spec = std::array::from_fn(|k| e[k] * self.trim[k]);
        let bins = points(&z, self.offset(j), self.rot, &mut self.pts);
        self.slotted += 1;
        if j < self.mode.ndata && is_special(&self.pts) {
            if self.slots.specials.len() < 32 {
                self.slots.specials.push(j);
            }
            self.slots.stages[3] += t0.elapsed();
            return;
        }
        // The LAG symbols' errors went in at start.
        if self.entry % 4 == 0 && j >= LAG {
            for (p, &b) in self.pts.iter().zip(bins) {
                carry.push_err(ix(b as i32), near_err(*p));
            }
        }
        self.entry += 1;
        if self.entry % NOISE_EVERY == 0 {
            self.update_noise(carry);
        }
        let limit = 3.0 * self.frame_med;
        let scr = &tables().scr;
        self.slots.slots.extend(self.pts.iter().zip(scr).zip(bins).map(|((&p, &sc), &b)| {
            let m = self.med[ix(b as i32)];
            slot_bits(p, sc) | if m > limit && m > 0.0 { 0x10 } else { 0 }
        }));
        if self.doubt {
            doubts(&self.pts, bins, &self.nf, &mut self.slots.doubt);
        }
        self.slots.stages[3] += t0.elapsed();
        self.rows(codec, false);
    }

    fn rows(&mut self, codec: &mut Codec, all: bool) {
        let m = self.mode;
        let rec = 2 * m.luma + 2 * m.chroma;
        while self.rows < m.rows && (all || self.slots.slots.len() >= rec * m.cols * (self.rows + 1)) {
            codec.row(m, &self.slots.slots, &self.slots.doubt, self.rows, &mut self.pic);
            self.rows += 1;
        }
    }

    /// The frame's end: X (the symbol two before the next training run), if it came.
    pub fn finish(mut self, x: Option<&Spec>, carry: &mut Carry, codec: &mut Codec) -> (FrameSlots, Picture) {
        if self.o0.is_none() && !self.wait.is_empty() {
            self.start(carry, codec);
        }
        let m = self.mode;
        let t0 = Instant::now();
        // The gap rule: each special over the mode's count leaves out a symbol's worth of slots before X.
        let extra = self.slots.specials.len() as i32 - m.specials as i32;
        if extra > 0 && self.o0.is_some() {
            let gap = extra as usize * record_bins(self.offset(m.ndata)).len();
            self.slots.gap = gap;
            self.slots.slots.extend(std::iter::repeat_n(0x20, gap));
            if self.doubt {
                self.slots.doubt.extend(std::iter::repeat_n(0, gap));
            }
        }
        self.slots.stages[3] += t0.elapsed();
        if let (Some(x), Some(_)) = (x, self.o0) {
            let t0 = Instant::now();
            let mut e = [ZERO; N];
            equalize(x, &self.h, &self.hinv, &mut e);
            self.slots.stages[1] += t0.elapsed();
            self.slot(&e, m.ndata, carry, codec);
        }
        self.rows(codec, true);
        codec.finish(&self.pic);
        let s = &mut self.slots;
        (s.o0, s.rot, s.hp_zero_fraction) = (self.o0.unwrap_or(0), self.q, self.hp0);
        (self.slots, self.pic)
    }
}

fn near_err(p: C32) -> f32 {
    let near = |x: f32| {
        let a = x.abs();
        let d = if a < 1.5 * A { a - A } else { a - 2.0 * A };
        d * d
    };
    near(p.re) + near(p.im)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_ring_keeps_the_latest() {
        let mut c = Carry::default();
        for i in 0..ECAP + 10 {
            c.push_err(7, i as f32);
        }
        assert_eq!(c.errn[7] as usize, ECAP);
        let kept: Vec<f32> = c.err[7 * ECAP..8 * ECAP].to_vec();
        assert!(kept.iter().all(|&v| v >= 10.0));
        assert_eq!(c.errn[6], 0);
    }
}
