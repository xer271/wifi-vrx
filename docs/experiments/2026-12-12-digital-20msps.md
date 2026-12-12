# 2026-12-12: digital video from 20 MS/s

## Question

Can the digital video decoder work from a 20 MS/s stream, so digital video receivers no longer need 40 MS/s and a USB bus each?

## Setup

- Commit: this one. Suggested from the GPU/power thread.
- Signal: the four C5 captures of 2026-11-04 (`reference-captures/iq-20261104-1912*.bin`, 40 MS/s, R8, 720p60), skipping the first 65536 samples.
- `WVRX_RATE=20 wvrx-replay CAPTURE 65536` cuts a capture to 20 MS/s: a 127-tap Kaiser low-pass (β 7) at `WVRX_BW` MHz (default 9.5, standing in for the adapter's own filter), then every second sample. The streaming resampler takes 20 MS/s as 27/20.

## Method

Decoded each capture at 40 and at 20 MS/s with the streaming decoder. Compared frames, the share of noisy slots, and one frame's picture. Swept the low-pass edge from 8.5 to 10 MHz on two captures. Played a capture through `wvrx-iq-replay --digital-rate 20 | wvrx-live` (with `WVRX_DIGITAL_RATE=20`) to check switching and CPU.

## Results

The signal is wider than 20 MS/s carries. Active carriers span ±444 bins of 26.4 kHz, ±11.7 MHz, so at 20 MS/s the outer 65 on each side (about 15 % of carriers) are gone.

| Capture | Frames at 40 / 20 | Noisy slots at 40 | Noisy slots at 20 |
|---|---|---|---|
| 191206 | 11 / 11 | 10.9 % | 16.1 % |
| 191225 | 10 / 10 | 8.4 % | 17.5 % |
| 191237 | 11 / 11 | 5.2 % | 5.7 % |
| 191250 | 10 / 10 | 10.4 % | 10.5 % |

- Every frame still decodes, and lock and CFO are the same. On two captures the outer carriers cost almost nothing; on the other two noisy slots double.
- The low-pass edge matters below 9.5 MHz: on 191225, 10 and 9.5 MHz give 17 %, 9 and 8.5 MHz give 23 to 24 %.
- The picture (frame 4 of 191225, 40 MS/s above, 20 below): the same scene, with scattered wrong-coloured blocks at 20 MS/s instead of the few concealed ones at 40.

![40 MS/s above, 20 MS/s below](img/2026-12-12-digital-20msps.jpg)

- Live path: wvrx-live finds digital video at 20 MS/s, asks for it, and decodes 55 frames a second after the retune, at 0.62 of a P-core against 0.67 at 40 MS/s.

## Verdict

Usable but worse, and how much worse depends on the signal. Kept as an option (`-digital-rate 20`, no USB budget) for A/B on the Wi-Fi adapter; 40 MS/s stays the default.

## Next

On the Wi-Fi adapter with a VTX on air: compare noisy slots at both rates, and check what the adapter's 20 MS/s filter really passes. Marking the missing carriers as erasures, or a narrower digital video mode, could close the gap.
