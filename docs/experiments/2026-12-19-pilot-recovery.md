# 2026-12-19: recovering the scattered pilots and the training symbol from our own captures

## Question

Can we rebuild the scattered-pilot table (a real value P(k) on the 107 lattice bins k = 4 mod 8, sent on bins k mod 32 = o(n) of data symbol n) from our captures alone, without the reference's `pilots.npz`? Is it the same for every VTX and for the Wi-Fi adapter? And how far does the same method get with the training symbol T?

## Setup

- Commit: this one, release build, on an M4.
- C5 captures, Nov 4: iq-20261104-191206.0, 191225.0, 191237.0, 191250.0 (one VTX, first 65,536 samples skipped). Event, Nov 18: iq-R8-20261118-195448 and 200600 (another VTX, received a whole bin off; the brief's "200616" has no capture, 200600 is the nearest). Wi-Fi adapter: aviq-R1-20261216-190248-o0 and aviq-R6-20261216-190416-o0, frames 0 to 4 left out (before drift lock).
- Reference (the reference decoder's `pilots.npz`, `train.npy`, `train_lattice.npy`) was loaded only after every recovered table had been written out.
- No adapters or boards opened. Scripts and per-capture tables (`recover.py`, `agree.py`, `compare*.py`, `*.rec.json`, `merged_P.json`) stayed in a scratch folder outside the repo.

## Method

`WVRX_DUMP_EQ=FILE wvrx-replay` (stream decoder, row path) writes, per frame, the mean of its equalised training symbols on every bin, and each data symbol after equalisation on the 112 bins b = 4 mod 8. Equalisation uses only the training run (T taken as real with unit magnitude, signs chosen to keep the channel phase continuous from the 24 continual pilots) and the continual pilots' per-symbol phase and gain fit, so nothing in it knows the scattered pilots.

Recovery (`recover.py`):

1. Per data symbol and each candidate offset o in {4, 12, 20, 28}: the share of bins b mod 32 = o (continual-pilot bins left out) with |Re| > 0.75 and |Im| < 0.2. 16-QAM points never have |Im| < 0.2, a ±1.35 real pilot nearly always does.
2. Per frame: o0 by the vote summed over its symbols, with symbol n's offset o0 − 8n. The single-symbol vote agreed with the frame's choice on 96.2 to 99.5 % of symbols.
3. Per bin: the mean, spread and count of Re over its pilot REs, scaled by the RMS of the same bin's data REs (equalisation leaves data power off 1 by the bin's |T|, see below). A bin counts as recovered if |mean| > 0.5 and the spread is under half of it.
4. T: the sign of each bin's mean equalised training. Its magnitude cannot come from training alone (the channel estimate absorbs it), but 1 / the data RMS above measures it on the lattice bins.

## Results

| capture | VTX | frames | bins recovered | sign agrees with reference | \|P\| recovered / reference | T sign agrees (clear bins) |
| --- | --- | --- | --- | --- | --- | --- |
| 191206 | Nov 4 | 12 | 106 | 106 | 0.945 ± 0.084 | 876 of 876 |
| 191225 | Nov 4 | 11 | 105 | 105 | 0.955 ± 0.086 | 875 of 875 |
| 191237 | Nov 4 | 12 | 59 | 59 | 0.917 ± 0.084 | 666 of 673 |
| 191250 | Nov 4 | 11 | 80 | 80 | 0.940 ± 0.084 | 777 of 778 |
| 195448 | Nov 18 | 12 | 107 | 107 | 0.969 ± 0.070 | 874 of 874 |
| 200600 | Nov 18 | 9 | 70 | 70 | 0.887 ± 0.080 | 769 of 775 |
| R1 0 MHz | Wi-Fi | 112 | 98 | 98 | 0.941 ± 0.096 | 874 of 874 |
| R6 0 MHz | Wi-Fi | 113 | 104 | 104 | 0.955 ± 0.079 | 874 of 874 |

- Every pair of captures agrees on the sign of every bin both recovered, across both VTXs and the Wi-Fi adapter, so the table is fixed for the 720p60 mode on both VTXs. Merged by vote, the captures cover all 107 bins, unanimously, and all 107 signs match `scattered` in `pilots.npz`.
- Recovered |P| is 1.19 to 1.30 (data-RMS units, noise included), 0.89 to 0.97 of the reference's. The reference's per-bin magnitudes (1.27 to 1.45, mean 1.345) do not correlate with ours (r = −0.10 to 0.03 per capture), so the table is ±1.35 with the same magnitude on every bin as far as these captures show; the reference's spread is its own measurement noise.
- Not recovered: the five lattice bins under continual pilots or the DC gap (−444, −4, 364, 404, 444; the reference leaves out the same five). The weaker captures (191237, 191250, 200600, R1) lose the band edges (|b| over 270 to 350) and a few scattered bins to noise, not to anything structural. R1 also loses ±180 and 76.
- T: signs match `train.npy` on all clear bins (|Re T| ≥ 0.5) of the strong captures, and on 99.0 to 99.9 % of the weak ones. T is not unit BPSK: the reference has |T| from 0.58 to 1.46 (median 1.06), and 1 / the data RMS per lattice bin follows it with r = 0.93 to 0.97 on 195448, 191206 and R6. `train_lattice.npy` differs from `train.npy` on the lattice bins by up to 0.74, so it is a separate measurement, not a subset.

## Verdict

Confirmed: the scattered-pilot signs on all 107 lattice bins are recoverable blind, the same for both VTXs and through the Wi-Fi adapter, and match the reference exactly; the magnitude is a constant of about 1.35. T's signs are recoverable from training, and its per-bin magnitude from data power.

## Next

The decoder's channel estimate takes |T| = 1, so each bin's equalised data is off by its |T| (0.58 to 1.46) until trim corrects it. A |T| table, measured this way over many frames, would make the first symbols of each frame right before any trim (it matters most for the row decoder's causal trim).
