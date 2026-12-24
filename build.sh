#!/bin/sh
# Build govee-ctl and sign it with a stable identity, so macOS keeps its
# Bluetooth permission across rebuilds (an ad-hoc signature changes every build,
# and each change brings a new permission prompt).
# Identity: $GOVEE_SIGN_IDENTITY, else the first Developer ID in the keychain, else
# the first code-signing identity. Changing it brings a new permission prompt.
set -eu
cd "$(dirname "$0")"
cargo build --release
BIN=target/release/govee-ctl
ID=${GOVEE_SIGN_IDENTITY:-$(security find-identity -v -p codesigning |
    awk -F'"' 'NF>1 && !first {first=$2} /Developer ID Application/ && !dev {dev=$2}
               END {print dev ? dev : first}')}
if [ -z "$ID" ]; then
    echo "warning: no code-signing identity; Bluetooth will re-prompt after each build" >&2
    exit 0
fi
codesign --force --sign "$ID" --identifier com.github.govee-ctl "$BIN"
echo "signed $BIN with $ID"
