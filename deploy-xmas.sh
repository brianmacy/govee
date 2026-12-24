#!/bin/sh
# Copy the custom scenes and epileptic-xmas.sh to the Mac that drives the
# lights, start the show there, and take camera stills from this Mac.
#   ./deploy-xmas.sh <user@host> [scene|rotate|strobe|calm]
set -eu
cd "$(dirname "$0")"
HOST="${1:?usage: ./deploy-xmas.sh <user@host> [scene|rotate|strobe|calm]}"
MODE="${2:-rotate}"
REMOTE=dev/govee # relative to the home folder there
OUT="$PWD/xmas-check"
mkdir -p "$OUT"

echo "== copying scenes to $HOST:$REMOTE"
ssh "$HOST" "test -x $REMOTE/target/release/govee-ctl" ||
  { echo "can't reach $HOST, or no govee-ctl in $REMOTE there" >&2; exit 1; }
rsync -a custom_scenes.yaml epileptic-xmas.sh "$HOST:$REMOTE/"

echo "== starting: $MODE"
if [ "$MODE" = rotate ] || [ "$MODE" = strobe ]; then
  ssh "$HOST" "cd $REMOTE && nohup ./epileptic-xmas.sh $MODE > /tmp/govee-xmas-rotate.log 2>&1 < /dev/null &"
  sleep 45
else
  ssh "$HOST" "cd $REMOTE && ./epileptic-xmas.sh \"$MODE\""
fi

echo "== camera stills"
for i in 1 2 3; do ./target/release/govee-ctl config.yaml snapshot "$OUT/xmas-$i.jpg"; done
