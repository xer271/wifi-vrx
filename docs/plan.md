# wifi-vrx plan

2026-12-03. Research only so far: no adapter has been plugged in or opened. Labels: [M] measured by wifi-sdr or kepyur on Linux/Android, [L] checked on this Mac, [I] inference.

## Goal

Up to four TP-Link USB Wi-Fi adapters on a Mac, each receiving one analog or digital video channel. Outputs: H.264 to disk (DVR), a web page with channel scan and change, and streams that OBS, FPV Trackside and RotorHazard setups can use.

Guiding principle: the host should do as little work as possible. Make it work first, then make it fast. Known later savings:

- Encode in the engine through VideoToolbox, sending H.264 instead of raw frames over a pipe (raw 960 x 720 x 60 RGB is ~166 MB/s per stream).
- Have the decoder write NV12 straight into the encoder's buffers rather than RGBX.
- Encode each stream once and share it between DVR, the web and RTSP; no transcoding.
- Default to the "Best" antenna mode (about one antenna's CPU) and combine only when a signal is weak.
- Stream at 20 MS/s for analog channels.
- Power: it runs on mains, so decoders ask for the performance cores (QoS user-interactive in wvrx-iq and wvrx-live). On an efficiency core the analog decoder takes 82 % of a core against 30 % on a performance core, and four streams fell behind (see [2026-12-12-cpu-qos.md](experiments/2026-12-12-cpu-qos.md)). Block on USB and queues rather than polling, and stop streaming adapters nobody is watching or recording.

## How the adapters become receivers

- The T3U, T3U Plus and T4U v3 are all RTL8812BU (RTL8822B baseband) under TP-Link's USB id. The RTL8812AU parts (older T4U v1/v2, T4E) have no capture path and will not work.
- No kernel driver and no flashing. devourer (userspace libusb driver) loads the stock firmware and sets up the radio. wifi-sdr then arms the baseband's logic-analyser tap and loads a small MIPS16e2 program into the chip's RAM, which ships each 64 KiB ring bank to the host over bulk-IN. Nothing persists on the adapter.
- Samples: 12-bit I/Q for both antennas packed in one u64 per sample. 40 MS/s gives ~40 MHz real bandwidth; 20 MS/s gives ~18 MHz.
- Digital video needs 40 MS/s. Analog works at 20 MS/s.
- macOS has no driver for these chips, so libusb claims them without setup. kepyur's web build runs over WebUSB on macOS, but its own changelog says digital video at 40 MS/s in a browser is untried on hardware. Nobody has published 40 MS/s on macOS.
- Adapters enumerate at USB 2 after a cold plug. wifi-sdr's `request_usb3()` switches them to USB 3 (re-enumeration); this needs checking on macOS.

## USB bandwidth (blocking for "4 streams on one hub")

The chip ships 8 bytes per sample whatever the antenna count: 320 MB/s per adapter at 40 MS/s, 160 MB/s at 20 MS/s [M: dma 0 and dma 4 both 318.85 MB/s]. On-chip packing tops out at 3.8 MS/s, so this can't be reduced.

| Link the adapters share | Usable bulk (approx.) | At 40 MS/s (digital video) | At 20 MS/s (analog only) |
|---|---|---|---|
| USB 3.2 Gen 1 hub (5 Gb/s) | ~400 MB/s | 1 | 2 |
| USB 3.2 Gen 2 hub (10 Gb/s) | ~900-1000 MB/s | 2 (3 is on the edge) | 4 |
| Two Gen 2 hubs, one per Mac port | 2 x the above | 4 | 4+ |

- This MacBook Air (M4) has two independent USB 3.1 Gen 2 xHCI controllers, one per Thunderbolt port [L: `AppleT8132USBXHCI@00000000` and `@01000000`].
- So four digital video streams need two Gen 2 hubs, one on each port, two adapters per hub. A Gen 2 hub should sum Gen 1 devices past 5 Gb/s [I: hub architecture, to verify with the actual hub].
- wifi-sdr saw one AMD xHCI wedge on large C2H packets while another was flawless [M]. Apple's controller is untested.

## CPU

- kepyur's digital video decoder runs ~2x real time on one Ryzen 9 7900 core (about half a core per stream, one antenna) [M]. Combining both antennas adds roughly half again; "Best" antenna costs about one antenna.
- Analog costs ~0.15 core per stream [M].
- Four digital video streams, plus USB unpacking and VideoToolbox H.264 encoding (hardware), is about 2.5-4 cores on a 4P+6E fanless M4 Air [I]. Sustained throttling is a real risk; measure before committing to four.

## kepyur: reference, not code

Nathan (2026-12-04) is fine writing the decoders from scratch, using kepyur only as documentation, and porting to another language. Proposed split:

- IQ source (GPL-2.0, separate process): wifi-sdr + devourer, unchanged apart from the macOS patch. The chip bring-up (firmware, RF tables, the on-chip streamer) is large and has nothing to do with decoding, so reimplementing it buys only a licence change. Later it could move behind a shared-memory ring instead of a pipe.
- Decoders (new, MIT): written from [p4vrx](https://github.com/zerowidth/p4vrx)'s digitalrx decoder and findings, with kepyur's notes as a guide to what works at speed. Our codec is more complete than kepyur's (start-position shifts, all head codes, the last 10 records). For the PHY, kepyur's scattered-pilot channel suits the Wi-Fi adapter's 40 MHz filter even though it lost on the C5.
- Oracles: kepyur's tools (built from the macOS patch) and digitalrx run on the same recordings, so each new stage can be checked against both. Running them for comparison copies no code.
- Language for the decoders: Rust (Nathan, 2026-12-04), since LLVM vectorises the hot loops (resampler, FFT, IDCT) as it does for kepyur's C++. Go would need assembly or cgo for those loops to stay near 0.3 of a core per stream.
- Server, web, encoding and integrations: Go, as before.
- Make it work first: kepyur's engine can run the first end-to-end tests with real adapters while the new decoders are being written.

## Building kepyur on macOS (done 2026-12-03, no hardware)

kepyur at `2c27910` builds on the M4 with the Homebrew packages in the [Brewfile](../Brewfile) (`brew bundle`; the MIPS binutils are found on PATH, no flag needed). libusb, devourer and wifi-sdr build unchanged. kepyur needed two macOS fixes, in [patches/kepyur-macos.patch](../patches/kepyur-macos.patch): no-op core pinning, and QoS user-interactive instead of per-thread nice.

```sh
git clone https://github.com/gilankpam/kepyur && cd kepyur
git submodule update --init third_party/libusb third_party/wifi-sdr
git -C third_party/wifi-sdr submodule update --init external/devourer
git apply ../wifi-vrx/patches/kepyur-macos.patch
cmake -S native -B build/desktop -G Ninja -DKEPYUR_RADIO=ON -DCMAKE_BUILD_TYPE=Release
ninja -C build/desktop kp_replay digital_replay kp_live kp_sim wsdr_usbmode
```

- The combiner and picture tests pass. `radio_unit` doesn't compile on macOS (it tests Linux affinity).
- kepyur's recordings aren't public, so decoding hasn't been tested end to end. The first `kp_live --record` from a T3U Plus will be the test input.
- A C5 capture (191225, 0.2 s, 7-bit) didn't lock in `digital_replay`. That was expected: it's a different front end with a narrow filter.

## Presumptive CPU load from C5 captures (2026-12-03)

kepyur's `digital_replay` locks onto 8 of the ~60 C5 digital video captures (recorded with p4vrx, converted from 8-bit to cs16), despite the C5's narrow filter. `iq-R8-20261118-191442` decodes frames (EVM -12 dB). Each capture is only 0.1 s long, so it was repeated 200 times to give 20 s of signal; the joins cost relocks, and about 25 of 60 frames a second decoded.

- One stream: 3.8x real time on one core, 21 % of a core (user time).
- Four at once: 2.8x real time each, 26 % of a core each, about 1.05 cores in all. No throttling showed in 7 s of wall time.
- Per stage on one capture: resampler 44 %, sync + FFT 25 %, equalizer 16 %, block decode and colour 12 %. Block decode is about 1 ms a frame, so a full 60 fps adds about 4 % of a core per stream.

The Rust decoder (`decoder/`, a port of digitalrx, which decodes these captures far better than kepyur) streams at 48 % of one M4 core per digital video stream on 191225 (`WVRX_STREAM=8192 WVRX_BENCH=8 target/release/wvrx-replay CAPTURE 65536`). Resampler 17 %, codec 7 %, equalizer 6 %, spectra 6 %, slots 5 %, the rest under 3 % each. It acquires on 400 symbols, then tracks CP timing and the carrier, so it never searches the whole buffer.

Estimate: ~0.3 of an M4 core per digital video stream at full lock with one antenna, ~1.2 cores for four. That's well inside the budget, if USB transfer overhead on macOS turns out small. Not measured: analog (no captures), libusb at 320 MB/s, encoding, a sustained run of minutes.

## Architecture

```mermaid
flowchart LR
  A1[Wi-Fi adapter 1] --> E1[engine 1]
  A2[Wi-Fi adapter 2] --> E2[engine 2]
  A3[Wi-Fi adapter 3..4] --> E3[engine 3..4]
  E1 -- raw frames --> F1[ffmpeg h264_videotoolbox]
  E2 -- raw frames --> F2[ffmpeg]
  E3 -- raw frames --> F3[ffmpeg]
  F1 & F2 & F3 -- RTSP publish --> M[mediamtx, embedded in Go server]
  M --> DVR[recordings on disk]
  M --> W[web page via WebRTC]
  M --> O[OBS via RTSP or SRT]
  G[Go server: supervise, scan/tune API, UI] -- stdin JSON --> E1 & E2 & E3
```

- One engine process per adapter, so a USB wedge or crash takes out one receiver only.
- mediamtx (Go) gives RTSP, SRT, WebRTC and recording without custom muxing.
- A fake engine (frames from a test pattern or a kepyur `.cs16` recording through `kp_sim`) for web UI tests, so no real hardware is opened.

## Integrations, not yet researched

- OBS: RTSP or SRT media source works; NDI only if latency needs it.
- FPV Trackside is Windows-only and expects capture devices. Options are RTSP if it accepts it, or a capture path on the Windows machine. To check.
- RotorHazard has no video input of its own; this likely means the lap-timer server or a plugin consumes the RTSP streams.

## Order

1. Build the kepyur desktop tools on macOS. One adapter: 60 s stream test at 40 MS/s, then watch an analog and a digital video VTX into ffplay. Record CPU per stream.
2. Two adapters on one Gen 2 hub at 40 MS/s, then four across both ports. Decide the hub topology.
3. Engine fork with bus/port selection and the JSON-lines control.
4. Go server: engine supervisor, ffmpeg/VideoToolbox, mediamtx, scan/tune API and web page, fake engine.
5. Integrations: OBS first, then FPV Trackside and RotorHazard.

## Hardware on order

- Two TP-Link T3U Plus (`2357:0138`, single external antenna), two more to follow.
- One 4-port 10 Gb/s hub. At most two digital video streams at a time are expected at events, so three adapters on the hub and one direct on the Mac's other port is enough.
