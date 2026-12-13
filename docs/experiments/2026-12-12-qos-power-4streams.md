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

Follow-up, hub on external USB-C power (from 18:07), four streams at interactive, 40 s per wvrx-live build:

| wvrx-live build | Restarts per stream in 40 s | Drops per stream | wvrx-live per stream |
|---|---|---|---|
| kxuz (20 MS/s video, one thread) | 0 | 87 to 93/s, backlog at the 100 ms cap | 0.93 core |
| rqpo (10 MS/s) | 0 to 3 | 0 | 0.57 core |
| oykt (fused NCO) | 2 to 6 | 0 | 0.45 core |
| mwor (two threads) | 1 | 0 | 0.45 core |

- External power takes the current build from 20 to 23 restarts per 40 s to 1, so the hub's supply caused most of them. The builds don't differ beyond run-to-run spread.
- kxuz no longer kept up with four streams (0.93 of a core each, against 0.62 this afternoon); the Mac had a load average near 9 from other work, so this run doesn't say why.

## Verdict

Interactive stays the default. The hub needs its external supply with four adapters: without it, stream restarts cost more than any QoS choice.

## Next

Retry utility and background on the powered hub, with wvrx-iq at a higher class than wvrx-live.
