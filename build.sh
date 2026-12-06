#!/bin/sh
# Build govee-sun and sign it with a stable identity, so macOS keeps its
# Bluetooth permission across rebuilds (an ad-hoc signature changes every build,
# and each change brings a new permission prompt).
# Identity: $GOVEE_SIGN_IDENTITY, else the first code-signing identity in the keychain.
set -eu
cd "$(dirname "$0")"
cargo build --release
BIN=target/release/govee-sun
ID=${GOVEE_SIGN_IDENTITY:-$(security find-identity -v -p codesigning |
    awk -F'"' 'NR==1 && NF>1 {print $2}')}
if [ -z "$ID" ]; then
    echo "warning: no code-signing identity; Bluetooth will re-prompt after each build" >&2
    exit 0
fi
codesign --force --sign "$ID" --identifier com.github.govee-sun "$BIN"
echo "signed $BIN with $ID"
