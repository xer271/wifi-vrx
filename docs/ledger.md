# Ledger

One line per experiment or decision, oldest first: date · area · verdict · what and the numbers · note.

- 2026-12-03 · build · adopted · kepyur builds on the M4 with two macOS fixes (no-op core pinning, QoS instead of nice) in `patches/kepyur-macos.patch` · [plan.md](plan.md)
- 2026-12-03 · decision · adopted · decoders written fresh in Rust (MIT) with kepyur, digitalrx and p4vrx as references only; wifi-sdr stays the I/Q source as a separate GPL-2.0 process; Go for the server · [plan.md](plan.md)
- 2026-12-03 · digital · adopted · Rust digitalrx port agrees with digitalrx to 3-9 slots per million; streaming decoder at 48 % of an M4 core, with fewer noisy slots than digitalrx on three captures · [2026-12-03-rust-decoders.md](experiments/2026-12-03-rust-decoders.md)
- 2026-12-03 · analog · adopted · new analog decoder locks all six NTSC C5 captures (mostly 240/240 lines) at 17.6 % of a core for 20 MS/s · [2026-12-03-rust-decoders.md](experiments/2026-12-03-rust-decoders.md)
- 2026-12-03 · live · adopted · wvrx-iq (wifi-sdr at 66a78e5 with a macOS recorder patch) writes AVIQ; wvrx-live decodes it to fields; replayed capture held lock at about 55 fields/s · [topics/analog.md](topics/analog.md)
- 2026-12-04 · usb · adopted · `request_usb3` switches a cold-plugged T3U Plus to USB 3 on macOS, but `libusb_exit` then deadlocks; wvrx-iq runs it in a forked child (cold-plug retest pending) · [2026-12-04-first-light.md](experiments/2026-12-04-first-light.md)
- 2026-12-04 · live · adopted · first light: T3U Plus at USB 3, 20 MS/s, no drops; analog VTX found on R4 (5769 MHz) and decoded live · [2026-12-04-first-light.md](experiments/2026-12-04-first-light.md)
- 2026-12-04 · gain · adopted · front end compresses past an I/Q magnitude of about 1100 (noise 0.2-0.4 levels at 6-12 dB, 7-8 at 18-30 dB on a desk VTX); chip AGC hunts (6,004 click lines in 2 s); host AGC in wvrx-iq holds rms 450-900 and settled at 8-10 dB · [2026-12-04-analog-picture.md](experiments/2026-12-04-analog-picture.md)
- 2026-12-04 · analog · rejected · p4vrx-style luma notch at fsc with a comb on demodulated chroma: skin rippled at about 2.5 MHz from chroma sidebands passing the notch · [2026-12-04-analog-picture.md](experiments/2026-12-04-analog-picture.md)
- 2026-12-04 · analog · adopted · composite line comb (chroma from half the difference with the previous line, luma as composite less its ±1.3 MHz band), click hold, TNR at 3 x measured noise (a fixed 8-level floor left trails), median deinterlace; 31 % of a core · [2026-12-04-analog-picture.md](experiments/2026-12-04-analog-picture.md)
- 2026-12-04 · analog · adopted · bands on bright skin came from the receiver's DC notch at its own centre (|z| dips 900 to 830 and scatters when the FM frequency crosses it); wvrx-iq now runs 40 MS/s with the centre 10 MHz above the carrier; wvrx-live 40 % and wvrx-iq about 40 % of a core · [2026-12-04-dc-notch-banding.md](experiments/2026-12-04-dc-notch-banding.md)
