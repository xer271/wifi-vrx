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

A stall shared by every adapter sets off each burst. It reaches an adapter on a separate USB controller too (see the follow-up), so it is on the Mac's side, not the hub's. Restarts then cascade between adapters on the same hub. Not caused by wvrx-live, the QoS class or (now) power.

## Next

Find what stalls both controllers at once (a kernel trace across a burst). A gentler recovery than a full stream restart could break the cascade (in wifi-sdr, so a patch).

Follow-up, one adapter moved to a Mac port (bus 1, its own XHCI controller, `AppleT8132USBXHCI@01000000`), three still on the powered hub (bus 0), the server running, 21:45:28 to 21:48:35:

- The adapter on the Mac port joins the bursts at the same moment as the hub's, within 1 to 50 ms: 21:45:08.0, 21:45:14.3, 21:45:36.6, 21:46:01.9, 21:48:00.2, 21:48:29.2 and 21:48:34.7.
- For about 2 minutes after the re-plug, bursts came every 1 to 6 s (Nathan had just moved the adapter); then every 20 to 45 s, 1 to 2 restarts per adapter per 40 s, like the earlier powered runs and unlike the bus-powered 20 or more.
- Nothing else is on USB: four adapters, the hub and the two controllers.

So the hub is not the cause: two separate USB controllers stall together, which points at the Mac itself (kernel, interrupts or power management), not at either bus.

Follow-up, a 40 s System Trace (xctrace) with the server running, 22:17:51 to 22:18:34. The trace's own load made bursts more frequent (every 1 to 4 s), so it describes a loaded Mac rather than the untraced pattern.

- At three bursts (11.57 s, 18.16 s, 20.81 s into the trace) wvrx-iq's threads sat Preempted or Runnable for 5 to 22 ms in the 150 ms before the fault; a bank is 0.41 ms, so that is enough for a deadline fault.
- Quiet moments show waits of up to 8 ms without a fault, so waiting alone does not mark a burst, and the named preempters are the USB driver threads (`AppleT8132USBXHCI@00000000`, `@01000000`, hub ports) at burst and quiet times alike. `VM_pageout_scan` appears in one burst: the disk was nearly full.
- The hang table shows iStat Menus' menu bar hanging for 1.8 s across the burst at 2.16 s, and four times more; it polls hardware sensors and is a suspect worth testing by quitting it.

The trace does not name a cause. Every wait it shows is under 25 ms, which the 50 ms late-bank tolerance in wvrx-iq rides out without a restart.

Follow-up, 2026-12-13: iStat Menus and a gentler recovery. Four adapters (one on a Mac port, three on the powered hub), R8 carrying the bench camera, 10 minutes per run with the server running:

| Run | wvrx-iq | iStat Menus | Restarts per adapter | Per 40 s | Bursts of 3 or more | Signal lost |
|---|---|---|---|---|---|---|
| 19:54 | late banks tolerated | running | 55 to 65 | 3.7 to 4.3 | 49 | 1.42 to 1.59 s/min |
| 20:07 | late banks tolerated | menus off, app running | 16 to 22 | 1.1 to 1.5 | 16 | 0.36 to 0.49 s/min |
| 20:18 | late banks tolerated | quit | 10 to 12 | 0.7 to 0.8 | 6 | 0.28 to 0.31 s/min |
| 20:33 | + resync on framing | quit | 6 to 7 on the hub, 0 on the Mac port | 0.4 to 0.5 | 6 | 0.21 s/min; Mac port 9.4 s/min |
| 20:49 | + restart after 10 % lost in 1 s | quit | 6 to 7 | 0.4 to 0.5 | 6 | 0.19 to 0.21 s/min |

- iStat Menus causes most of the bursts: quitting it cut restarts by 5 times. iCloud was syncing in every run (fileproviderd busiest, 40 to 110 % of a core, in the 20:18 one), so that is not what fell.
- Late banks: a bank that ends late is dropped and the stream goes on, unless late banks run for 50 ms (122 banks). That alone turned every deadline restart into a framing restart on the next bank, because the chip also drops packets while it is behind.
- Resync: on a framing fault, wvrx-iq skips to the next trailer and takes the bank number from it. With that, an adapter on a Mac port went on dropping banks for minutes instead of restarting (0 restarts, 15 % of its banks lost), hence the last rule: more than a tenth of a second's banks lost within one second restarts the stream. wvrx-iq counts the dropped banks as drops and marks the gap for wvrx-live.
- The restarts left are 21 framing and 6 deadline faults in 27, still often several adapters at once.

Verdict: adopted. Quit iStat Menus (or anything that polls SMC sensors) on the receiver Mac. The recovery lowers restarts a further 40 % and costs nothing when nothing is late.
