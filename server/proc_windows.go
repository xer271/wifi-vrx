package main

import (
	"os"
	"os/exec"
	"strconv"
	"syscall"
)

// terminate stops a child. Windows has no SIGTERM for console programs started without a console of their own,
// so it is killed; the children keep no state that a kill loses, and Windows releases the adapter's USB handle.
func terminate(p *os.Process) error { return p.Kill() }

// passFieldStream lets c inherit w's handle and names it in WVRX_FIELD_HANDLE: Windows passes no descriptors past
// stderr.
func passFieldStream(c *exec.Cmd, w *os.File) {
	if c.SysProcAttr == nil {
		c.SysProcAttr = &syscall.SysProcAttr{}
	}
	c.SysProcAttr.AdditionalInheritedHandles = append(c.SysProcAttr.AdditionalInheritedHandles, syscall.Handle(w.Fd()))
	c.Env = append(c.Env, "WVRX_FIELD_HANDLE="+strconv.FormatUint(uint64(w.Fd()), 10))
}
