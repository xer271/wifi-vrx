package main

import (
	"fmt"
	"strconv"
	"strings"
)

// The 5.8 GHz video bands, as Betaflight's VTX tables name them; the same table as wvrx-iq's.
var bands = []struct {
	Name string `json:"name"`
	MHz  [8]int `json:"mhz"`
}{
	{"A", [8]int{5865, 5845, 5825, 5805, 5785, 5765, 5745, 5725}},
	{"B", [8]int{5733, 5752, 5771, 5790, 5809, 5828, 5847, 5866}},
	{"E", [8]int{5705, 5685, 5665, 5645, 5885, 5905, 5925, 5945}},
	{"F", [8]int{5740, 5760, 5780, 5800, 5820, 5840, 5860, 5880}},
	{"R", [8]int{5658, 5695, 5732, 5769, 5806, 5843, 5880, 5917}},
	{"L", [8]int{5362, 5399, 5436, 5473, 5510, 5547, 5584, 5621}},
}

// channelMHz normalises a channel name such as "r4" to "R4", or names a frequency in MHz such as "5769", and gives
// its frequency.
func channelMHz(ch string) (string, int, error) {
	ch = strings.ToUpper(strings.TrimSpace(ch))
	if mhz, err := strconv.Atoi(ch); err == nil {
		// Raceband first, so 5880 is R7 rather than F8.
		for _, raceband := range []bool{true, false} {
			for _, b := range bands {
				if (b.Name == "R") != raceband {
					continue
				}
				for i, f := range b.MHz {
					if f == mhz {
						return fmt.Sprintf("%s%d", b.Name, i+1), mhz, nil
					}
				}
			}
		}
		return "", 0, fmt.Errorf("%d MHz is not a channel in the band table", mhz)
	}
	if len(ch) == 2 && ch[1] >= '1' && ch[1] <= '8' {
		for _, b := range bands {
			if b.Name[0] == ch[0] {
				return ch, b.MHz[ch[1]-'1'], nil
			}
		}
	}
	return "", 0, fmt.Errorf("unknown channel %q", ch)
}
