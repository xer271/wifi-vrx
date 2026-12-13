# 2026-12-12: stream restarts on the powered hub

## Question

On the externally powered hub, four streams still restart up to 9 times per 40 s each. What causes the restarts, and do they hit the adapters together?

## Setup

- Commit: this one. wvrx-iq now logs every restart as `{"ev":"restart","t_ms":...,"restarts":N,"why":...}` on stderr (checked every 20 ms), which the server writes to its log.
- Four Wi-Fi adapters on the powered 4-port hub (bus 0, ports 2.1 to 2.4), R8, 20 MS/s.

## Method

Ran the server (four full pipelines) for about 4 minutes, then four bare wvrx-iq processes writing to /dev/null for 2 minutes, with no decoders, and lined up every restart by wall-clock time.

## Results

- Restarts come in bursts that hit all four adapters within 1 to 50 ms of each other: with the server at 18:43:06.5, 18:44:08.4, 18:44:44.2, 18:45:06.3, 18:45:08.6, 18:45:44.5 and 18:46:33.5; bare wvrx-iq at 18:47:12.5, 18:48:00.6 and 18:48:38.3. Bursts came every 20 to 60 s.
- Two kinds of fault start a burst: `deadline` (a bank finished shipping 0.4 to 105 ms after the chip's other buffer needed it, so its data was overwritten) and `framing` (a bulk-IN transfer of 16376 bytes of zeros, or a short one).
- After the first fault, the others often fail again on their first banks back by 410 to 456 µs, just over the 409.6 µs bank period: one adapter's restart (control transfers on the shared hub) holds up the others' bulk-IN long enough to trip them.
- Bare wvrx-iq bursts just the same, so the decoders and their CPU load are not the cause. The system log shows nothing new in the bursts' seconds.

## Verdict

A stall shared by every adapter on the hub, either in the hub or in the Mac's USB host path, sets off each burst. Restarts then cascade between adapters on the same hub. Not caused by wvrx-live, the QoS class or (now) power.

## Next

Move one adapter to a Mac port: if it stops joining the bursts, the hub is the cause. A gentler recovery than a full stream restart could break the cascade (in wifi-sdr, so a patch).
