# 2026-12-19: where a receiver's CPU goes, and which hardware tricks are worth it

## Question

For the usual load (four analog receivers, two of them for lap timing and DVR, one or two digital), where do the CPU seconds go, which cheap changes cut them, and which hardware options (AMX through Accelerate, Metal, merging processes, a lower adapter rate, encoder settings, efficiency cores) are worth building?

## Setup

- Commit: this one, release build, on an M4 (mains power, otherwise idle).
- Analog: C5 capture iq-R8-20261118-191917 (NTSC), played by `wvrx-iq-replay --half --loop` at 20 MS/s. Digital: Wi-Fi adapter capture aviq-R6-20261216-190416-o0 at 40 MS/s.
- Each chain as the server runs it: `wvrx-iq-replay | wvrx-live | ffmpeg` with the server's VideoToolbox flags (`-vf format=nv12 -c:v h264_videotoolbox -realtime 1 -prio_speed 1 ... -b:v 6M -g 60 -bf 0`), output to a file or /dev/null instead of RTSP. 20 s of signal per run, CPU from `/usr/bin/time`, the VideoToolbox encoder service from `ps`, hot spots from `sample` (10 s).
- No adapters or boards opened. `powermetrics` needs a password here, so there are no watts in this note; costs are in CPU.
- Scripts (`chains.sh`, the AMX benchmark `amx/bench.c`) stayed in a scratch folder outside the repo.

## Results

Per stream, % of one core:

| part | analog | digital |
| --- | --- | --- |
| wvrx-live | 28.5 (one stream), 29.8 to 31.0 (four at once) | 97.2 to 99.2 |
| ffmpeg (VideoToolbox) | 2.5 to 3.8 | 2.8 to 3.0 |
| VTEncoderXPCService | about 1.6 | not measured |
| the pipe into wvrx-live (80 MB/s) | 1.7 writer + 1.8 reader system time | twice that at 160 MB/s |
| wvrx-iq (adapter, not run) | 26 (2026-12-05) | not measured |

Four analog chains at once: 0 drops, 60 fields a second each.

Where wvrx-live's busy time goes (`sample`):

- Analog: line sync and sampling 28 %, FM front end (DC, NCO, halfband, discriminator, low-pass) 22 %, picture scaling to 1280x720 13 %, colour 21 % (comb 11, decimate 8, FIR 2), TNR and deinterlace 5 %.
- Digital: 40 to 27 MS/s resampler 25 %, block codec 23 % (rows 16, magnitudes 5, IDCT 2), doubts and noise (medians, sorts, variance table) 15 %, equalise 6 %, picture conversion and scaling 8 %, FFT 3 %.

Efficiency cores (`WVRX_QOS`): two analog chains at `utility` still ran on performance cores on an idle Mac (31 % each). At `background` they ran on efficiency cores at 82 to 83 % of a core each, with 0 drops and 60 fields a second.

Encoder: the same chain at 30 fps (`-r 30`) took ffmpeg 2.1 % against 2.7 %. Feeding VideoToolbox yuv420p instead of nv12 cost more (5.2 %).

AMX: the digital resampler is a 27/40 polyphase filter, 32 taps per phase. Written as matrix products (blocks of 40 input samples against a 72 x 27 banded tap matrix, two `cblas_sgemm` per component), Accelerate runs a second of 40 MS/s in 33 to 39 ms against 157 to 169 ms for an eight-accumulator FMA loop in C, 4.7x, with outputs within 3.3e-6.

Tried and reverted: horizontal-first picture scaling with fixed-point colour conversion. The scaler alone was 20 % faster on analog pictures and bit-exact, but wvrx-live's CPU did not change measurably (28.2 to 28.8 % analog, 98.9 to 99.2 % digital).

## Hardware options, ranked

Estimates are from the numbers above; none of these is built yet.

1. Efficiency cores for the two lap-timing receivers. They need no live view latency, and at `background` QoS two analog chains keep up on E-cores with 0 drops. Needs a per-receiver QoS in the server (today `-qos` is global). Energy is unmeasured: E-cores do the same work at a fraction of a P-core's energy, but on 2026-12-12 four streams at `background` drew 7.4 W against 6.8 W at `interactive` while dropping 21 fields a second, so measure with `sudo powermetrics --samplers cpu_power` before relying on it. Two streams, not four, is the case that fits.
2. Accelerate (AMX) for the digital resampler: about 18 to 20 points of a core per digital stream (25 % of a ~97 % chain, cut 4.7x). Medium effort: an FFI to `cblas_sgemm` behind `cfg(target_os = "macos")`, the NEON loop kept for Linux, and the stream decoder's block alignment. Agreement checked by `rake check`.
3. Concealment: `WVRX_CONCEAL=bin` saves 14 to 22 points of a core per digital stream against the default damage mode ([2026-12-19-doubt-conceal.md](2026-12-19-doubt-conceal.md)). A DVR-only digital receiver could use it.
4. vDSP for the analog FIRs: little to gain. The halfband (23 taps) and 4.6 MHz low-pass (25 taps, every second sample) are short and already vectorised; the whole FM front end is 22 % of 28.5 %, about 6 points. The rest of the analog chain is sequential (sync, line clock) or per-pixel work that BLAS doesn't fit.
5. A shared-memory ring between wvrx-iq and wvrx-live instead of the pipe: about 3.5 points per analog stream (7 at 40 MS/s), the system time measured above. Merging the two processes is not an option, since wvrx-iq links GPL-2.0 code and wvrx-live is MIT. wvrx-iq's own 26 % is likely USB transfers and unpacking rather than the pipe, which costs it under 2 %; that needs a profile with an adapter.
6. Encoder settings for DVR-only receivers: ffmpeg and the encoder service take about 4 to 5 points per stream; 30 fps saves under 1. The media engine's power is not visible in CPU time. Not worth a separate path.
7. Metal: no. The work arrives in about 1 ms chunks (20,000 to 40,000 samples), a command buffer costs tens of µs to submit and wait for, and the parts that would move (FIR, resampler, FFT) are the ones AMX already speeds up 4.7x on the CPU without waking the GPU. The stateful stages (timing, sync, line clock, codec) stay on the CPU either way. It would only pay batching all receivers into blocks of 10 ms or more, at the cost of latency.
8. A lower adapter rate for analog (10 MS/s): not viable. FM video needs about ±6 MHz around the carrier, and the carrier already sits 4 to 7 MHz off the adapter's centre to keep it off the DC notch; 10 MS/s keeps ±5 MHz.

## Verdict

Measured, nothing adopted in code. For the lap-timing pair, per-receiver background QoS is the cheapest change to try, once watts are measured. For digital, the AMX resampler is the largest CPU win available.

## Next

Measure watts with `powermetrics` for two analog chains at interactive and background. Build the AMX resampler. Profile wvrx-iq with an adapter to see what its 26 % is.
