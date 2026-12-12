package main

import (
	"testing"

	"github.com/stretchr/testify/assert"
)

func TestUSBBudgetCapsEachBus(t *testing.T) {
	b := newUSBBudget(2)
	r1, r2, r3 := &receiver{Bus: 0}, &receiver{Bus: 0}, &receiver{Bus: 0}
	other := &receiver{Bus: 1}
	assert.True(t, b.take(r1))
	assert.True(t, b.take(r1))
	assert.True(t, b.take(r2))
	assert.False(t, b.take(r3))
	assert.True(t, b.take(other))
	b.give(r1)
	assert.True(t, b.take(r3))
}
