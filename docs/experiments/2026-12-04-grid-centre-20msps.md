# 2026-12-04: 20 MS/s with the centre on a nearby 5 MHz grid point

## Question

At 20 MS/s (half the USB load of 40 MS/s) the adapter tunes only on a 5 MHz grid. Is there a grid point near the carrier that keeps the DC notch out of the video?

## Setup

- Commit: this one (wvrx-iq `--offset` now takes negative values).
- Adapters: one T3U Plus, USB 3, host AGC (settled at 10 to 12 dB, level 640 to 810).
- Signal: analog VTX on R4 (5769 MHz), on the desk, pointed at the white tape roll that banded before.
- Captures: `scratchpad/g20/d{-4,1,6,-9}.aviq`, 3 s each, not kept.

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

## Verdict

Adopted for `--rate 20`: wvrx-iq now picks the first grid point at least 4 MHz above the carrier (D from 4 to 8.99 MHz). 40 MS/s with D = +10 stays the default until the larger offsets are tested.

By Raceband channel that gives D = 7 (R1, R6), 5 (R2, R7), 8 (R3, R8), 6 (R4) and 4 (R5). Only 4 to 6 are measured; at 7 and 8 the sync tip falls 12 to 13 MHz below the centre.

## Next

Put the VTX on R3 (D = 8, or the alternatives -2 and +3) and R1 (D = 7) to see where the sync tip edge breaks lock. If 8 fails, those channels need 40 MS/s.
