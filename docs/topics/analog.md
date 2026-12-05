# Analog video

Current truth for live analog on a Wi-Fi adapter. History is in the [ledger](../ledger.md).

## Running it

```sh
rake 'live[5769]'
```

That runs `wvrx-iq --freq 5769 | wvrx-live | ffplay`. `ARGS='--gain 12'` goes to wvrx-iq. `WVRX_TNR=0` turns off noise reduction. `rake 'replay[capture]'` plays a recording through the same path.

## Chain

```mermaid
flowchart LR
  A[adapter 20 MS/s] --> I[wvrx-iq: unpack, host AGC]
  I -- AVIQ on stdout --> M[wvrx-live: NCO, FM demod]
  M --> S[sync lock, line count]
  S --> C[line comb: chroma and luma]
  C --> P[TNR, median deinterlace]
  P -- yuv422p 720x480 per field --> F[ffplay]
```

- AVIQ frames: a 40-byte header (`AVIQ`, version, flags with bit 0 for a dropped bank, generation, samples, seq, fs, shift_hz) and int16 I/Q.
- Gain: wvrx-iq keeps the rms I/Q magnitude between 450 and 900, because the front end compresses past about 1100 and that shows as colour noise. The chip's AGC hunts on FM video. `--gain` or `--agc` turns host control off.
- Demod: halfband to 20 MS/s when needed, DC removal, polynomial atan2 discriminator, 4.6 MHz low-pass.
- Video: sync polarity and standard from pulse spacing, a line clock on hsync falling edges, vsync parity from broad pulses, back-porch clamp, Catmull-Rom sampling at 720 pixels.
- Colour (NTSC only): composite line comb (half the difference from the previous line, aligned on the hsync edge), demodulated against an absolute-time subcarrier and the smoothed burst. ±0.5 MHz for the picture, ±1.3 MHz re-modulated and subtracted for luma. Luma is then low-passed at 3 MHz with a notch at fsc. Burst gain control and a colour killer. Lines with an FM click keep the previous line's colour.
- Frames: TNR against the same-parity field, with a threshold of 3 x the sync-tip noise (off below 2 levels), then a median deinterlace.

## Control and status

- wvrx-iq stdin, one per line: `freq MHZ`, `gain DB`, `auto`, `agc`, `rate 20|40`. stderr, each second: state, banks, drops, restarts, centre_hz, fs, gain, level.
- wvrx-live stderr, each second: locked, std, fields, clicks, noise, acquisitions, losses, drops, cpu.

## Costs

About 31 % of an M4 core at 20 MS/s (wvrx-live), plus wvrx-iq's unpacking (about 28 % in `ps`, not yet profiled).

## Open

- Horizontal colour streaks on single lines in the live picture.
- PAL timing exists but has no colour and no capture.
