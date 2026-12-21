//go:build !windows

package main

import (
	"os"
	"os/exec"
	"strconv"
	"syscall"
)

// terminate asks a child to stop; it has WaitDelay to do so before it is killed.
func terminate(p *os.Process) error { return p.Signal(syscall.SIGTERM) }

// passFieldStream hands w to c as file descriptor 3 and names it in WVRX_FIELD_FD.
func passFieldStream(c *exec.Cmd, w *os.File) {
	c.ExtraFiles = append(c.ExtraFiles, w)
	c.Env = append(c.Env, "WVRX_FIELD_FD="+strconv.Itoa(2+len(c.ExtraFiles)))
}

// drawtextFont is empty: ffmpeg's drawtext finds a font through fontconfig.
func drawtextFont() string { return "" }

// killChildrenOnExit does nothing here: children get SIGTERM on a clean exit.
func killChildrenOnExit() {}
