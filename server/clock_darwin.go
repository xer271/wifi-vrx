package main

import "golang.org/x/sys/unix"

// hostNowUS is the clock wvrx-iq stamps banks with and the lap timer stamps video and RSSI with.
func hostNowUS() uint64 {
	var ts unix.Timespec
	if err := unix.ClockGettime(unix.CLOCK_UPTIME_RAW, &ts); err != nil {
		return 0
	}
	return uint64(ts.Nano() / 1000)
}
