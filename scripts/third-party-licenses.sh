#!/bin/sh
# Collects the licence texts of everything a release binary contains. They have to travel with
# every copy of it.   usage: scripts/third-party-licenses.sh <output-dir>
# Runs on Linux x86-64 with the pinned toolchain; the result covers every release target.
set -eu

version=0.9.3
sha256=3ad1e94ea1e63d69d1961f4fb15ccbbe9575d906111f96d2cb4dce6df48f71b4

mkdir -p "${1:?usage: scripts/third-party-licenses.sh <output-dir>}"
output=$(cd "$1" && pwd)
cd "$(dirname "$0")/.."

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
name="cargo-about-$version-x86_64-unknown-linux-musl"
curl --proto '=https' -fsSL -o "$tmp/about.tar.gz" \
  "https://github.com/EmbarkStudios/cargo-about/releases/download/$version/$name.tar.gz"
echo "$sha256  $tmp/about.tar.gz" | sha256sum -c - >/dev/null
tar -xzf "$tmp/about.tar.gz" -C "$tmp"

# Fails on a crate whose licence is not accepted in about.toml or cannot be determined.
"$tmp/$name/cargo-about" generate --locked --fail about.hbs -o "$output/THIRD-PARTY-LICENSES.txt"
# The standard library is part of the binary too; its notices come with the toolchain.
cp "$(rustc --print sysroot)/share/doc/rust/COPYRIGHT-library.html" \
  "$output/RUST-STANDARD-LIBRARY-LICENSES.html"
