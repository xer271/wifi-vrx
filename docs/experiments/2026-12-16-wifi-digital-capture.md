# 2026-12-16: first digital video captures from the Wi-Fi adapter

## Question

Can the Wi-Fi adapter capture digital video well enough for the decoder, and which centre offset from the carrier is best?

## Setup

- Commit: 02e9230d5791 (aviq::Baseband, rake digitalcap), release build.
- Adapters: one RTL8812BU on bus 0 port 2, USB 5 Gb/s, 40 MS/s, host gain control.
- Signal: two digital video VTXs on air, R1 (5658 MHz) and R6 (5843 MHz), on the bench.
- Captures: `aviq-R{1,6}-*-o*.aviq` (2 s each, about 310 MB), status lines beside them, decoder output under `out/<ch>-o<offset>/`. Not in the repo.

## Method

- `rake 'digitalcap[R1]' DIR=…/digital/wifi OFFSETS=-12,-6,-3,0,3,6,12`, then the same for R6.
- Per capture: `wvrx-detect` (cyclic-prefix score), `wvrx-replay FILE 0 OUTDIR` (16 frames as PPM), `WVRX_STREAM=8192 wvrx-replay FILE` (every frame's slot counts), and `wvrx-live < FILE | ffmpeg -crf 12` to mp4 with its last frame as PNG.
- Controls: a copy of R1 +0 with Q negated and shift_hz flipped (spectrum inverted); a frame from the C5 capture iq-20261104-191225.0 decoded earlier by p4vrx.

## Results

| ch | asked MHz | actual centre − carrier MHz | gain dB | level | drops | detect median | frames | s | gap frames | noisy slots % | locks | CFO kHz |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| R1 | -12 | -13 | 28 | 478 | 0 | 16.94 | 116 | 1.96 | 0 | 0.571 | 1 | 74.6 |
| R1 | -6 | -8 | 2 | 693 | 0 | 17.84 | 102 | 1.73 | 0 | 0.001 | 1 | 71.6 |
| R1 | -3 | -3 | 2 | 742 | 0 | 18.49 | 116 | 1.95 | 0 | 0.001 | 1 | 71.6 |
| R1 | +0 | +2 | 2 | 709 | 0 | 18.77 | 117 | 1.96 | 0 | 0.000 | 1 | 72.4 |
| R1 | +3 | +2 | 16 | 744 | 0 | 18.47 | 116 | 1.95 | 0 | 0.016 | 1 | 72.1 |
| R1 | +6 | +7 | 12 | 912 | 30 | 18.85 | 115 | 1.94 | 0 | 0.001 | 1 | 72.2 |
| R1 | +12 | +12 | 26 | 668 | 0 | 17.42 | 116 | 1.96 | 0 | 0.314 | 1 | 74.4 |
| R6 | -12 | -13 | 36 | 494 | 0 | 17.43 | 116 | 1.96 | 0 | 0.502 | 1 | 77.8 |
| R6 | -6 | -8 | 32 | 476 | 0 | 18.81 | 115 | 1.95 | 0 | 0.036 | 1 | 77.8 |
| R6 | -3 | -3 | 30 | 347 | 0 | 19.09 | 116 | 1.95 | 0 | 0.067 | 1 | 78.0 |
| R6 | +0 | +2 | 28 | 338 | 0 | 18.96 | 117 | 1.95 | 0 | 0.115 | 1 | 77.9 |
| R6 | +3 | +2 | 30 | 412 | 0 | 19.39 | 116 | 1.96 | 0 | 0.100 | 1 | 78.2 |
| R6 | +6 | +7 | 26 | 635 | 0 | 18.87 | 116 | 1.96 | 0 | 0.007 | 1 | 77.9 |
| R6 | +12 | +12 | 28 | 478 | 0 | 18.10 | 114 | 1.93 | 0 | 0.397 | 1 | 78.0 |

- At 40 MS/s the adapter tunes on a 5 MHz grid, so the centre lands up to 2 MHz from the one asked for; asked 0 and +3 MHz gave the same centre (carrier +2 MHz).
- Every capture locked once and decoded every frame after the first: 114 to 117 frames of 720p60 in 1.93 to 1.96 s. R1 −6 holds only 1.73 s of signal (102 frames) with no drops counted.
- Noisy slots: under 0.12 % from −8 to +7 MHz; 0.3 to 0.57 % at ±12 to 13 MHz, where the 23.4 MHz signal reaches the adapter's filter edge. R1 was strong (gain 2 dB at most offsets); R6 needed 26 to 36 dB.
- CFO about +72 kHz on R1 and +78 kHz on R6 (3 whole bins plus a fraction) at every offset, so the shift_hz mix is right: a wrong sign would move it by twice the offset.
- The pictures are colour noise at every offset, from wvrx-replay's own frames as well as wvrx-live's, although slots decode with almost no noise. The spectrum-inverted copy also decodes to noise. The C5 reference frame shows a clear picture, so the codec path has worked on other captures.
- Crosstalk: R1 and R6 are 185 MHz apart and a 40 MS/s capture spans ±20 MHz, so neither capture can hold the other channel.

## Follow-up: p4vrx's decoder on the same capture

- R1 +0 converted to the C5's format (int8 I/Q words at 40 MS/s, after aviq::Baseband) and decoded with p4vrx's digitalrx_host (build of 2026-12-02): CP peak/mean 4.34, CFO +72.4 kHz (+3 whole bins), 720p60, 337532 slots, no records concealed, and the same colour noise. The Rust port is not the cause.
- Whole bins: pre-shifting by 1 to 4 bins (26.4 kHz each) moves the estimate to +2, +1, 0 and −1 with the same fractional part, so +3 (about 12 ppm) is the true offset, not the edge of the ±3 search. The picture stays noise at every pre-shift.
- Orientation: the HP-zero fraction is 0.607 as captured and 0.503 conjugated; the good C5 frames have 0.60 to 0.62. The capture's I/Q order is right and its slots look like real coded video.
- Unlike the C5 frames, these frames carry no special records ("specials" empty, against 3 per frame on the C5) and no concealed records.

## Verdict

Open; resolved in [2026-12-16-wifi-digital-clock-drift.md](2026-12-16-wifi-digital-clock-drift.md): the Wi-Fi adapter's sample clock drifts 13 ppm against the VTX's and the stream tracker fell behind, so the noisy-slot figures here come from mistimed frames. Capture works: no restarts, 30 dropped banks in 14 captures, clean sync and slots at any offset from −8 to +7 MHz, with carrier +2 or +7 MHz cleanest (0.000 % and 0.007 % noisy slots). The decoded data is wrong somewhere between slots and codec on Wi-Fi adapter captures.

## Next

Find out what the VTXs sent (camera attached, picture in goggles, firmware, power and mode against the November captures). If they sent a picture, compare the codec's input on these frames with the C5 frames, starting with the missing special records.
