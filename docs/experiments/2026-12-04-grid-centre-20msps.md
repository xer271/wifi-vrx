# 2026-12-04: 20 MS/s with the centre on a nearby 5 MHz grid point

## Question

At 20 MS/s (half the USB load of 40 MS/s) the adapter tunes only on a 5 MHz grid. Is there a grid point near the carrier that keeps the DC notch out of the video?

## Setup

- Commit: this one (wvrx-iq `--offset` now takes negative values).
- Adapters: one T3U Plus, USB 3, host AGC (settled at 10 to 12 dB, level 640 to 810).
- Signal: analog VTX on R4 (5769 MHz), on the desk, pointed at the white tape roll that banded before.
- Captures: one per offset D (-4, +1, +6, -9 MHz), 3 s each, not kept.

## Method

`wvrx-iq --freq 5769 --rate 20 --offset D --seconds 3` for D = centre minus carrier = -4, +1, +6 and -9 MHz (centres 5765, 5770, 5775, 5760), decoded with `wvrx-live`. Frame 140 cropped around the tape roll; clicks and noise from wvrx-live's status for the last second, after the AGC settled.

## Results

![Tape roll at each offset](img/2026-12-04-grid20.jpg)

| D (MHz) | notch relative to the video | clicks in the last second | noise (levels) | picture |
|---|---|---|---|---|
| +1 | in the picture (bright grey) | 15 | 0.1 | rings on the white tape, as at 40 MS/s centred |
| -4 | on the sync tip's upper edge | 52 | 0.9 | tape clean; full-width colour streak lines |
| +6 | 2 MHz above white | 0 | 0.3 | clean |
| -9 | 4 MHz below the sync tip | 16 | 0.1 | clean, but white reaches 13 MHz from centre, past the ±10 MHz filter |

The sync tip at D = +6 sits 11 MHz below the centre, just past the ±10 MHz filter, and still locks with no clicks.

### R1 (5658 MHz), 2026-12-05

Same method, VTX moved to R1; gain 12 to 14 dB, level 560 to 800. Clicks and noise per second, after the first.

![R1 tape roll at each offset](img/2026-12-05-grid20-r1.jpg)

| D (MHz) | clicks | noise (levels) | picture |
|---|---|---|---|
| +2 | 72, then 1 | 0.2 | rings on the white tape |
| -3 | 4, then 0 | 1.4, 1.3 | tape clean; grainier (notch in the gap above the sync tip, where noise is measured) |
| +7 | 0, 0 | 0.3 | clean; sync tip 12 MHz below the centre still locks |
| -8 | 7, then 0 | 0.2 | clean |

### R3 (5732 MHz), 2026-12-05

Same method, VTX on R3. The AGC's first second (overloaded at 20 dB) inflates clicks, so each offset was also captured at a fixed 13 dB (level 600 to 750). Clicks per field over the whole capture, AGC run then fixed gain.

![R3 tape roll at each offset](img/2026-12-05-grid20-r3.jpg)

| D (MHz) | clicks per field | noise (levels) | picture |
|---|---|---|---|
| +3 | 1.34, 2.21 | 0.1 to 0.2 | rings on the white tape |
| -2 | 1.27, 2.66 | 5.0 to 5.7 | notch at blanking: sync noise, grainy |
| +8 | 4.07, 3.43 | 0.2, then 16 on a second run | fails: sync tip 13 MHz below the centre |
| -7 | 0.47, 0.02 | 0.4 to 0.6 | clean |

### R8 (5917 MHz), 2026-12-05

Fixed 13 dB, level 495 to 520. The automatic centre is 5910 (-7 MHz).

| D (MHz) | clicks per field | noise (levels) |
|---|---|---|
| -7 (auto) | 0.00 | 0.6 |
| +8 | 0.00 | 0.2 |
| +3 | 0.00 | 0.2 |

+8 held lock on R8, unlike R3, so the sync tip edge at 13 MHz is marginal rather than a hard limit; -7 is clean on both. Running wvrx-iq and wvrx-live together for 10 s at 20 MS/s used 2.7 s and 3.1 s of CPU.

## Verdict

Adopted for `--rate 20`: wvrx-iq picks the first grid point at least 4 MHz above the carrier, and when that is 8 MHz or more, the one 15 MHz lower instead (D = -7 for the channels where +8 would apply). 20 MS/s became the default on 2026-12-05, so a USB 3 Gen 2 hub carries four adapters; `--rate 40` keeps D = +10.

By Raceband channel that gives D = 7 (R1, R6), 5 (R2, R7), -7 (R3, R8), 6 (R4) and 4 (R5). Measured clean: +6 (R4), +7 and -8 (R1), -7 (R3). +4 and +5 sit between measured-clean points.

## Next

Check +4 (R5) when convenient. Run four adapters on one hub.
