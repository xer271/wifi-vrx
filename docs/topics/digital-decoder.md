# Digital video decoder

Current truth for the Rust digital video decoder (`decoder/src/digital`). History is in the [ledger](../ledger.md) and [plan](../plan.md).

- A port of [p4vrx](https://github.com/zerowidth/p4vrx)'s digitalrx: 40 to 27 MS/s resampler, CP timing and carrier, whole-bin offset, training runs, channel and equalizer, trim, slots, block codec and colour.
- `digital::stream::Decoder` acquires on 400 symbols, then tracks CP timing and carrier every 64 symbols; clock steps are applied at a frame's first data symbol. A frame waits for the next training run (its X symbol), up to 1,800 symbols.
- 48 % of an M4 core streaming on capture 191225; see [2026-12-03-rust-decoders.md](../experiments/2026-12-03-rust-decoders.md).
- `rake check` compares batch and stream against digitalrx on C5 captures.
- Live: wvrx-live runs it when its detector finds digital video and the server has switched wvrx-iq to 40 MS/s (see [server.md](server.md)); pictures are scaled to 1280x720 at 16:9 (960x720p60 at 4:3). Replaying 191442 through the server: 720p60 at 50 to 53 frames a second, 0.8 to 0.9 of a core per stream with four streams running.
- From 20 MS/s: the streaming resampler also takes 20 MS/s. Every frame decodes, but the carriers past ±10 MHz (about 15 %) are lost, and noisy slots rose from 5 to 11 % to 6 to 18 % on the C5 captures ([2026-12-12-digital-20msps.md](../experiments/2026-12-12-digital-20msps.md)).
- Not yet run on a live adapter: no digital video VTX on air so far.
- Capturing from the Wi-Fi adapter: `rake 'digitalcap[R1]'` records 2 s of 40 MS/s I/Q per centre offset (`OFFSETS=-6,-3,0,3,6` MHz from the carrier) as `.aviq` with wvrx-iq's status lines beside it, into the directory given as `DIR` (required). Every reader of `.aviq` (wvrx-replay, wvrx-detect, wvrx-iq-replay) removes the adapter's DC and mixes by each frame's `shift_hz`, as wvrx-live does (`aviq::Baseband`), so a capture decodes the same whatever offset it was tuned with. The first Wi-Fi adapter captures (R1, R6) sync and decode every frame with under 0.12 % noisy slots from −8 to +7 MHz off the carrier, but their pictures are colour noise; at 40 MS/s the adapter tunes on a 5 MHz grid ([2026-12-16-wifi-digital-capture.md](../experiments/2026-12-16-wifi-digital-capture.md)).
- The block codec's IDCT uses NEON on aarch64 and plain arrays elsewhere (x86_64 Linux); a test on aarch64 checks the two agree to the bit (20,000 random blocks, some at the i32 extremes). The plain version's speed is not measured.
