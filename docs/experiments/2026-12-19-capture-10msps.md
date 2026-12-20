# 2026-12-19: analog capture at 10 MS/s

## Question

Can wvrx-iq capture analog video at 10 MS/s instead of 20, halving USB and some CPU, without losing the picture? Does the RTL8812BU support 10 MS/s at all, and where does the band have to sit?

## Setup

- Commit: this one, on stall-ride. wifi-sdr at 66a78e5 with `patches/wifi-sdr-macos.patch`.
- Adapters: one RTL8812BU on bus 0 port 2.3, USB 3, gain 12 dB (host gain control), levels 518 to 863.
- Signal: the bench VTX's test pattern on R1 (5658 MHz), on the desk. Captures stay out of the repo, in a scratch folder: `r1-20.aviq` (20 MS/s, default offset, centre 5665 MHz), `r1-10-o2.aviq` (10 MS/s, centre 5660 MHz) and `r1-10-o-3.aviq` (10 MS/s, centre 5655 MHz), 4 s each.

## Method

- `wvrx-iq --rate 10` now selects rate_sel 3 (80 MHz >> 3). With `--offset 0` and `--offset 2` the chip tuned to 5660 MHz, and with `--offset -3` to 5655 MHz: it tunes on the same 5 MHz grid as at 20 MS/s, so R1's carrier can only sit 2 MHz below or 3 MHz above the centre.
- `wvrx-aviq-rate --up` doubles a 10 MS/s capture to 20 MS/s (zero-stuffing and a 127-tap low-pass), so the unchanged 20 MS/s demod decodes it.
- `wvrx-aviq-rate --window LO,HI` simulates an ideal 10 MS/s capture by keeping only LO to HI MHz about the carrier of the 20 MS/s capture (255-tap Blackman sinc, passband 92 % of the half-width), without a DC notch.
- Each variant decoded with `wvrx-analog` at 20 MS/s. Lock, clicks and noise averaged over fields 4 onwards; PSNR with ffmpeg over fields 10 to 229 against the 20 MS/s decode of the same capture, which only the simulations share.

## Results

| Capture | Band about the carrier | Lines locked | Clicks per field | Noise | Acquisitions, losses | PSNR vs 20 MS/s |
|---|---|---|---|---|---|---|
| 20 MS/s | -3 to +17 MHz | 100 % | 0.00 | 0.49 | 1, 0 | - |
| sim 10 MS/s | -5 to +5 MHz | 100 % | 0.00 | 0.47 | 1, 0 | 22.3 dB |
| sim 10 MS/s | -4.5 to +5.5 MHz | 100 % | 0.00 | 0.43 | 1, 0 | 20.5 dB |
| sim 10 MS/s | -4 to +6 MHz | 100 % | 0.00 | 0.56 | 1, 0 | 20.8 dB |
| sim 10 MS/s | -6 to +4 MHz | 100 % | 12.95 (up to 239) | 0.48 | 1, 0 | 18.1 dB |
| sim 10 MS/s | -8 to +2 MHz | 100 % | 0.04 | 0.49 | 1, 0 | 12.3 dB |
| sim 10 MS/s | -3.5 to +6.5 MHz | 41 % | 17.25 | 19.98 | 1, 0 | - |
| sim 10 MS/s | -3 to +7 MHz | 0 % | 0.00 | 21.15 | 0, 0 | - |
| real 10 MS/s, centre +2 MHz | -3 to +7 MHz | 47 % | 0.01 | 6.75 | 2, 1 | - |
| real 10 MS/s, centre -3 MHz | -8 to +2 MHz | 39 % | 1.94 (up to 96) | 6.26 | 1, 0 | - |

![Top: 20 MS/s, sim -5 to +5, sim -8 to +2. Bottom: sim -3 to +7, real centre +2, real centre -3.](img/2026-12-19-capture-10msps.jpg)

- The best window, -5 to +5 MHz, keeps lock and shape but not quality: colour streaks on saturated boxes and bars, and PSNR 22.3 dB, against 46.6 dB for the 10 MS/s video path after a 20 MS/s discriminator ([2026-12-12-video-10msps.md](2026-12-12-video-10msps.md)).
- A window that reaches only 2 MHz above the carrier loses white (12.3 dB, the white parts turn to noise); one that starts above -3.5 MHz loses the sync tip and the lock.
- Both real 10 MS/s captures were worse than their simulated windows: neither kept lock for more than half the lines, and neither gave a usable field. The chip's own decimation filter and the DC notch at the centre, which lands in the picture, cost more than the band edges alone.
- Not measured: wvrx-iq and wvrx-live CPU at 10 MS/s live. USB would be 80 MB/s per adapter instead of 160.

## Verdict

Rejected. Analog FPV video needs more than 10 MHz before the discriminator: the best ideal 10 MHz window loses colour detail (22 dB), and the chip's 5 MHz tuning grid can't centre one on half the raceband channels (R1, R3, R6 and R8 sit 2 or 3 MHz off any grid point). The real captures lost lock. Capture stays at 20 MS/s. `--rate 10` stays in wvrx-iq for tests; it needs `--offset`, since the 20 MS/s offset rule puts the carrier outside a 10 MS/s band.

## Next

Nothing for analog. If USB budget gets tight, 20 MS/s with a narrower video path is the lever, not a lower capture rate.
