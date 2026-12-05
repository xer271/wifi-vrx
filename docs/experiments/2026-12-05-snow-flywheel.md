# 2026-12-05: snow instead of black when the signal goes

## Question

When the signal faded past lock, wvrx-live showed black until it re-acquired. Can it show snow throughout, and bring the picture back as soon as sync returns?

## Setup

- Commit: this one.
- Signal: R1 capture at 20 MS/s (`scratchpad/r1/d7.aviq`, 3 s, clean), turned into a test by `scratchpad/fade.py`: full signal to 0.8 s, a linear fade to nothing by 1.3 s, pure Gaussian noise (σ 150) to 1.8 s with one 8192-sample block (6.4 lines) cut out at 1.55 s so the line phase jumps, then a fade back by 2.3 s. Also an all-noise version.

## Method

`wvrx-live < fade.aviq`, every 12th frame tiled; counted frames with over 30 % of pixels at black. Clean captures (R1 +7, R3 -7, R4 +6) decoded before and after for regressions.

## Results

![Before (top) and after (bottom), every 12th frame](img/2026-12-05-flywheel.jpg)

Before: the decoder dropped its lock after 40 missed hsyncs and buffered 8 ms for each new acquisition attempt, emitting nothing; fields with hsyncs on fewer than half their lines were also dropped, so wvrx-live filled with black frames. 61 black frames (1.0 s) in the fade test.

After:

- The line clock keeps running at its last period, fields are started when vsync is overdue (NTSC 264 lines), and tip and blanking levels only update on lines with an hsync. 177 frames in 3 s, none black; all-noise input gives 176 frames of grey snow and no false acquisitions.
- In noise, the old edge test (a crossing low for 16 of 20 samples) passed often. After 3 misses an edge must now stay low for 70 to 120 samples (an hsync's width), and is searched across the whole line; a pulse found that way moves the clock but counts as a miss until the next line confirms it. Vertical sync only counts on lines with an hsync. Losses in the fade test: 19 before these checks, 1 after.
- Colour only on lines with an hsync, and rows without colour are neutral, so snow is grey rather than confetti.
- A field cut short starts from the previous field's picture, so its unreached rows aren't black.
- TNR is skipped on fields with hsyncs on fewer than half their lines, so snow stays snow.
- Recovery: as the signal fades back in, the picture appears about 130 ms before the clock settles, rolling and offset (like a TV finding sync), then locks.
- Clean captures: same fields (177 in 3 s), clicks (0, 2, 0) and noise (0.3, 0.4, 0.3) as before.

### On the R8 transmitter

`wvrx-iq --freq R8 --seconds 7` with `freq L1` sent on stdin after 4 s and `freq R8` after 6 s (`scratchpad/live8b.aviq`), then `wvrx-live`.

![R8, retuned to an empty L1 and back, every 12th frame](img/2026-12-05-retune-r8.jpg)

- First try showed a dark, nearly black frame on the empty channel, not snow. With no signal the adapter's samples have rms 13 counts and a DC offset of 12 (mean 6.6 + 9.5j), so after the NCO the DC is a steady tone 7 MHz below the carrier, which the discriminator reads as below black. wvrx-live now subtracts a running mean of the raw samples before the NCO: grey snow (σ 46 Y levels) on L1. Clean captures are unchanged (R3 -7 noise went from 0.4 to 0.1).
- The start-up flywheel's guessed levels (tip -4.4, blank -2.15 MHz) let it lock onto a real signal with the wrong mid-level: vsync fired on most lines, giving 1,053 short fields in 6 s. Now no edge is trusted until a detection has measured the levels; 347 frames in 6 s.
- The wide search could move an edge past the samples available and panic; lines now wait for 1.5 periods of samples.
- wvrx-live rebuilt the video decoder on each stream restart, so a retune started from black. It now keeps it: 406 frames in 7 s and none black across both retunes; the picture is back within 12 frames of returning to R8.

## Verdict

Adopted.

## Next

Try it on real fades (walk the VTX away, or unplug its antenna). Snow saturates to near black and white because the discriminator's noise is wider than black to white; a softer clip would look more like a TV.
