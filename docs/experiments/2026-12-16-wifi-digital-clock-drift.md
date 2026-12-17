# 2026-12-16: Wi-Fi adapter digital video colour noise is sample-clock drift; 20 against 40 MS/s

## Question

Why do the first Wi-Fi adapter digital video captures ([2026-12-16-wifi-digital-capture.md](2026-12-16-wifi-digital-capture.md)) decode to colour noise when the C5's don't, and is 20 MS/s enough for digital video on the Wi-Fi adapter?

## Setup

- Commit: the stream tracker change after xprkrtmrqpmx, release build; p4vrx digitalrx (2026-12-02) instrumented in a scratch copy for the diagnosis.
- Captures: the 14 Wi-Fi adapter captures, R1 (5658 MHz) and R6 (5843 MHz), centre offsets −12 to +12 MHz, 2 s each, in `digital/wifi` beside the repo. C5 control: `iq-R8-20261118-191442` and the two other `rake check` captures.

## Method

- digitalrx on R1 +0 (converted to C5 format) with `is_special` and the equalized constellation instrumented; then I/Q gain and phase balance, clipping, level over time, power spectrum and per-symbol common phase error, each against the C5 capture.
- Symbol timing: CP sync (`digital::sync::Sync`) on successive 20 ms windows of each capture, start taken mod one symbol (1056 samples at 27 MS/s).
- Resampled R6 +6 by −13.4 ppm offline and decoded it with `WVRX_STREAM=8192 wvrx-replay`.
- Rewrote `digital::stream`'s timing tracker (below) and decoded every capture with `WVRX_STREAM=8192 wvrx-replay FILE 0 OUT`, then again with `WVRX_RATE=20` at `WVRX_BW=9.5` and `10`. "Good" frames have an HP-zero fraction above 0.55 (coded video gives 0.60 to 0.63, noise 0.50).
- `rake check` on the C5 captures, and the old tracker's stream numbers on the same captures for comparison.

## Results

Ruled out: I/Q gain (Q/I 0.975 on R1, 0.999 on R6) and phase (correlation 0.000) imbalance, clipping (none; peak 1483 of 2047), spectrum (flat band, no spurs), and per-symbol phase error (correcting it changed nothing).

Timing drifts on every Wi-Fi adapter capture: the CP start moves 7.2 samples per 20 ms at 27 MS/s (−13.4 ppm), against 3 samples per 20 ms on the C5 (about 5.5 ppm). The rate matches the carrier offset over the RF frequency (78 kHz / 5843 MHz = 13.3 ppm, 72 kHz / 5658 MHz = 12.7 ppm), so the adapter's one crystal sets both. That is 6 samples per 720p60 frame; the old tracker moved the symbol clock at most 1 sample per frame, so after about 15 frames every frame decoded to noise (HP-zero 0.50, no special symbols). The batch decoder, like digitalrx, takes one timing for the whole buffer and fails from the first frame on a 2 s capture. Resampling R6 +6 by −13.4 ppm held the timing within 2 samples over 2 s and every frame decoded with HP-zero 0.60 to 0.63.

Four captures (R1 −6, R1 +6, R6 −6, R6 +12) also jump about 350 samples once, from samples lost in USB transfer, which a ±2 sample search cannot see.

The new tracker:

- fits a line to the CP peak over the first 6 tracks (64 symbols, 2.5 ms each) for the start and drift rate, then follows it with an alpha-beta filter (0.1, 0.005) against the uncorrected clock;
- moves the symbol clock by whole samples at any data symbol, but not inside a training run or in the last 24 symbols before the next one (the per-symbol pilot fit absorbs the step);
- drops the lock when the CP peak beats the correlation half a symbol away by less than 1.5 for two tracks, and reacquires.

Wi-Fi adapter captures, every frame, streamed; 20 MS/s cuts the 40 MS/s capture down around its centre:

| ch | offset MHz | 40: frames | good | noisy % | locks | 20 bw 9.5: frames | good | noisy % | 20 bw 10: frames | good | noisy % |
|---|---|---|---|---|---|---|---|---|---|---|---|
| R1 | -12 | 116 | 116 | 12.96 | 1 | 116 | 116 | 15.18 | 116 | 116 | 14.60 |
| R1 | -6 | 102 | 102 | 0.24 | 2 | 102 | 102 | 12.35 | 102 | 102 | 10.61 |
| R1 | -3 | 116 | 116 | 0.16 | 1 | 116 | 116 | 11.90 | 116 | 116 | 10.01 |
| R1 | 0 | 117 | 117 | 0.27 | 1 | 117 | 117 | 13.37 | 117 | 117 | 11.72 |
| R1 | 3 | 116 | 116 | 5.00 | 1 | 116 | 116 | 14.76 | 116 | 116 | 14.04 |
| R1 | 6 | 114 | 114 | 1.20 | 2 | 114 | 114 | 11.13 | 114 | 114 | 9.68 |
| R1 | 12 | 116 | 116 | 8.17 | 1 | 115 | 115 | 13.57 | 115 | 115 | 12.84 |
| R6 | -12 | 116 | 116 | 15.18 | 1 | 116 | 116 | 19.37 | 116 | 116 | 20.02 |
| R6 | -6 | 115 | 115 | 1.65 | 2 | 115 | 115 | 16.80 | 115 | 115 | 16.61 |
| R6 | -3 | 116 | 116 | 1.69 | 1 | 116 | 116 | 15.12 | 116 | 116 | 14.37 |
| R6 | 0 | 117 | 117 | 2.74 | 1 | 117 | 117 | 17.65 | 117 | 117 | 17.39 |
| R6 | 3 | 116 | 116 | 1.63 | 1 | 116 | 116 | 16.05 | 116 | 116 | 15.55 |
| R6 | 6 | 116 | 116 | 1.38 | 1 | 116 | 116 | 14.75 | 116 | 116 | 14.12 |
| R6 | 12 | 113 | 113 | 8.38 | 2 | 113 | 113 | 15.59 | 113 | 113 | 15.39 |

- 40 MS/s: every frame decodes, 1605 of 1605. Noisy slots 0.2 to 2.7 % from −6 to +6 MHz asked (−8 to +7 actual), except R1 +3 at 5.0 %; 8 to 15 % at ±12. The captures with a sample gap relock once (locks 2).
- 20 MS/s: still every frame, but noisy slots 10 to 18 % at offsets within ±6 MHz, against 0.2 to 2.7 % at 40. BW 10 is 0.2 to 1.7 points better than 9.5. Pictures show scattered wrong blocks where 40 MS/s is clean (`digital/wifi/rate-40-vs-20-R1o0-R6o6.png` beside the repo).
- C5 (`rake check`): passes. Batch differs from digitalrx in 0.0001 to 0.0002 % of slots (unchanged). Stream noisy slots 34901, 303109 and 100936 against digitalrx's 34086, 297112 and 97068 (2 to 4 % more); the old tracker gave 26966, 281743 and 83128. Shift hysteresis of 1 to 1.5 samples changed these by under 1 %. Placing the FFT window 6 to 12 samples later cut noisy slots by up to half but lost frames.
- Tests: `symbol_clock_follows_a_drifting_sample_clock` (random OFDM losing a sample every 60 symbols: the clock ends within 3 samples, 23 off without shifts) and `a_gap_in_the_samples_drops_the_lock`.
- Pictures: `digital/wifi/fixed-R1-o0-f100.png` and `fixed-R6-o6-f100.png` beside the repo.

## Verdict

Adopted. The Wi-Fi adapter's digital video pictures were never a capture or codec problem: its sample clock is about 13 ppm off the VTX's and the stream tracker could not follow. With the new tracker every frame of every capture decodes. 20 MS/s decodes every frame but with 10 to 18 % noisy slots against under 3 % at 40, so digital video on the Wi-Fi adapter should stay at 40 MS/s.

## Next

- A live run on an adapter with the server, to confirm the tracker on a stream longer than 2 s.
- Where the FFT window sits in the CP: later windows cut C5 noisy slots but lost frames; worth its own experiment.
- The batch decoder (and `rake check`'s reference) cannot decode a long Wi-Fi adapter capture; it stays matched to digitalrx.
