//! Composite video at 20 MS/s (the discriminator's output, in MHz) to fields: find the sync polarity and the
//! standard, lock a line clock to the hsync edges, clamp each line to its back porch, count lines from the
//! vertical sync, and sample the active picture.

use super::demod::FS;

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
};

pub const WIDTH: usize = 720;

pub struct Field {
    pub std: &'static Standard,
    /// 0 when the field's broad pulses start on a line boundary (NTSC field 1, PAL field 1), else 1.
    pub parity: u8,
    /// BT.601 luma, WIDTH x std.lines.
    pub y: Vec<u8>,
    /// Lines that had an hsync where expected.
    pub locked: usize,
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
}

pub struct Decoder {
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
        Decoder { buf: vec![], b0: 0, lock: None, stats: Stats::default() }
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
                if let Some(f) = l.field.take()
                    && f.locked > f.std.lines / 2
                {
                    self.stats.fields += 1;
                    out.push(f);
                }
                let parity = if first_half { 0 } else { 1 };
                l.line = Some(0);
                l.field = Some(Field { std, parity, y: vec![16; WIDTH * std.lines], locked: 0 });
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
                    let scale = 219.0 * std.sync / (l.blank - l.tip);
                    let step = std.active_width * us / WIDTH as f64 * l.period / std.line;
                    let t0 = e0 + std.active_start * us + 0.5 * step;
                    let dst = &mut f.y[row * WIDTH..(row + 1) * WIDTH];
                    for (j, p) in dst.iter_mut().enumerate() {
                        let x = s * catmull_rom(v, t0 + j as f64 * step);
                        *p = (16.0 + (x - l.blank) * scale).clamp(0.0, 255.0) as u8;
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
