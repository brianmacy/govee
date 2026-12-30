#!/bin/sh
# Fail if an image fills more than 95% of a program slot.
set -e
cd "$(dirname "$0")"
slot=$(($(sed -n 's/^ota_0,.*,\(0x[0-9a-f]*\),$/\1/p' partitions.csv)))
size=$(wc -c <"$1")
# scenes.yaml is not in the repository; a build with it is about 40 KB larger.
[ -f ../scenes.yaml ] || size=$((size + 40 * 1024))
echo "$((size / 1024)) KB, $((size * 100 / slot))% of a slot"
[ $((size * 100)) -le $((slot * 95)) ] || {
    echo "over 95% of a slot" >&2
    exit 1
}
