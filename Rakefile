# frozen_string_literal: true

task default: "-T"
task "-T" do
  sh "rake", "-T"
end

desc "Build the Rust decoder (release)"
task :build do
  sh "cargo", "build", "--release"
end

desc "Run the Rust tests"
task :test do
  sh "cargo", "test", "--release"
end

FPV = File.expand_path(ENV.fetch("FPV", ".."), __dir__)
P4VRX = ENV.fetch("P4VRX", "#{FPV}/p4vrx")
CAPTURES = ENV.fetch("DIGITAL_CAPTURES", "#{FPV}/reference-captures")
CHECK_CAPTURES = %w[iq-R8-20261118-191442 iq-20261104-191225.0 iq-R8-20261118-195448].freeze

desc "Decode C5 captures with p4vrx's digitalrx_host and wvrx-replay; slots must agree to 1 in 10,000"
task check: :build do
  require "json"
  require "tmpdir"
  src = %w[host/main.c phy.c codec.c fft.c slots.c].map { |f| "#{P4VRX}/digitalrx/#{f}" }
  ref = "target/digitalrx_host"
  sh "cc", "-O2", "-fcx-limited-range", "-o", ref, *src, "-lm" unless uptodate?(ref, src)
  # outside ~/Documents, so the dumps don't get synced
  root = ENV.fetch("CHECK_DIR", File.join(Dir.tmpdir, "wifi-vrx-check"))
  failed = false
  CHECK_CAPTURES.each do |name|
    prefix = "#{CAPTURES}/#{name}"
    meta = JSON.parse(File.read("#{prefix}.json"))
    words = File.size("#{prefix}.bin") / 2
    skip = words <= 1_400_000 ? 0 : meta.fetch("unsettled_leading_samples", 0)
    ref_dir = "#{root}/#{name}/digitalrx"
    out_dir = "#{root}/#{name}/wvrx"
    rm_rf [ref_dir, out_dir], verbose: false
    mkdir_p [ref_dir, out_dir], verbose: false
    dumps = (0..15).flat_map { |i| %w[slots Y Cb Cr].map { |p| "f#{i}.#{p}" } }.join(",")
    sh ref, prefix, ref_dir, "--window", (words - skip).to_s, "--dump", dumps, out: File::NULL, err: File::NULL
    sh "target/release/wvrx-replay", "#{prefix}.bin", skip.to_s, out_dir, out: File::NULL
    frames = Dir["#{ref_dir}/f*.slots.bin"].size
    sd, sn = Dir["#{ref_dir}/f*.slots.bin"].map { |a| count_diff(a, File.join(out_dir, File.basename(a))) }.transpose.map(&:sum)
    pd, pn = Dir["#{ref_dir}/f*.{Y,Cb,Cr}.bin"].map { |a| count_diff(a, File.join(out_dir, File.basename(a))) }.transpose.map(&:sum)
    puts format("%s: %d frames, slots %d of %d differ (%.4f %%), picture bytes %d of %d differ",
                name, frames, sd || 0, sn || 0, 100.0 * (sd || 0) / [sn || 1, 1].max, pd || 0, pn || 0)
    failed ||= frames.zero? || (sd || 0) > (sn || 0) / 10_000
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
