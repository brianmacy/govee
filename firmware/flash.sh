#!/bin/sh
# Build and flash over USB: ./flash.sh [--setup <config.yaml>]
# Plain, the board keeps its settings. --setup replaces them, and any scenes
# pushed to the board, with what the config and its credentials file say.
set -e
config=
if [ "$1" = --setup ]; then
    [ -f "$2" ] || { echo "usage: $0 [--setup <config.yaml>]" >&2; exit 1; }
    config=$(cd "$(dirname "$2")" && pwd)/$(basename "$2")
fi
cd "$(dirname "$0")"
./build.sh
out=target/riscv32imac-esp-espidf/release
if [ -n "$config" ]; then
    echo "replacing the board's settings and its own scenes"
    # Holds the secrets, so it is private and always removed.
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT INT TERM
    (cd .. && cargo run --quiet --locked -- "$config" board setup "$tmp")
    idf=$(sed -n 's/^ESP_IDF_VERSION = "\(.*\)"/\1/p' .cargo/config.toml)
    python=$(ls "$HOME"/.espressif/python_env/*/bin/python | head -1)
    "$python" "$HOME/.espressif/esp-idf/$idf/components/nvs_flash/nvs_partition_generator/nvs_partition_gen.py" \
        generate "$tmp/setup.csv" "$tmp/settings.bin" 0x10000 >/dev/null
    espflash write-bin --chip esp32c6 0x3f0000 "$tmp/settings.bin"
fi
# ESP-IDF's own bootloader: espflash's cannot go back to an old version.
# Clearing otadata makes the board start from the slot written here.
espflash flash --chip esp32c6 --bootloader "$out/bootloader.bin" --partition-table partitions.csv \
    --erase-parts otadata "$out/govee-board"
