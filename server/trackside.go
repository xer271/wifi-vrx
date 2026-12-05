package main

import (
	"context"
	"encoding/json"
	"fmt"
	"log"
	"net/http"
	"strings"
	"sync"
	"time"
)

// trackside follows the race selected in FPV Trackside, by polling its REST API, and tunes the receivers to that
// race's channels. Polling recovers from a missed change or a restart on either side by itself.
type trackside struct {
	base   string
	client *http.Client

	mu     sync.Mutex
	race   string
	want   []string
	err    string
	polled time.Time
	last   string
}

type tracksideJSON struct {
	URL      string    `json:"url"`
	Race     string    `json:"race,omitempty"`
	Channels []string  `json:"channels,omitempty"`
	Error    string    `json:"error,omitempty"`
	Polled   time.Time `json:"polled"`
}

type tsChannel struct {
	Label     string `json:"label"`
	Frequency int    `json:"frequency"`
}

type tsRace struct {
	ID     string `json:"id"`
	Name   string `json:"name"`
	Pilots []struct {
		Name    string     `json:"name"`
		Channel *tsChannel `json:"channel"`
	} `json:"pilots"`
}

func newTrackside(base string) *trackside {
	return &trackside{base: strings.TrimRight(base, "/"), client: &http.Client{Timeout: 2 * time.Second}}
}

func (t *trackside) snapshot() tracksideJSON {
	t.mu.Lock()
	defer t.mu.Unlock()
	return tracksideJSON{URL: t.base, Race: t.race, Channels: t.want, Error: t.err, Polled: t.polled}
}

// current returns the selected race, or nil when none is selected.
func (t *trackside) current(ctx context.Context) (*tsRace, error) {
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, t.base+"/api/v1/races/current", nil)
	if err != nil {
		return nil, err
	}
	res, err := t.client.Do(req)
	if err != nil {
		return nil, err
	}
	defer res.Body.Close()
	switch res.StatusCode {
	case http.StatusOK:
	case http.StatusNotFound:
		return nil, nil
	default:
		return nil, fmt.Errorf("FPV Trackside: %s", res.Status)
	}
	var race tsRace
	if err := json.NewDecoder(res.Body).Decode(&race); err != nil {
		return nil, fmt.Errorf("FPV Trackside: %v", err)
	}
	return &race, nil
}

// channelOf names an FPV Trackside channel in our band table, by its label when that agrees with its frequency,
// else by frequency alone.
func channelOf(c tsChannel) (string, bool) {
	if ch, mhz, err := channelMHz(c.Label); err == nil && mhz == c.Frequency {
		return ch, true
	}
	for _, b := range bands {
		for i, mhz := range b.MHz {
			if mhz == c.Frequency {
				return fmt.Sprintf("%s%d", b.Name, i+1), true
			}
		}
	}
	return "", false
}

// plan gives each receiver its channel for the race: a receiver already on one of the race's channels keeps it, and
// the rest of the channels go to the other receivers in order. "" leaves a receiver as it is.
func plan(current, want []string) []string {
	out := make([]string, len(current))
	taken := make([]bool, len(current))
	var rest []string
	for _, ch := range want {
		kept := false
		for i, cur := range current {
			if !taken[i] && cur == ch {
				taken[i], kept = true, true
				break
			}
		}
		if !kept {
			rest = append(rest, ch)
		}
	}
	for i := range current {
		if len(rest) == 0 {
			break
		}
		if !taken[i] {
			out[i], rest = rest[0], rest[1:]
		}
	}
	return out
}

// follow polls FPV Trackside and retunes when the race, its channels or the set of receivers changes; a channel
// picked by hand in between stays until then.
func (t *trackside) follow(ctx context.Context, s *server, every time.Duration) {
	for {
		t.poll(ctx, s)
		select {
		case <-ctx.Done():
			return
		case <-time.After(every):
		}
	}
}

func (t *trackside) poll(ctx context.Context, s *server) {
	race, err := t.current(ctx)
	t.mu.Lock()
	defer t.mu.Unlock()
	t.polled = time.Now()
	if err != nil {
		if t.err != err.Error() {
			log.Printf("trackside: %v", err)
		}
		t.err = err.Error()
		return
	}
	t.err = ""
	if race == nil {
		t.race, t.want = "", nil
		return
	}
	var want []string
	for _, p := range race.Pilots {
		if p.Channel == nil {
			continue
		}
		ch, ok := channelOf(*p.Channel)
		if !ok {
			log.Printf("trackside: %s's channel %s (%d MHz) is not one we can tune", p.Name, p.Channel.Label, p.Channel.Frequency)
			continue
		}
		want = append(want, ch)
	}
	t.race, t.want = race.Name, want

	var rxs []*receiver
	var current []string
	for _, rx := range s.list() {
		if snap := rx.snapshot(); snap.State != "stopped" {
			rxs = append(rxs, rx)
			current = append(current, snap.Channel)
		}
	}
	ids := make([]string, len(rxs))
	for i, rx := range rxs {
		ids[i] = rx.ID
	}
	key := race.ID + " " + strings.Join(want, ",") + " " + strings.Join(ids, ",")
	if key == t.last {
		return
	}
	t.last = key
	if len(want) > len(rxs) {
		log.Printf("trackside: %s has %d channels but there are %d receivers", race.Name, len(want), len(rxs))
	}
	for i, ch := range plan(current, want) {
		if ch == "" {
			continue
		}
		if err := rxs[i].setChannel(ch); err != nil {
			log.Printf("trackside: %s to %s: %v", rxs[i].ID, ch, err)
			continue
		}
		log.Printf("trackside: %s: %s to %s", race.Name, rxs[i].ID, ch)
	}
}
