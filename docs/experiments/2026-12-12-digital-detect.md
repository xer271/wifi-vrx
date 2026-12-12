# 2026-12-12: detecting digital video at 20 MS/s

## Question

Can a receiver sitting at 20 MS/s for analog tell that a channel carries digital video (23.4 MHz wide), so it only asks for 40 MS/s when there is something to decode?

## Setup

- Commit: this one.
- Signal: the C5 captures in reference-captures (40 MS/s, 7-bit, narrow filter), digital video and NTSC analog; halved to 20 MS/s with the analog halfband filter for the 20 MS/s case.

## Method

`digital::detect::cp_score`: x[n]·conj(x[n + N]) summed over a CP-length window, folded by the symbol period over about 300 symbols (12 ms), peak over mean. Lag, window and period scale with the sample rate, so the same code runs at 20 and 40 MS/s. `wvrx-detect CAPTURE...` prints min, median and max over a capture's 12 ms blocks.

## Results

- Clean digital video captures (R3-183515, R8-191358, R8-192516 and 20 more): medians 12 to 16 at 40 MS/s and 11 to 15 at 20 MS/s; halving keeps about 90 % of the score.
- NTSC analog captures (R8-191917, 193057, 193234, 193919, 194119, R4-184331/184408/184448): max 3.38 at either rate, medians 1.1 to 2.6. Random noise folds to about 2.5 (the largest of about 1,000 noise bins).
- Captures tagged digital video that score about 2 (R4-184020/184057/184133, R4-1850xx) are ones that also never decoded: weak or absent signal.

## Verdict

Adopted: digital video is detectable at 20 MS/s. A block scoring 4.5 or more is digital video; analog never reached 3.4.

## Next

Use it in wvrx-live to ask for 40 MS/s, and check the score on the Wi-Fi adapter's own front end when a digital video VTX is on air.
