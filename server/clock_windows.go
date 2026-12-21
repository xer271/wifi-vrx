package main

import (
	"unsafe"

	"golang.org/x/sys/windows"
)

var (
	kernel32 = windows.NewLazySystemDLL("kernel32.dll")
	qpc      = kernel32.NewProc("QueryPerformanceCounter")
	qpf      = kernel32.NewProc("QueryPerformanceFrequency")
)

// hostNowUS is the clock wvrx-iq stamps banks with on Windows: QueryPerformanceCounter in µs, as wvrx-iq and
// wvrx-live read it.
func hostNowUS() uint64 {
	var c, f int64
	if r, _, _ := qpc.Call(uintptr(unsafe.Pointer(&c))); r == 0 {
		return 0
	}
	if r, _, _ := qpf.Call(uintptr(unsafe.Pointer(&f))); r == 0 || f <= 0 {
		return 0
	}
	return uint64(c/f)*1_000_000 + uint64(c%f)*1_000_000/uint64(f)
}
