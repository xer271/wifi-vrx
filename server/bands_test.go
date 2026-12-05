package main

import (
	"testing"

	"github.com/stretchr/testify/assert"
	"github.com/stretchr/testify/require"
)

func TestChannelMHz(t *testing.T) {
	ch, mhz, err := channelMHz(" r4 ")
	require.NoError(t, err)
	assert.Equal(t, "R4", ch)
	assert.Equal(t, 5769, mhz)

	ch, mhz, err = channelMHz("5760")
	require.NoError(t, err)
	assert.Equal(t, "F2", ch)
	assert.Equal(t, 5760, mhz)

	ch, _, err = channelMHz("5880")
	require.NoError(t, err)
	assert.Equal(t, "R7", ch)

	_, _, err = channelMHz("5660")
	assert.Error(t, err)
	_, _, err = channelMHz("R9")
	assert.Error(t, err)
}
