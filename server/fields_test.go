package main

import (
	"bytes"
	"encoding/binary"
	"io"
	"net"
	"testing"
	"time"

	"github.com/stretchr/testify/require"
)

func TestFieldHubRelaysFrames(t *testing.T) {
	h, err := newFieldHub(t.Context(), "127.0.0.1:0")
	require.NoError(t, err)
	c, err := net.Dial("tcp", h.Addr())
	require.NoError(t, err)
	defer c.Close()
	// Wait for the hub to take the client on.
	require.Eventually(t, func() bool {
		h.mu.Lock()
		defer h.mu.Unlock()
		return len(h.clients) == 1
	}, time.Second, 5*time.Millisecond)

	pic := bytes.Repeat([]byte{7}, fieldSize)
	var stream bytes.Buffer
	stream.Write(encodeField(fieldFlagLocked, 1, 1000, pic))
	stream.Write(encodeField(0, 2, 17683, pic))
	require.ErrorIs(t, h.readFields(&stream), io.EOF)

	for _, want := range []struct {
		flags uint16
		host  uint64
	}{{fieldFlagLocked, 1000}, {0, 17683}} {
		f := make([]byte, fieldHeader+fieldSize)
		c.SetReadDeadline(time.Now().Add(time.Second))
		_, err := io.ReadFull(c, f)
		require.NoError(t, err)
		require.Equal(t, "WVRF", string(f[:4]))
		require.Equal(t, want.flags, binary.LittleEndian.Uint16(f[6:]))
		require.Equal(t, want.host, binary.LittleEndian.Uint64(f[16:]))
		require.Equal(t, pic, f[fieldHeader:])
	}
}
