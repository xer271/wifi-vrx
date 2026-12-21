//! Composite video at 10 or 20 MS/s (the discriminator's output, in MHz) to fields: find the sync polarity and the
//! standard, lock a line clock to the hsync edges, clamp each line to its back porch, count lines from the
//! vertical sync, and sample the active picture.

use super::chroma::{self, Chroma};
use super::demod::{Rate, kaiser_sinc};
use num_complex::Complex32 as C32;

#[derive(Debug, PartialEq)]
pub struct Standard {
    pub name: &'static str,
    /// Line period, in µs.
    pub line_us: f64,
    /// Active picture start after the hsync leading edge, and its width, in µs (BT.601's 720 samples).
    pub active_start: f64,
    pub active_width: f64,
    pub lines: usize,
    /// Lines from the first line with a broad pulse to the first active line, for a field whose broad pulses start
    /// on a line boundary (parity 0), and for one whose start mid-line (parity 1). The mid-line field's count starts
    /// half a line before its vsync, so these are chosen to put its rows half a line below parity 0's: post weaves
    /// parity 0 on even rows and parity 1 on odd ones.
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
    /// Line period, in samples at fs.
    pub fn line(&self, fs: f64) -> f64 {
        self.line_us * fs / 1e6
    }

    pub fn field_rate(&self) -> f64 {
        1e6 / self.line_us / (self.lines_per_frame as f64 / 2.0)
    }
}

pub const NTSC: Standard = Standard {
    name: "NTSC",
    line_us: 63.555_556,
    active_start: 122.0 / 13.5,
    active_width: 720.0 / 13.5,
    lines: 240,
    // Line 21 and line 284, which sits half a line below it.
    skip: [17, 18],
    sync: 0.4,
    porch: (5.4, 5.4 + 10.0 / 3.579_545),
    fsc: Some(3_579_545.45),
    lines_per_frame: 525,
};

pub const PAL: Standard = Standard {
    name: "PAL",
    line_us: 64.0,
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
    /// Where the field ended: the hsync edge of the next field's first line, as an index into the samples pushed
    /// since the decoder was made.
    pub end: f64,
}

impl Field {
    pub fn new(std: &'static Standard, parity: u8) -> Self {
        let n = WIDTH * std.lines;
        Field { std, parity, y: vec![16; n], cb: vec![128; n / 2], cr: vec![128; n / 2], locked: 0, noise: 0.0, clicks: 0, end: 0.0 }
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
    /// std's line period in samples.
    nominal: f64,
    /// Stream index of the last edge where the standard was detected afresh.
    detected: f64,
    /// Detections in a row that found nothing; each doubles the wait before the next, up to IDLE_MAX.
    idle: u32,
    /// False for the start-up flywheel, whose levels are guesses: until a detection measures them, no edge is trusted.
    measured: bool,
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

impl Lock {
    fn new(t: &Timing, std: &'static Standard, sign: f32, edge: f64, tip: f32, blank: f32) -> Self {
        let nominal = std.line(t.fs);
        Lock {
            std,
            nominal,
            detected: edge,
            idle: 0,
            measured: true,
            sign,
            edge,
            period: nominal,
            tip,
            blank,
            misses: 0,
            line: Some(0),
            in_vsync: false,
            field: Some(Field::new(std, 0)),
            chroma: std.fsc.map(|fsc| Chroma::new(fsc, t.rate)),
            yh: match std.fsc {
                Some(fsc) => chroma::luma_filter(fsc, t.rate),
                None => kaiser_sinc(24 / t.rate.decim | 1, 3.0e6 / t.fs, 5.0),
            },
            prev_uv: vec![],
            prev_seg: (vec![], 0.0),
            noise: (0.0, 0),
        }
    }

    fn lost(&self) -> bool {
        self.misses > LOST_AFTER
    }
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
    lock: Lock,
    t: Timing,
    pub stats: Stats,
}

/// Sample counts at one video rate.
#[derive(Clone, Copy)]
struct Timing {
    rate: Rate,
    fs: f64,
    /// Samples per µs.
    us: f64,
    /// Samples the standard is detected on (8 ms).
    acq: usize,
    /// Edge search window around the predicted edge (1.5 µs).
    win: usize,
    /// An hsync's width (3.5 to 6 µs), inclusive.
    hsync: (usize, usize),
    /// An edge must stay low for 80 % of this (1 µs).
    low_run: usize,
    /// A jump between samples, as a fraction of black to white, that only an FM click makes (0.5 at 20 MS/s).
    click: f32,
}

impl Timing {
    fn new(rate: Rate) -> Self {
        let fs = rate.fs();
        let us = fs / 1e6;
        Timing {
            rate,
            fs,
            us,
            acq: (8000.0 * us) as usize,
            win: (1.5 * us) as usize,
            hsync: ((3.5 * us) as usize, (6.0 * us) as usize),
            low_run: us as usize,
            click: 0.5 * rate.decim as f32,
        }
    }
}

const LOST_AFTER: u32 = 40;
/// While nothing is found, detection backs off to once per 2^IDLE_MAX half-windows (64 ms): an empty channel
/// would otherwise spend most of its CPU on it.
const IDLE_MAX: u32 = 4;
/// Misses after which the edge is looked for across the whole line, not just near where it should be.
const WIDE_AFTER: u32 = 3;

fn catmull_rom(v: &[f32], t: f64) -> f32 {
    let i = t.floor() as usize;
    let f = (t - i as f64) as f32;
    let (a, b, c, d) = (v[i - 1], v[i], v[i + 1], v[i + 2]);
    b + 0.5 * f * (c - a + f * (2.0 * a - 5.0 * b + 4.0 * c - d + f * (3.0 * (b - c) + d - a)))
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new(Rate::default())
    }
}

impl Decoder {
    pub fn new(rate: Rate) -> Self {
        let t = Timing::new(rate);
        Decoder {
            seg: vec![],
            tipseg: (vec![], vec![]),
            comb: vec![],
            uv: vec![],
            line: chroma::Line { y: vec![], uv: vec![], band: vec![] },
            buf: vec![],
            b0: 0,
            // Until a signal is found, a flywheel at NTSC timing with typical levels, so noise shows as snow.
            lock: Lock { misses: LOST_AFTER + 1, measured: false, ..Lock::new(&t, &NTSC, 1.0, 0.0, -4.4, -2.15) },
            t,
            stats: Stats::default(),
        }
    }

    pub fn locked(&self) -> bool {
        !self.lock.lost()
    }

    pub fn push(&mut self, x: &[f32], out: &mut Vec<Field>) {
        self.buf.extend_from_slice(x);
        self.lines(out);
        // acq samples behind the edge stay, for detecting the standard while lost.
        let keep = ((self.lock.edge.max(0.0) as u64).saturating_sub(self.b0 + 64 + self.t.acq as u64)) as usize;
        if keep > 1 << 16 {
            self.buf.drain(..keep);
            self.b0 += keep as u64;
        }
    }

    /// Polarity, standard and levels from w: the sign whose low tail makes hsync-wide pulses one line apart. Returns
    /// (sign, standard, tip, blank, index of an edge in w).
    fn detect(t: &Timing, w: &[f32]) -> Option<(f32, &'static Standard, f32, f32, usize)> {
        let mut best: Option<(usize, f32, &'static Standard, f32, f32, usize)> = None;
        for sign in [1f32, -1.0] {
            let mut s: Vec<f32> = w.iter().step_by(4).map(|v| sign * v).collect();
            s.sort_unstable_by(f32::total_cmp);
            let pc = |p: f64| s[((s.len() - 1) as f64 * p) as usize];
            let (tip, blank) = (pc(0.02), pc(0.25));
            let thr = 0.5 * (tip + blank);
            let mut edges = vec![];
            let mut i = 1;
            while i < w.len() {
                if sign * w[i - 1] >= thr && sign * w[i] < thr {
                    let mut j = i;
                    while j < w.len() && sign * w[j] < thr {
                        j += 1;
                    }
                    if (t.hsync.0..=t.hsync.1).contains(&(j - i)) {
                        edges.push(i);
                    }
                    i = j;
                }
                i += 1;
            }
            for std in [&NTSC, &PAL] {
                let line = std.line(t.fs);
                let hits = edges.windows(2).filter(|e| ((e[1] - e[0]) as f64 - line).abs() < 0.3 * t.us).count();
                if hits > best.map_or(0, |b| b.0) {
                    let first = edges.windows(2).find(|e| ((e[1] - e[0]) as f64 - line).abs() < 0.3 * t.us);
                    best = Some((hits, sign, std, tip, blank, first.unwrap()[0]));
                }
            }
        }
        best.filter(|b| b.0 > 40).map(|(_, sign, std, tip, blank, first)| (sign, std, tip, blank, first))
    }

    /// While lost, look for a signal of any polarity and standard on the samples before the edge, and if one is there
    /// put the line clock on its edges.
    fn redetect(&mut self) {
        let (l, t) = (&mut self.lock, &self.t);
        l.detected = l.edge;
        let i = (l.edge - self.b0 as f64) as usize;
        if i < t.acq {
            return;
        }
        let Some((sign, std, tip, blank, first)) = Self::detect(t, &self.buf[i - t.acq..i]) else {
            l.idle = (l.idle + 1).min(IDLE_MAX);
            return;
        };
        let first = (self.b0 + (i - t.acq + first) as u64) as f64 - 1.0;
        let line = std.line(t.fs);
        let edge = first + ((l.edge - first) / line).round() * line;
        if std::ptr::eq(std, l.std) {
            (l.sign, l.tip, l.blank, l.edge, l.misses, l.measured, l.idle) = (sign, tip, blank, edge, 0, true, 0);
        } else {
            *l = Lock::new(t, std, sign, edge, tip, blank);
        }
        self.stats.acquisitions += 1;
    }

    /// Lines while the buffer holds them. Without hsyncs the line clock runs on at its last period (a flywheel), so
    /// noise still makes fields of snow and a returning signal lands back in place.
    fn lines(&mut self, out: &mut Vec<Field>) {
        let t = self.t;
        let (win, us) = (t.win, t.us);
        loop {
            if self.lock.lost() && self.lock.edge - self.lock.detected >= ((t.acq / 2) << self.lock.idle) as f64 {
                self.redetect();
            }
            let l = &mut self.lock;
            let std = l.std;
            let pred = l.edge + l.period;
            let lo = (pred - self.b0 as f64) as usize - win;
            // Room for the line even if a wide search moves its edge half a line on.
            if lo + win + (1.5 * l.period) as usize + 2 * win + 4 > self.buf.len() {
                return;
            }
            let v = &self.buf;
            let s = l.sign;
            let mid = 0.5 * (l.tip + l.blank);
            // The first falling crossing in the window that stays low for most of a microsecond; once hsyncs have been
            // missing, it must stay low for an hsync's width, which noise rarely does.
            let strict = l.misses >= WIDE_AFTER;
            let mut found = None;
            for i in (lo + 1..lo + 2 * win).filter(|_| l.measured) {
                if s * v[i - 1] >= mid
                    && s * v[i] < mid
                    && (i..i + t.low_run).filter(|&k| s * v[k] < mid).count() >= t.low_run * 4 / 5
                    && (!strict || pulse_width(t.hsync, v, s, mid, i).is_some())
                {
                    let (a, b) = (s * v[i - 1], s * v[i]);
                    found = Some((i - 1) as f64 + ((a - mid) / (a - b)) as f64 + self.b0 as f64);
                    break;
                }
            }
            match found {
                Some(e) => {
                    let err = e - pred;
                    l.edge = pred + 0.3 * err;
                    l.period = (l.period + 0.01 * err).clamp(l.nominal - 0.4 * us, l.nominal + 0.4 * us);
                    if l.lost() {
                        self.stats.acquisitions += 1;
                    }
                    l.misses = 0;
                    l.idle = 0;
                }
                None => {
                    // A pulse elsewhere in the line moves the clock there, but it still counts as a miss until the
                    // next line finds its hsync where this one predicts.
                    let wide = (l.measured && l.misses >= WIDE_AFTER).then(|| hsync_near(t.hsync, v, s, mid, pred - self.b0 as f64, l.period));
                    l.edge = wide.flatten().map_or(pred, |e| e + self.b0 as f64);
                    l.misses += 1;
                    if l.misses == LOST_AFTER + 1 {
                        self.stats.losses += 1;
                    }
                }
            }
            self.stats.lines += 1;
            let e0 = l.edge - self.b0 as f64;
            let at = |t_us: f64| (e0 + t_us * us) as usize;
            let low = |a: usize, b: usize| (a..b).filter(|&k| s * v[k] < mid).count() as f32 / (b - a) as f32;
            let half = l.period / us / 2.0;
            let first_half = low(at(6.0), at(half - 2.0)) > 0.6;
            let second_half = low(at(half + 6.0), at(2.0 * half - 2.0)) > 0.6;
            // Only lines with an hsync can be vertical sync; noise is often low for half a line.
            let vs = found.is_some() && (first_half || second_half);
            // No vertical sync a line after one was due: start the next field anyway.
            let overdue = l.line.is_some_and(|n| n > std.lines_per_frame / 2 + 1);
            if (vs && !l.in_vsync) || overdue {
                let parity = match (vs, &l.field) {
                    (true, _) => u8::from(!first_half),
                    (false, Some(f)) => 1 - f.parity,
                    (false, None) => 0,
                };
                // Rows a short field never reaches keep the last field's picture or snow rather than going black.
                let mut next = Field::new(std, parity);
                if let Some(mut f) = l.field.take() {
                    let frac = std.sync / (l.blank - l.tip);
                    f.noise = (l.noise.0 / l.noise.1.max(1) as f32).sqrt() * 219.0 * frac;
                    next.y.clone_from(&f.y);
                    next.cb.clone_from(&f.cb);
                    next.cr.clone_from(&f.cr);
                    self.stats.fields += 1;
                    f.end = l.edge;
                    out.push(f);
                }
                l.line = Some(0);
                l.field = Some(next);
                l.prev_uv.clear();
                l.prev_seg.0.clear();
                l.noise = (0.0, 0);
            }
            l.in_vsync = vs;
            // Levels only from lines with an hsync: noise would pull the tip and blanking together.
            if !vs && found.is_some() {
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
                    let step = std.active_width * us / WIDTH as f64 * l.period / l.nominal;
                    let t0 = e0 + std.active_start * us + 0.5 * step;
                    // The line from its burst to past its active end, black-referenced, sign-corrected.
                    let delay = chroma::delay(t.rate);
                    let i0 = (e0 + std.porch.0 * us) as usize - 2 * delay;
                    let i1 = (t0 + WIDTH as f64 * step) as usize + 2 * delay;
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
                        let b0 = 2 * delay;
                        c.line(comb, self.b0 + i0 as u64, b0..b0 + ((std.porch.1 - std.porch.0) * us) as usize, ln);
                        // Colour gain from the burst (nominally 20 % of black to white); no colour without one.
                        if c.burst.norm() * frac > 0.05 && l.misses == 0 {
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
                            let x = (t0 + (2 * q) as f64 * step + 0.5 * step - delay as f64) / chroma::dec(t.rate) as f64;
                            let j = x as usize;
                            let w = (x - j as f64) as f32;
                            (ln.uv[j] * (1.0 - w) + ln.uv[j + 1] * w) * acc
                        }));
                        // An FM click is a jump far steeper than any picture edge; it rings through the chroma band
                        // as a dash of saturated colour, so the line keeps the last line's colour instead.
                        let a0 = (t0 as usize).max(1);
                        let a1 = ((t0 + WIDTH as f64 * step) as usize).min(self.seg.len());
                        let jump = self.seg[a0 - 1..a1].windows(2).map(|w| (w[1] - w[0]).abs()).fold(0f32, f32::max);
                        let click = jump * frac > t.click;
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
                    } else {
                        let c = row * WIDTH / 2..(row + 1) * WIDTH / 2;
                        f.cb[c.clone()].fill(128);
                        f.cr[c].fill(128);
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

/// The width of the low pulse starting at v[i], if it is an hsync's (3.5 to 6 µs).
fn pulse_width(hsync: (usize, usize), v: &[f32], s: f32, mid: f32, i: usize) -> Option<usize> {
    let end = (i + hsync.1 + 1).min(v.len());
    let w = (i..end).find(|&k| s * v[k] >= mid).unwrap_or(end) - i;
    (hsync.0..=hsync.1).contains(&w).then_some(w)
}

/// The falling edge of an hsync-wide pulse within half a line of pred, the one nearest it.
fn hsync_near(hsync: (usize, usize), v: &[f32], s: f32, mid: f32, pred: f64, period: f64) -> Option<f64> {
    let lo = (pred - period / 2.0).max(1.0) as usize;
    let hi = ((pred + period / 2.0) as usize).min(v.len().saturating_sub(hsync.1 + 1));
    let mut best: Option<f64> = None;
    let mut i = lo;
    while i < hi {
        if s * v[i - 1] >= mid && s * v[i] < mid {
            let w = pulse_width(hsync, v, s, mid, i);
            if w.is_some() {
                let (a, b) = (s * v[i - 1], s * v[i]);
                let e = (i - 1) as f64 + ((a - mid) / (a - b)) as f64;
                if best.is_none_or(|x| (x - pred).abs() > (e - pred).abs()) {
                    best = Some(e);
                }
            }
            i += w.unwrap_or(0);
        }
        i += 1;
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    /// NTSC as the discriminator would give it (MHz, 3 MHz from blanking to white), at rate. picture gives the active
    /// picture's IRE from the time into the line, the line's place in the interlaced frame (0 to 524, top down: a
    /// field's lines on every other place) and the subcarrier's phase.
    fn ntsc(rate: Rate, seconds: f64, picture: impl Fn(f64, usize, f64) -> f64) -> Vec<f32> {
        let (fs, h, fsc) = (rate.fs(), 63.555_556e-6, 3_579_545.45);
        (0..(fs * seconds) as usize)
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
                    // Field 1's lines start on whole half-lines 0, 2, ... and field 2's half a line on, from 525.
                    picture(tl, (half & !1) % 525, w)
                } else {
                    0.0
                };
                (0.03 * ire) as f32
            })
            .collect()
    }

    /// NTSC colour bars.
    fn bars(rate: Rate, seconds: f64) -> Vec<f32> {
        let rgb = [(0.75, 0.75, 0.75), (0.75, 0.75, 0.0), (0.0, 0.75, 0.75), (0.0, 0.75, 0.0), (0.75, 0.0, 0.75), (0.75, 0.0, 0.0), (0.0, 0.0, 0.75)];
        ntsc(rate, seconds, |tl, _, w| {
            let (r, g, b) = rgb[((tl - 9.4e-6) / 52.6e-6 * 7.0) as usize];
            let y = 0.299 * r + 0.587 * g + 0.114 * b;
            7.5 + 92.5 * y + 92.5 * (0.492 * (b - y) * w.sin() + 0.877 * (r - y) * w.cos())
        })
    }

    #[test]
    fn locks_ntsc_at_either_rate() {
        for rate in [Rate::MS10, Rate::MS20] {
            let x = bars(rate, 0.2);
            let (mut dec, mut out) = (Decoder::new(rate), vec![]);
            for c in x.chunks(20_000) {
                dec.push(c, &mut out);
            }
            assert!(out.len() >= 8, "{rate:?}: {} fields", out.len());
            let f = &out[out.len() - 2];
            assert_eq!(f.std.name, "NTSC");
            assert!(f.locked > 230, "{rate:?}: {} lines locked", f.locked);
            // The yellow bar's centre: high luma, low Cb.
            let (row, col) = (120, 720 * 3 / 14);
            assert!(f.y[row * 720 + col] > 150, "{rate:?}: Y {}", f.y[row * 720 + col]);
            assert!(f.cb[row * 360 + col / 2] < 100, "{rate:?}: Cb {}", f.cb[row * 360 + col / 2]);
        }
    }

    /// Two fields of a still picture, woven by post, put every line where it was sent: down a vertical ramp, each row
    /// is a step brighter than the one above.
    #[test]
    fn fields_weave_in_scan_order() {
        // Grey, 1.4 IRE (3.4 Y levels) a place, rising down the frame and starting again every 64 places.
        let x = ntsc(Rate::MS10, 0.2, |_, place, _| 10.0 + 1.4 * (place % 64) as f64);
        let (mut dec, mut fields) = (Decoder::new(Rate::MS10), vec![]);
        for c in x.chunks(20_000) {
            dec.push(c, &mut fields);
        }
        let n = fields.len();
        assert!(n >= 8, "{n} fields");
        let mut post = super::super::post::Post::new();
        post.tnr = false;
        let mut frame = None;
        for f in fields.drain(n - 3..n - 1) {
            frame = Some(post.frame(f));
        }
        let frame = frame.unwrap();
        let col: Vec<i32> = (0..frame.height).map(|r| frame.data[r * WIDTH + WIDTH / 2] as i32).collect();
        // Each step is about +3.4. The restarts drop by about 200, and the row after one is a neighbour's. Fields
        // woven out of order give each row twice.
        let d: Vec<i32> = col.windows(2).map(|w| w[1] - w[0]).collect();
        for r in 1..d.len() {
            if d[r] < -100 || d[r - 1] < -100 {
                continue;
            }
            assert!(d[r] >= 1, "rows {r} to {}: {} then {}", r + 1, col[r], col[r + 1]);
        }
    }
}
