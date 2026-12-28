#!/bin/sh
# Builds the release binary for Linux against glibc 2.28, so that it starts on RHEL 8, Debian 10
# and everything newer.   usage: scripts/build-linux.sh <rust-target>
# Needs Docker and the pinned toolchain, on a machine of the target's architecture.
set -eu

target=${1:?usage: scripts/build-linux.sh <rust-target>}
# AlmaLinux 8 with a current GCC, tag 2026.12.24-1. Pinned: what is released is linked in here.
case "$target" in
  x86_64-unknown-linux-gnu)
    image=quay.io/pypa/manylinux_2_28_x86_64@sha256:bebc4d849e2a03ded5255f6ab2bc20accf34e892eb2f2e5d9d8341acf8836058 ;;
  aarch64-unknown-linux-gnu)
    image=quay.io/pypa/manylinux_2_28_aarch64@sha256:d2196af56918e44fe6bac0940fd5b8eeb5ca320fa0e451b1eb314780f7516ace ;;
  *)
    echo "build-linux: no build image for $target" >&2
    exit 1 ;;
esac

cd "$(dirname "$0")/.."
cargo_home=${CARGO_HOME:-$HOME/.cargo}
mkdir -p "$cargo_home" target

# What the container writes should belong to whoever runs this; without root, its root does.
case "$(docker info --format '{{.SecurityOptions}}')" in
  *rootless*) user=0:0 ;;
  *) user=$(id -u):$(id -g) ;;
esac

# The toolchain of the host runs in the container: Rust itself asks for an even older glibc.
# The last command proves that the binary starts there.
# DOCKER_LIMITS takes further options, such as "--cpus 2 --memory 3g".
# shellcheck disable=SC2016,SC2086 # expanded in the container; several options in one variable
docker run --rm --user "$user" --env HOME=/tmp --env CARGO_HOME=/cargo \
  --env TARGET="$target" --env CARGO_TERM_COLOR ${DOCKER_LIMITS:-} \
  --volume "$PWD:/src" --workdir /src \
  --volume "$cargo_home:/cargo" --volume "$(rustc --print sysroot):/rust:ro" \
  "$image" sh -euc '
    PATH=/rust/bin:$PATH
    cargo build --release --locked --target "$TARGET" --bin codevello
    "target/$TARGET/release/codevello" --version
  '
