# Analog video

Current truth for live analog on a Wi-Fi adapter. History is in the [ledger](../ledger.md).

## Running it

```sh
rake 'live[R4]'
```

That runs `wvrx-iq --freq R4 | wvrx-live | ffplay`. `ARGS='--gain 12'` goes to wvrx-iq. `WVRX_TNR=0` turns off noise reduction. `rake 'replay[capture]'` plays a recording through the same path.

## Chain

```mermaid
flowchart LR
  A[adapter 20 MS/s, centre 4 to 7 MHz off] --> I[wvrx-iq: unpack, host AGC]
  I -- AVIQ on stdout --> M[wvrx-live: NCO, FM demod]
  M --> S[sync lock, line count]
  S --> C[line comb: chroma and luma]
  C --> P[TNR, median deinterlace]
  P -- 1280x720 yuv420p, 60 fps, 4:3 pillarboxed --> F[ffplay]
```

- AVIQ frames: a 48-byte header (`AVIQ`, version 2, flags with bit 0 for a dropped bank, generation, samples, seq, fs, shift_hz, host_us) and int16 I/Q. seq counts lost banks too, so a gap says how many went missing. host_us is when the bank reached the Mac, on `CLOCK_UPTIME_RAW` in µs (`CLOCK_MONOTONIC_RAW` on Linux), the clock the lap timer stamps video and RSSI with. Readers still take version 1 (40 bytes, no host time), so older `.aviq` captures play.
- Tuning: the receiver notches its own centre frequency, and FM video crossing it bands at that brightness. wvrx-iq runs 20 MS/s by default, where the adapter tunes on a 5 MHz grid: the centre goes 4 to 7 MHz above the carrier (notch above white), or 7 MHz below it (notch under the sync tip) where the only point above white is +8 (R3, R8). `--rate 40` puts the centre 10 MHz above instead; `--offset MHZ` overrides either. wvrx-iq writes the carrier's shift in each frame for wvrx-live's NCO.
- Gain: wvrx-iq keeps the rms I/Q magnitude between 450 and 900, because the front end compresses past about 1100 and that shows as colour noise. The chip's AGC hunts on FM video. `--gain` or `--agc` turns host control off.
- Demod: the adapter's DC offset removed (a running mean, about 8 ms), NCO to the carrier, halfband to 20 MS/s, DC removal, polynomial atan2 discriminator, 4.6 MHz low-pass computed only at every second sample, so everything after runs at 10 MS/s ([2026-12-12-video-10msps.md](../experiments/2026-12-12-video-10msps.md)). `WVRX_VIDEO_RATE=20` keeps every sample instead, so sync, chroma and luma run at 20 MS/s, for comparison; the server sets it per receiver ([server.md](server.md)). The 20 MS/s path counts many more clicks, as the experiment found, since its 0.5 threshold also catches sharp edges and the subcarrier.
- Video: sync polarity and standard from pulse spacing, a line clock on hsync falling edges, vsync parity from broad pulses, back-porch clamp, Catmull-Rom sampling at 720 pixels. The line clock never stops: without hsyncs it runs on at its last period (from start-up, at NTSC timing), fields start on time when vsync is a line overdue, and levels hold, so lost signal shows as grey snow. After 3 missed hsyncs an edge must be hsync-wide (3.5 to 6 µs) to count, and is looked for across the whole line; after 40 the standard and polarity are re-detected, every 4 ms at first and, while nothing is found, backing off to every 64 ms, so an empty channel costs about what a locked one does ([2026-12-13-analog-search-backoff.md](../experiments/2026-12-13-analog-search-backoff.md)). Colour needs an hsync on that line. Until a detection has measured the levels, the start-up flywheel trusts no edge. The video decoder survives stream restarts (retunes), so a retune shows snow, not black.
- Colour (NTSC only): composite line comb (half the difference from the previous line, aligned on the hsync edge), demodulated against an absolute-time subcarrier and the smoothed burst. ±0.5 MHz for the picture, ±1.3 MHz re-modulated and subtracted for luma. Luma is then low-passed at 3 MHz with a notch at fsc. Burst gain control and a colour killer. Lines with an FM click keep the previous line's colour.
- Frames: TNR against the same-parity field, with a threshold of 3 x the sync-tip noise (off below 2 levels, and on fields with hsyncs on fewer than half their lines), then a median deinterlace. The field whose broad pulses start mid-line goes on the odd rows; NTSC skips one more line in it than in the other (lines 21 and 284) so that its lines sit half a line below the other's.

## Recording output

`WVRX_FIELD_FD=N` makes wvrx-live also write every analog field on that descriptor, for the lap timer's recordings: a 32-byte header (`WVRF`, version, flags with bit 0 for lock and bit 1 for a field over lost banks, width, height, field number, host µs, payload size) and the field's deinterlaced picture as 720x480 NV12, so one frame per field at NTSC's 59.94. Its time is where the field ends (the hsync of the next field's first line), on `CLOCK_UPTIME_RAW` through the least offset between bank stamps and sample time over the last second, which rides over late USB delivery ([2026-12-19-field-timestamps.md](../experiments/2026-12-19-field-timestamps.md)). Banks lost within a generation (a gap in seq) are filled with flat signal of their length, up to 250 ms (wvrx-iq restarts after a longer stall), so the field count follows the signal's time. A writer thread with an 8-frame queue sends them, so a slow reader loses fields and never the live picture. The live output is unchanged.

## Control and status

- wvrx-iq stdin, one per line: `freq CHANNEL|MHZ` (the carrier, a channel such as R4 or a frequency), `gain DB`, `auto`, `agc`, `rate 20|40`. stderr, each second: state, banks, drops, restarts, centre_hz, fs, gain, level.
- wvrx-live stderr, each second: locked, std, fields, clicks, noise, acquisitions, losses, drops, cpu, video_rate (10 or 20 MS/s), and with the recording output rec_fields (sent this second), rec_dropped (queue full, since start) and rec_filled (filler samples, since start).

## Costs

wvrx-live runs the front end (read, DC, NCO, discriminator) and the rest on two threads, so one stream keeps up on efficiency cores ([2026-12-12-live-two-threads.md](../experiments/2026-12-12-live-two-threads.md)). At 20 MS/s: wvrx-live about 30 % of an M4 core (25 % less since the video runs at 10 MS/s), wvrx-iq about 26 % (mostly system time on the pipe). USB 160 MB/s per adapter, so four per USB 3 Gen 2 hub. Capture can't drop to 10 MS/s: FM video needs more than 10 MHz before the discriminator, and the chip tunes on a 5 MHz grid, so real 10 MS/s captures lost lock and an ideal 10 MHz window scored 22 dB PSNR ([2026-12-19-capture-10msps.md](../experiments/2026-12-19-capture-10msps.md)). At 40 MS/s: wvrx-live about 40 %, wvrx-iq about 40 %, USB 320 MB/s, and on a shared hub only while every other adapter on it is idle ([2026-12-12-usb-40msps-hub.md](../experiments/2026-12-12-usb-40msps-hub.md)).
- Measured from replays on 2026-12-19: wvrx-live 28.5 % of a core (30 to 31 % with four running), ffmpeg with VideoToolbox about 3 % plus 1.6 % in the encoder service, the pipe into wvrx-live 3.5 % system time across both ends. Two streams at `WVRX_QOS=background` keep up on efficiency cores at 82 % of a core each. Options for cutting power are ranked in [2026-12-19-efficiency.md](../experiments/2026-12-19-efficiency.md).

## Open

- Horizontal colour streaks on single lines in the live picture.
- PAL timing exists but has no colour and no capture.
