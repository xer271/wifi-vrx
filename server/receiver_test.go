package main

import (
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/stretchr/testify/assert"
	"github.com/stretchr/testify/require"
)

func TestAnalogRateRestartsOnlyThatReceiver(t *testing.T) {
	rx1 := newReceiver("rx1", 0, "", true, "R1")
	rx2 := newReceiver("rx2", 0, "", true, "R3")
	ended := false
	rx1.endRun = func() { ended = true }
	s := &server{receivers: []*receiver{rx1, rx2}}
	h := s.routes()

	put := func(id, body string) *httptest.ResponseRecorder {
		w := httptest.NewRecorder()
		h.ServeHTTP(w, httptest.NewRequest(http.MethodPut, "/api/receivers/"+id+"/analog-rate", strings.NewReader(body)))
		return w
	}

	assert.Equal(t, 10, rx1.snapshot().Analog)
	assert.Equal(t, http.StatusBadRequest, put("rx1", `{"msps":15}`).Code)
	assert.False(t, ended)

	w := put("rx1", `{"msps":20}`)
	require.Equal(t, http.StatusOK, w.Code)
	assert.Contains(t, w.Body.String(), `"analog_msps":20`)
	assert.True(t, ended)
	assert.Len(t, rx1.restart, 1)
	assert.Equal(t, 10, rx2.snapshot().Analog)
	assert.Empty(t, rx2.restart)

	assert.Equal(t, http.StatusNotFound, put("rx9", `{"msps":20}`).Code)
}

func TestDigitalRatePerReceiverAndUSBBudget(t *testing.T) {
	usb := newUSBBudget(1)
	rx1 := newReceiver("rx1", 0, "", true, "R1")
	rx2 := newReceiver("rx2", 0, "", true, "R3")
	rx3 := newReceiver("rx3", 1, "", true, "R5")
	for _, rx := range []*receiver{rx1, rx2, rx3} {
		rx.usb = usb
	}
	s := &server{receivers: []*receiver{rx1, rx2, rx3}}
	h := s.routes()
	put := func(id, body string) *httptest.ResponseRecorder {
		w := httptest.NewRecorder()
		h.ServeHTTP(w, httptest.NewRequest(http.MethodPut, "/api/receivers/"+id+"/digital-rate", strings.NewReader(body)))
		return w
	}

	assert.Equal(t, 40, rx1.snapshot().digital video)
	assert.Equal(t, http.StatusBadRequest, put("rx1", `{"msps":30}`).Code)
	assert.Equal(t, http.StatusNotFound, put("rx9", `{"msps":20}`).Code)

	w := put("rx2", `{"msps":20}`)
	require.Equal(t, http.StatusOK, w.Code)
	assert.Contains(t, w.Body.String(), `"digital_msps":20`)
	assert.Len(t, rx2.restart, 1)
	assert.Equal(t, 40, rx1.snapshot().digital video)
	assert.Empty(t, rx1.restart)

	// rx1 holds bus 0's one 40 MS/s slot; rx2 is decoding digital video at 20 and so holds none.
	require.True(t, usb.take(rx1))
	rx2.rate = "digital"
	w = put("rx2", `{"msps":40}`)
	assert.Equal(t, http.StatusConflict, w.Code)
	assert.Contains(t, w.Body.String(), "no room")
	assert.Equal(t, 20, rx2.snapshot().digital video)

	// Another bus has its own budget, and a receiver not in digital video mode can always choose 40.
	rx3.digitalMSPS, rx3.rate = 20, "digital"
	assert.Equal(t, http.StatusOK, put("rx3", `{"msps":40}`).Code)
	rx2.rate = "analog"
	assert.Equal(t, http.StatusOK, put("rx2", `{"msps":40}`).Code)
}

func TestDigitalAt20SkipsTheUSBBudget(t *testing.T) {
	usb := newUSBBudget(1)
	rx1 := newReceiver("rx1", 0, "", false, "R1")
	rx2 := newReceiver("rx2", 0, "", false, "R3")
	var out1, out2 strings.Builder
	rx1.usb, rx1.stdin, rx1.rate = usb, &out1, "analog"
	rx2.usb, rx2.stdin, rx2.rate, rx2.digitalMSPS = usb, &out2, "analog", 20
	rx1.switchRate("digital")
	rx2.switchRate("digital")
	assert.Equal(t, "digital", rx1.rate)
	assert.Equal(t, "digital", rx2.rate)
	assert.Equal(t, "mode digital\n", out2.String())
	assert.False(t, usb.room(newReceiver("rx3", 0, "", false, "R5")))
}
