//! One frame from its training run to descrambled picture-stream slots: digitalrx's decode_frame (non-causal).

use super::consts::*;
use super::modes::Mode;
use num_complex::Complex32 as C32;
use std::f32::consts::{FRAC_PI_2, PI};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// 1/sqrt(5): 16-QAM levels at unit mean power.
const A: f32 = 0.447_213_6;
const EXPJ_N: usize = 4096;
const MAX_PTS: usize = 848;

struct Tables {
    expj: Vec<C32>,
    interp_p: [u8; N],
    interp_f: [f32; N],
    /// The scrambler's four bits for slot i of a symbol, as slot_bits lays them out.
    scr: Vec<u8>,
    cont: [bool; N],
    /// The record bins for each scattered-pilot offset o (index o / 8; o is 4 mod 8).
    record_bins: [Vec<i16>; 4],
}

fn spec_lfsr(first32: &str, n: usize, invert: bool) -> Vec<u8> {
    let mut s: Vec<u8> = first32.bytes().map(|c| c - b'0').collect();
    for r in 32..n {
        s.push(s[r - 18] ^ s[r - 25] ^ s[r - 29] ^ s[r - 32]);
    }
    if invert {
        s.iter_mut().for_each(|v| *v ^= 1);
    }
    s
}

fn tables() -> &'static Tables {
    static T: OnceLock<Tables> = OnceLock::new();
    T.get_or_init(|| {
        let expj = (0..=EXPJ_N)
            .map(|i| {
                let a = 2.0 * std::f64::consts::PI * i as f64 / EXPJ_N as f64;
                C32::new(a.cos() as f32, a.sin() as f32)
            })
            .collect();
        let mut interp_p = [0u8; N];
        let mut interp_f = [0f32; N];
        for i in 0..N {
            let k = i as i32 - 512;
            let mut p = 0;
            while p < CONT.len() - 2 && CONT[p + 1] < k {
                p += 1;
            }
            let f = (k - CONT[p]) as f32 / (CONT[p + 1] - CONT[p]) as f32;
            interp_p[i] = p as u8;
            interp_f[i] = f.clamp(0.0, 1.0);
        }
        let mut cont = [false; N];
        for &c in &CONT {
            cont[ix(c)] = true;
        }
        let record_bins = std::array::from_fn(|q| {
            let o = 4 + 8 * q as i32;
            (-443..=443)
                .rev()
                .filter(|&b| !record_excluded(b) && !cont[ix(b)] && pymod(b, 32) != o)
                .map(|b| b as i16)
                .collect()
        });
        Tables {
            cont,
            record_bins,
            expj,
            interp_p,
            interp_f,
            scr: {
                let hp = spec_lfsr("11101000110010011010010100011011", 2 * 824, false);
                let lp = spec_lfsr("01000100100010110001110011101010", 2 * 824, true);
                (0..824).map(|i| hp[2 * i] | hp[2 * i + 1] << 1 | lp[2 * i] << 2 | lp[2 * i + 1] << 3).collect()
            },
        }
    })
}

/// exp(ja) from a table with linear interpolation, as digitalrx (within 3e-7).
fn expj(a: f32) -> C32 {
    let t = tables();
    let x = a * (EXPJ_N as f64 / (2.0 * std::f64::consts::PI)) as f32;
    let fl = x.floor();
    let f = x - fl;
    let i = (fl as i32 & (EXPJ_N as i32 - 1)) as usize;
    t.expj[i] + (t.expj[i + 1] - t.expj[i]) * f
}

fn pymod(a: i32, m: i32) -> i32 {
    a.rem_euclid(m)
}
fn floordiv2(a: i32) -> i32 {
    a.div_euclid(2)
}
fn is_cont(b: i32) -> bool {
    tables().cont[ix(b)]
}
fn record_excluded(b: i32) -> bool {
    (-11..=3).contains(&b)
}

fn unwrap(ph: &mut [f32]) {
    let mut off = 0f32;
    for i in 1..ph.len() {
        let d = ph[i] + off - ph[i - 1];
        let mut dd = d - 2.0 * PI * ((d + PI) / (2.0 * PI)).floor();
        if dd == -PI && d > 0.0 {
            dd = PI;
        }
        if d.abs() >= PI {
            off += dd - d;
        }
        ph[i] += off;
    }
}

fn linfit(y: &[f32; 24]) -> (f32, f32) {
    let (mut xm, mut ym) = (0f64, 0f64);
    for p in 0..24 {
        xm += CONT[p] as f64;
        ym += y[p] as f64;
    }
    xm /= 24.0;
    ym /= 24.0;
    let (mut sxy, mut sxx) = (0f64, 0f64);
    for p in 0..24 {
        sxy += (CONT[p] as f64 - xm) * (y[p] as f64 - ym);
        sxx += (CONT[p] as f64 - xm) * (CONT[p] as f64 - xm);
    }
    let b = (sxy / sxx) as f32;
    ((ym - b as f64 * xm) as f32, b)
}

fn arg(z: C32) -> f32 {
    z.im.atan2(z.re)
}

type Spec = [C32; N];
const ZERO: C32 = C32 { re: 0.0, im: 0.0 };
const ONE: C32 = C32 { re: 1.0, im: 0.0 };

/// H from a training average Z, T being real BPSK: each bin's sign chosen to keep the phase continuous, walking out
/// from the continual pilots.
fn sign_walk(z: &Spec, h: &mut Spec) {
    h.fill(ONE);
    for p in 0..24 {
        h[ix(CONT[p])] = z[ix(CONT[p])] * CONT_VALUE[p];
    }
    for i in 0..24 {
        let p = CONT[i];
        let lo = if i > 0 { CONT[i - 1] } else { -445 };
        let hi = if i + 1 < 24 { CONT[i + 1] } else { 445 };
        let mid_lo = if i > 0 { floordiv2(lo + p) + 1 } else { -444 };
        let mid_hi = if i + 1 < 24 { floordiv2(p + hi) } else { 444 };
        for dir in 0..2 {
            let mut prev = h[ix(p)];
            let (k0, k1, step) = if dir == 1 { (p - 1, mid_lo - 1, -1) } else { (p + 1, mid_hi + 1, 1) };
            let mut k = k0;
            while k != k1 {
                if is_active(k) {
                    let zz = z[ix(k)];
                    let hh = if (zz - prev).norm_sqr() <= (-zz - prev).norm_sqr() { zz } else { -zz };
                    h[ix(k)] = hh;
                    prev = hh;
                }
                k += step;
            }
        }
    }
}

fn channel_from_training(t: &[Spec], h: &mut Spec) {
    let mut z = [ZERO; N];
    let r = &t[0];
    for ts in t {
        let mut d = [ZERO; 24];
        let mut m = ZERO;
        for p in 0..24 {
            d[p] = ts[ix(CONT[p])] * r[ix(CONT[p])].conj();
            m += d[p];
        }
        let ma = arg(m);
        let mut ph = [0f32; 24];
        for p in 0..24 {
            ph[p] = arg(d[p] * expj(-ma));
        }
        unwrap(&mut ph);
        let (a, b) = linfit(&ph);
        for k in 0..N {
            z[k] += ts[k] * expj(-(ma + a + b * (k as f32 - 512.0)));
        }
    }
    for v in z.iter_mut() {
        *v /= t.len() as f32;
    }
    sign_walk(&z, h);
}

/// 1/H per bin, computed once per frame so equalize multiplies instead of divides.
fn inverse(h: &Spec) -> Box<Spec> {
    Box::new(std::array::from_fn(|i| {
        let d = h[i] + 1e-9;
        d.conj() / d.norm_sqr()
    }))
}

/// Divide by H (hinv = 1/H), then by a per-symbol gain from the 24 continual pilots, interpolated across bins.
fn equalize(st: &Spec, h: &Spec, hinv: &Spec, out: &mut Spec) {
    let (mut mag, mut ph, mut res) = ([0f32; 24], [0f32; 24], [0f32; 24]);
    for p in 0..24 {
        let r = st[ix(CONT[p])] / (h[ix(CONT[p])] * CONT_VALUE[p]);
        mag[p] = super::consts::mag(r);
        ph[p] = arg(r);
    }
    unwrap(&mut ph);
    let (a, b) = linfit(&ph);
    for p in 0..24 {
        res[p] = ph[p] - (a + b * CONT[p] as f32);
    }
    let t = tables();
    // Phase (in table steps) and 1/gain per bin in one vectorisable pass; the table lookups follow.
    let x_scale = (EXPJ_N as f64 / (2.0 * std::f64::consts::PI)) as f32;
    let (mut xs, mut ig) = ([0f32; N], [0f32; N]);
    for i in 0..N {
        let k = i as f32 - 512.0;
        let (p, f) = (t.interp_p[i] as usize, t.interp_f[i]);
        xs[i] = (a + b * k + (res[p] + f * (res[p + 1] - res[p]))) * x_scale;
        ig[i] = 1.0 / (mag[p] + f * (mag[p + 1] - mag[p]));
    }
    for i in 0..N {
        let fl = xs[i].floor();
        let j = (fl as i32 & (EXPJ_N as i32 - 1)) as usize;
        // conj(e) is 1/e: the table's lerp keeps |e| within 3e-7 of 1.
        let e = t.expj[j] + (t.expj[j + 1] - t.expj[j]) * (xs[i] - fl);
        out[i] = st[i] * hinv[i] * e.conj() * ig[i];
    }
}

/// By boost, the scattered-pilot offset of data symbol 0 (data symbol j has o0 - 8j).
fn scattered_offset_d0(e: &[Spec]) -> i32 {
    let mut score = [0f64; 4];
    for (j, ej) in e.iter().enumerate() {
        let (mut cm, mut cn) = ([0f64; 4], [0u32; 4]);
        for b in -300..300 {
            if is_cont(b) || record_excluded(b) {
                continue;
            }
            let o = pymod(b, 32);
            if o % 8 != 4 {
                continue;
            }
            cm[(o / 8) as usize] += mag(ej[ix(b)]) as f64;
            cn[(o / 8) as usize] += 1;
        }
        for c in 0..4 {
            cm[c] /= cn[c] as f64;
        }
        for c0 in 0..4 {
            let o = (pymod(4 + 8 * c0 as i32 - 8 * j as i32, 32) / 8) as usize;
            let others: f64 = (0..4).filter(|&c| c != o).map(|c| cm[c]).sum();
            score[c0] += cm[o] - others / 3.0;
        }
    }
    let best = (1..4).fold(0, |b, c| if score[c] > score[b] { c } else { b });
    4 + 8 * best as i32
}

/// Record bins without the scattered pilots of offset o, descending.
fn record_bins(o: i32) -> &'static [i16] {
    &tables().record_bins[(o / 8) as usize]
}

fn median(v: &mut [f32]) -> f32 {
    let n = v.len();
    let (lo, mid, _) = v.select_nth_unstable_by(n / 2, f32::total_cmp);
    if n % 2 == 1 { *mid } else { 0.5 * (lo.iter().copied().fold(f32::MIN, f32::max) + *mid) }
}

/// Per-bin gain and phase trim: phase from the data's 4th power, its 90-degree choice from angle(mean T^2) / 2, gain
/// from data power. Scattered-pilot REs are left out of the data statistics.
fn per_bin_trim(e: &[Spec], offsets: &[i32], teq: &[Spec], trim: &mut Spec) {
    let mut pw = [0f32; N];
    for k in 0..N {
        let km = pymod(k as i32 - 512, 32);
        let (mut t2, mut p4, mut p2, mut w) = (ZERO, ZERO, 0f32, 0u32);
        for t in teq {
            t2 += t[k] * t[k];
        }
        for (j, ej) in e.iter().enumerate() {
            if km == offsets[j] {
                continue;
            }
            let x = ej[k];
            let x2 = x * x;
            p4 += x2 * x2;
            p2 += x.norm_sqr();
            w += 1;
        }
        t2 /= teq.len() as f32;
        p4 /= w.max(1) as f32;
        pw[k] = p2 / w.max(1) as f32;
        let coarse = arg(t2) / 2.0;
        let fine = (-p4.im).atan2(-p4.re) / 4.0;
        let ph = fine + FRAC_PI_2 * ((coarse - fine) / FRAC_PI_2).round_ties_even();
        trim[k] = expj(-ph);
    }
    let mut mid = pw[312..712].to_vec();
    let med = median(&mut mid);
    for k in 0..N {
        let amp = (pw[k] / med).sqrt();
        trim[k] /= if amp > 1e-3 { amp } else { 1e-3 };
    }
    let mut p = 0f64;
    for ej in e {
        for k in 312..712 {
            p += (ej[k] * trim[k]).norm_sqr() as f64;
        }
    }
    let norm = (p / (e.len() as f64 * 400.0)).sqrt() as f32;
    for v in trim.iter_mut() {
        *v /= norm;
    }
}

fn jpow(q: i32) -> C32 {
    [ONE, C32::new(0.0, 1.0), -ONE, C32::new(0.0, -1.0)][(q & 3) as usize]
}

/// Hard bits of a symbol's points, descrambled, as b0 | b1 << 1 | b2 << 2 | b3 << 3.
fn slot_bits(z: C32, scr: u8) -> u8 {
    ((z.re > 0.0) as u8 | ((z.im > 0.0) as u8) << 1 | ((z.re.abs() > 1.5 * A) as u8) << 2 | ((z.im.abs() > 1.5 * A) as u8) << 3)
        ^ scr
}

/// A special symbol (a copy of T) has nearly all points with large |I| and small |Q|.
fn is_special(pts: &[C32]) -> bool {
    let c = pts.iter().filter(|p| p.re.abs() > 1.5 * A && p.im.abs() < 1.5 * A).count();
    c as f32 / pts.len() as f32 > 0.55
}

fn points(z: &Spec, o: i32, rot: C32, pts: &mut Vec<C32>) -> &'static [i16] {
    let bins = record_bins(o);
    pts.clear();
    pts.extend(bins.iter().map(|&b| z[ix(b as i32)] * rot));
    bins
}

pub struct FrameSlots {
    pub mode: &'static Mode,
    pub o0: i32,
    pub rot: i32,
    pub hp_zero_fraction: f32,
    pub specials: Vec<usize>,
    pub gap: usize,
    /// One slot per byte: bits b0..b3 in bits 0..3, bit 4 set if the slot is on a noisy bin, bit 5 if it wasn't sent.
    pub slots: Vec<u8>,
    /// Time in each stage: FFTs, channel and equalizer, trim, slots.
    pub stages: [Duration; 4],
}

/// The frame whose training run is symbols a..b (b the first data symbol); nxt is the next run's first symbol.
/// spec: every symbol's spectrum, as Sync::spectra gives them.
pub fn decode_frame(spec: &[Spec], a: usize, b: usize, nxt: Option<usize>, m: &'static Mode) -> FrameSlots {
    let nd = m.ndata;
    let nt = b - 1 - (a + 1);
    let xi = nxt.map(|n| n - 2);
    let ecap = nd / 4 + 2;
    let mut st = [Duration::ZERO; 4];
    let mut tm = Instant::now();
    let mut lap = |st: &mut [Duration; 4], i: usize| {
        let now = Instant::now();
        st[i] += now - tm;
        tm = now;
    };
    let mut tr: Vec<Spec> = spec[a + 1..a + 1 + nt].to_vec();
    let mut e: Vec<Spec> = spec[b..b + nd].to_vec();
    lap(&mut st, 0);
    let mut h = [ZERO; N];
    channel_from_training(&tr, &mut h);
    let hinv = inverse(&h);
    let mut x = [ZERO; N];
    for ej in e.iter_mut() {
        x = *ej;
        equalize(&x, &h, &hinv, ej);
    }
    let o0 = scattered_offset_d0(&e);
    let offsets: Vec<i32> = (0..nd).map(|j| pymod(o0 - 8 * j as i32, 32)).collect();
    for ts in tr.iter_mut() {
        let tmp = *ts;
        equalize(&tmp, &h, &hinv, ts);
    }
    lap(&mut st, 1);
    let mut trim = [ZERO; N];
    per_bin_trim(&e, &offsets, &tr, &mut trim);
    lap(&mut st, 2);
    for ej in e.iter_mut() {
        for k in 0..N {
            ej[k] *= trim[k];
        }
    }
    let mut x_off = -1;
    if let Some(xi) = xi {
        equalize(&spec[xi], &h, &hinv, &mut x);
        for k in 0..N {
            x[k] *= trim[k];
        }
        x_off = pymod(o0 - 8 * (xi as i32 - b as i32), 32);
    }
    // The 4th power leaves 0/90/180/270 open: T is real, which settles 0/90; descrambled HP bits of a picture favour
    // 0 (mid-gray is all zeros), which settles 0/180.
    let (mut sre, mut sim) = (0f64, 0f64);
    for ts in &tr {
        for bb in -444..=444 {
            if is_active(bb) {
                let z = ts[ix(bb)] * trim[ix(bb)];
                sre += z.re.abs() as f64;
                sim += z.im.abs() as f64;
            }
        }
    }
    let q0 = if sre > sim { 0 } else { 1 };
    let (mut bestq, mut bestz) = (q0, -1f32);
    let mut pts = Vec::with_capacity(MAX_PTS);
    for q in [q0, q0 + 2] {
        let (mut zeros, mut total) = (0u64, 0u64);
        for j in 5..60 {
            points(&e[j], offsets[j], jpow(q), &mut pts);
            for (&p, &scr) in pts.iter().zip(&tables().scr) {
                let sb = slot_bits(p, scr);
                zeros += (sb & 1 == 0) as u64 + (sb & 2 == 0) as u64;
            }
            total += 2 * pts.len() as u64;
        }
        let z = zeros as f32 / total as f32;
        if z > bestz {
            bestz = z;
            bestq = q;
        }
    }
    let rot = jpow(bestq);

    // Data slots with specials skipped, then X. A bin is noisy if its median distance to the nearest 16-QAM
    // point is over 3x the frame's median.
    let mut f = FrameSlots {
        mode: m,
        o0,
        rot: bestq & 3,
        hp_zero_fraction: bestz,
        specials: vec![],
        gap: 0,
        slots: Vec::with_capacity((nd + 1) * MAX_PTS),
        stages: [Duration::ZERO; 4],
    };
    let mut slot_bin: Vec<i16> = Vec::with_capacity((nd + 1) * MAX_PTS);
    let mut err = vec![0f32; N * ecap];
    let mut errn = vec![0usize; N];
    let mut entry = 0;
    for j in 0..=nd {
        let (z, off) = if j < nd { (&e[j], offsets[j]) } else { (&x, x_off) };
        if j == nd {
            // The gap rule: each special over the mode's count leaves out a symbol's worth of slots before X.
            let extra = f.specials.len() as i32 - m.specials as i32;
            if extra > 0 {
                f.gap = extra as usize * record_bins(pymod(o0 - 8 * nd as i32, 32)).len();
                f.slots.extend(std::iter::repeat_n(0x20, f.gap));
                slot_bin.extend(std::iter::repeat_n(0, f.gap));
            }
            if xi.is_none() {
                break;
            }
        }
        let bins = points(z, off, rot, &mut pts);
        if j < nd && is_special(&pts) {
            if f.specials.len() < 32 {
                f.specials.push(j);
            }
            continue;
        }
        if entry % 4 == 0 {
            const LV: [f32; 4] = [-2.0 * A, -A, A, 2.0 * A];
            for (i, p) in pts.iter().enumerate() {
                let er = LV.iter().map(|l| (p.re - l) * (p.re - l)).fold(1e9f32, f32::min);
                let ei = LV.iter().map(|l| (p.im - l) * (p.im - l)).fold(1e9f32, f32::min);
                let k = ix(bins[i] as i32);
                if errn[k] < ecap {
                    err[k * ecap + errn[k]] = er + ei;
                    errn[k] += 1;
                }
            }
        }
        entry += 1;
        let scr = &tables().scr;
        f.slots.extend(pts.iter().zip(scr).map(|(&p, &sc)| slot_bits(p, sc)));
        slot_bin.extend_from_slice(bins);
    }
    let mut med = [0f32; N];
    let mut meds = vec![];
    for k in 0..N {
        if errn[k] > 0 {
            med[k] = median(&mut err[k * ecap..k * ecap + errn[k]]);
            meds.push(med[k]);
        }
    }
    let limit = 3.0 * median(&mut meds);
    for (sl, &bin) in f.slots.iter_mut().zip(&slot_bin) {
        let k = ix(bin as i32);
        if *sl & 0x20 == 0 && errn[k] > 0 && med[k] > limit {
            *sl |= 0x10;
        }
    }
    lap(&mut st, 3);
    f.stages = st;
    f
}
