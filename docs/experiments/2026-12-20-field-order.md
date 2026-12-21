# 2026-12-20: NTSC field order

## Question

Why does analog OSD text look vertically fuzzy and bob up and down a line or two in lap-timer recordings, when a median deinterlace should hold still text exactly?

## Setup

- Commit: this repo before the fix (NTSC `skip: [17, 17]`)
- Signal: a lap-timer recording from 2026-12-20 on R1 (wvrx-live's field output, one 720x480 frame per field, H.264 at about 8 Mb/s), with the drone sitting still on the Betaflight stats screen at the start and flying from frame 776 on

## Method

Each recorded frame keeps its own field's rows untouched, so the field's parity shows as the rows that are not between their neighbours. Measured the vertical shift between successive frames by gradient cross-correlation, wove the source rows of two still fields both ways and scored combing (mean |row less the mean of its neighbours|), and re-ran the median deinterlace on the extracted fields with the order fixed. For the wavy poles in frame 776, compared the frame with its own field line-doubled, and measured the horizontal spread of OSD glyph edges across rows.

## Results

- Still picture: alternate frames sit 2.7 rows apart vertically; in flight the OSD timer moves 2.9 rows between frames 776 and 777.
- The field whose broad pulses start mid-line (parity 1) is counted from half a line before its vsync, so with equal skips its rows land half a line above parity 0's, while post puts them on the odd rows below. Woven as the code placed them, two still fields score 12.2; with parity 1 a row above, 5.4, crisper than either recorded frame (5.8).
- With parity 1's rows put back in place, the median deinterlace of frames 776 and 777 leaves the OSD 0.03 rows apart (from 2.87).
- The fix skips one more line in the mid-line field (lines 21 and 284), which keeps post's even/odd placement. New test `fields_weave_in_scan_order`: a synthetic NTSC vertical ramp woven by post rises every row; with the old skip every row comes out twice.
- The wavy diagonals in frame 776 are in the field itself, not the deinterlace. OSD edges, which the flight controller adds after the camera, line up within 0.1 px across rows, and on the still frames lines jitter by under 0.1 px, so the line clock is steady. That points to the camera's rolling shutter and prop vibration.

![Still OSD: recorded frames, the fields woven with parity 1 on top, and as the code placed them](img/2026-12-20-field-order.jpg)

## Verdict

Adopted: NTSC `skip: [17, 18]`. Recordings made before it keep the bob; their field rows are intact, so export could re-weave them.

## Next

Check the live picture and a new recording on an adapter. PAL's [22, 23] already puts its mid-line field below, by the same reasoning, but is untested.
