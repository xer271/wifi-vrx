# 2026-12-04: first light on a T3U Plus

## Question

Does the live analog path (adapter, wvrx-iq, wvrx-live, ffplay) work on the M4 Air with a real T3U Plus, and what does it take?

## Setup

- Commits: wvrx-iq USB 3 switch and gain changes on 2026-12-03 and 04 (see the ledger)
- Adapter: T3U Plus (`2357:0138`), one on the left Thunderbolt port, cold-plugged
- Signal: an analog VTX on the desk, Raceband R4 (5769 MHz), about a metre away

## Method

`wvrx-iq --list`, then `wvrx-iq --freq F --seconds N > file.aviq` at 5800 and in 20 MHz steps across 5660-5920, spectra from the AVIQ files, then `wvrx-live < file.aviq` and frames through ffmpeg. Gains 20, 30 and 40 dB compared.

## Results

- The adapter enumerated at USB 2 (bus 1 port 1). wifi-sdr's `request_usb3` switched it to USB 3 (bus 1 port 2), but `libusb_exit` then deadlocked in `darwin_exit`, waiting on the hotplug thread, which was blocked in `darwin_devices_detached`. wvrx-iq now runs the request in a forked child and kills it once it has answered. Not yet retested from a cold plug.
- At USB 3: 20 MS/s streamed with no drops, about 2,440 banks/s (160 MB/s). wifi-sdr reported 2 restarts in about 3 s once; wvrx-live resets on each generation.
- No signal at 5800 (flat noise). A constant-envelope signal at 5760-5780 was the VTX on R4. Tuning is on a 5 MHz grid; wvrx-iq reports a shift of -1 MHz for 5769 and wvrx-live mixes it out.
- wvrx-live locked NTSC at once and decoded 148 fields from 2.5 s.
- Gain 40 dB gave a picture covered in rainbow chroma noise; 20 and 30 dB were clean that day. See [2026-12-04-analog-picture.md](2026-12-04-analog-picture.md) for why.

## Verdict

Adopted: the live analog path works on macOS with one adapter at 20 MS/s.

## Next

Confirm the forked USB 3 switch from a cold plug. Two adapters on one hub.
