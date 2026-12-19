# 2026-12-19: per-bit doubt and damage-weighted concealment for digital video

## Question

Does flagging each 16-QAM bit by how sure it is, and hiding 8x8 blocks by the damage their doubted bits would do (from the previous picture), beat digitalrx's rule of copying the record above when a header slot sits on a noisy bin? The idea comes from openOFDM (dji-g3-hdzero, `fe_doubts`, `dmg_luma`/`dmg_chroma`); this is a fresh implementation, no code taken.

## Setup

- Commit: this one, release build, on an M4.
- C5 captures: the three `rake check` captures (`iq-R8-20261118-191442`, `iq-20261104-191225.0`, `iq-R8-20261118-195448`).
- Wi-Fi adapter captures: the 14 `aviq-R{1,6}-*-o*.aviq` from [2026-12-16-wifi-digital-capture.md](2026-12-16-wifi-digital-capture.md), 40 MS/s, 2 s each.
- No adapters or boards opened.

## Method

Demapper (`frame.rs`, `doubts`): per slot, two doubt bits for each of its four bits (b0, b1 the I and Q signs; b2, b3 the I and Q levels): 0 if the max-log LLR is 3 or more, then 1, 2, 3 for LLR under 3, 2, 1. The LLR uses a per-axis noise variance of the symbol's noise times a per-bin factor:

- Symbol noise: the median of the nearest-level error over every third point (bins with factor under 3), over 2 ln 2, then corrected for the nearest level hiding decision errors by a table of measured against true variance for the ±A, ±2A levels (exact at small noise, 2x and more by σ = 0.2).
- Bin factor: the larger of |trim|²/|h|² (the channel, so notch bins are doubted on clean symbols) and the bin's measured median error over the frame's (needed for carriers past the adapter's filter edge: they are pure noise, and trim scales them back to unit power, so the channel factor stays near 1).

Codec (`codec.rs`, `Codec`): while decoding each block it adds up the expected squared coefficient error of its doubted bits, each weighted by its chance of being wrong (0.08, 0.18, 0.38 by level): a header bit costs a 16-level RMS block, a sign bit 4v², a magnitude bit 4^place, times the quantiser step squared. Expected RMS damage is its square root over 8. A block over 3 levels is shown from the previous picture, luma for up to 2 pictures, chroma 4, and 6 if the block is ruined (over 12) or its record was not sent. A ruined block that has been held as long as it may takes the record above. Nothing is held where the picture moves: if a freshly decoded, undamaged luma block in the record above or to the left changed by more than 10 levels RMS since the last picture, the block is shown as decoded (or from above if ruined). Without a previous picture, the old rule applies. `WVRX_CONCEAL=off|bin|damage` picks the mode, damage by default; `rake check` sets bin.

Measured with `WVRX_STREAM=8192 wvrx-replay CAPTURE SKIP OUT` per mode (`WVRX_BENCH` for CPU). Picture quality on static scenes: the share of 8x8 luma blocks more than 10 (or 30) levels RMS from the per-pixel median of the unconcealed (`off`) frames of the same capture, which favours `off`. On the Wi-Fi capture, frames 40 to 48 only. Scripts and full output (`tools/`, `t1-final.txt`) and the PNGs stayed in a scratch folder outside the repo.

## Results

Calibration on R1 −3 (frames 40-48): of blocks shown with an expected damage under 1 level, 0.2 % were more than 10 levels off; 2 levels, 1.1 %; 4, 6.6 %; 6, 13.6 %; 8, 23.8 %; 10 to 12, 35 to 58 %. On the C5 the estimate runs high (blocks predicted 12 or more were 4 to 6 % off).

Doubt rate: 24 to 54 % of slots have at least one doubted bit, also on Wi-Fi captures with 0.16 % noisy slots. That is honest: the constellation's level bits sit A apart, and at σ ≈ 0.1 per axis (the Wi-Fi adapter after drift lock) a quarter of points lie within an LLR of 3 of the level threshold. The first five frames of each Wi-Fi capture, before the drift tracker settles, are a blob with no level structure.

Static scenes, share of blocks off by more than 10 / 30 levels:

| Capture | off | bin | damage |
| --- | --- | --- | --- |
| C5 191442 | 3.0 / 1.1 % | 11.7 / 5.3 % | 4.1 / 1.7 % |
| C5 195448 | 3.4 / 1.6 % | 8.7 / 3.9 % | 5.2 / 2.3 % |
| Wi-Fi R1 −3, frames 40-48 | 5.6 / 0.8 % | 6.4 / 1.2 % | 5.2 / 2.1 % |

Per frame, records copied from above and blocks held (of 21,600), and CPU as a share of an M4 core per stream:

| Capture | bin: records from above | damage: records from above, blocks held | bin CPU | damage CPU |
| --- | --- | --- | --- | --- |
| C5 191442 | 870 | 132, 6019 | 53.9 % | 68.6 % |
| C5 191225 | 1246 | 1105, 2530 | 52.3 % | 67.2 % |
| C5 195448 | 852 | 174, 3894 | 55.3 % | 72.7 % |
| Wi-Fi, 10 captures within ±6 MHz | 123 to 2048 | 101 to 568, 711 to 4065 | 57 to 62 % | 74 to 81 % |
| Wi-Fi, 4 captures at ±12 MHz | 991 to 1605 | 596 to 855, 2172 to 4374 | 55 to 57 % | 75 to 76 % |

Of the extra 14 to 22 points of a core, the codec's share goes from 8 to 11 % to 16 to 23 % and the slots stage (doubts) by about 6.

Visually (PNGs): on static C5 frames, damage removes bin's vertical streaks and the garbage rows that bin leaves when header slots aren't on noisy bins; frames that bin wrecked (195448 f5, 27 % bad blocks) come out clean. At ±12 MHz the dead outer carriers give bin columns of streaks and damage a clean picture. In a fast-moving Wi-Fi scene (R1 +3) the two are close; before the motion check, damage turned that scene into a mosaic of stale blocks. In 195448 the OSD text in the top rows is missing from damage's later frames: held blocks are older than the OSD update.

![bin against damage: Wi-Fi R1 −12 MHz frame 60 (top) and C5 195448 frame 5 (bottom)](img/2026-12-19-doubt-conceal.jpg)

## Verdict

Adopted as the default (`WVRX_CONCEAL=damage`), with `bin` kept for A/B and for `rake check` (unchanged: slots and pictures agree with digitalrx as before). It wins clearly on static scenes and on dead carriers, and roughly ties in fast motion, for about 0.15 to 0.2 of a core per stream more. Live flying is mostly motion, so this needs a look on a live feed before it is trusted.

## Next

- Look at it live: held blocks in motion, and the OSD going stale (consider never holding the OSD rows, or limiting holds where text changes).
- The constellation on the Wi-Fi adapter is σ ≈ 0.1 per axis against σ ≈ 0.08 on the C5; the level bits are the weak ones.
- CPU: the per-bit damage bookkeeping could skip blocks whose doubts are all in low magnitude bits.
