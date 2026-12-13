# 2026-12-12: power per QoS class, four analog streams

## Question

With video at 10 MS/s, the fused NCO and wvrx-live on two threads, what does each QoS class cost in watts on four live analog streams, and which ones keep up?

## Setup

- Commits up to mwor. Four Wi-Fi adapters on the 4-port hub (bus 0), all on R8 with the bench camera, 20 MS/s.
- `wvrx-server -qos CLASS -channels R8,R8,R8,R8`, 20 s to settle, then 40 s measured. Nathan ran `sudo powermetrics --samplers cpu_power -i 5000`, filtered to cluster residency and CPU power, into `/tmp/wvrx-power.txt`. The five-second samples line up with the runs by the dips at each server restart.

## Method

Mean CPU power over the eight samples inside each measured window. Drops and restarts from wvrx-iq's status, CPU from `ps`. Idle with the pipeline stopped: 0.2 to 0.5 W.

## Results

| QoS | CPU power | wvrx-live / wvrx-iq cores | Drops per stream | Backlog | Stream restarts per 40 s |
|---|---|---|---|---|---|
| interactive | 11.0 W | 1.62 / 1.25 | 0 to 14/s | 1 to 19 ms | 20 to 23 |
| default | 10.7 W | 1.76 / 1.32 | 0 to 14/s | 1 to 4 ms | 10 |
| utility | 8.5 W | 2.87 / 1.21 | 6/s | 37 to 43 ms | 1 |
| background | 7.4 W | 2.97 / 1.30 | 31 to 45/s | at the 100 ms cap | 3 to 7 |

- Background (efficiency cores only) saves a third of the power but can't hold four streams: wvrx-live and wvrx-iq need about 4.3 E-cores between them. One stream alone kept up ([2026-12-12-live-two-threads.md](2026-12-12-live-two-threads.md)).
- Utility saves 23 % for a steady 6 drops a second per stream (about 0.5 % of banks) and 40 ms of backlog.
- At interactive and default, wvrx-iq restarted its streams 10 to 23 times in 40 s, which is where their drops come from. The same four adapters ran clean at 20 MS/s earlier today, so this is new and not yet explained; the restarts fall as the class gets lower.

## Verdict

Interactive stays the default. The stream restarts come first: they cost more than any QoS choice.

## Next

Find why wvrx-iq restarts at the higher classes on four streams. Then retry utility, and background with wvrx-iq at a higher class than wvrx-live.
