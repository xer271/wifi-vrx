# wifi-vrx

An FPV video receiver for events, built from TP-Link Archer USB Wi-Fi adapters on a Mac or a Fedora Linux machine. [wifi-sdr](https://github.com/snokvist/wifi-sdr) turns each RTL8812BU adapter into a raw I/Q source, and Rust decoders turn analog and digital video into pictures. A Go server runs one receiver per adapter and serves them as a web page and as RTSP for OBS.

Status: live analog NTSC works at 20 MS/s, on several adapters through the server. The digital video decoder works on recorded captures and has not yet run live.

## How it fits together

`wvrx-server` finds the adapters and runs one pipeline of separate processes per adapter, joined by pipes. `wvrx-iq` owns the adapter and takes control commands (channel, gain) on stdin; `wvrx-live` decodes; ffmpeg encodes H.264 on the Mac's VideoToolbox and publishes to mediamtx, which serves RTSP, RTMP and WebRTC.

```mermaid
flowchart LR
  A1[Wi-Fi adapter] -- "bulk USB<br/>160 MB/s" --> IQ
  subgraph rx[one pipeline per adapter]
    IQ["wvrx-iq<br/>(GPL-2.0, wifi-sdr)<br/>tune, gain, I/Q out"]
    LV["wvrx-live<br/>analog or digital video,<br/>detection, scaling"]
    FF["ffmpeg<br/>H.264 (VideoToolbox)"]
    IQ -- "AVIQ frames<br/>(int16 I/Q, 20 or 40 MS/s)" --> LV
    LV -- "1280x720 yuv420p<br/>60 fps" --> FF
  end
  FF -- "RTSP publish rxN" --> MTX[mediamtx]
  SRV["wvrx-server<br/>discovery, restarts,<br/>web page, JSON API"]
  SRV -- "freq R4, mode digital (stdin)" --> IQ
  IQ -. "status JSON (stderr)" .-> SRV
  LV -. "status JSON (stderr)" .-> SRV
  MTX -- "RTSP :8554" --> OBS[OBS]
  MTX -- "RTMP :1935" --> FPVT[FPV Trackside]
  MTX -- "WebRTC :8889" --> WEB[web page]
  SRV -- "HTTP :8090" --> WEB
```

## Hardware

- A Mac with USB 3 (developed on an M4 MacBook Air), or a Fedora Linux machine with USB 3 (x86_64 or aarch64; not yet tried with adapters).
- TP-Link Archer T3U, T3U Plus or T4U v3 (all RTL8812BU). The older RTL8812AU models do not work.
- For more than one adapter, a USB 3.2 Gen 2 (10 Gb/s) hub: it carries four adapters at 20 MS/s (analog) or two at 40 MS/s (digital video).

Nothing is flashed: the adapter's RAM gets a small capture program each time it is opened.

## Setup

```bash
mise install
```

```bash
brew bundle
```

mise installs Rust, Go and Ruby at the versions in `mise.toml`. `brew bundle` installs the `Brewfile`: cmake, ninja, libusb, ffmpeg, mediamtx, and the MIPS binutils that wifi-sdr uses to build its on-chip program.

```bash
rake build iq
```

builds the Rust tools into `target/release` and `wvrx-iq` into `target/iqsrc`. The first `iq` build fetches wifi-sdr and applies `patches/wifi-sdr-macos.patch`.

### Fedora Linux

```bash
script/setup-fedora.sh
```

installs and builds everything, using sudo where it needs root: the build packages, RPM Fusion's ffmpeg (Fedora's own `ffmpeg-free` has no libx264), mise and the toolchains in `mise.toml`, the latest mediamtx, and USB access to the adapters. It is safe to run again. `--dry-run` prints what it would do; `--help` lists the options.

What it changes on the system, from `linux/`:

- `/etc/udev/rules.d/70-wifi-vrx.rules`: the logged-in user and the `wifi-vrx` group (which it adds you to) can open the adapters without root.
- `/etc/modprobe.d/wifi-vrx-rtw88.conf`: blacklists the kernel's `rtw88_8822bu` driver, which otherwise claims each adapter as it is plugged in. An RTL8812BU dongle then no longer works as a network card; `--keep-rtw88` skips this.
- `/etc/tmpfiles.d/wifi-vrx-usbfs.conf`: lifts usbfs's 16 MiB cap on in-flight USB transfers, shared by all the adapters.
- Fedora has only mips64 cross binutils, so it writes `mipsel-linux-gnu-{as,ld,objcopy}` wrappers for wifi-sdr into your user binary directory (`systemd-path user-binaries`), with mediamtx beside them.
- `--open-firewall` opens the server's ports in firewalld: 8090, 8554, 1935 and 8889 TCP and 8189 UDP (WebRTC).

Replug the adapters afterwards. On Linux the server encodes with x264 on the CPU (`-encoder x264`, the default there) instead of VideoToolbox.

## Running

Run the server on the attached adapters, then open http://localhost:8090:

```bash
rake server
```

Each adapter becomes a receiver (`rx1`, `rx2`, ...) with a live feed and band and channel buttons on the web page. OBS takes the feeds as RTSP at `rtsp://<mac>:8554/rx1` and so on, and FPV Trackside as RTMP at `rtmp://<mac>:1935/rx1`. `rake server TRACKSIDE=http://localhost:8080` tunes the receivers to the race selected in FPV Trackside. A RotorHazard plugin in `rotorhazard/` tunes each receiver to a seat's frequency. `rake server FAKE=2` runs two test-pattern receivers without touching an adapter. [docs/topics/server.md](docs/topics/server.md) covers the flags and the API.

Channels are named by band and number as in Betaflight's VTX tables (A, B, E, F, R and L, 1 to 8); a frequency in MHz also works.

To watch one adapter without the server, here on Raceband R4:

```bash
rake 'live[R4]'
```

`ARGS` passes options to `wvrx-iq`, for example `ARGS='--rate 40'` or `ARGS='--gain 12'`. `rake -T` lists the other tasks. [docs/topics/analog.md](docs/topics/analog.md) covers the processing chain, the control commands and the status output.

## Layout

- `rotorhazard/`: a RotorHazard plugin that tunes receivers to seats' frequencies.
- `iqsrc/`: `wvrx-iq`, which opens one adapter and writes I/Q frames to stdout.
- `server/`: `wvrx-server`, the Go control server and its web page.
- `decoder/`: the Rust decoders and tools (`wvrx-live`, `wvrx-analog`, `wvrx-replay`, `wvrx-iq-replay`).
- `patches/`: macOS patches for wifi-sdr.
- `script/`, `linux/`: Fedora setup and the system files it installs.
- `docs/`: the plan, topics, experiment notes and a ledger of what was tried. Start at [docs/INDEX.md](docs/INDEX.md).

## Licence

The decoders and tools are MIT. `iqsrc/` links wifi-sdr and devourer and is GPL-2.0; it runs as a separate process, and the decoders only read its byte stream.

## Credits

- [wifi-sdr](https://github.com/snokvist/wifi-sdr) and devourer, for the RTL8812BU capture path.
- [kepyur](https://github.com/gilankpam/kepyur), a digital video receiver for the same adapters, used as a reference.
- [p4vrx](https://github.com/zerowidth/p4vrx), whose digital video and analog work this builds on, and [C5VRX](https://github.com/Twotoz/C5VRX) before it.
