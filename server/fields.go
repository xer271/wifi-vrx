package main

import (
	"bufio"
	"context"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"log"
	"net"
	"strings"
	"sync"
	"time"
)

// The recording stream wvrx-live writes on fd 3: per analog field a 32-byte header (WVRF, version, flags, width,
// height, field number, host µs, payload size) and a 720x480 NV12 picture. See decoder/src/fields.rs.
const (
	fieldHeader      = 32
	fieldW, fieldH   = 720, 480
	fieldSize        = fieldW * fieldH * 3 / 2
	fieldFlagLocked  = 1
	fieldClientQueue = 8 // about 130 ms of fields
)

// fieldHub serves one receiver's field stream to every client of its TCP listener on localhost. It outlives the
// receiver's pipeline, so a restart only pauses the stream. A client that falls behind loses fields rather than
// holding up the others.
type fieldHub struct {
	ln net.Listener

	mu      sync.Mutex
	clients map[chan []byte]struct{}
}

func newFieldHub(ctx context.Context, addr string) (*fieldHub, error) {
	ln, err := net.Listen("tcp", addr)
	if err != nil {
		return nil, err
	}
	h := &fieldHub{ln: ln, clients: map[chan []byte]struct{}{}}
	go func() {
		<-ctx.Done()
		ln.Close()
	}()
	go h.accept()
	return h, nil
}

func (h *fieldHub) Addr() string {
	if h == nil {
		return ""
	}
	return h.ln.Addr().String()
}

func (h *fieldHub) accept() {
	for {
		c, err := h.ln.Accept()
		if err != nil {
			return
		}
		go h.serve(c)
	}
}

func (h *fieldHub) serve(c net.Conn) {
	defer c.Close()
	ch := make(chan []byte, fieldClientQueue)
	h.mu.Lock()
	h.clients[ch] = struct{}{}
	h.mu.Unlock()
	defer func() {
		h.mu.Lock()
		delete(h.clients, ch)
		h.mu.Unlock()
	}()
	// A closed connection shows up as a read error.
	gone := make(chan struct{})
	go func() {
		io.Copy(io.Discard, c)
		close(gone)
	}()
	for {
		select {
		case f := <-ch:
			c.SetWriteDeadline(time.Now().Add(2 * time.Second))
			if _, err := c.Write(f); err != nil {
				return
			}
		case <-gone:
			return
		}
	}
}

// send hands one whole frame (header and picture) to every client. Frames are shared, read only.
func (h *fieldHub) send(f []byte) {
	h.mu.Lock()
	defer h.mu.Unlock()
	for ch := range h.clients {
		select {
		case ch <- f:
		default:
		}
	}
}

var errFieldFormat = errors.New("not a WVRF field stream")

// readFields passes each frame wvrx-live writes to the hub until the stream ends.
func (h *fieldHub) readFields(r io.Reader) error {
	br := bufio.NewReaderSize(r, 1<<20)
	for {
		f := make([]byte, fieldHeader, fieldHeader+fieldSize)
		if _, err := io.ReadFull(br, f); err != nil {
			return err
		}
		if string(f[:4]) != "WVRF" {
			return errFieldFormat
		}
		size := binary.LittleEndian.Uint32(f[24:28])
		if size > 4*fieldSize {
			return fmt.Errorf("field of %d bytes", size)
		}
		f = f[:fieldHeader+int(size)]
		if _, err := io.ReadFull(br, f[fieldHeader:]); err != nil {
			return err
		}
		h.send(f)
	}
}

// encodeField writes a header for a picture, as wvrx-live does.
func encodeField(flags uint16, number uint32, hostUS uint64, picture []byte) []byte {
	f := make([]byte, fieldHeader, fieldHeader+len(picture))
	copy(f, "WVRF")
	binary.LittleEndian.PutUint16(f[4:], 1)
	binary.LittleEndian.PutUint16(f[6:], flags)
	binary.LittleEndian.PutUint16(f[8:], fieldW)
	binary.LittleEndian.PutUint16(f[10:], fieldH)
	binary.LittleEndian.PutUint32(f[12:], number)
	binary.LittleEndian.PutUint64(f[16:], hostUS)
	binary.LittleEndian.PutUint32(f[24:], uint32(len(picture)))
	return append(f, picture...)
}

// fakeFields makes a fake receiver's field stream: grey with a bar that moves a step a field, at NTSC's 59.94
// fields a second, stamped with the host clock and locked unless the channel is in L band (which fakes treat as
// empty).
func (h *fieldHub) fakeFields(ctx context.Context, channel string) {
	locked := !strings.HasPrefix(channel, "L")
	period := time.Second * 1001 / 60000
	start := time.Now()
	base := make([]byte, fieldSize)
	for i := range fieldW * fieldH {
		base[i] = 60
	}
	for i := fieldW * fieldH; i < fieldSize; i++ {
		base[i] = 128
	}
	// A band per channel number, so two fakes look different.
	if n := channel[len(channel)-1] - '0'; n >= 1 && n <= 8 {
		for y := 40; y < 80; y++ {
			for x := 40; x < 40+int(n)*60; x++ {
				base[y*fieldW+x] = 200
			}
		}
	}
	var flags uint16
	if locked {
		flags = fieldFlagLocked
	}
	for n := uint32(0); ; n++ {
		due := start.Add(time.Duration(n) * period)
		select {
		case <-ctx.Done():
			return
		case <-time.After(time.Until(due)):
		}
		pic := append([]byte(nil), base...)
		x0 := int(n*6) % (fieldW - 24)
		for y := 120; y < fieldH; y++ {
			row := pic[y*fieldW:]
			for x := x0; x < x0+24; x++ {
				row[x] = 235
			}
		}
		h.send(encodeField(flags, n, hostNowUS(), pic))
	}
}

func logFieldEnd(id string, err error) {
	if err != nil && !errors.Is(err, io.EOF) && !errors.Is(err, io.ErrUnexpectedEOF) {
		log.Printf("%s fields: %v", id, err)
	}
}
