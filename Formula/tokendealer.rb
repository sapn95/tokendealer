# frozen_string_literal: true

# This is the formula; sapn95/homebrew-tap carries a copy of it so that
# `brew install sapn95/tap/tokendealer` works. The tap's hourly updater takes
# this file out of whichever release is newest, points its urls at that
# release and writes each sha256 from the archive it downloaded.
#
# The checksums below are therefore not to be trusted, and nobody installs from
# here: a checksum cannot be written before the tag it belongs to exists, so
# the copy of this file inside a release names the archives without knowing
# their sums.
class Tokendealer < Formula
  desc "Knows what each coding-assistant subscription has left, keeps work and private apart"
  homepage "https://github.com/sapn95/tokendealer"
  version "0.1.1"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/sapn95/tokendealer/releases/download/v0.1.1/tokendealer-v0.1.1-aarch64-apple-darwin.tar.gz"
      sha256 "0000000000000000000000000000000000000000000000000000000000000000"
    end
    on_intel do
      url "https://github.com/sapn95/tokendealer/releases/download/v0.1.1/tokendealer-v0.1.1-x86_64-apple-darwin.tar.gz"
      sha256 "0000000000000000000000000000000000000000000000000000000000000000"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/sapn95/tokendealer/releases/download/v0.1.1/tokendealer-v0.1.1-aarch64-unknown-linux-musl.tar.gz"
      sha256 "0000000000000000000000000000000000000000000000000000000000000000"
    end
    on_intel do
      url "https://github.com/sapn95/tokendealer/releases/download/v0.1.1/tokendealer-v0.1.1-x86_64-unknown-linux-musl.tar.gz"
      sha256 "0000000000000000000000000000000000000000000000000000000000000000"
    end
  end

  def install
    bin.install "tokendealer"
  end

  test do
    assert_match(/^tokendealer \d+\.\d+\.\d+$/, shell_output("#{bin}/tokendealer --version"))
  end
end
