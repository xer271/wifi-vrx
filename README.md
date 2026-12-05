# wifi-vrx

An FPV video receiver for events, built from TP-Link Archer USB Wi-Fi adapters on a Mac. [wifi-sdr](https://github.com/snokvist/wifi-sdr) turns each RTL8812BU adapter into a raw I/Q source, and Rust decoders turn analog and digital video into pictures. A Go server to supervise, record and serve several receivers is planned.

Status: live analog NTSC works on one adapter at 20 MS/s. The digital video decoder works on recorded captures and has not yet run live.

## How it fits together

Each adapter gets its own pipeline of separate processes joined by pipes. `wvrx-iq` owns the adapter and takes control commands (channel, gain) on stdin; `wvrx-live` decodes; the picture leaves as raw frames.

```mermaid
flowchart LR
  subgraph USB
    A1[Wi-Fi adapter]
  end
  subgraph rx[one pipeline per adapter]
    IQ["wvrx-iq<br/>(GPL-2.0, wifi-sdr)<br/>tune, gain, I/Q out"]
    LV["wvrx-live<br/>FM demod, sync,<br/>colour, TNR, deinterlace"]
    IQ -- "AVIQ frames<br/>(int16 I/Q, 20 MS/s)" --> LV
  end
  A1 -- "bulk USB<br/>160 MB/s" --> IQ
  LV -- "720x480 yuv422p<br/>59.94 fps" --> OUT[ffplay today]
  IQ -. "status JSON (stderr)" .-> S[(status)]
  LV -. "status JSON (stderr)" .-> S
  C[control] -- "freq R4, gain 12 (stdin)" --> IQ
```

## Hardware

- A Mac with USB 3 (developed on an M4 MacBook Air).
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

mise installs Rust, Go and Ruby at the versions in `mise.toml`. `brew bundle` installs the `Brewfile`: cmake, ninja, libusb, ffmpeg, and the MIPS binutils that wifi-sdr uses to build its on-chip program.

```bash
rake build iq
```

builds the Rust tools into `target/release` and `wvrx-iq` into `target/iqsrc`. The first `iq` build fetches wifi-sdr and applies `patches/wifi-sdr-macos.patch`.

## Running

Watch an analog channel live, here Raceband R4:

```bash
rake 'live[R4]'
```

Channels are named by band and number as in Betaflight's VTX tables (A, B, E, F, R and L, 1 to 8); a frequency in MHz also works.

`ARGS` passes options to `wvrx-iq`, for example `ARGS='--rate 40'` or `ARGS='--gain 12'`. `rake -T` lists the other tasks. [docs/topics/analog.md](docs/topics/analog.md) covers the processing chain, the control commands and the status output.

## Layout

- `iqsrc/`: `wvrx-iq`, which opens one adapter and writes I/Q frames to stdout.
- `decoder/`: the Rust decoders and tools (`wvrx-live`, `wvrx-analog`, `wvrx-replay`, `wvrx-iq-replay`).
- `patches/`: macOS patches for wifi-sdr.
- `docs/`: the plan, topics, experiment notes and a ledger of what was tried. Start at [docs/INDEX.md](docs/INDEX.md).

## Licence

The decoders and tools are MIT. `iqsrc/` links wifi-sdr and devourer and is GPL-2.0; it runs as a separate process, and the decoders only read its byte stream.

## Credits

- [wifi-sdr](https://github.com/snokvist/wifi-sdr) and devourer, for the RTL8812BU capture path.
- [kepyur](https://github.com/gilankpam/kepyur), a digital video receiver for the same adapters, used as a reference.
- [p4vrx](https://github.com/zerowidth/p4vrx), whose digital video and analog work this builds on, and [C5VRX](https://github.com/Twotoz/C5VRX) before it.
