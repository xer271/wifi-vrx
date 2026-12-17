# wifi-vrx

An event FPV video receiver built from TP-Link RTL8812BU USB Wi-Fi adapters on a Mac: wifi-sdr turns each adapter into an I/Q source, Rust decoders turn analog and digital video into pictures, and a Go server (`server/`) supervises and serves them.

## Layout

- `decoder/`: Rust decoders (digital video and analog) and their tools (`wvrx-replay`, `wvrx-analog`, `wvrx-live`, `wvrx-iq-replay`).
- `server/`: `wvrx-server`, which runs a pipeline per adapter and serves a web page, JSON API and RTSP (via mediamtx).
- `rotorhazard/`: a RotorHazard VRx control plugin that drives the server's API.
- `iqsrc/`: `wvrx-iq`, the adapter's I/Q source on stdout, built against wifi-sdr (GPL-2.0, separate process).
- `patches/`: macOS patches for wifi-sdr and kepyur.
- `script/setup-fedora.sh`, `linux/`: Fedora setup and the udev, modprobe and tmpfiles files it installs.
- `docs/`: knowledge. Start at `docs/INDEX.md`.

## Before you work

1. Read `docs/INDEX.md` for the current truth on the area you're touching.
2. Grep `docs/ledger.md` for the area. If something was already tried, read its experiment note before trying it again, and say why this attempt differs.

## After an experiment

Every experiment, including the ones that fail, gets:

1. A note in `docs/experiments/YYYY-MM-DD-slug.md`, from `docs/experiments/TEMPLATE.md`.
2. One line in `docs/ledger.md`, appended at the bottom.
3. An update to the topic in `docs/topics/` if it changes what we believe.

All three go in the same commit as the code. A current hardware result beats an old assumption. Record numbers with units, not adjectives.

## Hardware rules

- Only one process can open an adapter. Check for a running `wvrx-iq` (another session or a live view) before capturing.
- Web UI tests run against a server with fake video and fake RSSI, never a real adapter or board.

## Git

- Commit locally. Never push, and never open PRs unless asked.

## Provenance and licence

- Decoders and tools are MIT. [p4vrx](https://github.com/zerowidth/p4vrx)'s analog code (GPL-3.0, from [C5VRX](https://github.com/Twotoz/C5VRX)) and [kepyur](https://github.com/gilankpam/kepyur) (GPL-2.0) are references only: describe what they do and write it fresh; never copy their code.
- `iqsrc/` links wifi-sdr and devourer and stays GPL-2.0, as a separate process.

## Running things

`rake -T` lists the tasks. `mise install` sets up tool versions, `brew bundle` the Homebrew dependencies. On Fedora, `script/setup-fedora.sh` does both and the system setup.
