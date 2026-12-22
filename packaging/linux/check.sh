#!/bin/sh
# Installs the .deb on a bare Ubuntu, starts Glyphbind on an invisible screen and uses it, with a
# screenshot after each step:  sh packaging/linux/check.sh DEB APPIMAGE SCAN.pdf OUTDIR
# Run it in a fresh container, so that a dependency missing from the package shows.
# Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
set -eu
DEB=$1; APPIMAGE=$2; SCAN=$3; OUT=$4
export DEBIAN_FRONTEND=noninteractive
mkdir -p "$OUT"
apt-get update -qq
# First the package alone, then the tools of this check.
apt-get install -y -qq --no-install-recommends "$DEB" >/dev/null
apt-get install -y -qq --no-install-recommends xvfb openbox xdotool imagemagick xclip zenity fonts-liberation >/dev/null
glyphbind --version
glyphbind doctor | tee "$OUT/doctor.txt"
if grep -q "  0 font files" "$OUT/doctor.txt"; then echo "PROBLEM: no installed fonts found" | tee -a "$OUT/problems.txt"; fi
sh "$(dirname "$0")/../ocr-check.sh" glyphbind | tee "$OUT/ocr.txt"
grep -q "^all read" "$OUT/ocr.txt" || { echo "PROBLEM: OCR models or languages" | tee -a "$OUT/problems.txt"; exit 1; }
Xvfb :9 -screen 0 1360x860x24 >/dev/null 2>&1 &
export DISPLAY=:9 LIBGL_ALWAYS_SOFTWARE=1 GLYPHBIND_STARTUP_LOG=1
sleep 2
openbox >/dev/null 2>&1 &
bad=0
problem() { echo "PROBLEM: $1" | tee -a "$OUT/problems.txt"; bad=1; }
drawn() { # LOG: waits for the first frame
  for _ in $(seq 1 30); do grep -q "frame 0 end" "$1" && return 0; sleep 1; done
  return 1
}
shot() { import -window root "$OUT/$1.png"; kill -0 "$APP" 2>/dev/null || { problem "stopped before $1"; tail -20 "$OUT/app.log"; exit 1; }; }
key() { xdotool key --delay 100 "$@"; }
at() { xdotool mousemove "$1" "$2" sleep 0.3 click 1; sleep "${3:-1}"; }

cp "$SCAN" /tmp/scan.pdf
glyphbind-app /tmp/scan.pdf > "$OUT/app.log" 2>&1 &
APP=$!
drawn "$OUT/app.log" || problem "the .deb version drew nothing"
sleep 4; shot 01-opened
at 42 740 2; shot 02-ocr-panel
at 1198 387 40; shot 03-ocr-done
xdotool mousemove 850 500; key ctrl+f; sleep 1; xdotool type --delay 60 "ringwoodite"; key Return; sleep 3; shot 04-search
key ctrl+s; sleep 4; shot 05-saved
key ctrl+o; sleep 4; shot 06-open-window; key Escape; sleep 1
key ctrl+k; sleep 1; shot 07-commands; key Escape
kill "$APP"; sleep 1
glyphbind text /tmp/scan.pdf 2>/dev/null | grep -qi ringwoodite || problem "the saved scan has no recognised text"

# The AppImage, unpacked (containers have no FUSE), without the library the package brought.
apt-get remove -y -qq libxkbcommon-x11-0 >/dev/null 2>&1 || true
cp "$APPIMAGE" /tmp/g.AppImage; chmod +x /tmp/g.AppImage; (cd /tmp && ./g.AppImage --appimage-extract >/dev/null)
sh "$(dirname "$0")/../ocr-check.sh" /tmp/squashfs-root/usr/bin/glyphbind | grep -q "^all read" || problem "OCR in the AppImage"
/tmp/squashfs-root/AppRun /tmp/scan.pdf > "$OUT/appimage.log" 2>&1 &
APP=$!
drawn "$OUT/appimage.log" || { problem "the AppImage drew nothing"; tail -5 "$OUT/appimage.log"; }
sleep 3; shot 08-appimage; kill "$APP"
exit $bad
