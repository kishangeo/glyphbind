#!/bin/sh
# Installs the APK on the running emulator and saves screenshots of Glyphbind:
#   sh packaging/android/screens.sh APK OUTDIR "x,y;x,y"
# Taps are in screen pixels and are made one after another, with a screenshot after each.
# Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
set -u
APK=$1
OUT=$2
TAPS=${3:-}
PKG=in.kishantiwari.glyphbind
mkdir -p "$OUT"
adb wait-for-device
adb install -r -g "$APK"
# File access without the Settings screen, and a PDF to open.
adb shell appops set "$PKG" MANAGE_EXTERNAL_STORAGE allow || true
adb shell mkdir -p /sdcard/Download /sdcard/Documents/Glyphbind
adb push docs/USER_MANUAL.pdf /sdcard/Download/Glyphbind-User-Manual.pdf
adb shell wm size > "$OUT/screen-size.txt"
adb shell wm density >> "$OUT/screen-size.txt"
shot() {
  adb exec-out screencap -p > "$OUT/$1.png"
}
adb shell am start -n "$PKG/android.app.NativeActivity"
sleep 25
shot 01-start
# Scroll the start screen.
adb shell input swipe 540 1800 540 600 400
sleep 3
shot 02-start-scrolled
n=3
if [ -n "$TAPS" ]; then
  echo "$TAPS" | tr ';' '\n' | while IFS=, read -r x y; do
    [ -n "$x" ] || continue
    adb shell input tap "$x" "$y"
    sleep 6
    shot "$(printf '%02d' "$n")-after-tap-$x-$y"
    n=$((n + 1))
  done
fi
adb logcat -d -s RustStdoutStderr:V > "$OUT/log.txt" 2>/dev/null || true
ls -l "$OUT"
