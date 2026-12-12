package main

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"log"
	"math/rand/v2"
	"os"
	"os/exec"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"
)

type config struct {
	IQ, Live, FFmpeg string
	RTSPPort         int
	Bitrate          string
}

// The size of every receiver's stream, as wvrx-live writes it.
const videoWidth, videoHeight = 720, 480

// receiver is one adapter (or a fake) and the pipeline that turns it into an RTSP stream:
// wvrx-iq | wvrx-live | ffmpeg (VideoToolbox H.264) -> mediamtx.
type receiver struct {
	ID   string
	Bus  int
	Port string
	Fake bool

	// engine is the decoder in use: "analog", or "digital" once there is a live digital video decoder (fakes pretend).
	engine  string
	mu      sync.Mutex
	channel string
	state   string
	err     string
	since   time.Time
	iq      map[string]any
	live    map[string]any
	stdin   io.Writer
	restart chan struct{}
	stop    context.CancelFunc
}

type receiverJSON struct {
	ID      string         `json:"id"`
	Bus     int            `json:"bus,omitempty"`
	Port    string         `json:"port,omitempty"`
	Fake    bool           `json:"fake,omitempty"`
	Channel string         `json:"channel"`
	MHz     int            `json:"mhz"`
	State   string         `json:"state"`
	Mode    string         `json:"mode"`
	Error   string         `json:"error,omitempty"`
	Since   time.Time      `json:"since"`
	IQ      map[string]any `json:"iq,omitempty"`
	Live    map[string]any `json:"live,omitempty"`
}

func newReceiver(id string, bus int, port string, fake bool, channel string) *receiver {
	engine := "analog"
	if fake && strings.ContainsAny(id[len(id)-1:], "02468") {
		engine = "digital"
	}
	return &receiver{ID: id, Bus: bus, Port: port, Fake: fake, engine: engine, channel: channel, state: "starting", since: time.Now(), restart: make(chan struct{}, 1)}
}

func (r *receiver) snapshot() receiverJSON {
	r.mu.Lock()
	defer r.mu.Unlock()
	_, mhz, _ := channelMHz(r.channel)
	mode := "none"
	if locked, _ := r.live["locked"].(bool); r.state == "running" && locked {
		mode = r.engine
	}
	return receiverJSON{ID: r.ID, Bus: r.Bus, Port: r.Port, Fake: r.Fake, Channel: r.channel, MHz: mhz, State: r.state, Mode: mode, Error: r.err, Since: r.since, IQ: r.iq, Live: r.live}
}

func (r *receiver) setState(s, err string) {
	r.mu.Lock()
	defer r.mu.Unlock()
	if s != r.state {
		r.since = time.Now()
	}
	r.state, r.err = s, err
}

// setChannel retunes a running wvrx-iq through its stdin, with no restart; a fake restarts its test pattern.
func (r *receiver) setChannel(ch string) error {
	ch, _, err := channelMHz(ch)
	if err != nil {
		return err
	}
	r.mu.Lock()
	r.channel = ch
	w := r.stdin
	r.mu.Unlock()
	if r.Fake || w == nil {
		select {
		case r.restart <- struct{}{}:
		default:
		}
		return nil
	}
	_, err = fmt.Fprintf(w, "freq %s\n", ch)
	return err
}

// run keeps the pipeline going until ctx ends, restarting it with a growing pause when it fails.
func (r *receiver) run(ctx context.Context, cfg config) {
	ctx, r.stop = context.WithCancel(ctx)
	backoff := time.Second
	for ctx.Err() == nil {
		start := time.Now()
		var err error
		if r.Fake {
			err = r.runFake(ctx, cfg)
		} else {
			err = r.runAdapter(ctx, cfg)
		}
		if ctx.Err() != nil {
			break
		}
		if time.Since(start) > 10*time.Second {
			backoff = time.Second
		}
		msg := "pipeline ended"
		if err != nil {
			msg = err.Error()
		}
		log.Printf("%s: %s; restarting in %s", r.ID, msg, backoff)
		r.setState("restarting", msg)
		select {
		case <-ctx.Done():
		case <-time.After(backoff):
		case <-r.restart:
		}
		backoff = min(2*backoff, 10*time.Second)
	}
	r.setState("stopped", "")
}

func (r *receiver) halt() {
	if r.stop != nil {
		r.stop()
	}
}

func command(ctx context.Context, name string, args ...string) *exec.Cmd {
	c := exec.CommandContext(ctx, name, args...)
	c.Cancel = func() error { return c.Process.Signal(syscall.SIGTERM) }
	c.WaitDelay = 3 * time.Second
	return c
}

func (r *receiver) encoder(ctx context.Context, cfg config, input ...string) *exec.Cmd {
	args := append([]string{"-hide_banner", "-loglevel", "error", "-nostdin"}, input...)
	args = append(args,
		"-vf", "format=nv12",
		"-c:v", "h264_videotoolbox", "-realtime", "1", "-profile:v", "baseline", "-b:v", cfg.Bitrate, "-g", "60", "-bf", "0",
		"-f", "rtsp", "-rtsp_transport", "tcp", fmt.Sprintf("rtsp://127.0.0.1:%d/%s", cfg.RTSPPort, r.ID))
	return command(ctx, cfg.FFmpeg, args...)
}

// statusLines keeps the latest JSON object from a child's stderr; other lines go to the log.
func (r *receiver) statusLines(rd io.Reader, which string) {
	sc := bufio.NewScanner(rd)
	for sc.Scan() {
		line := sc.Bytes()
		var m map[string]any
		if json.Unmarshal(line, &m) != nil {
			log.Printf("%s %s: %s", r.ID, which, line)
			continue
		}
		r.mu.Lock()
		switch {
		case which == "wvrx-live":
			r.live = m
		case m["ev"] == "status":
			r.iq = m
		case m["ev"] == "open" && m["ok"] == float64(0):
			r.err, _ = m["error"].(string)
		default:
			log.Printf("%s %s: %s", r.ID, which, line)
		}
		r.mu.Unlock()
	}
}

func (r *receiver) runAdapter(ctx context.Context, cfg config) error {
	ctx, cancel := context.WithCancel(ctx)
	defer cancel()
	r.mu.Lock()
	ch := r.channel
	r.mu.Unlock()
	iq := command(ctx, cfg.IQ, "--bus", strconv.Itoa(r.Bus), "--port", r.Port, "--freq", ch)
	live := command(ctx, cfg.Live)
	enc := r.encoder(ctx, cfg, "-f", "rawvideo", "-pix_fmt", "yuv422p", "-s", fmt.Sprintf("%dx%d", videoWidth, videoHeight), "-framerate", "60000/1001", "-i", "pipe:0")

	iqOut, liveIn, err := os.Pipe()
	if err != nil {
		return err
	}
	liveOut, encIn, err := os.Pipe()
	if err != nil {
		return err
	}
	iq.Stdout, live.Stdin = liveIn, iqOut
	live.Stdout, enc.Stdin = encIn, liveOut
	enc.Stderr = os.Stderr
	ctl, err := iq.StdinPipe()
	if err != nil {
		return err
	}
	iqErr, _ := iq.StderrPipe()
	liveErr, _ := live.StderrPipe()
	cmds := []*exec.Cmd{enc, live, iq}
	for _, c := range cmds {
		if err := c.Start(); err != nil {
			return fmt.Errorf("%s: %v", c.Path, err)
		}
	}
	// The children hold their own ends now.
	for _, f := range []*os.File{iqOut, liveIn, liveOut, encIn} {
		f.Close()
	}
	go r.statusLines(iqErr, "wvrx-iq")
	go r.statusLines(liveErr, "wvrx-live")
	r.mu.Lock()
	r.stdin = ctl
	r.err = ""
	r.mu.Unlock()
	r.setState("running", "")
	defer func() {
		r.mu.Lock()
		r.stdin = nil
		r.mu.Unlock()
	}()

	// When any one exits, stop the rest.
	done := make(chan error, len(cmds))
	for _, c := range cmds {
		go func() {
			err := c.Wait()
			if err != nil {
				err = fmt.Errorf("%s: %v", c.Path, err)
			}
			done <- err
		}()
	}
	first := <-done
	cancel()
	for range len(cmds) - 1 {
		<-done
	}
	r.mu.Lock()
	if r.err != "" && first == nil {
		first = fmt.Errorf("%s", r.err)
	}
	r.mu.Unlock()
	return first
}

// runFake streams a test pattern labelled with the receiver and channel, and makes up a status, so the web page
// and API can be tested without touching an adapter.
func (r *receiver) runFake(ctx context.Context, cfg config) error {
	ctx, cancel := context.WithCancel(ctx)
	defer cancel()
	r.mu.Lock()
	ch := r.channel
	r.mu.Unlock()
	_, mhz, _ := channelMHz(ch)
	label := fmt.Sprintf("%s  %s  %d MHz  (fake)", r.ID, ch, mhz)
	src := fmt.Sprintf("testsrc2=size=%dx%d:rate=60000/1001,drawtext=text='%s':fontsize=36:fontcolor=white:box=1:boxcolor=black@0.6:x=24:y=24", videoWidth, videoHeight, label)
	enc := r.encoder(ctx, cfg, "-re", "-f", "lavfi", "-i", src)
	enc.Stderr = os.Stderr
	if err := enc.Start(); err != nil {
		return err
	}
	r.setState("running", "")
	done := make(chan error, 1)
	go func() { done <- enc.Wait() }()
	tick := time.NewTicker(time.Second)
	defer tick.Stop()
	for {
		select {
		case err := <-done:
			return err
		case <-r.restart:
			cancel()
			<-done
			return nil
		case <-tick.C:
			r.mu.Lock()
			// L band stands in for an empty channel, so the page's unlocked state can be seen.
			r.live = map[string]any{"locked": !strings.HasPrefix(ch, "L"), "std": "NTSC", "fields": 60, "clicks": 0, "noise": 0.2 + rand.Float64()*0.3}
			r.iq = map[string]any{"ev": "status", "state": "streaming", "centre_hz": float64(mhz+6) * 1e6, "gain": 12.0, "level": 600 + rand.Float64()*100}
			r.mu.Unlock()
		}
	}
}
