package main

import (
	"testing"

	"github.com/stretchr/testify/assert"
)

func TestIQArgsPassNothingNewByDefault(t *testing.T) {
	assert.Equal(t, []string{"--digital-offset", "0", "--digital-level", "450,900"}, iqArgs("0", "450,900", "", false))
	assert.Equal(t, []string{"--digital-offset", "0", "--digital-level", "450,900", "--digital-start-gain", "6", "--fast-attack"},
		iqArgs("0", "450,900", "6", true))
}
