#!/bin/sh
# Build the firmware, make the image that `board update` sends and check its size.
# Extra arguments go to cargo instead, e.g. ./build.sh clippy --release
set -e
cd "$(dirname "$0")"
toolchain=$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)
# The toolchain's own folder first: another cargo in PATH ignores rust-toolchain.toml.
PATH="$(dirname "$(rustup which --toolchain "$toolchain" cargo)"):$HOME/.cargo/bin:$PATH"
export PATH
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
dirty=$(git status --porcelain --untracked-files=no . ../core)
FIRMWARE_VERSION="$version-$(git rev-parse --short HEAD)${dirty:+-changed}"
export FIRMWARE_VERSION
if [ $# -gt 0 ]; then
    exec cargo "$@"
fi
cargo build --release --locked
out=target/riscv32imac-esp-espidf/release
espflash save-image --chip esp32c6 --flash-size 4mb "$out/govee-board" "$out/govee-board.bin" >/dev/null
./check-size.sh "$out/govee-board.bin"
