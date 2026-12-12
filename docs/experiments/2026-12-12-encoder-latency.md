# 2026-12-12: encoder latency to the browser

## Question

How much of the delay from wvrx-live's output to the WebRTC view do the encoder, mediamtx and the browser add, and what can be cut?

## Setup

- Commit: this one. mediamtx from `wvrx-server -fake 1` on alternate ports.
- Source: a script writing 1280x720 yuv420p at 60 fps to ffmpeg's stdin, each frame carrying the wall-clock milliseconds as 32 black and white bars, encoded with the server's ffmpeg arguments and published as RTSP path `lat`.

## Method

Decode the bars on the far side and subtract them from the clock, over 240 to 300 frames:

- ffmpeg reading RTSP from mediamtx (`-fflags nobuffer -flags low_delay -threads 1`) into a script.
- A local encoder-to-decoder pipe with no network (`-flush_packets 1 -f h264 -`).
- The in-app browser on mediamtx's WebRTC page, drawing the video to a canvas as fast as the page allows and stamping each new frame. This is when the frame reaches the page, before the display's own vsync.

## Results

| Path | Median | p90 |
|---|---|---|
| ffmpeg rawvideo passthrough (no encoder) | 18 ms | 22 ms |
| VT encode, server's flags, pipe | 136 ms | 138 ms |
| + `-prio_speed 1` | 119 ms | 121 ms |
| + `-flags +low_delay` | 41 ms | 44 ms |
| `-max_ref_frames 1` or `-constant_bit_rate 1` instead of low_delay | 119 to 120 ms | 122 to 123 ms |
| libx264 ultrafast zerolatency, for comparison | 36 ms | 39 ms |
| mediamtx RTSP reader, server's flags | 135 ms | 138 ms |
| mediamtx RTSP reader, + low_delay and prio_speed | 39 ms | 42 ms |
| browser WebRTC, server's flags | 130 ms | 133 ms |
| browser WebRTC, + low_delay and prio_speed | 30 ms | 32 ms |

- Browser stats: jitter buffer 7.7 ms per frame (target 11 ms), decode 1.3 ms, 60 fps, no drops. Setting `jitterBufferTarget = 0` changed nothing.

## Verdict

Adopted: `-prio_speed 1 -flags +low_delay` on h264_videotoolbox (VideoToolbox's low-latency rate control). It cuts 100 ms from wvrx-live's output to the browser, leaving 30 ms. The jitter buffer is not worth changing.

## Next

Glass to glass with the bench camera filming the latency clock, to add the radio, USB and wvrx-live's own delay.

## Follow-up: real analog through the whole server

- With `WVRX_STAMP=1`, replaying the Wi-Fi adapter's own R8 recording through `wvrx-server -replay` (wvrx-iq-replay, wvrx-live, ffmpeg with the new flags, mediamtx), the browser sees wvrx-live's frames 34 to 35 ms median after they are written (p90 36 ms over 235 frames).
- wvrx-live's `wait_ms` (picture ready to frame out, on the 60 fps tick): 3 to 9 ms. Writing each new picture at once and having ffmpeg stamp frames by arrival (`-use_wallclock_as_timestamps 1`, `-fps_mode passthrough`) took this to 0.2 ms, but raised the browser's share from 30 to 37 ms with the same test stream, so it gained nothing and is not adopted.

Live on R8 after these changes: ring backlog 0.4 to 1.6 ms, field ready to frame written 4 to 11 ms, frame written to browser 43 to 46 ms (median of three 4 s runs). Glass to glass from Nathan's photo of the latency clock: 83 ms (clock 48.007 against 47.924, 5 frames at 60 Hz), down from about 133 ms.
