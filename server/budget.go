package main

import "sync"

// usbBudget caps the receivers on one USB bus that run at 40 MS/s (digital video) at once. Four adapters at 20 MS/s fit a
// Gen 2 hub; 40 MS/s doubles each one's share, and the decoder's CPU with it.
type usbBudget struct {
	max int
	mu  sync.Mutex
	on  map[*receiver]bool
}

func newUSBBudget(max int) *usbBudget {
	return &usbBudget{max: max, on: map[*receiver]bool{}}
}

func (b *usbBudget) take(r *receiver) bool {
	if b == nil {
		return true
	}
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.on[r] {
		return true
	}
	n := 0
	for o := range b.on {
		if o.Bus == r.Bus {
			n++
		}
	}
	if n >= b.max {
		return false
	}
	b.on[r] = true
	return true
}

// room reports whether take would succeed, without taking.
func (b *usbBudget) room(r *receiver) bool {
	if b == nil {
		return true
	}
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.on[r] {
		return true
	}
	n := 0
	for o := range b.on {
		if o.Bus == r.Bus {
			n++
		}
	}
	return n < b.max
}

func (b *usbBudget) give(r *receiver) {
	if b == nil {
		return
	}
	b.mu.Lock()
	defer b.mu.Unlock()
	delete(b.on, r)
}
