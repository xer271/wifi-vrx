package main

import (
	"log"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"unsafe"

	"golang.org/x/sys/windows"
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

// drawtextFont names Arial for the test pattern's label: ffmpeg's drawtext crashes on Windows without a font file,
// since no fontconfig setup comes with it.
func drawtextFont() string {
	root := os.Getenv("WINDIR")
	if root == "" {
		root = `C:\Windows`
	}
	f := filepath.ToSlash(filepath.Join(root, "Fonts", "arial.ttf"))
	return ":fontfile='" + strings.ReplaceAll(f, ":", `\:`) + "'"
}

// killChildrenOnExit puts the server in a job that kills every process in it when the server's last handle closes,
// so a killed or crashed server takes wvrx-iq, wvrx-live, ffmpeg and mediamtx with it instead of leaving them
// holding the adapters and ports.
func killChildrenOnExit() {
	job, err := windows.CreateJobObject(nil, nil)
	if err != nil {
		log.Printf("job object: %v", err)
		return
	}
	info := windows.JOBOBJECT_EXTENDED_LIMIT_INFORMATION{}
	info.BasicLimitInformation.LimitFlags = windows.JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
	if _, err := windows.SetInformationJobObject(job, windows.JobObjectExtendedLimitInformation,
		uintptr(unsafe.Pointer(&info)), uint32(unsafe.Sizeof(info))); err != nil {
		log.Printf("job object: %v", err)
		return
	}
	if err := windows.AssignProcessToJobObject(job, windows.CurrentProcess()); err != nil {
		log.Printf("job object: %v", err)
	}
	// The handle stays open for the life of the process on purpose.
}
