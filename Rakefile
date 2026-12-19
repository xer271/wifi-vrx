# frozen_string_literal: true

task default: "-T"
task "-T" do
  sh "rake", "-T"
end

# cargo and ninja track their own dependencies, but each run still costs a second or two of checking; these file
# tasks skip them when no input changed.
RUST_STAMP = "target/release/.built"
RUST_SRC = FileList["Cargo.toml", "Cargo.lock", "decoder/Cargo.toml", "decoder/src/**/*.rs"]
file RUST_STAMP => RUST_SRC do
  sh "cargo", "build", "--release"
  touch RUST_STAMP, verbose: false
end

desc "Build the Rust decoder (release)"
task build: RUST_STAMP

desc "Remove every build output (target/: the Rust build, wvrx-iq's CMake build, wvrx-server, digitalrx_host)"
task :clean do
  rm_rf "target"
end

desc "Run the Rust and Go tests"
task :test do
  sh "cargo", "test", "--release"
  sh "go", "test", "-C", "server", "./..."
end

IQ_BUILD = "target/iqsrc"
IQ = "#{IQ_BUILD}/wvrx-iq"
IQ_NINJA = "#{IQ_BUILD}/build.ninja"

# CMake's cache holds the absolute source path, so a moved or renamed checkout can't reuse it; start that build over.
def drop_moved_iq_build
  cache = "#{IQ_BUILD}/CMakeCache.txt"
  return false unless File.exist?(cache)
  home = File.read(cache)[/^CMAKE_HOME_DIRECTORY:INTERNAL=(.*)$/, 1]
  return false if home == File.expand_path("iqsrc", __dir__)
  rm_rf IQ_BUILD
  true
end

file IQ_NINJA => FileList["iqsrc/CMakeLists.txt", "patches/wifi-sdr-macos.patch"] do
  drop_moved_iq_build
  sh "cmake", "-S", "iqsrc", "-B", IQ_BUILD, "-G", "Ninja"
end
file IQ => [IQ_NINJA, *FileList["iqsrc/*.cpp", "iqsrc/*.h"]] do
  sh "cmake", "-S", "iqsrc", "-B", IQ_BUILD, "-G", "Ninja" if drop_moved_iq_build
  sh "ninja", "-C", IQ_BUILD, "wvrx-iq"
end

desc "Build wvrx-iq, the adapter's IQ source (wifi-sdr, GPL-2.0), into target/iqsrc"
task iq: IQ

desc "Test wvrx-iq's loss budget: how much a stream may drop before it restarts"
task "iq:test" => IQ_NINJA do
  sh "ninja", "-C", IQ_BUILD, "loss-budget-test"
  sh "#{IQ_BUILD}/loss-budget-test"
end

SERVER = "target/wvrx-server"
file SERVER => FileList["server/go.mod", "server/go.sum", "server/*.go", "server/web/*"] do
  sh "go", "build", "-C", "server", "-o", File.expand_path(SERVER, __dir__), "."
end

desc "Run the control server: web page on :8090, RTSP on :8554/rxN, RTMP on :1935/rxN; FAKE=2 for test patterns instead of adapters, TRACKSIDE=http://localhost:8080 to follow FPV Trackside's races, ARGS for more flags"
task server: [SERVER, :build, :iq] do
  fake = ENV["FAKE"] ? "-fake #{ENV['FAKE']}" : ""
  trackside = ENV["TRACKSIDE"] ? "-trackside #{ENV['TRACKSIDE']}" : ""
  sh "#{SERVER} #{fake} #{trackside} #{ENV['ARGS']}"
end

FFPLAY = %w[ffplay -loglevel warning -f rawvideo -pixel_format yuv420p -video_size 1280x720 -framerate 60 -i -].freeze

desc "Watch analog live: rake live[R4] (a channel, or MHz; ARGS='--gain 40' etc. go to wvrx-iq)"
task :live, [:channel] => %i[build iq] do |_, a|
  sh "#{IQ} --freq #{a.fetch(:channel, "R1")} #{ENV['ARGS']} | target/release/wvrx-live | #{FFPLAY.join(' ')}"
end

desc "Capture digital video I/Q at 40 MS/s, one short .aviq per centre offset: rake 'digitalcap[R1]' DIR=path/to/captures (OFFSETS=-6,-3,0,3,6 MHz, SECONDS=2, ARGS for wvrx-iq)"
task :digitalcap, [:channel] => :iq do |_, a|
  usage = "usage: rake 'digitalcap[R1]' DIR=path/to/captures"
  ch = a.fetch(:channel) { abort usage }
  dir = ENV.fetch("DIR") { abort usage }
  busy = `pgrep -fl 'wvrx-(iq|server|live)'`.strip
  abort "an adapter may be in use; stop these first:\n#{busy}" unless busy.empty?
  mkdir_p dir, verbose: false
  stamp = Time.now.strftime("%Y%m%d-%H%M%S")
  ENV.fetch("OFFSETS", "-6,-3,0,3,6").split(",").each do |o|
    base = "#{dir}/aviq-#{ch}-#{stamp}-o#{o}"
    # no backlog limit: a recording keeps late banks that live video would skip
    sh "#{IQ} --freq #{ch} --rate 40 --offset #{o} --max-backlog 0 --seconds #{ENV.fetch('SECONDS', '2')} #{ENV['ARGS']} " \
       "> #{base}.aviq 2> #{base}.status.jsonl"
  end
end

desc "Watch a capture as if live: rake replay[path/to/capture.bin]"
task :replay, [:capture] => :build do |_, a|
  sh "target/release/wvrx-iq-replay #{a.fetch(:capture)} --loop | target/release/wvrx-live | #{FFPLAY.join(' ')}"
end

# A p4vrx checkout (https://github.com/zerowidth/p4vrx), by default beside this one.
P4VRX = ENV.fetch("P4VRX", File.expand_path("../p4vrx", __dir__))
CHECK_CAPTURES = %w[iq-R8-20261118-191442 iq-20261104-191225.0 iq-R8-20261118-195448].freeze

desc "Decode C5 captures with p4vrx's digitalrx_host and wvrx-replay; batch slots must agree to 1 in 10,000; the stream may lose a frame and have up to 10 % more noisy slots"
task check: :build do
  captures = ENV.fetch("DIGITAL_CAPTURES") { abort "set DIGITAL_CAPTURES to a directory holding the C5 captures #{CHECK_CAPTURES.join(', ')}" }
  require "json"
  require "tmpdir"
  src = %w[host/main.c phy.c codec.c fft.c slots.c].map { |f| "#{P4VRX}/digitalrx/#{f}" }
  ref = "target/digitalrx_host"
  sh "cc", "-O2", "-fcx-limited-range", "-o", ref, *src, "-lm" unless uptodate?(ref, src)
  # in the system temp dir, so the dumps stay out of synced folders
  root = ENV.fetch("CHECK_DIR", File.join(Dir.tmpdir, "wifi-vrx-check"))
  failed = false
  CHECK_CAPTURES.each do |name|
    prefix = "#{captures}/#{name}"
    meta = JSON.parse(File.read("#{prefix}.json"))
    words = File.size("#{prefix}.bin") / 2
    skip = words <= 1_400_000 ? 0 : meta.fetch("unsettled_leading_samples", 0)
    ref_dir = "#{root}/#{name}/digitalrx"
    out_dir = "#{root}/#{name}/wvrx"
    rm_rf [ref_dir, out_dir], verbose: false
    mkdir_p [ref_dir, out_dir], verbose: false
    dumps = (0..15).flat_map { |i| %w[slots Y Cb Cr].map { |p| "f#{i}.#{p}" } }.join(",")
    ENV["WVRX_CONCEAL"] = "bin" # digitalrx's concealment, for the picture comparison
    sh ref, prefix, ref_dir, "--window", (words - skip).to_s, "--dump", dumps, out: File::NULL, err: File::NULL
    sh "target/release/wvrx-replay", "#{prefix}.bin", skip.to_s, out_dir, out: File::NULL
    frames = Dir["#{ref_dir}/f*.slots.bin"].size
    sd, sn = Dir["#{ref_dir}/f*.slots.bin"].map { |a| count_diff(a, File.join(out_dir, File.basename(a))) }.transpose.map(&:sum)
    pd, pn = Dir["#{ref_dir}/f*.{Y,Cb,Cr}.bin"].map { |a| count_diff(a, File.join(out_dir, File.basename(a))) }.transpose.map(&:sum)
    puts format("%s: %d frames, slots %d of %d differ (%.4f %%), picture bytes %d of %d differ",
                name, frames, sd || 0, sn || 0, 100.0 * (sd || 0) / [sn || 1, 1].max, pd || 0, pn || 0)
    failed ||= frames.zero? || (sd || 0) > (sn || 0) / 10_000

    # The stream acquires on its first symbols and tracks from there, so its timing and carrier differ a little and
    # on these noisy captures the errors land elsewhere; judge it by its noisy slots against the reference frames.
    stream_dir = "#{root}/#{name}/stream"
    rm_rf stream_dir, verbose: false
    mkdir_p stream_dir, verbose: false
    sh({ "WVRX_STREAM" => "8192" }, "target/release/wvrx-replay", "#{prefix}.bin", skip.to_s, stream_dir, out: File::NULL)
    noisy = ->(x) { x.each_byte.count { |v| v & 0x10 != 0 } }
    refs = Dir["#{ref_dir}/f*.slots.bin"].map { |f| File.binread(f) }
    got = Dir["#{stream_dir}/f*.slots.bin"].map { |f| File.binread(f) }
    rn = gn = 0
    got.each do |g|
      r = refs.select { |x| x.bytesize == g.bytesize }.min_by { |x| (0...x.bytesize).step(97).count { |i| x.getbyte(i) != g.getbyte(i) } }
      rn += r ? noisy[r] : g.bytesize
      gn += noisy[g]
    end
    puts format("%s stream: %d of %d frames, noisy slots %d against digitalrx's %d", name, got.size, frames, gn, rn)
    failed ||= got.size < frames - 1 || gn > rn * 1.1
  end
  abort "slots disagree with digitalrx" if failed
end

def count_diff(a, b)
  x = File.binread(a)
  return [x.bytesize, x.bytesize] unless File.exist?(b)
  y = File.binread(b)
  return [x.bytesize, x.bytesize] unless x.bytesize == y.bytesize
  [x.bytes.zip(y.bytes).count { |p, q| p != q }, x.bytesize]
end
