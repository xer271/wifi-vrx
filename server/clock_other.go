//go:build !darwin && !windows

package main

import "golang.org/x/sys/unix"

// hostNowUS is the clock wvrx-iq stamps banks with on Linux.
func hostNowUS() uint64 {
	var ts unix.Timespec
	if err := unix.ClockGettime(unix.CLOCK_MONOTONIC_RAW, &ts); err != nil {
		return 0
	}
	return uint64(ts.Nano() / 1000)
}
