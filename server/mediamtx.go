package main

import (
	"context"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"syscall"
	"time"
)

// mediamtx takes each receiver's H.264 over RTSP and serves it again: RTSP for OBS and other players, WebRTC for
// the web page.
func startMediaMTX(ctx context.Context, bin string, rtspPort, webrtcPort int) (*exec.Cmd, error) {
	dir, err := os.MkdirTemp("", "wvrx-mediamtx")
	if err != nil {
		return nil, err
	}
	conf := filepath.Join(dir, "mediamtx.yml")
	yml := fmt.Sprintf(`logLevel: warn
api: no
rtmp: no
hls: no
srt: no
moq: no
rtsp: yes
rtspAddress: :%d
rtspTransports: [tcp]
webrtc: yes
webrtcAddress: :%d
paths:
  all_others:
`, rtspPort, webrtcPort)
	if err := os.WriteFile(conf, []byte(yml), 0o644); err != nil {
		return nil, err
	}
	cmd := exec.CommandContext(ctx, bin, conf)
	cmd.Dir = dir
	cmd.Stdout, cmd.Stderr = os.Stderr, os.Stderr
	cmd.Cancel = func() error { return cmd.Process.Signal(syscall.SIGTERM) }
	cmd.WaitDelay = 3 * time.Second
	if err := cmd.Start(); err != nil {
		return nil, fmt.Errorf("mediamtx: %v (brew bundle installs it)", err)
	}
	return cmd, nil
}
