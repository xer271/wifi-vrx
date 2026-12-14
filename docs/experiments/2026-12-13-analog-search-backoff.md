# 2026-12-13: back off the analog standard search on an empty channel

## Question

Why does wvrx-live use more than a core on a channel with no video, and can the no-signal search cost less without slowing lock?

## Setup

- Commit: this one, against wxpw
- Adapters: four T4U (RTL8812BU) at USB 3, 20 MS/s; one on a Mac port, three on the powered hub; iStat Menus quit
- Signal: bench camera VTX on R8 (rx4); R1, R3 and R6 empty

## Method

The server ran all four for 10 minutes before and after the change, with wvrx-live's own `cpu` field read once a minute from `/api/receivers` and the backlog-cap drops counted from wvrx-iq. Time to lock: five times, rx4 was tuned to R1 for 4 s and back to R8 through `PUT /api/receivers/rx4/channel`, and the API polled every 50 ms until it reported analog and locked.

While lost, the video decoder re-ran the standard and polarity detection every 4 ms over the last 8 ms of samples (two signs, a sort of a quarter of them and an edge scan of all of them). Now each detection that finds nothing doubles the wait before the next, up to 64 ms, and the wait goes back to 4 ms as soon as a detection or an hsync succeeds.

## Results

| | Before | After |
|---|---|---|
| wvrx-live CPU, empty channel | 1.09 to 1.19 cores | 0.56 to 0.70 cores |
| wvrx-live CPU, R8 locked | 0.73 to 0.77 cores | 0.49 to 0.68 cores |
| Banks dropped by the 100 ms backlog cap, per adapter in 10 min | 36,000 to 152,000 (empty), 1,000 to 1,400 (R8) | 560 to 670 (empty), 200 (R8) |
| Time to lock on R8 | 0.44 to 1.02 s, median 1.00 s | 0.57 to 1.01 s, median 0.97 s |

Lock times are bounded by the API's once-a-second status, so they say only that lock is no slower than a status tick. The locked stream's CPU fell too because the four streams no longer compete for cores.

## Verdict

Adopted. An empty channel now costs about what a locked one does, and wvrx-live keeps up, so the backlog cap no longer throws IQ away.

## Next

Time to lock measured on wvrx-live's own output rather than the API, if it ever matters.
