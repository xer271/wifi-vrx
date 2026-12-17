package main

import (
	"embed"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"net"
	"net/http"
)

//go:embed web
var web embed.FS

type receiverView struct {
	receiverJSON
	RTSP   string `json:"rtsp"`
	RTMP   string `json:"rtmp"`
	WebRTC string `json:"webrtc"`
	Width  int    `json:"width"`
	Height int    `json:"height"`
}

func (s *server) routes() http.Handler {
	mux := http.NewServeMux()
	static, _ := fs.Sub(web, "web")
	mux.Handle("GET /", http.FileServerFS(static))
	mux.HandleFunc("GET /api/channels", func(w http.ResponseWriter, r *http.Request) { writeJSON(w, http.StatusOK, bands) })
	mux.HandleFunc("GET /api/receivers", func(w http.ResponseWriter, r *http.Request) {
		views := []receiverView{}
		for _, rx := range s.list() {
			// An unplugged adapter's receiver is kept for its return, but not shown.
			if rx.snapshot().State == "stopped" {
				continue
			}
			views = append(views, s.view(r, rx))
		}
		writeJSON(w, http.StatusOK, views)
	})
	mux.HandleFunc("GET /api/receivers/{id}", func(w http.ResponseWriter, r *http.Request) {
		rx := s.find(r.PathValue("id"))
		if rx == nil {
			writeJSON(w, http.StatusNotFound, map[string]string{"error": "no such receiver"})
			return
		}
		writeJSON(w, http.StatusOK, s.view(r, rx))
	})
	mux.HandleFunc("PUT /api/receivers/{id}/channel", func(w http.ResponseWriter, r *http.Request) {
		rx := s.find(r.PathValue("id"))
		if rx == nil {
			writeJSON(w, http.StatusNotFound, map[string]string{"error": "no such receiver"})
			return
		}
		var body struct {
			Channel string `json:"channel"`
		}
		if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": err.Error()})
			return
		}
		if err := rx.setChannel(body.Channel); err != nil {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": err.Error()})
			return
		}
		writeJSON(w, http.StatusOK, s.view(r, rx))
	})
	mux.HandleFunc("PUT /api/receivers/{id}/analog-rate", func(w http.ResponseWriter, r *http.Request) {
		rx := s.find(r.PathValue("id"))
		if rx == nil {
			writeJSON(w, http.StatusNotFound, map[string]string{"error": "no such receiver"})
			return
		}
		var body struct {
			MSPS int `json:"msps"`
		}
		if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": err.Error()})
			return
		}
		if err := rx.setAnalogRate(body.MSPS); err != nil {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": err.Error()})
			return
		}
		writeJSON(w, http.StatusOK, s.view(r, rx))
	})
	mux.HandleFunc("PUT /api/receivers/{id}/digital-rate", func(w http.ResponseWriter, r *http.Request) {
		rx := s.find(r.PathValue("id"))
		if rx == nil {
			writeJSON(w, http.StatusNotFound, map[string]string{"error": "no such receiver"})
			return
		}
		var body struct {
			MSPS int `json:"msps"`
		}
		if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": err.Error()})
			return
		}
		if err := rx.setDigitalRate(body.MSPS); errors.Is(err, errNoUSBRoom) {
			writeJSON(w, http.StatusConflict, map[string]string{"error": err.Error()})
			return
		} else if err != nil {
			writeJSON(w, http.StatusBadRequest, map[string]string{"error": err.Error()})
			return
		}
		writeJSON(w, http.StatusOK, s.view(r, rx))
	})
	mux.HandleFunc("GET /api/trackside", func(w http.ResponseWriter, r *http.Request) {
		if s.trackside == nil {
			writeJSON(w, http.StatusNotFound, map[string]string{"error": "not following FPV Trackside; start with -trackside URL"})
			return
		}
		writeJSON(w, http.StatusOK, s.trackside.snapshot())
	})
	return mux
}

// view adds the stream URLs, using the host the request came in on so they work from other machines too.
func (s *server) view(r *http.Request, rx *receiver) receiverView {
	host, _, err := net.SplitHostPort(r.Host)
	if err != nil {
		host = r.Host
	}
	return receiverView{
		receiverJSON: rx.snapshot(),
		Width:        videoWidth,
		Height:       videoHeight,
		RTSP:         fmt.Sprintf("rtsp://%s/%s", net.JoinHostPort(host, fmt.Sprint(s.rtspPort)), rx.ID),
		RTMP:         fmt.Sprintf("rtmp://%s/%s", net.JoinHostPort(host, fmt.Sprint(s.rtmpPort)), rx.ID),
		WebRTC:       fmt.Sprintf("http://%s/%s/", net.JoinHostPort(host, fmt.Sprint(s.webrtcPort)), rx.ID),
	}
}

func writeJSON(w http.ResponseWriter, code int, v any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(code)
	json.NewEncoder(w).Encode(v)
}
