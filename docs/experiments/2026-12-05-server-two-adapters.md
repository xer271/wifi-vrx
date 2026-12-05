# 2026-12-05: control server on two adapters

## Question

Does `wvrx-server` bring up real adapters from cold, stream them over RTSP, and retune them through the API?

## Setup

- Commit: tzwv (`wvrx-iq: exec a fresh process for the USB 3 request ...`)
- Adapters: two T3U on the M4 MacBook Air, cold-plugged at USB 2 (bus 1 ports 1.1 and 1.2), automatic gain (48 dB)
- Signal: the bench VTX on R8

## Method

`target/wvrx-server -channels R8,R1`, then the API (`GET /api/receivers`, `PUT .../rx2/channel {"channel":"R8"}`) and one frame from each RTSP stream with ffmpeg. The web page was tested only in fake mode.

## Results

- The first run switched adapter 1-1.1 to USB 3 by hand but `wvrx-iq --usb3` from the server failed: macOS aborted the forked request child ("The process has forked and you cannot use this CoreFoundation functionality safely"), because libusb in the parent had already used CoreFoundation. Exec'ing a fresh wvrx-iq for the request fixed it.
- The second adapter's request then hung: the device switched (it reappeared at 1-2.2) but the child never answered, deadlocked in `libusb_exit`, and the parent's read blocked for good. wvrx-iq now waits 5 s and counts the adapter leaving its USB 2 address as success.
- With both at USB 3, both pipelines opened within 2 s of start. rx1 on R8 locked; rx2 on R1 (no transmitter) showed snow. The API retune moved rx2 to R8 with no restart.
- Both RTSP streams served frames ([image](img/2026-12-05-server-two-adapters.jpg): rx1 left, rx2 right after retune). rx2 got a much weaker picture than rx1 from the same VTX (not locked, noise 97 against 38), with the adapters side by side.

## Verdict

Adopted: the server runs real adapters end to end. A later cold start with both adapters replugged (Nathan, same day) switched both to USB 3 from inside the server and streamed both.

## Next

Compare the two adapters on the same channel, swapped, to see whether rx2's weak picture is the adapter or its position.
