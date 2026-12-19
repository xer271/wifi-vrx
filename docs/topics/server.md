# Control server

`wvrx-server` (Go, `server/`) runs one pipeline per adapter, publishes each picture as RTSP, RTMP and WebRTC through [mediamtx](https://github.com/bluenviron/mediamtx), and serves a web page and JSON API to watch and retune them.

## Running

```bash
rake server
```

```bash
rake server FAKE=2
```

The first uses the attached adapters. A second server on the same Mac needs its own ports for everything: `-addr`, `-rtsp`, `-rtmp`, `-webrtc` and `-webrtc-udp` (mediamtx's WebRTC media port, 8189). `FAKE=N` runs N test-pattern receivers with made-up status and touches no adapter; use it for web UI work. `ARGS='-replay A.bin,B.bin'` with `FAKE=N` instead plays captures through the real decoder with wvrx-iq-replay, switching capture every 8 s (`-replay-args '--switch 8 --snr 12 --cfo 30000'` changes that and adds noise and a carrier offset), which exercises digital video detection and rate switching without an adapter. `ARGS` passes flags, for example `ARGS='-channels R1,R3,R6,R8 -bitrate 8M'`; `target/wvrx-server -h` lists them.

- Web page: http://localhost:8090 (FPV Trackside's own web server has 8080), one cell per receiver, edge to edge, with its live feed at the largest size its shape allows. A chip on the video shows the channel and lock state; hovering (or tapping) adds noise, gain, mode, a `video 10`/`video 20` button that switches that receiver's analog video rate, an `digital 40`/`digital 20` button that switches its digital video I/Q rate, and RTSP and RTMP copy buttons. The band and channel buttons sit in the room the video's shape leaves (a column beside it or a row below it), or overlay the bottom of the video on hover when there is no room.
- RTSP: `rtsp://<mac>:8554/rx1`, `rx2`, ... for OBS (Media Source, untick "Local File"). TCP only.
- RTMP: `rtmp://<mac>:1935/rx1`, ... for FPV Trackside, which reads no RTSP (its RTSP source is disabled in the code). Add a video source, choose "RTMP Server" and give this URL; a non-local host makes it pull rather than listen.
- WebRTC player: `http://<mac>:8889/rx1/`, which the web page embeds.
- Field stream for recording: each receiver serves wvrx-live's recording output ([analog.md](analog.md)) on a localhost TCP port, listed as `fields` in `GET /api/receivers` (`-fields-port N` gives receiver k port N+k-1; by default the OS picks). Every client gets every field from when it connects; one that falls 8 fields behind loses fields. The listener outlives pipeline restarts, which only pause it. Fakes send a grey picture with a moving bar and a band as long as the channel number, at 59.94 fields a second, locked unless on L band.

## FPV Trackside

`-trackside http://localhost:8080` (or `rake server TRACKSIDE=http://localhost:8080`) follows FPV Trackside: once a second the server reads the selected race from FPV Trackside's REST API (`GET /api/v1/races/current`; switch the API on in Settings, Web, "Auto start HTTP Server") and tunes the receivers to its pilots' channels. Polling rather than FPV Trackside's push notifications means a missed update or a restart on either side corrects itself on the next poll.

- A receiver already on one of the race's channels keeps it; the remaining channels go to the other receivers in order, so a race change retunes as few receivers as possible.
- It retunes only when the race, its channels or the set of receivers changes, so a channel picked by hand stays until then.
- A channel is matched by FPV Trackside's label when it agrees with the frequency, else by frequency. One outside our band table (DJI, for example) is skipped and logged.
- With more channels than receivers, the extra channels go untuned and the log says so.
- A small chip floating at the top of the page shows the race and its channels, or FPV Trackside's error; without `-trackside` there is none.

## RotorHazard

`rotorhazard/wvrx_vrxc` is a RotorHazard (4.x, RHAPI 1.7) VRx control plugin. Copy or link it into the `plugins` folder of RotorHazard's data directory and restart RotorHazard; the server address goes in Settings, "wifi-vrx" (default http://localhost:8090).

- Each wvrx-server receiver becomes a VRx device for one seat: rx1 for seat 1, rx2 for seat 2, and so on.
- When a seat's frequency changes, its receiver is retuned with `PUT /api/receivers/{id}/channel` and the frequency in MHz. A seat set to off leaves its receiver alone.
- RotorHazard polls VRx status every few seconds while its web page is open; the plugin then mirrors the receivers (lock state, channel) and tunes any new receiver to its seat at once.
- Tested on 2026-12-05 against RotorHazard from source with 4 mock nodes and 4 fake receivers: start-up tuned all four seats, and a seat 2 change to R4 retuned rx2.

## Pipeline

Per receiver: `wvrx-iq --bus B --port P --freq CH | wvrx-live | ffmpeg` (h264_videotoolbox with low-latency rate control, baseline, no B-frames, 1 s GOP, 6 Mb/s; 30 ms from wvrx-live's output to the browser, [2026-12-12-encoder-latency.md](../experiments/2026-12-12-encoder-latency.md)) publishing to `rtsp://127.0.0.1:8554/rxN`, with wvrx-live's recording output on a pipe into the receiver's field stream. On Linux `-encoder` defaults to `x264` instead (libx264 on the CPU: ultrafast, zerolatency, baseline, no B-frames, 1 s GOP, one frame of VBV at the bitrate); its latency and CPU cost on the Linux machine are not yet measured. A retune is `freq CH` on wvrx-iq's stdin, with no restart.

`-qos` (default `interactive`) sets the macOS QoS class of wvrx-iq and wvrx-live (`default`, `utility` and `background` also work): four analog streams keep up only on performance cores ([2026-12-12-qos-live.md](../experiments/2026-12-12-qos-live.md)). It does nothing on Linux.

wvrx-iq skips any signal that has waited more than 100 ms in its ring (`--max-backlog MS`, 0 for never), counting it as drops, so a decoder that falls behind shows a glitch rather than video seconds old; the ring holds 1.6 s at 20 MS/s.

Latency probes: wvrx-iq's status has `backlog_ms`, the most signal waiting in its ring in the last second; wvrx-live's has `wait_ms`, the mean wait from a picture being ready to its frame going out (the 60 fps tick, 0 to 17 ms). `WVRX_STAMP=1 rake server` makes wvrx-live write the wall-clock milliseconds as 32 bars across the bottom 16 rows, which a script in the browser can read back from the WebRTC video.

wvrx-live always writes 1280x720 yuv420p at 60 fps, analog (pillarboxed at 4:3) or digital video, so ffmpeg and the streams never restart when the mode changes. Its status says which mode it wants; when that changes, the server sends wvrx-iq `mode digital` (40 MS/s, centre offset `-digital-offset`, default 0 MHz, gain control holding `-digital-level`, default 450,900) or `mode analog` (20 MS/s, the analog rules). Both digital video settings are flags so they can be tuned on the Wi-Fi adapter once a VTX is on air, e.g. `rake server ARGS='-digital-offset 2 -digital-level 300,600'`. Two more, off by default and untested on a live VTX, pass through to wvrx-iq. `-fast-attack` checks the level every 25 ms, in analog and digital video mode, and when it is above the range steps the gain straight down to the range's geometric middle (at most 18 dB at once, skipping the next 25 ms window before acting again); otherwise the gain moves every 4,000,000 samples (100 ms at 40 MS/s, 200 ms at 20), and raising always stays at +2 dB a step. `-digital-start-gain DB` sets the gain on switching to digital video, under host gain control. The checks they wait for are in [plan.md](../plan.md) under "Needs a live VTX".

- Detection: while analog has no lock, wvrx-live scores the cyclic-prefix correlation of each 12 ms block (works at 20 MS/s); two blocks at 4.5 or more ask for digital video, two below ask back. See [2026-12-12-digital-detect.md](../experiments/2026-12-12-digital-detect.md).
- At 40 MS/s, if no digital video frame comes within 2 s (or frames stop for 2 s), it asks for analog again and holds off detection for 10 s; an analog lock also ends digital video.
- Analog video rate: each receiver runs wvrx-live with `WVRX_VIDEO_RATE` 10 (the default) or 20 MS/s ([analog.md](analog.md)). Changing it restarts only that receiver's pipeline, at once and without the failure pause; the setting lasts until the server restarts.
- Digital video rate per receiver, 40 (default) or 20 MS/s: `-digital-rate` sets it for new receivers, and the API or the `digital` button switches one receiver, restarting only its pipeline (about 1 s). 20 MS/s skips the USB budget at the cost of the outer carriers: on the Wi-Fi adapter every frame still decodes, with 10 to 18 % noisy slots against 0.2 to 2.7 % at 40 ([2026-12-12-digital-20msps.md](../experiments/2026-12-12-digital-20msps.md), [2026-12-16-wifi-digital-clock-drift.md](../experiments/2026-12-16-wifi-digital-clock-drift.md)). wvrx-iq takes `--digital-rate`, and wvrx-live `WVRX_DIGITAL_RATE=20`, where it waits for the retune after asking before decoding.
- Four adapters on the hub need its external USB-C supply: bus-powered, their streams restarted 20 to 23 times in 40 s each, against 1 to 9 powered ([2026-12-12-qos-power-4streams.md](../experiments/2026-12-12-qos-power-4streams.md)). Those that remain come in bursts across all four adapters at once, on any USB controller, and iStat Menus causes most of them: quit it on the receiver Mac (restarts per adapter fall from about 4 to 0.75 per 40 s). wvrx-iq drops a late or broken bank and resyncs on the next one instead of restarting, unless late banks last longer than `--max-stall` (200 ms; it was 50 ms in the run that measured about 0.45 restarts per 40 s) or more than a tenth of a second's banks are lost within a second, not counting that second's longest stall ([2026-12-12-hub-restart-bursts.md](../experiments/2026-12-12-hub-restart-bursts.md), [2026-12-19-stall-ride-over.md](../experiments/2026-12-19-stall-ride-over.md)). wvrx-iq logs each restart's reason as an `ev: restart` line and each stall of 10 ms or more as an `ev: stall` line with its length, which the server writes to its log; the status line counts `stalls` and `stall_ms`, shown under `iq` in `GET /api/receivers`.
- USB budget: at most `-digital-per-bus` receivers (default 1) on one USB bus run digital video at 40 MS/s at once; receivers set to 20 don't count. On the 4-port hub, 40 MS/s streams only while no other adapter on the hub streams at all (see [2026-12-12-usb-40msps-hub.md](../experiments/2026-12-12-usb-40msps-hub.md)), so for digital video the adapters need to be spread over the Mac's own ports. Another that finds digital video stays at 20 MS/s, shows no picture, and its card says the bus has no room. When any process exits, the others are stopped and the pipeline restarts after 1 s, doubling to 10 s; a run over 10 s resets the pause.

## Adapters

The server lists adapters with `wvrx-iq --list` every 3 s. A cold-plugged adapter enumerates at USB 2; the server switches it with `wvrx-iq --usb3 --bus B --port P` (at most once a minute per address) and picks it up at its new USB 3 address. Receivers are named in order of discovery and keyed by USB 3 address, so an adapter that is unplugged and comes back keeps its name and channel. Default channels come from `-channels`, in discovery order.

The USB 3 request runs in a fresh exec'd wvrx-iq, because macOS aborts a forked child that uses CoreFoundation after the parent has, and libusb has. The request often deadlocks in `libusb_exit` once the device detaches, so wvrx-iq waits 5 s for an answer and otherwise counts the adapter leaving its USB 2 address as success.

## API

- `GET /api/channels`: the bands and their eight frequencies in MHz.
- `GET /api/receivers`: every receiver whose adapter is plugged in (an unplugged one is kept, with its name and channel, for when it comes back), with channel, MHz, state (`starting`, `running`, `restarting`, `stopped`), mode (`analog` or `digital` while showing a picture, else `none`, from wvrx-live; fakes report `digital` on even receivers and no lock on L band), `msps` (20 or 40, wvrx-iq's rate), `analog_msps` (10 or 20, wvrx-live's analog video rate), `digital_msps` (20 or 40, wvrx-iq's rate in digital video mode), a `note` such as a full USB budget, the latest wvrx-iq and wvrx-live status objects, its RTSP, RTMP and WebRTC URLs, and the stream's width and height (the page sizes each video to them).
- `GET /api/receivers/{id}`: one receiver.
- `PUT /api/receivers/{id}/channel` with `{"channel":"R4"}`: retune, by channel name as in [analog.md](analog.md) or by frequency in MHz (`"5769"`) when it is in the band table.
- `PUT /api/receivers/{id}/analog-rate` with `{"msps":20}`: run that receiver's analog video at 10 or 20 MS/s, restarting its pipeline.
- `PUT /api/receivers/{id}/digital-rate` with `{"msps":20}`: run that receiver's digital video at 20 or 40 MS/s, restarting its pipeline. 409 if it is decoding digital video and its bus has no 40 MS/s slot left; 400 for any other rate.
- `GET /api/trackside`: the FPV Trackside being followed, the selected race, its channels and the last error; 404 without `-trackside`.

## mediamtx

The server writes mediamtx's config to a temp directory and runs it there: RTSP over TCP, RTMP and WebRTC (its media on UDP `-webrtc-udp`), with API, HLS, SRT and MoQ off. MoQ is on by default in 1.22 and writes a key pair into its working directory.

The mediamtx WebRTC player freezes on its last frame when a stream is republished, so the web page reloads a card's player when its pipeline restarts.

## Open

- One black frame at stream start.
- Channel choices are not persisted across server restarts.
- Digital video has run only on C5 captures replayed through the live path; the Wi-Fi adapter's centre offset, gain level and decode quality wait for a VTX on air.
- Digital video costs about 0.8 to 0.9 of a core per stream live, analog about 0.4 (replay, four at once).
