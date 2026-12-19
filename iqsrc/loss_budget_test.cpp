// SPDX-License-Identifier: GPL-2.0-only
// Checks the loss budget wifi-sdr's stream applies (patches/wifi-sdr-macos.patch): one stall up to max_run a second
// rides over, but steady loss past a tenth of the banks still restarts.
#include <cstdio>
#include <cstdlib>

#include "stream88xx.h"

using wsdr::LossBudget;

static int failed = 0;

static void expect(bool got, bool want, const char *what) {
  if (got != want) {
    std::fprintf(stderr, "FAIL %s: over=%d, want %d\n", what, got, want);
    failed++;
  }
}

// Feeds a second of banks, losing lose(seq) before each, and returns whether the budget was ever over.
template <typename F> static bool second(LossBudget &b, uint32_t &seq, F lose) {
  bool over = false;
  for (uint32_t end = seq + b.win_banks; seq < end; seq++)
    over |= b.over(seq, lose(seq));
  return over;
}

int main() {
  // 20 MS/s: a bank is 409.6 us, so a second is 2441 banks and 200 ms is 488.
  const uint32_t win = 2441, stall200 = 488;
  {
    LossBudget b{stall200, win};
    uint32_t seq = 0;
    expect(second(b, seq, [](uint32_t s) { return s == 100 ? 171u : 0u; }), false, "one 70 ms stall");
    expect(second(b, seq, [&](uint32_t s) { return s % win == 100 ? stall200 : 0u; }), false, "one 200 ms stall");
    expect(second(b, seq, [&](uint32_t s) { return s % win == 100 ? stall200 : s % 25 == 0; }), false,
           "a 200 ms stall and 4 % lost");
  }
  {
    LossBudget b{stall200, win};
    uint32_t seq = 0;
    expect(second(b, seq, [](uint32_t s) { return s % 7 == 0 ? 1u : 0u; }), true, "14 % lost steadily");
  }
  {
    LossBudget b{stall200, win};
    uint32_t seq = 0;
    expect(second(b, seq, [](uint32_t s) { return s == 100 || s == 1200 ? 366u : 0u; }), true,
           "two 150 ms stalls in a second");
  }
  {
    // The old budget: 50 ms, so a 70 ms stall is over by the late-run limit before this one, and a 200 ms stall here.
    LossBudget b{122, win};
    uint32_t seq = 0;
    expect(second(b, seq, [](uint32_t s) { return s == 100 ? 488u : 0u; }), true, "200 ms over a 50 ms budget");
  }
  if (failed)
    return 1;
  std::printf("ok\n");
}
