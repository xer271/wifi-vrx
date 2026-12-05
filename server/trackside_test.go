package main

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"sync"
	"testing"

	"github.com/stretchr/testify/assert"
	"github.com/stretchr/testify/require"
)

func TestPlan(t *testing.T) {
	cases := []struct {
		name          string
		current, want []string
		out           []string
	}{
		{"all new", []string{"R1", "R1"}, []string{"R3", "R6"}, []string{"R3", "R6"}},
		{"keeps a receiver already on a channel", []string{"R1", "R6"}, []string{"R6", "R8"}, []string{"R8", ""}},
		{"already tuned", []string{"R3", "R1"}, []string{"R1", "R3"}, []string{"", ""}},
		{"more receivers than channels", []string{"R1", "R2", "R3"}, []string{"R8"}, []string{"R8", "", ""}},
		{"more channels than receivers", []string{"R1"}, []string{"R3", "R6"}, []string{"R3"}},
		{"two pilots on one channel need one receiver each", []string{"R1", "R1"}, []string{"R1", "R1"}, []string{"", ""}},
		{"no race", []string{"R1"}, nil, []string{""}},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			assert.Equal(t, c.out, plan(c.current, c.want))
		})
	}
}

func TestChannelOf(t *testing.T) {
	ch, ok := channelOf(tsChannel{Label: "R4", Frequency: 5769})
	assert.True(t, ok)
	assert.Equal(t, "R4", ch)

	// A label we name differently is found by frequency.
	ch, ok = channelOf(tsChannel{Label: "Fatshark 2", Frequency: 5760})
	assert.True(t, ok)
	assert.Equal(t, "F2", ch)

	_, ok = channelOf(tsChannel{Label: "DJI 1", Frequency: 5660})
	assert.False(t, ok)
}

// fakeTrackside serves /api/v1/races/current from a race the test can change.
type fakeTrackside struct {
	mu   sync.Mutex
	race map[string]any
}

func (f *fakeTrackside) set(id string, channels ...string) {
	f.mu.Lock()
	defer f.mu.Unlock()
	if id == "" {
		f.race = nil
		return
	}
	var pilots []map[string]any
	for _, ch := range channels {
		_, mhz, _ := channelMHz(ch)
		pilots = append(pilots, map[string]any{"name": "pilot " + ch, "channel": map[string]any{"label": ch, "frequency": mhz}})
	}
	f.race = map[string]any{"id": id, "name": "Race " + id, "pilots": pilots}
}

func (f *fakeTrackside) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	f.mu.Lock()
	defer f.mu.Unlock()
	if r.URL.Path != "/api/v1/races/current" || f.race == nil {
		http.NotFound(w, r)
		return
	}
	json.NewEncoder(w).Encode(f.race)
}

func channels(s *server) []string {
	var out []string
	for _, rx := range s.list() {
		out = append(out, rx.snapshot().Channel)
	}
	return out
}

func TestTracksideFollowsTheSelectedRace(t *testing.T) {
	fake := &fakeTrackside{}
	ts := httptest.NewServer(fake)
	defer ts.Close()
	s := &server{receivers: []*receiver{
		newReceiver("rx1", 0, "", true, "R1"),
		newReceiver("rx2", 0, "", true, "R1"),
	}}
	tr := newTrackside(ts.URL + "/")

	tr.poll(t.Context(), s)
	assert.Equal(t, []string{"R1", "R1"}, channels(s))
	assert.Equal(t, "", tr.snapshot().Race)

	fake.set("a", "R3", "R6")
	tr.poll(t.Context(), s)
	assert.Equal(t, []string{"R3", "R6"}, channels(s))
	assert.Equal(t, "Race a", tr.snapshot().Race)

	// A channel picked by hand stays until the race changes.
	err := s.receivers[0].setChannel("E1")
	require.NoError(t, err)
	tr.poll(t.Context(), s)
	assert.Equal(t, []string{"E1", "R6"}, channels(s))

	fake.set("b", "R6", "R8")
	tr.poll(t.Context(), s)
	assert.Equal(t, []string{"R8", "R6"}, channels(s))
}

func TestTracksideReportsErrors(t *testing.T) {
	ts := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.Error(w, "nope", http.StatusForbidden)
	}))
	defer ts.Close()
	s := &server{receivers: []*receiver{newReceiver("rx1", 0, "", true, "R1")}}
	tr := newTrackside(ts.URL)

	tr.poll(t.Context(), s)
	assert.Contains(t, tr.snapshot().Error, "403")
	assert.Equal(t, []string{"R1"}, channels(s))
}
