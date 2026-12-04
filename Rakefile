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
