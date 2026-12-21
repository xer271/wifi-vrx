package main

import (
	"log"
	"os"
	"path/filepath"
	"runtime"
	"strings"

	"golang.org/x/sys/cpu"
)

// pickLive prefers an AVX2 build of wvrx-live beside the given one (wvrx-live-avx2, or wvrx-live-avx2.exe) when this
// CPU has AVX2: on a Ryzen 7 5800X it took 52 % of a core for one analog receiver against 140 % for the baseline
// x86-64 build. Any other CPU, or no such file, keeps the binary as given.
func pickLive(live string) string {
	if runtime.GOARCH != "amd64" || !cpu.X86.HasAVX2 {
		return live
	}
	ext := filepath.Ext(live)
	base := strings.TrimSuffix(live, ext)
	for _, c := range []string{base + "-avx2" + ext, base + "-avx2.exe"} {
		if st, err := os.Stat(c); err == nil && !st.IsDir() {
			log.Printf("using %s (this CPU has AVX2)", c)
			return c
		}
	}
	return live
}
