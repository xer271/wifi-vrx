// wvrx-server supervises one receiver pipeline per Wi-Fi adapter, serves their video over RTSP and WebRTC through
// mediamtx, and offers a web page and JSON API for watching and retuning them.
package main

import (
	"context"
	"flag"
	"fmt"
	"log"
	"net/http"
	"os"
	"os/exec"
	"os/signal"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"
)

func main() {
	addr := flag.String("addr", ":8090", "address for the web page and API")
	fake := flag.Int("fake", 0, "run this many fake receivers (test pattern, made-up status) instead of adapters")
	channels := flag.String("channels", "R1,R3,R6,R8", "channels for receivers in the order they appear")
	iq := flag.String("iq", "target/iqsrc/wvrx-iq", "wvrx-iq binary")
	live := flag.String("live", "target/release/wvrx-live", "wvrx-live binary")
	ffmpeg := flag.String("ffmpeg", "ffmpeg", "ffmpeg binary")
	mtx := flag.String("mediamtx", "mediamtx", "mediamtx binary")
	rtspPort := flag.Int("rtsp", 8554, "RTSP port")
	rtmpPort := flag.Int("rtmp", 1935, "RTMP port (for FPV Trackside)")
	webrtcPort := flag.Int("webrtc", 8889, "WebRTC (web player) port")
	webrtcUDP := flag.Int("webrtc-udp", 8189, "WebRTC media UDP port (another server on this Mac needs its own)")
	bitrate := flag.String("bitrate", "6M", "H.264 bitrate per receiver")
	encoder := flag.String("encoder", defaultEncoder(), "H.264 encoder: videotoolbox (macOS), qsv (Intel), nvenc (NVIDIA), amf (AMD) or x264 (CPU)")
	qos := flag.String("qos", "interactive", "macOS QoS class for wvrx-iq and wvrx-live: interactive (performance cores), default, utility or background")
	digitalOffset := flag.String("digital-offset", "0", "Digital video: MHz between the adapter's centre and the carrier, passed to wvrx-iq")
	digitalLevel := flag.String("digital-level", "450,900", "Digital video: the I/Q level range wvrx-iq's gain control holds, LOW,HIGH")
	digitalStartGain := flag.String("digital-start-gain", "", "Digital video: gain in dB wvrx-iq sets on switching to digital video, under host gain control; empty keeps the gain")
	fastAttack := flag.Bool("fast-attack", false, "wvrx-iq also checks the level every 25 ms, analog and digital video, and steps straight down when it is too high (untested on a live VTX)")
	digitalPerBus := flag.Int("digital-per-bus", 1, "most receivers on one USB bus at 40 MS/s for digital video at once")
	digitalRate := flag.Int("digital-rate", 40, "Digital video: new receivers' MS/s, 40 or 20 (no USB budget, but the outer carriers past ±10 MHz are lost); each receiver can switch from the API")
	replay := flag.String("replay", "", "with -fake: comma-separated captures that wvrx-iq-replay plays into the real decoder instead of a test pattern")
	replayArgs := flag.String("replay-args", "--switch 8", "more wvrx-iq-replay flags, e.g. --switch 8 --snr 12 --cfo 30000")
	replayBin := flag.String("replay-bin", "target/release/wvrx-iq-replay", "wvrx-iq-replay binary")
	fieldsPort := flag.Int("fields-port", 0, "first localhost TCP port for the receivers' field streams for recording, one each from it in order; 0 picks free ports")
	ts := flag.String("trackside", "", "FPV Trackside to follow, e.g. http://localhost:8080: receivers tune to the selected race's channels")
	flag.Parse()
	if _, ok := encoders[*encoder]; !ok {
		log.Fatalf("unknown -encoder %q: videotoolbox, qsv, nvenc, amf or x264", *encoder)
	}

	killChildrenOnExit()
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	cfg := config{IQ: *iq, Live: pickLive(*live), FFmpeg: *ffmpeg, RTSPPort: *rtspPort, Bitrate: *bitrate, Encoder: *encoder, QoS: *qos,
		DigitalRate: *digitalRate, IQArgs: iqArgs(*digitalOffset, *digitalLevel, *digitalStartGain, *fastAttack)}
	if *replay != "" {
		cfg.Replay = append(append([]string{*replayBin}, strings.Split(*replay, ",")...), "--half", "--loop")
		cfg.Replay = append(cfg.Replay, strings.Fields(*replayArgs)...)
	}
	defaults := strings.Split(*channels, ",")
	for _, ch := range defaults {
		if _, _, err := channelMHz(ch); err != nil {
			log.Fatal(err)
		}
	}

	m, err := startMediaMTX(ctx, *mtx, *rtspPort, *rtmpPort, *webrtcPort, *webrtcUDP)
	if err != nil {
		log.Fatal(err)
	}
	if _, err := strconv.ParseFloat(*digitalStartGain, 64); *digitalStartGain != "" && err != nil {
		log.Fatalf("-digital-start-gain %q: want dB", *digitalStartGain)
	}
	if *digitalRate != 20 && *digitalRate != 40 {
		log.Fatalf("-digital-rate %d: want 20 or 40", *digitalRate)
	}
	usb := newUSBBudget(*digitalPerBus)
	s := &server{cfg: cfg, usb: usb, defaults: defaults, rtspPort: *rtspPort, rtmpPort: *rtmpPort, webrtcPort: *webrtcPort, fieldsPort: *fieldsPort, byAddr: map[string]*receiver{}}
	var wg sync.WaitGroup
	if *ts != "" {
		s.trackside = newTrackside(*ts)
		wg.Go(func() { s.trackside.follow(ctx, s, time.Second) })
	}
	if *fake > 0 {
		for range *fake {
			s.add(ctx, &wg, 0, "", cfg.Replay == nil)
		}
	} else {
		wg.Go(func() { s.discover(ctx, &wg) })
	}

	srv := &http.Server{Addr: *addr, Handler: s.routes()}
	go func() {
		<-ctx.Done()
		sctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
		defer cancel()
		srv.Shutdown(sctx)
	}()
	log.Printf("web page on http://localhost%s, RTSP on rtsp://localhost:%d/rxN, RTMP on rtmp://localhost:%d/rxN", *addr, *rtspPort, *rtmpPort)
	if err := srv.ListenAndServe(); err != http.ErrServerClosed {
		log.Print(err)
		stop()
	}
	wg.Wait()
	m.Wait()
}

type server struct {
	cfg                            config
	usb                            *usbBudget
	defaults                       []string
	rtspPort, rtmpPort, webrtcPort int
	fieldsPort                     int
	trackside                      *trackside

	mu        sync.Mutex
	receivers []*receiver
	// Receivers by USB address, kept while unplugged so an adapter that comes back keeps its name and channel.
	byAddr map[string]*receiver
}

func (s *server) add(ctx context.Context, wg *sync.WaitGroup, bus int, port string, fake bool) *receiver {
	s.mu.Lock()
	n := len(s.receivers)
	ch := s.defaults[n%len(s.defaults)]
	r := newReceiver(fmt.Sprintf("rx%d", n+1), bus, port, fake, ch)
	r.usb = s.usb
	r.digitalMSPS = s.cfg.DigitalRate
	fport := 0
	if s.fieldsPort > 0 {
		fport = s.fieldsPort + n
	}
	if h, err := newFieldHub(ctx, fmt.Sprintf("127.0.0.1:%d", fport)); err != nil {
		log.Printf("%s: no field stream: %v", r.ID, err)
	} else {
		r.fields = h
	}
	s.receivers = append(s.receivers, r)
	s.mu.Unlock()
	wg.Go(func() { r.run(ctx, s.cfg) })
	return r
}

func (s *server) list() []*receiver {
	s.mu.Lock()
	defer s.mu.Unlock()
	return append([]*receiver(nil), s.receivers...)
}

func (s *server) find(id string) *receiver {
	for _, r := range s.list() {
		if r.ID == id {
			return r
		}
	}
	return nil
}

type adapter struct {
	bus        int
	port       string
	superspeed bool
}

func (s *server) scan() ([]adapter, error) {
	out, err := exec.Command(s.cfg.IQ, "--list").Output()
	if err != nil {
		return nil, fmt.Errorf("%s --list: %v", s.cfg.IQ, err)
	}
	var as []adapter
	for _, line := range strings.Split(strings.TrimSpace(string(out)), "\n") {
		var a adapter
		var usb int
		if _, err := fmt.Sscanf(line, "bus %d port %s usb %d", &a.bus, &a.port, &usb); err == nil {
			a.superspeed = usb == 3
			as = append(as, a)
		}
	}
	return as, nil
}

// discover follows adapters coming and going. An adapter on USB 2 is switched to USB 3 first, where it reappears at
// another address; receivers are keyed by their USB 3 address.
func (s *server) discover(ctx context.Context, wg *sync.WaitGroup) {
	tried := map[string]time.Time{}
	for {
		as, err := s.scan()
		if err != nil {
			log.Print(err)
		}
		present := map[string]bool{}
		for _, a := range as {
			key := fmt.Sprintf("%d-%s", a.bus, a.port)
			if !a.superspeed {
				if time.Since(tried[key]) > time.Minute {
					tried[key] = time.Now()
					out, err := exec.CommandContext(ctx, s.cfg.IQ, "--usb3", "--bus", fmt.Sprint(a.bus), "--port", a.port).CombinedOutput()
					log.Printf("adapter %s on USB 2, switching to USB 3: %s %v", key, strings.TrimSpace(string(out)), err)
				}
				continue
			}
			present[key] = true
			s.mu.Lock()
			r := s.byAddr[key]
			s.mu.Unlock()
			switch {
			case r == nil:
				r = s.add(ctx, wg, a.bus, a.port, false)
				s.mu.Lock()
				s.byAddr[key] = r
				s.mu.Unlock()
				log.Printf("%s: adapter at bus %d port %s, channel %s", r.ID, a.bus, a.port, r.snapshot().Channel)
			case r.snapshot().State == "stopped":
				log.Printf("%s: adapter back", r.ID)
				wg.Go(func() { r.run(ctx, s.cfg) })
			}
		}
		s.mu.Lock()
		for key, r := range s.byAddr {
			if !present[key] && r.snapshot().State != "stopped" {
				log.Printf("%s: adapter gone", r.ID)
				r.halt()
			}
		}
		s.mu.Unlock()
		select {
		case <-ctx.Done():
			return
		case <-time.After(3 * time.Second):
		}
	}
}

func iqArgs(offset, level, startGain string, fastAttack bool) []string {
	args := []string{"--digital-offset", offset, "--digital-level", level}
	if startGain != "" {
		args = append(args, "--digital-start-gain", startGain)
	}
	if fastAttack {
		args = append(args, "--fast-attack")
	}
	return args
}
