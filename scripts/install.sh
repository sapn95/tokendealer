#!/bin/sh
# Installs the newest tokendealer release on Linux or macOS:
#
#   curl -fsSL https://github.com/sapn95/tokendealer/releases/latest/download/install.sh | sh
#
# It downloads the archive for this machine and the release's SHA256SUMS,
# refuses an archive whose checksum does not match, and puts the program into
# ~/.local/bin. TOKENDEALER_VERSION=v0.1.1 picks a release instead of the
# newest, TOKENDEALER_BIN_DIR another directory. Nothing runs as root.
set -eu

repo="sapn95/tokendealer"
bin_dir="${TOKENDEALER_BIN_DIR:-$HOME/.local/bin}"

fail() {
    echo "tokendealer install: $*" >&2
    exit 1
}

need() {
    command -v "$1" >/dev/null 2>&1 || fail "$1 is needed and not on PATH"
}

need curl
need tar
need uname

case "$(uname -s)" in
    Linux) os="unknown-linux-musl" ;;
    Darwin) os="apple-darwin" ;;
    *) fail "$(uname -s) is not covered here; on Windows use winget or Scoop" ;;
esac

case "$(uname -m)" in
    x86_64 | amd64) arch="x86_64" ;;
    arm64 | aarch64) arch="aarch64" ;;
    *) fail "no release is built for $(uname -m)" ;;
esac

if [ -n "${TOKENDEALER_VERSION:-}" ]; then
    tag="$TOKENDEALER_VERSION"
else
    # The latest release redirects to its tag, which names the archive.
    url="$(curl -fsSLI -o /dev/null -w '%{url_effective}' "https://github.com/$repo/releases/latest")"
    tag="${url##*/}"
fi
case "$tag" in
    v[0-9]*) ;;
    *) fail "could not tell the newest release from GitHub's answer: $tag" ;;
esac

name="tokendealer-$tag-$arch-$os"
base="https://github.com/$repo/releases/download/$tag"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT INT TERM

echo "downloading $name.tar.gz"
curl -fsSL -o "$work/$name.tar.gz" "$base/$name.tar.gz"
curl -fsSL -o "$work/SHA256SUMS" "$base/SHA256SUMS"

expected="$(awk -v file="$name.tar.gz" '$2 == file { print $1 }' "$work/SHA256SUMS")"
[ -n "$expected" ] || fail "SHA256SUMS of $tag has no line for $name.tar.gz"
if command -v sha256sum >/dev/null 2>&1; then
    actual="$(sha256sum "$work/$name.tar.gz" | awk '{ print $1 }')"
elif command -v shasum >/dev/null 2>&1; then
    actual="$(shasum -a 256 "$work/$name.tar.gz" | awk '{ print $1 }')"
else
    fail "neither sha256sum nor shasum is on PATH, so the download cannot be checked"
fi
[ "$expected" = "$actual" ] || fail "checksum mismatch for $name.tar.gz: expected $expected, got $actual"

tar xzf "$work/$name.tar.gz" -C "$work"
mkdir -p "$bin_dir"
# Copied to a name of its own and moved, so a running tokendealer is never
# half overwritten and two installs at once do not write the same file.
staged="$(mktemp "$bin_dir/.tokendealer.XXXXXX")"
trap 'rm -rf "$work"; rm -f "$staged"' EXIT INT TERM
cp "$work/$name/tokendealer" "$staged"
chmod 755 "$staged"
mv -f "$staged" "$bin_dir/tokendealer"

# A directory mounted noexec takes the file and refuses to start it.
version="$("$bin_dir/tokendealer" --version)" ||
    fail "$bin_dir/tokendealer was written but does not start"
echo "installed $version to $bin_dir/tokendealer"
case ":$PATH:" in
    *":$bin_dir:"*) ;;
    *) echo "note: $bin_dir is not on PATH yet" ;;
esac
