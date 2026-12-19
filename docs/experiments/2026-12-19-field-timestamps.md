# 2026-12-19: one recorded frame per analog field, stamped with host time

## Question

The lap timer wants to record each receiver with one frame per analog field and each frame's time on the Mac's `CLOCK_UPTIME_RAW`, so lap times can count frames as they do from the P4. wvrx-live's live output repeats or skips pictures on a 60.000 fps tick, so it can't be used. How steady are field times taken from the host time of the USB bank a field ends in, and does the field count survive lost banks?

## Setup

- Commit: the one that adds this note, release build, on an M4 on mains power.
- No adapter opened. Signal from `wvrx-iq-replay`, which now stamps each frame as it writes it, as wvrx-iq stamps a bank on arrival:
  - `synth:ntsc`: FM NTSC colour bars made up at 40 MS/s (white 3 MHz above blanking, sync tip 1.2 MHz below), played with `--half --loop` at 20 MS/s like the adapter. It loops without a new generation.
  - The C5 capture `iq-R8-20261118-191917.bin` (NTSC), which is only 0.1 s long, so each loop is a new generation and a jump in the picture.
- `--drop-every 50` leaves out every 50th bank (2 %), seq skipped, as lost USB banks. `--stamp-jitter 20` makes each stamp up to 20 ms late.
- `WVRX_FIELD_FD=3 wvrx-live 3>fields.bin`, 30 s of signal, and through `wvrx-server -fake 2 -replay synth:ntsc -replay-args ''` on other ports with both field sockets read at once for 30 s.
- Analysis script (`fields.py`, in a scratch folder outside the repo): intervals between stamps, and residuals from a straight line fitted to stamp against field number, skipping the first 10 to 30 fields.

## Method

wvrx-iq stamps each bank with `CLOCK_UPTIME_RAW` µs as its USB callback runs (AVIQ version 2, `host_us`), and counts lost banks in seq. wvrx-live notes, for each block it feeds the video decoder, the sample index the block ends at and its stamp. The host offset (stamp less sample time) is the least seen over the last second, since a bank can arrive late but never early, and is forgotten when the generation changes. A field's time is its end (the hsync edge of the next field's first line, in decoder samples) through that offset. A gap in seq within a generation is filled with flat signal of the lost banks' length (at most 1 s), so the line clock flywheels through it.

## Results

| input | fields in 30 s | interval mean | interval sd | residual sd | residual max |
| --- | --- | --- | --- | --- | --- |
| synth | 1768 | 16683.351 µs | 31.8 µs | 16.0 µs | 20.7 µs |
| synth, 2 % banks lost | 1768 (65 with filler) | 16683.350 µs | 38.2 µs | 22.4 µs | 112.3 µs |
| synth, stamps up to 20 ms late | 1768 | 16683.336 µs | 32.0 µs | 22.0 µs | 55.0 µs |
| synth through wvrx-server, two receivers | 1789 each | 16683.330 µs | 31.8 µs | 16.0 µs | 26.1 µs |
| C5 capture, 0.1 s loop | 1771 | 16654.9 µs | 2684 µs | 5986 µs | 107 ms |

- Fields come at 59.9401 a second, NTSC's 60000/1001, with lost banks too: the filler keeps the count at 1768, the same as without loss, and lock held through every gap.
- The interval sd of about 32 µs is the decoder, not the clock: a field ends on a line edge, so NTSC's 262.5-line fields alternate 262 and 263 lines (16651 and 16715 µs).
- Raw stamps, before the sliding minimum: 17.5 µs residual sd on a quiet standalone run, but through the server (with the default capture switch every 8 s, which also makes short fields) 2.0 ms sd and 6.6 ms at worst, as the replay's writes stalled under load. The minimum rides over such stalls and over 20 ms of made-up USB jitter.
- The C5 capture is too short to measure on: every 0.1 s loop is a new generation (which resets the offset) and a jump in the picture, which makes short fields (60.04 a second).
- wvrx-live's CPU with and without the field output, 15 s of synth: 11.87 against 11.76 s user, 1.32 against 1.40 s system. Its live output was byte-identical with and without it (3 s of synth).

## Verdict

Adopted. Field times are good to about 20 µs plus whatever the USB delivery's least delay varies by, against a frame of 16.7 ms. Nothing here measured a real adapter's USB timing.

## Next

- Check the stamps on an adapter: the spread of `host_us` less sample time over a minute, and how often a restart (new generation) costs the offset.
- A half line could be added to the time of fields whose broad pulses start mid-line, to take out the 262/263 alternation.
