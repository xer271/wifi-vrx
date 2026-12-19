# 2026-12-19: riding over USB stalls up to 200 ms

## Question

Two adapters restarted together about 5 times a minute each while recording, each time on a deadline fault 70 to 76 ms after due. Can wvrx-iq drop the banks a stall of that size costs and go on, instead of restarting, while still restarting an adapter that keeps losing banks?

## Setup

- Commit: this one, on field-video. wifi-sdr at 66a78e5 with `patches/wifi-sdr-macos.patch`.
- Adapters: two RTL8812BU at 20 MS/s, analog, R1 and R8, the bench VTX on R1.
- Load on the Mac: iStat Menus running, fileproviderd (iCloud Drive) at 95 to 104 % of a core, a full `go test -race` run and a 3-receiver decoder replay for part of the time.

## Method

Read each receiver's `iq.restarts` from `GET /api/receivers` before and after a quiet interval, with the extra load on and off. Then raised the late-run limit from 50 ms to a `--max-stall` flag (default 200 ms) and let one stall a second, up to that limit, fall outside the tenth-of-a-second loss window (`LossBudget` in the patch). wvrx-iq logs every stall of 10 ms or more as `{"ev":"stall","t_ms","stalls","ms","banks"}` and counts `stalls` and `stall_ms` in its status line. wvrx-live caps a gap's fill at 250 ms of flat signal instead of 1 s. `rake iq:test` checks the budget with synthetic losses; the adapters were in use, so the new build has not streamed from hardware yet.

## Results

- Restarts per receiver: about 5.4 a minute over 16 minutes with the extra load (87 and 84 since start); 1.3 a minute over 90 s with it stopped (2 each); 0.33 a minute over 3 minutes after the server restarted with iStat Menus paused (1 each).
- The faults in the log: `deadline: bank 483 ended 69956.6 us after due` and `bank 485 ended 75907.4 us after due`, both adapters in the same millisecond. At 409.6 µs a bank, 70 ms is about 171 late banks, past the old limit of 122.
- `loss-budget-test`, at 2441 banks a second: one 70 ms stall, one 200 ms stall, and a 200 ms stall with 4 % more lost all pass; 14 % lost steadily, two 150 ms stalls in one second, and a 200 ms stall against a 50 ms budget restart.
- rx1's field output had filled 216,514,560 samples (21.7 s at 10 MS/s) in 16 minutes, in fills of up to 1 s each.

## Verdict

Open until it streams from hardware. The faults seen were all under 200 ms, so each would have been a logged stall with about 70 ms of filled fields instead of a restart.

## Next

Run the new wvrx-iq on the two adapters for 10 minutes with iStat Menus quit and count `ev: stall` lines against `ev: restart`.
