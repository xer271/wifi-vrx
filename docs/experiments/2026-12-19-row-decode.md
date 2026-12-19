# 2026-12-19: decode digital video rows as the frame arrives

## Question

How long after a frame's last symbol does the stream decoder hand out the picture, and how much of that goes if it equalises, slots and decodes each record row as its symbols arrive instead of after the next training run? What does deciding trim, offset and noise causally cost in picture quality? The idea of a streaming pipeline comes from openOFDM (dji-g3-hdzero); this is a fresh implementation, no code taken.

## Setup

- Commit: this one, release build, on an M4.
- C5 captures: the three `rake check` captures. Wi-Fi adapter captures: the 14 `aviq-R{1,6}-*-o*.aviq` at 40 MS/s.
- No adapters or boards opened. wvrx-live was fed by `wvrx-iq-replay` of R6 0 MHz in a loop.

## Method

Whole-frame path (before, `WVRX_ROWS=0`): the stream decoder keeps the frame's spectra until the next training run is found, which fixes the X symbol (run start − 2), then `decode_frame` runs equalise, whole-frame trim, offset, rotation, per-bin noise, slots and the codec in one go.

Row path (`rows.rs`, `FrameStream`, default): each data symbol is equalised as it arrives. The first 32 data symbols decide the scattered-pilot offset, a first trim and the 0/180 rotation, then become slots; after that every symbol becomes slots at once, trim is refitted every 32 symbols from the sums so far, and per-bin noise medians every 128 symbols from a 104-sample ring of nearest-level errors per bin that carries over from frame to frame. Each record row goes to the codec (`Codec::row`) as soon as its last slot exists. When the next training run starts, the frame takes its X symbol and the gap rule, decodes the last rows and the picture is ready. wvrx-live sends a new digital picture at once instead of on its next output tick, and its ticks follow the picture.

Latency is measured in stream symbols from the last symbol the picture needs (X) to the symbol at which the picture is ready, plus the wall time of the decode burst at that moment (`wvrx-replay` in stream mode prints both). Quality: slots that differ from the whole-frame path, concealed records, and on the static C5 scenes the share of 8x8 luma blocks more than 10 (30) levels RMS from the per-pixel median of whole-frame `off` decodes (as in [2026-12-19-doubt-conceal.md](2026-12-19-doubt-conceal.md)). The scripts stayed in a scratch folder outside the repo.

## Results

Latency on all 17 captures, damage concealment:

| path | X to picture | decode burst (mean) | worst burst |
| --- | --- | --- | --- |
| whole frame | 16.1 to 16.3 symbols (0.63 ms) | 7.5 to 8.2 ms | 16.6 ms |
| rows | 4.0 symbols (0.16 ms) | 0.10 to 0.13 ms | 0.28 ms |

The whole-frame path waits 16 symbols because the next run is only recognised after its tenth training symbol. So a picture is ready about 8.3 ms sooner, half a 60 Hz frame. With bin concealment the old burst was 4.5 to 4.8 ms.

In wvrx-live (R6 0 MHz replayed in a loop, 8 s), the time a picture waits for the output tick was 2.3 to 3.1 ms (whole) and 6.4 to 8.9 ms (rows) when ticks ran on their own clock, depending on phase; sending the picture at once and moving the tick to it cut both to 0.0 to 0.1 ms.

Agreement with the whole-frame path: same frames, scattered-pilot offsets and rotations on every capture. Data slots differ by 2.0 to 6.7 % (11.8 % at −12 MHz on R1); the whole frame and digitalrx differ by 2.9 %. A few Wi-Fi captures have one frame (of about 116) at 84 to 91 % disagreement, the first frame before drift lock. Concealed records: +1 to +10 % on Wi-Fi, +3 % on C5 191225, +46 % on C5 195448 and 2.1x on 191442 (658 to 1,391 of 5 frames).

Static C5 blocks off by >10 (>30) levels, `off` concealment: 191442 whole 3.38 % (1.23 %), rows 5.20 % (2.08 %); 195448 whole 3.54 % (1.69 %), rows 3.69 % (1.76 %).

CPU on 195448 (`WVRX_BENCH`): whole 77.3 % of a core, rows 80.4 % (trim 3.0 → 5.1, codec 20.4 → 24.0). On R6 0 MHz, 1.56 against 1.64 s of user time.

What did not help:

- Carrying the trim sums from frame to frame (decayed 0.5 to 0.9 a frame): C5 191442 improved to 3.55 % blocks, but on the Wi-Fi adapter 4x more slots disagreed with the whole frame (R6 0 MHz 8.3 % against 2.0 %). Carrying the sums unequalised, or adjusting them by the old over new channel ratio (raw, linear-phase fit removed, or 31-bin local average removed), broke the C5 (37 to 47 % of slots off) or the Wi-Fi. Choosing per frame between carried and own trim by which fits the first 32 symbols better also lost on 191442 (6.35 %). Trim starts from zero each frame.
- A lag of 64 or 128 symbols before the first slots, and trim every 8 symbols: no better than 32.

## Verdict

Adopted: pictures are ready 4 symbols after X with a 0.1 ms burst instead of 16 symbols plus 8 ms, for about 3 points of a core more. The causal trim loses a little on the C5 (0.15 to 1.8 points of blocks off) and decodes 2 to 7 % of slots differently. `WVRX_ROWS=0` brings back the whole-frame path, and `rake check` still compares it against digitalrx (it passes; the row path's stream noisy slots are 20,515 / 249,647 / 82,703 against digitalrx's 35,306 / 608,572 / 105,818).

## Next

A trim that tracks within the frame (a short running estimate weighted toward recent symbols) might close the gap on 191442. Row decoding could also let wvrx-live start encoding before the last row, which the encoder does not support yet.
