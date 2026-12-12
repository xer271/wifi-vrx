# 2026-12-12: wvrx-live on two threads

## Question

With video at 10 MS/s, one analog stream still dropped 7 % at background QoS (efficiency cores only), because it needs more than one E-core. Does splitting wvrx-live into a front end (read, DC, NCO, discriminator) and a back end (video, chroma, digital video, output) let it keep up there?

## Setup

- Commit: this one. Suggested by the GPU/power bench (its RESULTS.md, in a scratch folder outside the repo: E-cores use 4 to 5 times less energy than P-cores).
- Live: one adapter on R8 (bench camera), `wvrx-server -qos background|interactive -channels R8`, 60 s of steady state after 30 s. Replay: `r8-15.aviq` and C5 capture 191225.

## Method

The front end sends each AVIQ frame, mixed and demodulated, over a 32-block channel (about 13 ms at 20 MS/s) and gets the buffers back for reuse. The back end tells it by a flag when digital video is showing, so it skips the discriminator then.

## Results

- Output: byte-identical frames to the one-thread build on `r8-2.1.aviq`. Digital video from 20 MS/s still decodes 55 frames a second.
- Replay, 15 s of signal: user CPU 4.0 s before, 4.2 s after (5 % for the hand-off); wall time 2.9 s.
- Live, background QoS: 0 drops (701/s before), wvrx-live 0.82 of a core over both threads, ring backlog up to 13.5 ms.
- Live, interactive QoS: 0 drops, wvrx-live 0.28 of a core, backlog 0.4 ms.
- wvrx-iq restarted its stream 3 times in the background run; the cause is not yet known.

## Verdict

Adopted. One analog stream now runs live on efficiency cores. The default stays interactive until four streams and the restarts are checked at background, and energy is measured.

## Next

Four streams at background QoS, with powermetrics, against interactive.
