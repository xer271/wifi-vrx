# 2026-12-04: analog picture quality

## Question

Why was the live analog picture full of chroma noise, and which of p4vrx's image processing helps on this front end?

## Setup

- Adapter: T3U Plus at USB 3, 20 MS/s
- Signal: analog VTX on R4 (5769 MHz) on the desk; AVIQ captures at gains 6-40 dB and with wifi-sdr's chip AGC
- Reference: [p4vrx firmware/p4/main/decode.c](https://github.com/zerowidth/p4vrx/blob/main/firmware/p4/main/decode.c) (GPL-3.0, read for ideas only)

## Method

Captures at fixed gains, I/Q magnitude statistics, frames from wvrx-live compared by eye and by its noise estimate (filtered sync-tip standard deviation in Y levels). Each processing change compared before and after on the same captures. Nathan checked the live picture.

## Results

- The 8812BU front end compresses once the I/Q magnitude passes about 1100 (12-bit units). Noise went from 0.2-0.4 Y levels at 6-12 dB to 7.3 at 18 dB and 8.3 at 30 dB with the VTX on the desk; this was the colour noise. Wrapping a hand round the antenna tip cleaned the picture, which fits.
- wifi-sdr's chip AGC hunts on FM video: 6,004 click lines in 2 s, noise 21 levels.
- Host AGC in wvrx-iq (rms magnitude kept in 450-900, steps of +2, -2 or -6 dB every 0.2 s of samples; gain changes are live on the 8812BU, no stream restart) settled at 8-10 dB on the desk VTX, noise 0.2 levels.
- p4vrx-style luma (low-pass at 3 MHz with a notch at fsc) and a two-line comb on demodulated chroma removed the dot crawl on fine detail. But skin showed fine ripples at about 2.5 MHz: chroma sidebands at fsc - 1.3 MHz pass the notch.
- Fixed with a composite line comb: chroma is half the difference from the previous line (aligned on the hsync edge by Catmull-Rom), band-limited to ±1.3 MHz and re-modulated; luma is the composite less that band, then the same luma filter. Picture chroma is that comb's chroma narrowed to ±0.5 MHz. Awaiting Nathan's look at skin.
- Temporal noise reduction (blend toward the same-parity field) with p4vrx's minimum threshold (8 levels, partial to 16) left trails on a moving hand on a clean signal. The threshold is now 3 x the measured noise, and off below 2 levels.
- Lines with an FM click (a sample-to-sample jump over half of black to white) keep the previous line's colour.
- A median deinterlace (above, below, the other field) shows no combing on still areas.
- A white disc on the desk shows a ±3 level ripple at about 2.3 MHz with no chroma, consistent across lines and fields; possibly the object itself. Unresolved.
- CPU, wvrx-live on 6 s at 20 MS/s: 22 % of a core before, 31 % now (the line comb's per-sample interpolation is most of the rise). Chroma filtering by phase saved 20 %.

## Verdict

Adopted: host AGC (the main fix), the composite line comb, click hold, noise-scaled TNR, median deinterlace.

## Next

Nathan to confirm skin is clean. The horizontal colour streaks on single lines in the live screenshot. Cheaper comb alignment (whole-sample shift plus one phase correction) to win back CPU.
