//! Composite video at 20 MS/s (the discriminator's output, in MHz) to fields: find the sync polarity and the
//! standard, lock a line clock to the hsync edges, clamp each line to its back porch, count lines from the
//! vertical sync, and sample the active picture.

use super::chroma::{self, Chroma};
use super::demod::{FS, kaiser_sinc};
use num_complex::Complex32 as C32;

#[derive(Debug, PartialEq)]
pub struct Standard {
    pub name: &'static str,
    /// Line period, in samples at FS.
    pub line: f64,
    /// Active picture start after the hsync leading edge, and its width, in µs (BT.601's 720 samples).
    pub active_start: f64,
    pub active_width: f64,
    pub lines: usize,
    /// Lines from the first line with a broad pulse to the first active line, for a field whose broad pulses start
    /// on a line boundary, and for one whose start mid-line.
    pub skip: [usize; 2],
    /// Sync depth as a fraction of black to white.
    pub sync: f32,
    /// Back porch window (µs after the leading edge): a whole number of burst cycles, so the burst averages out.
    pub porch: (f64, f64),
    /// Colour subcarrier; None to decode grey.
    pub fsc: Option<f64>,
    pub lines_per_frame: usize,
}

impl Standard {
    pub fn field_rate(&self) -> f64 {
        FS / self.line / (self.lines_per_frame as f64 / 2.0)
    }
}

pub const NTSC: Standard = Standard {
    name: "NTSC",
    line: 63.555_556 * FS / 1e6,
    active_start: 122.0 / 13.5,
    active_width: 720.0 / 13.5,
    lines: 240,
    skip: [17, 17],
    sync: 0.4,
    porch: (5.4, 5.4 + 10.0 / 3.579_545),
    fsc: Some(3_579_545.45),
    lines_per_frame: 525,
};

pub const PAL: Standard = Standard {
    name: "PAL",
    line: 64.0 * FS / 1e6,
    active_start: 132.0 / 13.5,
    active_width: 720.0 / 13.5,
    lines: 288,
    skip: [22, 23],
    sync: 0.3 / 0.7,
    porch: (5.6, 5.6 + 10.0 / 4.433_619),
    fsc: None,
    lines_per_frame: 625,
};

pub const WIDTH: usize = 720;

pub struct Field {
    pub std: &'static Standard,
    /// 0 when the field's broad pulses start on a line boundary (NTSC field 1, PAL field 1), else 1.
    pub parity: u8,
    /// BT.601 luma, WIDTH x std.lines, and chroma at half width (4:2:2).
    pub y: Vec<u8>,
    pub cb: Vec<u8>,
    pub cr: Vec<u8>,
    /// Lines that had an hsync where expected.
    pub locked: usize,
    /// Luma noise on the sync tip, in Y levels (standard deviation).
    pub noise: f32,
    /// Lines whose colour was held from the line before because of an FM click.
    pub clicks: usize,
}

impl Field {
    pub fn new(std: &'static Standard, parity: u8) -> Self {
        let n = WIDTH * std.lines;
        Field { std, parity, y: vec![16; n], cb: vec![128; n / 2], cr: vec![128; n / 2], locked: 0, noise: 0.0, clicks: 0 }
    }
}

#[derive(Default, Debug, Clone)]
pub struct Stats {
    pub acquisitions: u32,
    pub losses: u32,
    pub lines: u64,
    pub fields: u64,
    pub sign: f32,
    pub tip: f32,
    pub blank: f32,
    pub line_samples: f64,
}

struct Lock {
    std: &'static Standard,
    sign: f32,
    /// Stream index of the last line's leading edge, and the tracked line period.
    edge: f64,
    period: f64,
    tip: f32,
    blank: f32,
    misses: u32,
    /// Line number in the field (the first line with a broad pulse is 0), once a vertical sync has been seen.
    line: Option<usize>,
    in_vsync: bool,
    field: Option<Field>,
    chroma: Option<Chroma>,
    /// Luma filter.
    yh: Vec<f32>,
    /// The last line's U + jV per chroma pixel, for lines that hold it across a click; empty at a field's start.
    prev_uv: Vec<C32>,
    /// The last line's segment and its start against that line's leading edge, for the line comb; empty at a
    /// field's start.
    prev_seg: (Vec<f32>, f64),
    /// Sum of the tip's variance over the field's lines, and their count.
    noise: (f32, u32),
}

pub struct Decoder {
    seg: Vec<f32>,
    tipseg: (Vec<f32>, Vec<f32>),
    comb: Vec<f32>,
    uv: Vec<C32>,
    line: chroma::Line,
    buf: Vec<f32>,
    /// Stream index of buf[0].
    b0: u64,
    lock: Option<Lock>,
    pub stats: Stats,
}

const ACQ: usize = 160_000;
/// Edge search window around the predicted edge, in samples (1.5 µs).
const WIN: usize = 30;
const LOST_AFTER: u32 = 40;
/// A jump between samples, as a fraction of black to white, that only an FM click makes.
const CLICK: f32 = 0.5;

fn catmull_rom(v: &[f32], t: f64) -> f32 {
    let i = t.floor() as usize;
    let f = (t - i as f64) as f32;
    let (a, b, c, d) = (v[i - 1], v[i], v[i + 1], v[i + 2]);
    b + 0.5 * f * (c - a + f * (2.0 * a - 5.0 * b + 4.0 * c - d + f * (3.0 * (b - c) + d - a)))
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Decoder {
    pub fn new() -> Self {
        Decoder {
            seg: vec![],
            tipseg: (vec![], vec![]),
            comb: vec![],
            uv: vec![],
            line: chroma::Line { y: vec![], uv: vec![], band: vec![] },
            buf: vec![],
            b0: 0,
            lock: None,
            stats: Stats::default(),
        }
    }

    pub fn locked(&self) -> bool {
        self.lock.is_some()
    }

    pub fn push(&mut self, x: &[f32], out: &mut Vec<Field>) {
        self.buf.extend_from_slice(x);
        loop {
            if self.lock.is_none() && !self.acquire() {
                break;
            }
            if !self.lines(out) {
                break;
            }
        }
        let keep = match &self.lock {
            Some(l) => ((l.edge as u64).saturating_sub(self.b0 + 64)) as usize,
            None => self.buf.len().saturating_sub(ACQ),
        };
        if keep > 1 << 16 {
            self.buf.drain(..keep);
            self.b0 += keep as u64;
        }
    }

    /// Polarity and standard: the sign whose low tail makes hsync-wide pulses one line apart.
    fn acquire(&mut self) -> bool {
        while self.buf.len() >= ACQ {
            let w = &self.buf[..ACQ];
            let mut best: Option<(usize, f32, &'static Standard, f32, f32, usize)> = None;
            for sign in [1f32, -1.0] {
                let mut s: Vec<f32> = w.iter().step_by(4).map(|v| sign * v).collect();
                s.sort_unstable_by(f32::total_cmp);
                let pc = |p: f64| s[((s.len() - 1) as f64 * p) as usize];
                let (tip, blank) = (pc(0.02), pc(0.25));
                let thr = 0.5 * (tip + blank);
                let mut edges = vec![];
                let mut i = 1;
                while i < ACQ {
                    if sign * w[i - 1] >= thr && sign * w[i] < thr {
                        let mut j = i;
                        while j < ACQ && sign * w[j] < thr {
                            j += 1;
                        }
                        if (70..=120).contains(&(j - i)) {
                            edges.push(i);
                        }
                        i = j;
                    }
                    i += 1;
                }
                for std in [&NTSC, &PAL] {
                    let hits = edges.windows(2).filter(|e| ((e[1] - e[0]) as f64 - std.line).abs() < 6.0).count();
                    if hits > best.map_or(0, |b| b.0) {
                        let first = edges.windows(2).find(|e| ((e[1] - e[0]) as f64 - std.line).abs() < 6.0);
                        best = Some((hits, sign, std, tip, blank, first.unwrap()[0]));
                    }
                }
            }
            match best {
                Some((hits, sign, std, tip, blank, first)) if hits > 40 => {
                    self.stats.acquisitions += 1;
                    self.lock = Some(Lock {
                        std,
                        sign,
                        edge: (self.b0 + first as u64) as f64 - 1.0,
                        period: std.line,
                        tip,
                        blank,
                        misses: 0,
                        line: None,
                        in_vsync: false,
                        field: None,
                        chroma: std.fsc.map(Chroma::new),
                        yh: match std.fsc {
                            Some(fsc) => chroma::luma_filter(fsc),
                            None => kaiser_sinc(25, 3.0e6 / FS, 5.0),
                        },
                        prev_uv: vec![],
                        prev_seg: (vec![], 0.0),
                        noise: (0.0, 0),
                    });
                    return true;
                }
                _ => {
                    self.buf.drain(..ACQ / 2);
                    self.b0 += (ACQ / 2) as u64;
                }
            }
        }
        false
    }

    /// Lines while the buffer holds them; false when it needs more samples, true when the lock was lost.
    fn lines(&mut self, out: &mut Vec<Field>) -> bool {
        loop {
            let l = self.lock.as_mut().unwrap();
            let std = l.std;
            let pred = l.edge + l.period;
            let lo = (pred - self.b0 as f64) as usize - WIN;
            if lo + WIN + l.period as usize + 2 * WIN + 4 > self.buf.len() {
                return false;
            }
            let v = &self.buf;
            let s = l.sign;
            let mid = 0.5 * (l.tip + l.blank);
            // The first falling crossing in the window that stays low for most of a microsecond.
            let mut found = None;
            for i in lo + 1..lo + 2 * WIN {
                if s * v[i - 1] >= mid && s * v[i] < mid && (i..i + 20).filter(|&k| s * v[k] < mid).count() >= 16 {
                    let (a, b) = (s * v[i - 1], s * v[i]);
                    found = Some((i - 1) as f64 + ((a - mid) / (a - b)) as f64 + self.b0 as f64);
                    break;
                }
            }
            match found {
                Some(e) => {
                    let err = e - pred;
                    l.edge = pred + 0.3 * err;
                    l.period = (l.period + 0.01 * err).clamp(std.line - 8.0, std.line + 8.0);
                    l.misses = 0;
                }
                None => {
                    l.edge = pred;
                    l.misses += 1;
                    if l.misses > LOST_AFTER {
                        self.lock = None;
                        self.stats.losses += 1;
                        return true;
                    }
                }
            }
            self.stats.lines += 1;
            let e0 = l.edge - self.b0 as f64;
            let us = FS / 1e6;
            let at = |t_us: f64| (e0 + t_us * us) as usize;
            let low = |a: usize, b: usize| (a..b).filter(|&k| s * v[k] < mid).count() as f32 / (b - a) as f32;
            let half = l.period / us / 2.0;
            let first_half = low(at(6.0), at(half - 2.0)) > 0.6;
            let second_half = low(at(half + 6.0), at(2.0 * half - 2.0)) > 0.6;
            let vs = first_half || second_half;
            if vs && !l.in_vsync {
                if let Some(mut f) = l.field.take()
                    && f.locked > f.std.lines / 2
                {
                    let frac = std.sync / (l.blank - l.tip);
                    f.noise = (l.noise.0 / l.noise.1.max(1) as f32).sqrt() * 219.0 * frac;
                    self.stats.fields += 1;
                    out.push(f);
                }
                let parity = if first_half { 0 } else { 1 };
                l.line = Some(0);
                l.field = Some(Field::new(std, parity));
                l.prev_uv.clear();
                l.prev_seg.0.clear();
                l.noise = (0.0, 0);
            }
            l.in_vsync = vs;
            if !vs {
                let mean = |a: usize, b: usize| (a..b).map(|k| s * v[k]).sum::<f32>() / (b - a) as f32;
                let tip = mean(at(1.0), at(4.0));
                let blank = mean(at(std.porch.0), at(std.porch.1));
                l.tip += 0.05 * (tip - l.tip);
                l.blank += 0.2 * (blank - l.blank);
            }
            if let (Some(n), Some(f)) = (l.line, l.field.as_mut()) {
                let row = n.wrapping_sub(std.skip[f.parity as usize]);
                if row < std.lines {
                    let frac = std.sync / (l.blank - l.tip);
                    let step = std.active_width * us / WIDTH as f64 * l.period / std.line;
                    let t0 = e0 + std.active_start * us + 0.5 * step;
                    // The line from its burst to past its active end, black-referenced, sign-corrected.
                    let i0 = (e0 + std.porch.0 * us) as usize - 2 * chroma::DELAY;
                    let i1 = (t0 + WIDTH as f64 * step) as usize + 2 * chroma::DELAY;
                    self.seg.clear();
                    self.seg.extend(v[i0..i1].iter().map(|x| s * x - l.blank));
                    // Noise on the sync tip, through the luma filter.
                    let (ts, tf) = &mut self.tipseg;
                    ts.clear();
                    ts.extend(v[at(0.5)..at(4.5)].iter().map(|x| s * x));
                    chroma::fir(ts, &l.yh, tf);
                    let d = l.yh.len() / 2;
                    let tc = &tf[d..tf.len() - d];
                    let m = tc.iter().sum::<f32>() / tc.len() as f32;
                    l.noise.0 += tc.iter().map(|x| (x - m) * (x - m)).sum::<f32>() / tc.len() as f32;
                    l.noise.1 += 1;
                    let ln = &mut self.line;
                    let t0 = t0 - i0 as f64;
                    let mut colour = None;
                    if let Some(c) = l.chroma.as_mut() {
                        // The line comb: a line and the one before, a line period apart, carry the same luma and the
                        // subcarrier half a cycle apart, so half their difference is chroma and vertical detail.
                        let off = i0 as f64 - e0;
                        let comb = &mut self.comb;
                        comb.clear();
                        let (ps, poff) = (&l.prev_seg.0, l.prev_seg.1);
                        comb.extend(self.seg.iter().enumerate().map(|(k, &x)| {
                            let t = off + k as f64 - poff;
                            if t >= 1.0 && t + 3.0 < ps.len() as f64 { 0.5 * (x - catmull_rom(ps, t)) } else { x }
                        }));
                        l.prev_seg.0.clone_from(&self.seg);
                        l.prev_seg.1 = off;
                        let b0 = 2 * chroma::DELAY;
                        c.line(comb, self.b0 + i0 as u64, b0..b0 + ((std.porch.1 - std.porch.0) * us) as usize, ln);
                        // Colour gain from the burst (nominally 20 % of black to white); no colour without one.
                        if c.burst.norm() * frac > 0.05 {
                            colour = Some(0.2 / c.burst.norm());
                        }
                        // Luma is the composite less the chroma band, which keeps vertical detail out of it.
                        for (x, b) in comb.iter_mut().zip(self.seg.iter().zip(&ln.band)) {
                            *x = b.0 - b.1;
                        }
                        chroma::fir(comb, &l.yh, &mut ln.y);
                    } else {
                        chroma::fir(&self.seg, &l.yh, &mut ln.y);
                    }
                    let dst = &mut f.y[row * WIDTH..(row + 1) * WIDTH];
                    for (j, p) in dst.iter_mut().enumerate() {
                        let x = catmull_rom(&ln.y, t0 + j as f64 * step);
                        *p = (16.0 + 219.0 * x * frac).clamp(0.0, 255.0) as u8;
                    }
                    if let Some(acc) = colour {
                        let uv = &mut self.uv;
                        uv.clear();
                        uv.extend((0..WIDTH / 2).map(|q| {
                            let t = (t0 + (2 * q) as f64 * step + 0.5 * step - chroma::DELAY as f64) / chroma::DEC as f64;
                            let j = t as usize;
                            let w = (t - j as f64) as f32;
                            (ln.uv[j] * (1.0 - w) + ln.uv[j + 1] * w) * acc
                        }));
                        // An FM click is a jump far steeper than any picture edge; it rings through the chroma band
                        // as a dash of saturated colour, so the line keeps the last line's colour instead.
                        let a0 = (t0 as usize).max(1);
                        let a1 = ((t0 + WIDTH as f64 * step) as usize).min(self.seg.len());
                        let jump = self.seg[a0 - 1..a1].windows(2).map(|w| (w[1] - w[0]).abs()).fold(0f32, f32::max);
                        let click = jump * frac > CLICK;
                        if click {
                            f.clicks += 1;
                        }
                        let prev = &mut l.prev_uv;
                        if click && !prev.is_empty() {
                            uv.copy_from_slice(prev);
                        } else if !click {
                            prev.clone_from(uv);
                        }
                        let (cb, cr) = (&mut f.cb[row * WIDTH / 2..], &mut f.cr[row * WIDTH / 2..]);
                        for (q, uv) in uv.iter().enumerate() {
                            // BT.601 from NTSC's U = 0.492 (B - Y), V = 0.877 (R - Y).
                            cb[q] = (128.0 + 126.3 / 0.492 * uv.re).clamp(0.0, 255.0) as u8;
                            cr[q] = (128.0 + 159.7 / 0.877 * uv.im).clamp(0.0, 255.0) as u8;
                        }
                    }
                    if found.is_some() {
                        f.locked += 1;
                    }
                }
                l.line = Some(n + 1);
            }
            self.stats.sign = s;
            self.stats.tip = l.tip;
            self.stats.blank = l.blank;
            self.stats.line_samples = l.period;
        }
    }
}
