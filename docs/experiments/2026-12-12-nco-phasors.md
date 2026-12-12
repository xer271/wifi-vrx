# 2026-12-12: DC removal fused into an eight-phasor NCO

## Question

Does fusing wvrx-live's DC subtraction into the NCO, and running the NCO as eight phasors a sample apart, cut CPU as the GPU bench predicted (DC + NCO from 5.6 % to 3.5 % of a core per stream)?

## Setup

- Commit: this one. Idea and estimate from the GPU/power bench (its RESULTS.md, in a scratch folder outside the repo); the code here is written fresh.
- Signal: the 15 s R8 recording (`r8-15.aviq`, 20 MS/s), on the 10 MS/s video build.

## Method

One pass computes `(x - dc) · r[k]` for eight phasors, each advanced by step⁸, instead of a DC pass then a serial NCO whose every sample waits on the last multiply. Compared output frames and user CPU with the previous build.

## Results

- Output: PSNR 91.6 dB (Y) against the previous build, rounding only.
- CPU for 15 s of signal: 4.27 to 4.42 s before, 4.00 to 4.02 s after (about 7 % of wvrx-live, 2 % of a core).
- `main` (where DC and NCO run) fell from 18 % to 10 % of samples.

## Verdict

Adopted.

## Next

The 1280x720 scaler (now 14 %) and the video decoder (21 %).
