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

desc "Decode C5 captures with p4vrx's digitalrx_host and wvrx-replay, and compare their pictures"
task check: :build do
  require "json"
  src = %w[host/main.c phy.c codec.c fft.c slots.c].map { |f| "#{P4VRX}/digitalrx/#{f}" }
  ref = "target/digitalrx_host"
  sh "cc", "-O2", "-fcx-limited-range", "-o", ref, *src, "-lm" unless uptodate?(ref, src)
  failed = false
  CHECK_CAPTURES.each do |name|
    prefix = "#{CAPTURES}/#{name}"
    meta = JSON.parse(File.read("#{prefix}.json"))
    words = File.size("#{prefix}.bin") / 2
    skip = words <= 1_400_000 ? 0 : meta.fetch("unsettled_leading_samples", 0)
    ref_dir = "target/check/#{name}/digitalrx"
    out_dir = "target/check/#{name}/wvrx"
    mkdir_p [ref_dir, out_dir], verbose: false
    dumps = (0..15).flat_map { |i| %w[Y Cb Cr].map { |p| "f#{i}.#{p}" } }.join(",")
    sh ref, prefix, ref_dir, "--window", (words - skip).to_s, "--dump", dumps, out: File::NULL, err: File::NULL
    sh "target/release/wvrx-replay", "#{prefix}.bin", skip.to_s, out_dir, out: File::NULL
    frames = Dir["#{ref_dir}/f*.Y.bin"].size
    diffs = Dir["#{ref_dir}/f*.bin"].sum do |a|
      b = File.join(out_dir, File.basename(a))
      next File.size(a) unless File.exist?(b)
      x, y = File.binread(a), File.binread(b)
      x.bytesize == y.bytesize ? x.bytes.zip(y.bytes).count { |p, q| p != q } : x.bytesize
    end
    puts "#{name}: #{frames} frames, #{diffs} bytes differ"
    failed ||= frames.zero? || diffs.positive?
  end
  abort "pictures differ from digitalrx" if failed
end
