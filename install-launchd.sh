#!/bin/sh
# Build govee-ctl (or use a copied signed build where there is no Rust) and run
# it at login as a launchd user agent.
# Usage: ./install-launchd.sh [config.yaml]
set -eu
cd "$(dirname "$0")"
DIR=$(pwd)
CONFIG=$(cd "$(dirname "${1:-config.yaml}")" && pwd)/$(basename "${1:-config.yaml}")
LABEL=com.github.govee-ctl
PLIST="$HOME/Library/LaunchAgents/$LABEL.plist"
LOG="$HOME/Library/Logs/govee-ctl.log"

if command -v cargo >/dev/null 2>&1; then
  ./build.sh
elif [ -x target/release/govee-ctl ]; then
  # A Mac without Rust: install a signed build copied from another Mac.
  echo "no cargo: installing the existing target/release/govee-ctl"
else
  echo "no cargo and no target/release/govee-ctl: build on a Mac with Rust and copy it here" >&2
  exit 1
fi
mkdir -p "$HOME/Library/LaunchAgents" "$HOME/Library/Logs"
cat > "$PLIST" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>$LABEL</string>
  <key>ProgramArguments</key>
  <array>
    <string>$DIR/target/release/govee-ctl</string>
    <string>$CONFIG</string>
    <string>run</string>
  </array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>StandardOutPath</key><string>$LOG</string>
  <key>StandardErrorPath</key><string>$LOG</string>
</dict>
</plist>
EOF
launchctl bootout "gui/$(id -u)/$LABEL" 2>/dev/null || true
# bootout returns before the old job is gone; bootstrap fails until it is.
for _ in 1 2 3 4 5 6 7 8 9 10; do
  launchctl print "gui/$(id -u)/$LABEL" >/dev/null 2>&1 || break
  sleep 1
done
launchctl bootstrap "gui/$(id -u)" "$PLIST"
echo "installed $PLIST; log: $LOG"
