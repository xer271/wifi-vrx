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
