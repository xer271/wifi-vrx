# Control server

`wvrx-server` (Go, `server/`) runs one pipeline per adapter, publishes each picture as RTSP, RTMP and WebRTC through [mediamtx](https://github.com/bluenviron/mediamtx), and serves a web page and JSON API to watch and retune them.

## Running

```bash
rake server
```

```bash
rake server FAKE=2
```

The first uses the attached adapters. `FAKE=N` runs N test-pattern receivers with made-up status and touches no adapter; use it for web UI work. `ARGS` passes flags, for example `ARGS='-channels R1,R3,R6,R8 -bitrate 8M'`; `target/wvrx-server -h` lists them.

- Web page: http://localhost:8090 (FPV Trackside's own web server has 8080), one card per receiver with its live feed, band and channel buttons, lock state, noise, gain, and RTSP and RTMP addresses with copy buttons.
- RTSP: `rtsp://<mac>:8554/rx1`, `rx2`, ... for OBS (Media Source, untick "Local File"). TCP only.
- RTMP: `rtmp://<mac>:1935/rx1`, ... for FPV Trackside, which reads no RTSP (its RTSP source is disabled in the code). Add a video source, choose "RTMP Server" and give this URL; a non-local host makes it pull rather than listen.
- WebRTC player: `http://<mac>:8889/rx1/`, which the web page embeds.

## Pipeline

Per receiver: `wvrx-iq --bus B --port P --freq CH | wvrx-live | ffmpeg` (h264_videotoolbox, baseline, no B-frames, 2 s GOP, 6 Mb/s) publishing to `rtsp://127.0.0.1:8554/rxN`. A retune is `freq CH` on wvrx-iq's stdin, with no restart. When any process exits, the others are stopped and the pipeline restarts after 1 s, doubling to 10 s; a run over 10 s resets the pause.

## Adapters

The server lists adapters with `wvrx-iq --list` every 3 s. A cold-plugged adapter enumerates at USB 2; the server switches it with `wvrx-iq --usb3 --bus B --port P` (at most once a minute per address) and picks it up at its new USB 3 address. Receivers are named in order of discovery and keyed by USB 3 address, so an adapter that is unplugged and comes back keeps its name and channel. Default channels come from `-channels`, in discovery order.

The USB 3 request runs in a fresh exec'd wvrx-iq, because macOS aborts a forked child that uses CoreFoundation after the parent has, and libusb has. The request often deadlocks in `libusb_exit` once the device detaches, so wvrx-iq waits 5 s for an answer and otherwise counts the adapter leaving its USB 2 address as success.

## API

- `GET /api/channels`: the bands and their eight frequencies in MHz.
- `GET /api/receivers`: every receiver, with channel, MHz, state (`starting`, `running`, `restarting`, `stopped`), the latest wvrx-iq and wvrx-live status objects, and its RTSP, RTMP and WebRTC URLs.
- `GET /api/receivers/{id}`: one receiver.
- `PUT /api/receivers/{id}/channel` with `{"channel":"R4"}`: retune. Channel names as in [analog.md](analog.md).

## mediamtx

The server writes mediamtx's config to a temp directory and runs it there: RTSP over TCP, RTMP and WebRTC, with API, HLS, SRT and MoQ off. MoQ is on by default in 1.22 and writes a key pair into its working directory.

The mediamtx WebRTC player freezes on its last frame when a stream is republished, so the web page reloads a card's player when its pipeline restarts.

## Open

- One black frame at stream start.
- Channel choices are not persisted across server restarts.
- Digital video (40 MS/s) and hub bandwidth budgeting are not handled yet.
