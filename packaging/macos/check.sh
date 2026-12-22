#!/bin/sh
# Installs Glyphbind from its disk image on this Mac and uses it, with a screenshot after each
# step:  sh packaging/macos/check.sh DMG SCAN.pdf OUTDIR       (for a GitHub runner)
# Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
set -u
DMG=$1; SCAN=$2; OUT=$3
mkdir -p "$OUT"
bad=0
problem() { echo "PROBLEM: $1" | tee -a "$OUT/problems.txt"; bad=1; }
hdiutil attach "$DMG" -mountpoint /tmp/glyphbind-dmg -nobrowse -quiet
cp -R /tmp/glyphbind-dmg/Glyphbind.app /Applications/
hdiutil detach /tmp/glyphbind-dmg -quiet
/Applications/Glyphbind.app/Contents/Resources/bin/glyphbind --version
/Applications/Glyphbind.app/Contents/Resources/bin/glyphbind doctor | tee "$OUT/doctor.txt"
grep -q "  0 font files" "$OUT/doctor.txt" && problem "no installed fonts found"
G=/Applications/Glyphbind.app/Contents/Resources/bin/glyphbind
"$G" ocr "$SCAN" /tmp/ocr.pdf && "$G" text /tmp/ocr.pdf | grep -qi ringwoodite || problem "OCR did not read the scan"
sh packaging/ocr-check.sh "$G" | tee "$OUT/ocr.txt"
grep -q "^all read" "$OUT/ocr.txt" || problem "OCR models or languages"
"$G" scale-bars "$SCAN" | tee "$OUT/scale-bars.txt"
LOG="$PWD/$OUT/app.log"; : > "$LOG"
shot() { screencapture -x "$OUT/$1.png"; pgrep -x glyphbind-app >/dev/null || { problem "stopped before $1"; tail -20 "$LOG"; exit 1; }; }
keys() { osascript -e "tell application \"System Events\" to $1" 2>>"$OUT/osascript.txt"; sleep "${2:-2}"; }

# As a double-click in the Finder does it: the file comes as an event, not on the command line.
cp "$SCAN" /tmp/scan.pdf; cp docs/USER_MANUAL.pdf /tmp/second.pdf
open -a /Applications/Glyphbind.app --env GLYPHBIND_STARTUP_LOG=1 --stderr "$LOG" --stdout "$LOG" /tmp/scan.pdf
for _ in $(seq 1 60); do grep -q "frame 0 end" "$LOG" && break; sleep 1; done
grep -q "frame 0 end" "$LOG" || problem "drew nothing in 60 s"
sleep 6; shot 01-opened-from-finder
keys 'get name of every window of process "glyphbind-app"' 1 | tee "$OUT/window.txt"
osascript -e 'tell application "System Events" to get name of every window of process "glyphbind-app"' > "$OUT/window.txt" 2>&1
grep -q "scan.pdf" "$OUT/window.txt" || problem "a file opened from the Finder is not shown (window: $(cat "$OUT/window.txt"))"
open -a /Applications/Glyphbind.app /tmp/second.pdf; sleep 5; shot 02-second-file
osascript -e 'tell application "System Events" to get name of every window of process "glyphbind-app"' > "$OUT/window2.txt" 2>&1
grep -q "second.pdf" "$OUT/window2.txt" || problem "a second file is not shown (window: $(cat "$OUT/window2.txt"))"
keys 'keystroke "f" using command down'; keys 'keystroke "redact"'; keys 'key code 36' 4; shot 03-search
keys 'keystroke "k" using command down'; keys 'keystroke "ocr"'; shot 04-commands; keys 'key code 53'
keys 'keystroke "o" using command down' 5; shot 05-open-window; keys 'key code 53'
screencapture -x "$OUT/06-before-quit.png"
keys 'keystroke "q" using command down' 4
pgrep -x glyphbind-app >/dev/null && problem "Command+Q did not quit"
exit $bad
