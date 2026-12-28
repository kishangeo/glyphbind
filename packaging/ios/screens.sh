#!/bin/bash
# Runs the app in a simulated iPhone or iPad and takes pictures of the whole screen:
#   packaging/ios/screens.sh "iPhone 17" SCRIPT OUTDIR [PDF]
# SCRIPT: the steps (see crates/glyphbind-app/src/demo.rs), with "shot NAME" for a picture.
# Needs the app built with "--features demo" in dist/ios-sim. Fails when the app stops early.
# Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
set -uo pipefail
cd "$(dirname "$0")/../.."
DEVICE=$1 SCRIPT=$(cd "$(dirname "$2")" && pwd)/$(basename "$2") OUT=$3 PDF=${4:-}
[ -n "$PDF" ] && PDF=$(cd "$(dirname "$PDF")" && pwd)/$(basename "$PDF")
PKG=in.kishantiwari.glyphbind
mkdir -p "$OUT"; OUT=$(cd "$OUT" && pwd)
REC=$(mktemp -d)
xcrun simctl boot "$DEVICE" 2>/dev/null
xcrun simctl bootstatus "$DEVICE" -b > /dev/null
xcrun simctl status_bar "$DEVICE" override --time 9:41 --batteryState charged --batteryLevel 100
xcrun simctl install "$DEVICE" dist/ios-sim/Glyphbind.app || exit 1
NAME=$(basename "$SCRIPT" .txt)
export SIMCTL_CHILD_GLYPHBIND_PLAY=$SCRIPT SIMCTL_CHILD_GLYPHBIND_REC=$REC SIMCTL_CHILD_GLYPHBIND_TIMES=1 SIMCTL_CHILD_RUST_BACKTRACE=1
xcrun simctl launch --terminate-running-process --console-pty "$DEVICE" $PKG ${PDF:+"$PDF"} > "$OUT/$NAME.log" 2>&1 &
LAUNCH=$!
WANT=$(grep -c '^shot ' "$SCRIPT") n=0
for _ in $(seq 1 600); do
  if [ -s "$REC/shot" ]; then
    sleep 1 # keyboards and sheets slide in
    xcrun simctl io "$DEVICE" screenshot "$OUT/$NAME-$(cat "$REC/shot").png" 2>/dev/null
    rm "$REC/shot"
    n=$((n + 1))
    [ $n = "$WANT" ] && break
  fi
  kill -0 $LAUNCH 2>/dev/null || break
  sleep 0.2
done
xcrun simctl terminate "$DEVICE" $PKG 2>/dev/null
cat "$OUT/$NAME.log" | tail -30
echo "$NAME: $n of $WANT pictures"
[ $n = "$WANT" ]
