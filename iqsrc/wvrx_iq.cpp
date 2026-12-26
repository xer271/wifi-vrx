// SPDX-License-Identifier: GPL-2.0-only
// wvrx-iq: one Wi-Fi adapter (RTL8812BU) as an IQ source on stdout, for the wvrx decoders.
//
//   wvrx-iq --freq R4|5800 [--rate 10|20|40] [--offset MHZ] [--gain DB | --agc] [--path a|b] [--bus N --port P] [--seconds S] [--max-backlog MS]
//           [--max-stall MS] [--digital-offset MHZ] [--digital-level LOW,HIGH] [--digital-rate 20|40] [--digital-start-gain DB] [--fast-attack]
//   wvrx-iq --list
//
// stdout: frames of a 48-byte header (AVIQ, u16 version 2, u16 flags, u32 gen, u32 samples, u64 seq, f64 fs,
// f64 shift_hz, u64 host_us; little-endian) and then the samples as int16 I, Q (the 12-bit values, unscaled). flags
// bit 0: a bank was dropped before this one. seq counts every bank, lost ones too, so a gap says how many were lost.
// shift_hz: the requested frequency less the hardware centre, which the consumer mixes to 0 Hz. gen changes when the
// stream restarts (reset any lock). host_us: when the bank reached the host, CLOCK_UPTIME_RAW (macOS),
// QueryPerformanceCounter (Windows) or CLOCK_MONOTONIC_RAW in µs.
// stdin, one command a line: "freq MHZ", "gain DB", "agc", "auto" (host gain control, the default), "rate 20|40",
// "mode digital" (--digital-rate, default 40 MS/s, the digital video centre offset and level) or "mode analog" (back). stderr: a JSON status line a second.
// Host gain control measures the level every 4,000,000 words (100 ms at 40 MS/s, 200 ms at analog's 20) and steps
// +2, -2 or -6 dB. --fast-attack also checks every 25 ms, in either mode, and steps straight down to the middle of the
// level range when it is too high. --digital-start-gain sets the gain on switching to digital video. Both are off by default.
//
// A USB stall of up to --max-stall (default 200 ms) drops the banks it costs and the stream goes on; a longer one
// restarts it. Each stall of 10 ms or more is logged as {"ev":"stall",...}, and the status line counts them.
//
// The sink runs on libusb's event thread and only copies; unpacking and writing happen on the main thread.
#include <algorithm>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <csignal>
#include <cstdio>
#include <cstdlib>
#include <cmath>
#include <cctype>
#include <cstring>
#include <ctime>
#include <mutex>
#include <string>
#include <thread>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#include <windows.h>
#else
#include <poll.h>
#include <sys/wait.h>
#endif
#ifdef __APPLE__
#include <mach-o/dyld.h>
#include <pthread/qos.h>
#endif
#ifndef _WIN32
#include <unistd.h>
#endif
#include <vector>

#include <libusb.h>

#include "receiver.h"
#include "usbmode.h"
#include "stream88xx.h"
#include "stream_cu.h"

using namespace wsdr;

namespace {

constexpr size_t kBank = 65536;
constexpr size_t kRing = 512; // 32 MiB: about 0.8 s at 40 MS/s

struct Slot {
  uint8_t data[kBank];
  size_t bytes;
  BankMeta meta;
  bool dropped_before;
  uint64_t seq; // meta.seq plus every bank lost before it
  uint64_t host_us;
};

#pragma pack(push, 1)
struct Header {
  char magic[4] = {'A', 'V', 'I', 'Q'};
  uint16_t version = 2;
  uint16_t flags = 0;
  uint32_t gen = 0;
  uint32_t samples = 0;
  uint64_t seq = 0;
  double fs = 0;
  double shift_hz = 0;
  uint64_t host_us = 0;
};
#pragma pack(pop)
static_assert(sizeof(Header) == 48);

// The clock the lap timer stamps video and RSSI with, so a bank's time lines up with both.
uint64_t host_now_us() {
#if defined(__APPLE__)
  return clock_gettime_nsec_np(CLOCK_UPTIME_RAW) / 1000;
#elif defined(_WIN32)
  LARGE_INTEGER c, f;
  QueryPerformanceCounter(&c);
  QueryPerformanceFrequency(&f);
  if (f.QuadPart <= 0)
    return 0;
  return uint64_t(c.QuadPart / f.QuadPart) * 1000000 + uint64_t(c.QuadPart % f.QuadPart) * 1000000 / uint64_t(f.QuadPart);
#else
  timespec ts{};
  clock_gettime(CLOCK_MONOTONIC_RAW, &ts);
  return uint64_t(ts.tv_sec) * 1000000 + uint64_t(ts.tv_nsec) / 1000;
#endif
}

// Banks lost before the ones still to come: shipped late upstream, or no room in the ring.
std::atomic<uint64_t> lost_banks{0};
// Stalls ridden over, their total length, and the newest one's, written by the sink and logged by the main loop.
constexpr double kStallLogUS = 10000;
std::atomic<uint64_t> stalls{0}, stall_us_total{0}, last_stall_banks{0}, last_stall_us{0};

std::vector<Slot> ring(kRing);
std::atomic<uint64_t> head{0}, tail{0}, drops{0};
std::atomic<bool> drop_pending{false}, quit{false};
// SIGINT or SIGTERM: stop and close the adapter cleanly rather than leave it streaming.
volatile std::sig_atomic_t stop_req = 0;
std::mutex mu;
std::condition_variable cv;

bool write_all(const void *p, size_t n) {
  auto *b = static_cast<const uint8_t *>(p);
  while (n) {
#ifdef _WIN32
    const int w = ::_write(1, b, static_cast<unsigned>(std::min<size_t>(n, 1u << 30)));
#else
    const ssize_t w = ::write(1, b, n);
#endif
    if (w <= 0)
      return false;
    b += w;
    n -= static_cast<size_t>(w);
  }
  return true;
}

double mhz_or_hz(const char *v) {
  const double f = std::strtod(v, nullptr);
  return std::fabs(f) < 1e5 ? f * 1e6 : f;
}

// The 5.8 GHz video bands, as Betaflight's VTX tables name them.
struct Band {
  char name;
  int mhz[8];
};
constexpr Band kBands[] = {
    {'A', {5865, 5845, 5825, 5805, 5785, 5765, 5745, 5725}},
    {'B', {5733, 5752, 5771, 5790, 5809, 5828, 5847, 5866}},
    {'E', {5705, 5685, 5665, 5645, 5885, 5905, 5925, 5945}},
    {'F', {5740, 5760, 5780, 5800, 5820, 5840, 5860, 5880}},
    {'R', {5658, 5695, 5732, 5769, 5806, 5843, 5880, 5917}},
    {'L', {5362, 5399, 5436, 5473, 5510, 5547, 5584, 5621}},
};

// A channel name such as R4, or a frequency in MHz or Hz; NAN if it is neither.
double carrier_of(const char *v) {
  if (std::isalpha(static_cast<unsigned char>(v[0])) && v[1] >= '1' && v[1] <= '8' && !v[2])
    for (const auto &b : kBands)
      if (b.name == std::toupper(static_cast<unsigned char>(v[0])))
        return b.mhz[v[1] - '1'] * 1e6;
  char *end = nullptr;
  std::strtod(v, &end);
  return end != v && !*end ? mhz_or_hz(v) : NAN;
}

// Host-side gain control, unless a gain or the chip's AGC was asked for: the chip's AGC hunts on FM video, and
// past an I/Q magnitude of about 1100 the front end compresses and the picture fills with colour noise.
std::atomic<bool> level_auto{true};
constexpr double kLevelLow = 450, kLevelHigh = 900, kLevelFar = 1000;
std::atomic<double> level_low{kLevelLow}, level_high{kLevelHigh};

// Digital video's settings, to tune on the Wi-Fi adapter once a VTX is on air: the centre's offset from the carrier (the 23.4 MHz
// signal fills most of 40 MS/s, so the analog rule's +10 MHz would push one edge to the filter skirt) and the level
// host gain control holds.
double digital_offset = 0, digital_low = kLevelLow, digital_high = kLevelHigh, digital_rate = 40;
// Untested on a live VTX: a signal that jumps past the compression point stays broken for one slow window per
// -2/-6 dB step, and a strong digital video VTX starting at 20 dB loses the first ~0.3 s.
bool fast_attack = false;
double digital_start_gain = NAN;
constexpr double kAttackMaxDb = 18;

// The receiver notches its own centre (DC), and FM video crossing it bands at whatever brightness sits there; so
// at 40 MS/s the centre goes this far above the carrier, and wvrx-live mixes the carrier back down.
std::atomic<double> carrier{5800e6}, offset_req{NAN};
double offset_for(int rate_sel) {
  const double o = offset_req.load();
  if (!std::isnan(o)) return o;
  if (rate_sel <= 1) return 10e6;
  // At 20 MS/s the adapter tunes on a 5 MHz grid: the notch goes 4 to 7 MHz above the carrier (above white), or
  // failing that 7 MHz below (under the sync tip); 8 above loses the sync tip past the filter edge.
  const double c = carrier.load();
  const double d = std::ceil((c + 4e6) / 5e6) * 5e6 - c;
  return d > 7.5e6 ? d - 15e6 : d;
}

int rate_sel_of(double msps) { return msps > 30 ? 1 : msps > 15 ? 2 : 3; }

void control(Receiver &rx) {
  char line[256];
  while (!quit && std::fgets(line, sizeof line, stdin)) {
    RxSettings s = rx.settings();
    char cmd[32] = {}, arg[32] = {};
    const int n = std::sscanf(line, "%31s %31s", cmd, arg);
    if (n < 1)
      continue;
    const std::string c = cmd;
    const double v = std::strtod(arg, nullptr);
    if (c == "freq" && n == 2 && !std::isnan(carrier_of(arg)))
      carrier = carrier_of(arg);
    else if (c == "gain" && n == 2)
      s.gain_db = v, s.agc = false, level_auto = false;
    else if (c == "agc")
      s.agc = true, level_auto = false;
    else if (c == "auto")
      s.agc = false, level_auto = true;
    else if (c == "rate" && n == 2)
      s.rate_sel = rate_sel_of(v);
    else if (c == "mode" && std::string(arg) == "digital") {
      s.rate_sel = rate_sel_of(digital_rate), offset_req = digital_offset, level_low = digital_low, level_high = digital_high;
      if (level_auto && !std::isnan(digital_start_gain))
        s.gain_db = digital_start_gain;
    } else if (c == "mode" && std::string(arg) == "analog")
      s.rate_sel = 2, offset_req = NAN, level_low = kLevelLow, level_high = kLevelHigh;
    else {
      std::fprintf(stderr, "{\"ev\":\"error\",\"error\":\"unknown command\"}\n");
      continue;
    }
    s.freq = carrier + offset_for(s.rate_sel);
    rx.set(s);
  }
}

struct Adapter {
  int bus;
  std::string port;
  bool superspeed;
};

std::vector<Adapter> adapters() {
  std::vector<Adapter> out;
  libusb_context *ctx = nullptr;
  if (libusb_init(&ctx) != 0)
    return out;
  libusb_device **list = nullptr;
  const ssize_t n = libusb_get_device_list(ctx, &list);
  for (ssize_t i = 0; i < n; i++) {
    libusb_device_descriptor dd{};
    if (libusb_get_device_descriptor(list[i], &dd) != 0 || realtek_pid(dd.idVendor, dd.idProduct) != kPid8812bu)
      continue;
    uint8_t ports[8];
    const int np = libusb_get_port_numbers(list[i], ports, sizeof ports);
    std::string path;
    for (int k = 0; k < np; k++)
      path += (k ? "." : "") + std::to_string(ports[k]);
    out.push_back({libusb_get_bus_number(list[i]), path, libusb_get_device_speed(list[i]) >= LIBUSB_SPEED_SUPER});
  }
  libusb_free_device_list(list, 1);
  libusb_exit(ctx);
  return out;
}

// libusb_exit deadlocks on macOS when the device detaches during it, which the switch makes it do; so the request
// runs in a child that is killed once it has answered. The child execs a fresh wvrx-iq, since macOS forbids
// CoreFoundation (which libusb has already used here) after a bare fork.
#ifdef _WIN32
// Windows: the same request in a child (a fresh wvrx-iq), which is killed once it has answered or after 5 s.
Usb3Switch switch_usb3(int bus, const std::string &port, std::string &why) {
  char self[4096];
  const DWORD len = GetModuleFileNameA(nullptr, self, sizeof self);
  if (len == 0 || len >= sizeof self)
    return Usb3Switch::Failed;
  SECURITY_ATTRIBUTES sa{sizeof sa, nullptr, TRUE};
  HANDLE rd = nullptr, wr = nullptr;
  if (!CreatePipe(&rd, &wr, &sa, 0))
    return Usb3Switch::Failed;
  SetHandleInformation(rd, HANDLE_FLAG_INHERIT, 0);
  std::string cmd = std::string("\"") + self + "\" --usb3-request " + std::to_string(bus) + " \"" + port + "\"";
  STARTUPINFOA si{};
  si.cb = sizeof si;
  si.dwFlags = STARTF_USESTDHANDLES;
  si.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
  si.hStdOutput = wr;
  si.hStdError = GetStdHandle(STD_ERROR_HANDLE);
  PROCESS_INFORMATION pi{};
  const bool started = CreateProcessA(nullptr, cmd.data(), nullptr, nullptr, TRUE, CREATE_NO_WINDOW, nullptr, nullptr, &si, &pi);
  CloseHandle(wr);
  char buf[512];
  DWORD n = 0;
  bool got = false;
  if (started) {
    // The child writes its answer once and exits; wait for either, then read what is there.
    for (int i = 0; i < 100 && !got; i++) {
      DWORD avail = 0;
      if (PeekNamedPipe(rd, nullptr, 0, nullptr, &avail, nullptr) && avail > 0)
        got = ReadFile(rd, buf, sizeof buf - 1, &n, nullptr) && n > 0;
      else if (WaitForSingleObject(pi.hProcess, 50) == WAIT_OBJECT_0) {
        got = PeekNamedPipe(rd, nullptr, 0, nullptr, &avail, nullptr) && avail > 0 &&
              ReadFile(rd, buf, sizeof buf - 1, &n, nullptr) && n > 0;
        break;
      }
    }
    TerminateProcess(pi.hProcess, 1);
    WaitForSingleObject(pi.hProcess, 2000);
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
  }
  CloseHandle(rd);
  if (!got) {
    const auto all = adapters();
    const bool gone = std::none_of(all.begin(), all.end(), [&](const Adapter &a) { return a.bus == bus && a.port == port && !a.superspeed; });
    why = gone ? "no answer, but it left USB 2" : "no answer";
    return started && gone ? Usb3Switch::Requested : Usb3Switch::Failed;
  }
  buf[n] = 0;
  char *rest = nullptr;
  const long r = std::strtol(buf, &rest, 10);
  why = *rest ? rest + 1 : "";
  return static_cast<Usb3Switch>(r);
}
#else
Usb3Switch switch_usb3(int bus, const std::string &port, std::string &why) {
  char self[4096];
  int fd[2];
#ifdef __APPLE__
  uint32_t size = sizeof self;
  const bool found = _NSGetExecutablePath(self, &size) == 0;
#else
  const ssize_t len = readlink("/proc/self/exe", self, sizeof self - 1);
  const bool found = len > 0;
  if (found)
    self[len] = 0;
#endif
  if (!found || pipe(fd) != 0)
    return Usb3Switch::Failed;
  const std::string bus_s = std::to_string(bus);
  const pid_t pid = fork();
  if (pid == 0) {
    close(fd[0]);
    dup2(fd[1], 1);
    execl(self, self, "--usb3-request", bus_s.c_str(), port.c_str(), static_cast<char *>(nullptr));
    _exit(127);
  }
  close(fd[1]);
  // A pipe write is atomic below PIPE_BUF, so the whole answer arrives in one read. The request can deadlock
  // before answering; then the adapter leaving its USB 2 address is the answer.
  char buf[512];
  pollfd pfd{fd[0], POLLIN, 0};
  const ssize_t n = pid > 0 && poll(&pfd, 1, 5000) == 1 ? read(fd[0], buf, sizeof buf - 1) : -1;
  close(fd[0]);
  if (pid > 0) {
    kill(pid, SIGKILL);
    waitpid(pid, nullptr, 0);
  }
  if (n <= 0) {
    const auto all = adapters();
    const bool gone = std::none_of(all.begin(), all.end(), [&](const Adapter &a) { return a.bus == bus && a.port == port && !a.superspeed; });
    why = gone ? "no answer, but it left USB 2" : "no answer";
    return pid > 0 && gone ? Usb3Switch::Requested : Usb3Switch::Failed;
  }
  buf[n] = 0;
  char *rest = nullptr;
  const long r = std::strtol(buf, &rest, 10);
  why = *rest ? rest + 1 : "";
  return static_cast<Usb3Switch>(r);
}
#endif

// The adapter to use, switched to USB 3 first: a cold-plugged one enumerates at USB 2, too slow for 20 MS/s.
bool pick(int &bus, std::string &port) {
  auto match = [&](const Adapter &a) { return (bus < 0 || a.bus == bus) && (port.empty() || a.port == port); };
  for (int tries = 0; tries < 2; tries++) {
    const auto all = adapters();
    const auto it = std::find_if(all.begin(), all.end(), match);
    if (it == all.end())
      return false;
    bus = it->bus;
    port = it->port;
    if (it->superspeed)
      return true;
    std::string why;
    const Usb3Switch r = switch_usb3(bus, port, why);
    std::fprintf(stderr, "{\"ev\":\"usb3\",\"bus\":%d,\"port\":\"%s\",\"result\":\"%s\",\"detail\":\"%s\"}\n", bus,
                 port.c_str(), usb3_switch_name(r), why.c_str());
    if (r != Usb3Switch::Requested)
      return true;
    // It re-enumerates, possibly on another bus; find it again by any address.
    bus = -1;
    port.clear();
    std::this_thread::sleep_for(std::chrono::seconds(3));
  }
  return true;
}

} // namespace

// QoS class from WVRX_QOS (interactive by default, default, utility, background); later threads inherit it.
// macOS QoS classes; on Windows interactive raises the thread priority so the stream keeps up beside OBS, and
// utility or background lower it. Linux has no QoS classes, and its scheduler keeps the process on the cores it chooses.
#if defined(_WIN32)
static void set_qos() {
  const char *e = std::getenv("WVRX_QOS");
  const std::string q = e ? e : "";
  int prio;
  if (q.empty() || q == "interactive")
    prio = THREAD_PRIORITY_HIGHEST;
  else if (q == "utility")
    prio = THREAD_PRIORITY_BELOW_NORMAL;
  else if (q == "background")
    prio = THREAD_PRIORITY_LOWEST;
  else
    return;
  SetThreadPriority(GetCurrentThread(), prio);
}
#elif !defined(__APPLE__)
static void set_qos() {}
#else
static void set_qos() {
  const char *e = std::getenv("WVRX_QOS");
  const std::string q = e ? e : "";
  qos_class_t c;
  if (q.empty() || q == "interactive")
    c = QOS_CLASS_USER_INTERACTIVE;
  else if (q == "utility")
    c = QOS_CLASS_UTILITY;
  else if (q == "background")
    c = QOS_CLASS_BACKGROUND;
  else
    return;
  pthread_set_qos_class_self_np(c, 0);
}
#endif

int main(int argc, char **argv) {
#ifdef _WIN32
  // Binary stdout: no newline translation in the IQ stream.
  _setmode(1, _O_BINARY);
  // The MSVCRT buffers stderr when it is a pipe, which held status lines back for seconds and cut them off at a
  // restart; the server reads them as they come.
  setvbuf(stderr, nullptr, _IONBF, 0);
#else
  std::signal(SIGPIPE, SIG_IGN);
#endif
  std::signal(SIGINT, [](int) { stop_req = 1; });
  std::signal(SIGTERM, [](int) { stop_req = 1; });
  set_qos();
  RxSettings set;
  set.max_stall_us = 200000;
  bool usb3_only = false;
  if (argc == 4 && std::string(argv[1]) == "--usb3-request") {
    std::string w;
    const Usb3Switch r = request_usb3(kPid8812bu, std::atoi(argv[2]), argv[3], &w);
    const std::string msg = std::to_string(static_cast<int>(r)) + " " + w;
#ifdef _WIN32
    (void)!_write(1, msg.data(), static_cast<unsigned>(msg.size()));
#else
    (void)!write(1, msg.data(), msg.size());
#endif
    _exit(0);
  }
  set.rate_sel = 2;
  set.gain_db = 20;
  int bus = -1;
  std::string port;
  bool path_b = false;
  double seconds = 0;
  // Signal older than this when it reaches the front of the ring is skipped: live video, not a recording.
  double max_backlog = 0.1;
  for (int i = 1; i < argc; i++) {
    const std::string k = argv[i];
    const char *v = i + 1 < argc ? argv[i + 1] : "";
    if (k == "--freq" && !std::isnan(carrier_of(v))) carrier = carrier_of(v), i++;
    else if (k == "--offset") offset_req = mhz_or_hz(v), i++;
    else if (k == "--digital-offset") digital_offset = mhz_or_hz(v), i++;
    else if (k == "--digital-rate") digital_rate = std::strtod(v, nullptr), i++;
    else if (k == "--digital-level" && std::sscanf(v, "%lf,%lf", &digital_low, &digital_high) == 2) i++;
    else if (k == "--fast-attack") fast_attack = true;
    else if (k == "--digital-start-gain") digital_start_gain = std::strtod(v, nullptr), i++;
    else if (k == "--rate") set.rate_sel = rate_sel_of(std::strtod(v, nullptr)), i++;
    else if (k == "--gain") set.gain_db = std::strtod(v, nullptr), level_auto = false, i++;
    else if (k == "--agc") set.agc = true, level_auto = false;
    else if (k == "--path") path_b = std::string(v) == "b", i++;
    else if (k == "--bus") bus = std::atoi(v), i++;
    else if (k == "--port") port = v, i++;
    else if (k == "--seconds") seconds = std::strtod(v, nullptr), i++;
    else if (k == "--max-backlog") max_backlog = std::strtod(v, nullptr) / 1e3, i++;
    else if (k == "--max-stall") set.max_stall_us = static_cast<int>(std::strtod(v, nullptr) * 1e3), i++;
    else if (k == "--usb3") usb3_only = true;
    else if (k == "--list") {
      for (const auto &a : adapters())
        std::printf("bus %d port %s usb %d\n", a.bus, a.port.c_str(), a.superspeed ? 3 : 2);
      return 0;
    }
    else {
      std::fprintf(stderr, "usage: wvrx-iq --freq CHANNEL|MHZ [--rate 10|20|40] [--offset MHZ] [--gain DB | --agc] [--path a|b] [--bus N --port P] [--digital-offset MHZ] [--digital-level LOW,HIGH] [--digital-rate 20|40] "
                           "[--digital-start-gain DB] [--fast-attack] [--seconds S] [--max-backlog MS] [--max-stall MS] | --usb3 [--bus N --port P] | --list\n");
      return 2;
    }
  }
  if (usb3_only) {
    // Switch one adapter and exit, so a supervisor can address each adapter by its USB 3 bus and port.
    for (const auto &a : adapters())
      if ((bus < 0 || a.bus == bus) && (port.empty() || a.port == port)) {
        std::string why;
        const Usb3Switch r = a.superspeed ? Usb3Switch::NotNeeded : switch_usb3(a.bus, a.port, why);
        std::printf("%s\n", usb3_switch_name(r));
        return r == Usb3Switch::Failed ? 1 : 0;
      }
    return 3;
  }
#ifdef _WIN32
  if (_isatty(1)) {
#else
  if (isatty(1)) {
#endif
    std::fprintf(stderr, "wvrx-iq writes binary IQ; pipe it into wvrx-live\n");
    return 2;
  }
  if (!pick(bus, port)) {
    std::fprintf(stderr, "{\"ev\":\"open\",\"ok\":0,\"error\":\"adapter not found\"}\n");
    return 3;
  }
  Receiver rx(std::make_shared<Logger>());
  try {
    set.freq = carrier + offset_for(set.rate_sel);
    rx.open(kPid8812bu, set, bus, port);
  } catch (const std::exception &e) {
    std::fprintf(stderr, "{\"ev\":\"open\",\"ok\":0,\"error\":\"%s\"}\n", e.what());
    return 3;
  }
  const RxCaps caps = rx.caps();
  std::fprintf(stderr, "{\"ev\":\"open\",\"ok\":1,\"chip\":\"%s\",\"superspeed\":%d,\"paths\":%d}\n", caps.chip.c_str(),
               caps.superspeed, caps.paths);
  rx.start([](const uint8_t *bank, size_t n, const BankMeta &m) {
    const uint64_t now = host_now_us();
    if (m.skipped) {
      drops += m.skipped;
      lost_banks += m.skipped;
      drop_pending = true;
      const double us = m.fs > 0 ? m.skipped * (n / 8.0) / m.fs * 1e6 : 0;
      if (us >= kStallLogUS) {
        last_stall_banks = m.skipped;
        last_stall_us = static_cast<uint64_t>(us);
        stall_us_total += static_cast<uint64_t>(us);
        stalls++;
      }
    }
    const uint64_t h = head.load(std::memory_order_relaxed);
    if (h - tail.load(std::memory_order_acquire) >= kRing) {
      drops++;
      lost_banks++;
      drop_pending = true;
      return;
    }
    Slot &s = ring[h % kRing];
    s.bytes = std::min(n, kBank);
    std::memcpy(s.data, bank, s.bytes);
    s.meta = m;
    s.dropped_before = drop_pending.exchange(false);
    s.seq = m.seq + lost_banks.load();
    s.host_us = now;
    head.store(h + 1, std::memory_order_release);
    cv.notify_one();
  });
  std::thread ctl(control, std::ref(rx));
  ctl.detach();
  int exit_code = 0;
  const auto t0 = std::chrono::steady_clock::now();
  auto next_status = t0;
  std::vector<int16_t> out(kBank / 8 * 2);
  double power = 0, level = 0;
  // The most signal waiting in the ring over the last second: latency added when wvrx-live falls behind.
  double backlog_max = 0;
  bool skip_pending = false;
  uint64_t restarts_seen = 0, stalls_seen = 0;
  auto next_fault_check = std::chrono::steady_clock::now();
  size_t power_n = 0;
  double fast_power = 0;
  size_t fast_n = 0;
  bool fast_skip = false;
  for (;;) {
    const auto now = std::chrono::steady_clock::now();
    if (stop_req || (seconds > 0 && std::chrono::duration<double>(now - t0).count() >= seconds))
      break;
    if (now >= next_fault_check) {
      // Every restart with its reason and wall-clock time, so restarts can be lined up across adapters.
      const RxStatus st = rx.status();
      if (st.restarts != restarts_seen) {
        const auto ms = std::chrono::duration_cast<std::chrono::milliseconds>(
                            std::chrono::system_clock::now().time_since_epoch()).count();
        std::fprintf(stderr, "{\"ev\":\"restart\",\"t_ms\":%lld,\"restarts\":%llu,\"why\":\"%s\"}\n",
                     static_cast<long long>(ms), static_cast<unsigned long long>(st.restarts), st.last_fault.c_str());
        restarts_seen = st.restarts;
      }
      if (const uint64_t n = stalls.load(); n != stalls_seen) {
        const auto ms = std::chrono::duration_cast<std::chrono::milliseconds>(
                            std::chrono::system_clock::now().time_since_epoch()).count();
        std::fprintf(stderr, "{\"ev\":\"stall\",\"t_ms\":%lld,\"stalls\":%llu,\"ms\":%.1f,\"banks\":%llu}\n",
                     static_cast<long long>(ms), static_cast<unsigned long long>(n), last_stall_us.load() / 1e3,
                     static_cast<unsigned long long>(last_stall_banks.load()));
        stalls_seen = n;
      }
      next_fault_check = now + std::chrono::milliseconds(20);
    }
    if (now >= next_status) {
      const RxStatus st = rx.status();
      std::fprintf(stderr,
                   "{\"ev\":\"status\",\"state\":\"%s\",\"banks\":%llu,\"drops\":%llu,\"restarts\":%llu,\"stalls\":%llu,"
                   "\"stall_ms\":%.0f,\"centre_hz\":%.0f,\"fs\":%.0f,\"gain\":%.1f,\"level\":%.0f,\"backlog_ms\":%.1f,\"error\":\"%s\"}\n",
                   rx_state_name(st.state), static_cast<unsigned long long>(st.banks),
                   static_cast<unsigned long long>(drops.load()), static_cast<unsigned long long>(st.restarts),
                   static_cast<unsigned long long>(stalls.load()), stall_us_total.load() / 1e3,
                   st.centre_hz, st.fs, rx.settings().gain_db, level, backlog_max * 1e3, st.error.c_str());
      backlog_max = 0;
      next_status += std::chrono::seconds(1);
      if (st.state == RxState::Lost || st.state == RxState::Error) {
        // A supervisor must not take this for a clean end: say why, and exit non-zero.
        std::fprintf(stderr, "{\"ev\":\"exit\",\"state\":\"%s\",\"why\":\"%s\"}\n", rx_state_name(st.state),
                     st.error.c_str());
        exit_code = 4;
        break;
      }
    }
    const uint64_t t = tail.load(std::memory_order_relaxed);
    if (t == head.load(std::memory_order_acquire)) {
      std::unique_lock<std::mutex> lk(mu);
      cv.wait_for(lk, std::chrono::milliseconds(50));
      continue;
    }
    const Slot &s = ring[t % kRing];
    const size_t words = s.bytes / 8;
    const uint64_t queued = head.load(std::memory_order_acquire) - t;
    const double backlog = s.meta.fs > 0 ? double(queued) * words / s.meta.fs : 0;
    backlog_max = std::max(backlog_max, backlog);
    if (max_backlog > 0 && backlog > max_backlog) {
      drops += queued - 1;
      skip_pending = true;
      tail.store(t + queued - 1, std::memory_order_release);
      continue;
    }
    for (size_t i = 0; i < words; i++) {
      uint64_t w;
      std::memcpy(&w, s.data + 8 * i, 8);
      out[2 * i] = static_cast<int16_t>(path_b ? path_b_i(w, s.meta.cu) : la_i(w));
      out[2 * i + 1] = static_cast<int16_t>(path_b ? path_b_q(w, s.meta.cu) : la_q(w));
      power += double(out[2 * i]) * out[2 * i] + double(out[2 * i + 1]) * out[2 * i + 1];
    }
    power_n += words;
    if (fast_attack) {
      for (size_t i = 0; i < 2 * words; i++)
        fast_power += double(out[i]) * out[i];
      fast_n += words;
    } else {
      fast_power = 0;
      fast_n = 0;
      fast_skip = false;
    }
    if (fast_n > 0 && fast_n >= s.meta.fs * 0.025) {
      const double fast_level = std::sqrt(fast_power / fast_n);
      fast_power = 0;
      fast_n = 0;
      RxSettings g = rx.settings();
      const double hi = level_high.load();
      if (fast_skip) {
        // This window began before the last step took effect.
        fast_skip = false;
      } else if (level_auto && !g.agc && fast_level > hi) {
        const double target = std::sqrt(level_low.load() * hi);
        const double step = std::max(std::round(20 * std::log10(target / fast_level)), -kAttackMaxDb);
        const double to = std::clamp(g.gain_db + step, 0.0, caps.gain_max);
        if (to != g.gain_db) {
          g.gain_db = to;
          rx.set(g);
          fast_skip = true;
          // The slow window holds samples from before the step; start it again so it does not step down twice.
          power = 0;
          power_n = 0;
        }
      }
    }
    if (power_n >= 4'000'000) {
      level = std::sqrt(power / power_n);
      power = 0;
      power_n = 0;
      RxSettings g = rx.settings();
      const double hi = level_high.load();
      const double step = level > hi + (kLevelFar - kLevelHigh) ? -6 : level > hi ? -2 : level < level_low.load() ? 2 : 0;
      const double to = std::clamp(g.gain_db + step, 0.0, caps.gain_max);
      if (level_auto && !g.agc && to != g.gain_db) {
        g.gain_db = to;
        rx.set(g);
      }
    }
    Header h;
    h.flags = s.dropped_before || skip_pending ? 1 : 0;
    skip_pending = false;
    h.gen = s.meta.gen;
    h.samples = static_cast<uint32_t>(words);
    h.seq = s.seq;
    h.host_us = s.host_us;
    h.fs = s.meta.fs;
    h.shift_hz = carrier - s.meta.centre_hz;
    tail.store(t + 1, std::memory_order_release);
    if (!write_all(&h, sizeof h) || !write_all(out.data(), words * 4))
      break;
  }
  quit = true;
  rx.stop();
  rx.close();
  return exit_code;
}
