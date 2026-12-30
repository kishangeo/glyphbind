#!/bin/bash
# Runs the app in a simulated iPhone or iPad and takes pictures of the whole screen:
#   packaging/ios/screens.sh "iPhone 17" SCRIPT OUTDIR [PDF]
# SCRIPT: the steps (see crates/glyphbind-app/src/demo.rs), with "shot NAME" for a picture.
# Needs the app built with "--features demo" in dist/ios-sim. Fails when the app stops early or
# when the on-screen keyboard does not come (step "keyboard", which waits up to 90 seconds).
# Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
set -uo pipefail
cd "$(dirname "$0")/../.."
DEVICE=$1 SCRIPT=$(cd "$(dirname "$2")" && pwd)/$(basename "$2") OUT=$3 PDF=${4:-}
[ -n "$PDF" ] && PDF=$(cd "$(dirname "$PDF")" && pwd)/$(basename "$PDF")
PKG=in.kishantiwari.glyphbind
mkdir -p "$OUT"; OUT=$(cd "$OUT" && pwd)
REC=$(mktemp -d)
# One simulator at a time: with a second one running, the system took minutes to bring its
# keyboard for the first time, or lost it again.
xcrun simctl list devices booted | grep -vF "    $DEVICE (" | grep -oE '[0-9A-F]{8}(-[0-9A-F]{4}){3}-[0-9A-F]{12}' | while read -r other; do xcrun simctl shutdown "$other"; done
xcrun simctl boot "$DEVICE" 2>/dev/null
xcrun simctl bootstatus "$DEVICE" -b > /dev/null
xcrun simctl status_bar "$DEVICE" override --time 9:41 --batteryState charged --batteryLevel 100
xcrun simctl install "$DEVICE" dist/ios-sim/Glyphbind.app || exit 1
NAME=$(basename "$SCRIPT" .txt)
export SIMCTL_CHILD_GLYPHBIND_PLAY=$SCRIPT SIMCTL_CHILD_GLYPHBIND_REC=$REC SIMCTL_CHILD_GLYPHBIND_TIMES=1 SIMCTL_CHILD_RUST_BACKTRACE=1
BEGIN=$(date '+%Y-%m-%d %H:%M:%S')
touch "$REC/begin"
# (A simulated app is a process of this Mac, so its number can be watched.)
APP=$(xcrun simctl launch --terminate-running-process --stdout="$OUT/$NAME.log" --stderr="$OUT/$NAME.err" "$DEVICE" $PKG ${PDF:+"$PDF"} | sed 's/.*: //')
echo "$NAME: process $APP"
WANT=$(grep -c '^shot ' "$SCRIPT") n=0
for _ in $(seq 1 1200); do
  if [ -s "$REC/shot" ]; then
    sleep 1 # keyboards and sheets slide in
    xcrun simctl io "$DEVICE" screenshot "$OUT/$NAME-$(cat "$REC/shot").png" 2>/dev/null
    rm "$REC/shot"
    n=$((n + 1))
    [ $n = "$WANT" ] && break
  fi
  kill -0 "$APP" 2>/dev/null || break
  sleep 0.2
done
cat "$OUT/$NAME.log" "$OUT/$NAME.err" | tail -40
echo "$NAME: $n of $WANT pictures"
OK=1
[ $n = "$WANT" ] || OK=0
if grep -q "demo: no keyboard" "$OUT/$NAME.err"; then OK=0; echo "$NAME: the on-screen keyboard did not come"; fi
if [ $OK = 0 ]; then
  # What it looked like, what the system noted and the crash report, if there is one.
  xcrun simctl io "$DEVICE" screenshot "$OUT/$NAME-stopped.png" 2>/dev/null
  xcrun simctl spawn "$DEVICE" log show --start "$BEGIN" --style compact --predicate 'process == "Glyphbind"' > "$OUT/$NAME-system.txt" 2>&1
  grep -iE "error|fault|exception|terminat" "$OUT/$NAME-system.txt" | cut -c1-300 | tail -25
  sleep 5
  find ~/Library/Logs/DiagnosticReports -name 'Glyphbind*' -newer "$REC/begin" | while read -r f; do
    cp "$f" "$OUT/$NAME-$(basename "$f")"
    python3 - "$f" <<'END'
import json, sys
r = json.loads(open(sys.argv[1]).read().split("\n", 1)[1])
print("CRASH", r.get("exception"), r.get("termination"), r.get("asi"))
images = r["usedImages"]
show = lambda frames: [print("  ", images[f["imageIndex"]].get("name"), f.get("symbol", hex(f["imageOffset"]))[:140]) for f in frames[:45]]
if r.get("lastExceptionBacktrace"):
    print(" thrown at"); show(r["lastExceptionBacktrace"])
print(" thread", r.get("faultingThread")); show(r["threads"][r.get("faultingThread", 0)]["frames"])
END
  done
fi
xcrun simctl terminate "$DEVICE" $PKG 2>/dev/null
[ $OK = 1 ]
