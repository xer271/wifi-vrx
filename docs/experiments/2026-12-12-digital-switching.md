# 2026-12-12: live digital video, detection and switching on replay

## Question

Can one receiver pipeline show analog or digital video, find which is on the channel by itself, switch wvrx-iq between 20 and 40 MS/s, and keep one steady stream for ffmpeg, before a digital video VTX is on air?

## Setup

- Commit: this one.
- Signal: C5 captures iq-R8-20261118-191917 (NTSC analog) and iq-R8-20261118-191442 (digital video 720p60), 40 MS/s, alternated every 8 s by `wvrx-iq-replay --switch 8`, started at 20 MS/s (`--half`) and switched by `mode digital|analog` on its stdin as wvrx-iq would be.
- Server: `wvrx-server -fake 4 -replay ...` on alternate ports, mediamtx's WebRTC UDP moved off the running server's.

## Method

Watch `/api/receivers` every 2 s and the web page, with four receivers and the default budget of two at 40 MS/s on one bus; then two receivers with `--snr 6 --cfo 40000`.

## Results

- Analog phase: all four `analog` at 20 MS/s, 60 fields/s, 0.39 to 0.42 of a core each (in-process decode time).
- Digital video phase: detector scores 14.7 to 15.8; two receivers granted 40 MS/s within about 2 s of the capture changing and showing 720p60 at 50 to 53 frames/s, 0.80 to 0.92 of a core each. The other two stayed at 20 MS/s with "no room" on the card and snow.
- Back to analog: the digital video decoder lost its frames, wvrx-live asked for analog within 2 s, and all four relocked.
- At 6 dB SNR and a 40 kHz carrier offset: digital video detected (15.0, 15.2) and decoded at 31 to 34 frames/s; the analog capture did not lock at that SNR (scores 2.2 to 2.9, no false digital video).
- One 1280x720 yuv420p 60 fps stream throughout; ffmpeg never restarted.

## Verdict

Adopted. Untested: the Wi-Fi adapter's own digital video signal, its best centre offset and gain level (flags `-digital-offset`, `-digital-level`), and 40 MS/s on several adapters on one hub.

## Next

With a VTX on air: sweep `-digital-offset` (0, ±2, ±5 MHz) and `-digital-level`, and measure 40 MS/s USB restarts and drops with two and four adapters on the hub.
