package main

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log"
	"math/rand/v2"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"sync"
	"time"
)

type config struct {
	IQ, Live, FFmpeg string
	RTSPPort         int
	Bitrate          string
	// Encoder is the H.264 encoder ffmpeg uses: videotoolbox (macOS) or x264 (CPU, anywhere).
	Encoder string
	// QoS goes to wvrx-iq and wvrx-live as WVRX_QOS.
	QoS string
	// IQArgs go to wvrx-iq: the digital video centre offset, level and start gain, and fast attack, to tune on the Wi-Fi adapter.
	IQArgs []string
	// DigitalRate is new receivers' digital video I/Q rate, 20 or 40 MS/s.
	DigitalRate int
	// Replay, when set, stands wvrx-iq-replay with these arguments in for each adapter.
	Replay []string
}

// The size and rate of every receiver's stream, as wvrx-live writes it, analog or digital video.
const videoWidth, videoHeight, videoRate = 1280, 720, 60

// receiver is one adapter (or a fake) and the pipeline that turns it into an RTSP stream:
// wvrx-iq | wvrx-live | ffmpeg (H.264: VideoToolbox on macOS, x264 elsewhere) -> mediamtx.
type receiver struct {
	ID   string
	Bus  int
	Port string
	Fake bool

	// engine is what a fake pretends to decode; a real pipeline reports its own mode.
	engine string
	usb    *usbBudget
	// fields serves the pipeline's field stream for recording; nil if its listener failed.
	fields *fieldHub

	mu sync.Mutex
	// rate is what wvrx-iq was last told: "analog" (20 MS/s) or "digital" (digitalMSPS).
	rate    string
	note    string
	channel string
	state   string
	err     string
	since   time.Time
	iq      map[string]any
	live    map[string]any
	stdin   io.Writer
	restart chan struct{}
	stop    context.CancelFunc

	// analogMSPS is wvrx-live's analog video rate after the discriminator, 10 or 20, as WVRX_VIDEO_RATE.
	analogMSPS int
	// digitalMSPS is wvrx-iq's rate in digital video mode, 20 or 40; only 40 counts against the bus's USB budget.
	digitalMSPS int
	// endRun stops the running pipeline, so run starts it again at once.
	endRun context.CancelFunc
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
	Rate    int            `json:"msps,omitempty"`
	Analog  int            `json:"analog_msps"`
	Digital int            `json:"digital_msps"`
	Note    string         `json:"note,omitempty"`
	Error   string         `json:"error,omitempty"`
	Since   time.Time      `json:"since"`
	IQ      map[string]any `json:"iq,omitempty"`
	Live    map[string]any `json:"live,omitempty"`
	// Fields is the localhost TCP address of the field stream for recording (see fields.go).
	Fields string `json:"fields,omitempty"`
}

func newReceiver(id string, bus int, port string, fake bool, channel string) *receiver {
	engine := "analog"
	if fake && strings.ContainsAny(id[len(id)-1:], "02468") {
		engine = "digital"
	}
	return &receiver{ID: id, Bus: bus, Port: port, Fake: fake, engine: engine, channel: channel, analogMSPS: 10, digitalMSPS: 40, state: "starting", since: time.Now(), restart: make(chan struct{}, 1)}
}

func (r *receiver) snapshot() receiverJSON {
	r.mu.Lock()
	defer r.mu.Unlock()
	_, mhz, _ := channelMHz(r.channel)
	mode := "none"
	if m, ok := r.live["mode"].(string); ok && r.state == "running" {
		mode = m
	} else if locked, _ := r.live["locked"].(bool); r.state == "running" && locked {
		mode = r.engine
	}
	rate := 0
	switch r.rate {
	case "analog":
		rate = 20
	case "digital":
		rate = r.digitalMSPS
	}
	return receiverJSON{ID: r.ID, Bus: r.Bus, Port: r.Port, Fake: r.Fake, Channel: r.channel, MHz: mhz, State: r.state, Mode: mode, Rate: rate, Analog: r.analogMSPS, Digital: r.digitalMSPS, Note: r.note, Error: r.err, Since: r.since, IQ: r.iq, Live: r.live, Fields: r.fields.Addr()}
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

// setAnalogRate restarts this receiver's pipeline with wvrx-live's analog video at msps (10 or 20).
func (r *receiver) setAnalogRate(msps int) error {
	if msps != 10 && msps != 20 {
		return fmt.Errorf("analog video rate %d: want 10 or 20", msps)
	}
	r.mu.Lock()
	if msps == r.analogMSPS {
		r.mu.Unlock()
		return nil
	}
	r.analogMSPS = msps
	r.mu.Unlock()
	log.Printf("%s: analog video at %d MS/s; restarting", r.ID, msps)
	r.restartRun()
	return nil
}

var errNoUSBRoom = errors.New("this USB bus has no room for another 40 MS/s digital video stream")

// setDigitalRate restarts this receiver's pipeline with wvrx-iq's digital video mode at msps (20 or 40). Moving a receiver
// that is decoding digital video to 40 needs room in its bus's USB budget.
func (r *receiver) setDigitalRate(msps int) error {
	if msps != 20 && msps != 40 {
		return fmt.Errorf("digital video rate %d: want 20 or 40", msps)
	}
	r.mu.Lock()
	if msps == r.digitalMSPS {
		r.mu.Unlock()
		return nil
	}
	if msps == 40 && r.rate == "digital" && !r.usb.room(r) {
		r.mu.Unlock()
		return errNoUSBRoom
	}
	r.digitalMSPS = msps
	r.mu.Unlock()
	log.Printf("%s: digital video at %d MS/s; restarting", r.ID, msps)
	r.restartRun()
	return nil
}

// restartRun ends the running pipeline so run starts it again at once with the receiver's current settings.
func (r *receiver) restartRun() {
	r.mu.Lock()
	end := r.endRun
	r.mu.Unlock()
	select {
	case r.restart <- struct{}{}:
	default:
	}
	if end != nil {
		end()
	}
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
			backoff = min(2*backoff, 10*time.Second)
		case <-r.restart:
			backoff = time.Second
		}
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
	c.Cancel = func() error { return terminate(c.Process) }
	c.WaitDelay = 3 * time.Second
	return c
}

func (r *receiver) encoder(ctx context.Context, cfg config, input ...string) *exec.Cmd {
	args := append([]string{"-hide_banner", "-loglevel", "error", "-nostdin"}, input...)
	args = append(args, encoderArgs(cfg.Encoder, cfg.Bitrate)...)
	args = append(args, "-f", "rtsp", "-rtsp_transport", "tcp", fmt.Sprintf("rtsp://127.0.0.1:%d/%s", cfg.RTSPPort, r.ID))
	return command(ctx, cfg.FFmpeg, args...)
}

// encoders are the H.264 encoders the server knows, each low-latency: baseline, no B-frames, a 1 s GOP.
var encoders = map[string]func(bitrate string) []string{
	"videotoolbox": func(b string) []string {
		return []string{"-vf", "format=nv12",
			"-c:v", "h264_videotoolbox", "-realtime", "1", "-prio_speed", "1", "-flags", "+low_delay", "-profile:v", "baseline", "-b:v", b, "-g", "60", "-bf", "0"}
	},
	// Hardware encoders for Windows and Linux PCs: Intel Quick Sync, NVIDIA NVENC and AMD AMF, each set for low
	// latency with no B-frames, as above.
	"qsv": func(b string) []string {
		return []string{"-vf", "format=nv12",
			"-c:v", "h264_qsv", "-preset", "veryfast", "-low_power", "1", "-async_depth", "1", "-profile:v", "baseline", "-b:v", b, "-maxrate", b, "-g", "60", "-bf", "0"}
	},
	"nvenc": func(b string) []string {
		return []string{"-vf", "format=nv12",
			"-c:v", "h264_nvenc", "-preset", "p1", "-tune", "ull", "-zerolatency", "1", "-profile:v", "baseline", "-b:v", b, "-maxrate", b, "-g", "60", "-bf", "0"}
	},
	"amf": func(b string) []string {
		return []string{"-vf", "format=nv12",
			"-c:v", "h264_amf", "-usage", "ultralowlatency", "-quality", "speed", "-profile:v", "main", "-b:v", b, "-maxrate", b, "-g", "60", "-bf", "0"}
	},
	// x264 on the CPU, for Linux: ultrafast with zerolatency (no lookahead, no frame threads' delay), one frame
	// of VBV so the rate holds per frame.
	"x264": func(b string) []string {
		return []string{"-pix_fmt", "yuv420p",
			"-c:v", "libx264", "-preset", "ultrafast", "-tune", "zerolatency", "-profile:v", "baseline", "-b:v", b, "-maxrate", b, "-bufsize", b, "-g", "60", "-bf", "0"}
	},
}

// defaultEncoder is VideoToolbox on macOS and x264 everywhere else.
func defaultEncoder() string {
	if runtime.GOOS == "darwin" {
		return "videotoolbox"
	}
	return "x264"
}

func encoderArgs(name, bitrate string) []string {
	if f, ok := encoders[name]; ok {
		return f(bitrate)
	}
	return encoders[defaultEncoder()](bitrate)
}

// switchRate tells wvrx-iq to change rate for the mode wvrx-live wants, if the bus's USB budget allows 40 MS/s.
// Called with r.mu held.
func (r *receiver) switchRate(want string) {
	if r.stdin == nil {
		return
	}
	if want == "digital" && r.digitalMSPS == 40 && !r.usb.take(r) {
		r.note = "Digital video found; " + errNoUSBRoom.Error()
		return
	}
	if want != "digital" {
		r.usb.give(r)
	}
	r.note = ""
	if _, err := fmt.Fprintf(r.stdin, "mode %s\n", want); err != nil {
		log.Printf("%s: mode %s: %v", r.ID, want, err)
		return
	}
	log.Printf("%s: mode %s", r.ID, want)
	r.rate = want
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
			if want, ok := m["want"].(string); ok && want != r.rate {
				r.switchRate(want)
			} else if want == "analog" {
				r.note = ""
			}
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
	ch, analog, digital := r.channel, r.analogMSPS, strconv.Itoa(r.digitalMSPS)
	r.endRun = cancel
	r.mu.Unlock()
	defer func() {
		r.mu.Lock()
		r.endRun = nil
		r.mu.Unlock()
	}()
	args := append([]string{cfg.IQ, "--bus", strconv.Itoa(r.Bus), "--port", r.Port, "--freq", ch, "--digital-rate", digital}, cfg.IQArgs...)
	if cfg.Replay != nil {
		args = append(append([]string{}, cfg.Replay...), "--digital-rate", digital)
	}
	iq := command(ctx, args[0], args[1:]...)
	live := command(ctx, cfg.Live)
	for _, c := range []*exec.Cmd{iq, live} {
		c.Env = append(os.Environ(), "WVRX_QOS="+cfg.QoS, "WVRX_DIGITAL_RATE="+digital, "WVRX_VIDEO_RATE="+strconv.Itoa(analog))
	}
	var fieldsR, fieldsW *os.File
	if r.fields != nil {
		fr, fw, err := os.Pipe()
		if err != nil {
			return err
		}
		fieldsR, fieldsW = fr, fw
		defer fieldsR.Close()
		passFieldStream(live, fieldsW)
		defer fieldsW.Close()
	}
	enc := r.encoder(ctx, cfg, "-f", "rawvideo", "-pix_fmt", "yuv420p", "-s", fmt.Sprintf("%dx%d", videoWidth, videoHeight), "-framerate", strconv.Itoa(videoRate), "-i", "pipe:0")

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
	for _, f := range []*os.File{iqOut, liveIn, liveOut, encIn, fieldsW} {
		if f != nil {
			f.Close()
		}
	}
	if fieldsR != nil {
		go func() { logFieldEnd(r.ID, r.fields.readFields(fieldsR)) }()
	}
	go r.statusLines(iqErr, "wvrx-iq")
	go r.statusLines(liveErr, "wvrx-live")
	r.mu.Lock()
	r.stdin = ctl
	r.err = ""
	r.rate, r.note = "analog", ""
	r.mu.Unlock()
	r.setState("running", "")
	defer func() {
		r.mu.Lock()
		r.stdin, r.rate = nil, ""
		r.mu.Unlock()
		r.usb.give(r)
	}()

	// When any one exits, stop the rest.
	done := make(chan error, len(cmds))
	type exit struct {
		name string
		err  error
	}
	exits := make(chan exit, len(cmds))
	for _, c := range cmds {
		go func() {
			err := c.Wait()
			exits <- exit{filepath.Base(c.Path), err}
			if err != nil {
				err = fmt.Errorf("%s: %v", c.Path, err)
			}
			done <- err
		}()
	}
	first := <-done
	// The first to exit is the cause; the rest were stopped because of it. Log it even after a clean exit, which
	// otherwise shows only as "pipeline ended".
	if e := <-exits; e.err == nil {
		log.Printf("%s: %s exited first (status 0)", r.ID, e.name)
	} else {
		log.Printf("%s: %s exited first: %v", r.ID, e.name, e.err)
	}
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
	ch, analog := r.channel, r.analogMSPS
	r.mu.Unlock()
	_, mhz, _ := channelMHz(ch)
	label := fmt.Sprintf("%s  %s  %d MHz  (fake)", r.ID, ch, mhz)
	src := fmt.Sprintf("testsrc2=size=%dx%d:rate=%d,drawtext=text='%s':fontsize=36:fontcolor=white:box=1:boxcolor=black@0.6:x=24:y=24"+drawtextFont(), videoWidth, videoHeight, videoRate, label)
	enc := r.encoder(ctx, cfg, "-re", "-f", "lavfi", "-i", src)
	enc.Stderr = os.Stderr
	if err := enc.Start(); err != nil {
		return err
	}
	r.setState("running", "")
	if r.fields != nil {
		go r.fields.fakeFields(ctx, ch)
	}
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
			r.live = map[string]any{"locked": !strings.HasPrefix(ch, "L"), "std": "NTSC", "fields": 60, "clicks": 0, "noise": 0.2 + rand.Float64()*0.3, "video_rate": analog}
			r.iq = map[string]any{"ev": "status", "state": "streaming", "centre_hz": float64(mhz+6) * 1e6, "gain": 12.0, "level": 600 + rand.Float64()*100}
			r.mu.Unlock()
		}
	}
}
