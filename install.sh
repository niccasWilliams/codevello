#!/bin/sh
# Installs a codevello release for this machine (macOS and Linux).
#
#   curl -fsSL https://raw.githubusercontent.com/niccasWilliams/codevello/main/install.sh | sh
#
# CODEVELLO_VERSION      release to install, e.g. 0.3.1 (default: latest)
# CODEVELLO_INSTALL_DIR  target directory (default: ~/.local/bin)
#
# Set them for the shell that runs the script, not for curl:
#   curl -fsSL … | CODEVELLO_VERSION=0.3.1 sh
set -eu

repo="niccasWilliams/codevello"

fail() {
  echo "install: $*" >&2
  exit 1
}

# Never leaves https, even when a server answers with a redirect to http.
fetch() {
  curl --proto '=https' --tlsv1.2 -fsSL "$1" -o "$2" || fail "cannot download $1"
}

# Everything runs from this function, which is called on the last line: a download that
# breaks off halfway leaves a script that does nothing instead of one that does half.
main() {
  version="${CODEVELLO_VERSION:-latest}"
  install_dir="${CODEVELLO_INSTALL_DIR:-$HOME/.local/bin}"

  case "$(uname -s)-$(uname -m)" in
    Darwin-arm64) target=aarch64-apple-darwin ;;
    Darwin-x86_64) target=x86_64-apple-darwin ;;
    Linux-x86_64) target=x86_64-unknown-linux-gnu ;;
    Linux-aarch64 | Linux-arm64) target=aarch64-unknown-linux-gnu ;;
    *) fail "no prebuilt binary for $(uname -s) $(uname -m); build from source with cargo" ;;
  esac

  if [ "$version" = latest ]; then
    base="https://github.com/$repo/releases/latest/download"
  else
    base="https://github.com/$repo/releases/download/v${version#v}"
  fi
  archive="codevello-$target.tar.gz"

  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT

  echo "Downloading $archive ($version)"
  fetch "$base/$archive" "$tmp/$archive"
  fetch "$base/SHA256SUMS" "$tmp/SHA256SUMS"

  expected=$(awk -v file="$archive" '$2 == file { print $1 }' "$tmp/SHA256SUMS")
  [ -n "$expected" ] || fail "$archive is not listed in SHA256SUMS"
  if command -v sha256sum >/dev/null 2>&1; then
    actual=$(sha256sum "$tmp/$archive" | awk '{ print $1 }')
  else
    actual=$(shasum -a 256 "$tmp/$archive" | awk '{ print $1 }')
  fi
  [ "$expected" = "$actual" ] || fail "checksum mismatch for $archive"

  tar -xzf "$tmp/$archive" -C "$tmp"
  mkdir -p "$install_dir"
  install -m 755 "$tmp/codevello" "$install_dir/codevello"

  installed=$("$install_dir/codevello" --version) ||
    fail "$install_dir/codevello does not run on this system (the Linux builds need glibc 2.28 or newer); build from source with cargo"
  echo "Installed $installed to $install_dir/codevello"
  case ":$PATH:" in
    *":$install_dir:"*) ;;
    *) echo "Add $install_dir to your PATH to run 'codevello' from anywhere." ;;
  esac
}

main "$@"
