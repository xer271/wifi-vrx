# 2026-12-03: Rust decoders from C5 captures

Backfilled on 2026-12-04 from the commits and session notes of 2026-12-03.

## Question

Can a fresh Rust port of digitalrx, and a new analog decoder, run well inside a quarter to half an M4 core per stream, before any adapter arrives?

## Setup

- Captures: C5 recordings made with [p4vrx](https://github.com/zerowidth/p4vrx) (40 MS/s, 7-bit), digital video 191225 and others; NTSC analog iq-R8-20261118-{191917, 193057, 193234, 193919, 194119} and iq-R1-20261202-201920
- Oracle: p4vrx's `digitalrx_host`, via `rake check`

## Method

Port digitalrx stage by stage, then optimise with `WVRX_BENCH` per-stage timings. Write a streaming decoder that acquires once and tracks. Write the analog decoder from scratch (FM discriminator, sync lock, line counting, NTSC colour).

## Results

- Digital video batch: slots agree with digitalrx to 3-9 per million. Streaming: 5 of 5, 10 of 11 and 11 of 11 frames, with fewer noisy slots than digitalrx on all three captures (26,966 against 34,086; 281,743 against 297,112; 83,128 against 97,068).
- Digital video CPU, streaming: 48 % of a core (resample 17.2, sync 1.4, spectra 5.8, runs 1.9, copy 0.7, equalize 6.4, trim 2.6, slots 5.2, codec 6.6). Batch 57 %.
- What it took: magnitudes without hypot, an eight-chain FMA resampler with `#[inline(always)]` (a plain refactor slowed it from 16.8 % to 20.4 %), lazy buffer compaction and index writes in the streaming resampler (33 % to 17 %), a NEON IDCT (LLVM wouldn't vectorise the array version), and a per-frame 1/H in the equalizer.
- Analog: locks on all six NTSC captures, mostly 240 of 240 lines. Demod 5.9 %, video 11.8 % of a core at 20 MS/s; the first scalar demod was 31 %.

## Verdict

Adopted.

## Next

Live tests on an adapter (done 2026-12-04). Integer resampler for digital video. PAL colour once a PAL capture exists.
