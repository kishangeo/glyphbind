#!/bin/sh
# Installs the APK on the running emulator and saves screenshots of Glyphbind:
#   sh packaging/android/screens.sh APK OUTDIR "x,y;x,y"
# Taps are in screen pixels, made on the start screen one after another, with a screenshot after
# each; then the start screen is scrolled and photographed.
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
# The emulator draws in software (no graphics card): no "isn't responding" dialogs over the
# screenshots, and time for the app to start.
adb shell settings put global hide_error_dialogs 1 || true
adb shell settings put global anr_show_background 0 || true
adb shell am start -n "$PKG/android.app.NativeActivity"
sleep 45
adb shell am broadcast -a android.intent.action.CLOSE_SYSTEM_DIALOGS >/dev/null 2>&1 || true
sleep 2
shot 01-start
n=3
if [ -n "$TAPS" ]; then
  echo "$TAPS" | tr ';' '\n' | while IFS=, read -r x y; do
    [ -n "$x" ] || continue
    adb shell input tap "$x" "$y"
    sleep 12
    adb shell am broadcast -a android.intent.action.CLOSE_SYSTEM_DIALOGS >/dev/null 2>&1 || true
    shot "$(printf '%02d' "$n")-after-tap-$x-$y"
    n=$((n + 1))
  done
fi
# Back to the start screen, then scroll it.
adb shell input keyevent KEYCODE_BACK
sleep 2
adb shell am start -n "$PKG/android.app.NativeActivity"
sleep 4
adb shell input swipe 540 1800 540 600 400
sleep 3
shot 02-start-scrolled
# Is Glyphbind offered for PDFs ("Open with")? Then open the sample PDF the way a file manager
# does (an ACTION_VIEW request), with the app closed first.
adb shell cmd package query-activities --brief -a android.intent.action.VIEW -t application/pdf > "$OUT/pdf-handlers.txt" 2>&1 || true
adb shell am force-stop "$PKG"
sleep 2
adb shell am start -a android.intent.action.VIEW -t application/pdf -d "file:///sdcard/Download/Glyphbind-User-Manual.pdf" -n "$PKG/android.app.NativeActivity"
sleep 40
adb shell am broadcast -a android.intent.action.CLOSE_SYSTEM_DIALOGS >/dev/null 2>&1 || true
sleep 2
shot 04-opened-from-another-app
adb logcat -d -s RustStdoutStderr:V > "$OUT/log.txt" 2>/dev/null || true
ls -l "$OUT"
