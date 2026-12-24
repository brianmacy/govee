#!/bin/sh
# Play the Epileptic Christmas scenes. Bluetooth needs Terminal or launchd
# (docs/macos.md), so each command runs as a one-off launchd job, which also
# makes this work over ssh.
#   ./epileptic-xmas.sh                      play a random "Epileptic Christmas" scene
#   ./epileptic-xmas.sh "Pong"               play one scene by name
#   ./epileptic-xmas.sh rotate [secs] [mins] shuffle them (45 s each, for 120 min), then calm
#   ./epileptic-xmas.sh strobe [secs] [mins] the same with the "Epileptic Strobe" scenes.
#       WARNING: 8-9 flashes a second can trigger seizures; put a sign where
#       people read it before they see the lights.
#   ./epileptic-xmas.sh calm                 stop shuffling, back to "Evergreen & Gold"
set -eu
cd "$(dirname "$0")"
BIN="$PWD/target/release/govee-ctl"
CFG="$PWD/config.yaml"
CALM="Evergreen & Gold"
LABEL="com.github.govee-xmas.$$"
PIDFILE="${TMPDIR:-/tmp}/govee-xmas-rotate.pid"
[ -x "$BIN" ] || { echo "no $BIN: build or copy it first (README)" >&2; exit 1; }

# Play scene $1; fails if govee-ctl does, or takes over 5 minutes.
# A one-shot job: `launchctl submit` would restart it and play the scene twice.
play() {
  out=$(mktemp "${TMPDIR:-/tmp}/govee-xmas.XXXXXX")
  plist="$out.plist"
  plutil -create xml1 "$plist"
  plutil -insert Label -string "$LABEL" "$plist"
  plutil -insert RunAtLoad -bool true "$plist"
  plutil -insert StandardOutPath -string "$out" "$plist"
  plutil -insert StandardErrorPath -string "$out" "$plist"
  plutil -insert ProgramArguments -array "$plist"
  for arg in "$BIN" "$CFG" scene "$1"; do
    plutil -insert ProgramArguments -string "$arg" -append "$plist"
  done
  launchctl bootstrap "gui/$(id -u)" "$plist"
  status=
  i=0
  while [ -z "$status" ] && [ $i -lt 300 ]; do
    sleep 1
    i=$((i+1))
    info=$(launchctl list "$LABEL")
    case "$info" in
      *'"PID"'*) ;;
      *) status=$(echo "$info" | sed -n 's/.*"LastExitStatus" = \([0-9]*\);/\1/p') ;;
    esac
  done
  launchctl bootout "gui/$(id -u)/$LABEL"
  echo "== $1"
  cat "$out"
  rm -f "$out" "$plist"
  [ "${status:-timeout}" = 0 ] || { echo "failed: $1 (${status:-timed out})" >&2; return 1; }
}

# Names of the scenes starting with $1, shuffled.
shuffled() {
  "$BIN" "$CFG" scenes | sed -n "s/.*\($1 [0-9]*\)\$/\1/p" | sort -R
}

stop_rotate() {
  [ -f "$PIDFILE" ] || return 0
  pid=$(cat "$PIDFILE")
  # Only if that process is still this script, not a reused id.
  case "$(ps -o args= -p "$pid" || true)" in
    *epileptic-xmas.sh\ rotate* | *epileptic-xmas.sh\ strobe*) kill "$pid"; echo "stopped rotating" ;;
  esac
  rm -f "$PIDFILE"
}

case "${1:-}" in
  "") stop_rotate; play "$(shuffled "Epileptic Christmas" | head -1)" ;;
  calm) stop_rotate; play "$CALM" ;;
  rotate | strobe)
    set_name="Epileptic Christmas"
    [ "$1" = rotate ] || set_name="Epileptic Strobe"
    secs="${2:-45}"
    end=$(( $(date +%s) + ${3:-120} * 60 ))
    stop_rotate
    echo $$ > "$PIDFILE"
    trap 'launchctl bootout "gui/$(id -u)/$LABEL" 2>/dev/null; rm -f "$PIDFILE" "$PIDFILE.scenes"; exit 0' INT TERM
    while [ "$(date +%s)" -lt $end ]; do
      shuffled "$set_name" > "$PIDFILE.scenes"
      while read -r s <&3; do
        # At the edge of range a play can fail; carry on with the next one.
        play "$s" || true
        sleep "$secs"
      done 3< "$PIDFILE.scenes"
    done
    rm -f "$PIDFILE" "$PIDFILE.scenes"
    play "$CALM" ;;
  *) stop_rotate; play "$1" ;;
esac
