#!/bin/sh
# Walks through Glyphbind on a tablet emulator (1280 x 800 points, rail and panels beside the
# page), with a screenshot after each step:  sh packaging/android/walk-tablet.sh OUTDIR
# Every tool is opened, the page panel closed and opened, the tablet turned and turned back; then a
# scan is recognised (OCR), searched and saved. The saved file is pulled to OUTDIR/scan-saved.pdf:
# it must contain the recognised text. The phone's walk is walk.sh.
# Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
set -u
OUT=$1
PKG=in.kishantiwari.glyphbind
D=$(adb shell wm density | tail -1 | grep -o '[0-9]*' | tail -1)
n=20
# Taps at x, y in points.
at() { adb shell input tap $(($1 * D / 160)) $(($2 * D / 160)); sleep "${3:-3}"; }
swipe() { adb shell input swipe $(($1 * D / 160)) $(($2 * D / 160)) $(($3 * D / 160)) $(($4 * D / 160)) 400; sleep 3; }
shot() {
  n=$((n + 1))
  adb exec-out screencap -p > "$OUT/$n-$1.png"
  if [ -z "$(adb shell pidof $PKG | tr -d '\r')" ]; then
    echo "Glyphbind stopped at step $n-$1" | tee -a "$OUT/problems.txt"
    adb logcat -d | grep -iE "RustStdoutStderr|AndroidRuntime|DEBUG|panicked" | tail -60 | tee "$OUT/crash.txt"
    exit 1
  fi
}
keyboard() {
  shot "$1"
  adb shell dumpsys input_method | grep -q "mInputShown=true" || { echo "no keyboard: $1" | tee -a "$OUT/problems.txt"; exit 1; }
}
# A tool on the rail, by its height there.
tool() { at 42 "$2" 4; shot "tool-$1"; }

pid=$(adb shell pidof $PKG)
tool measure 264
tool organize 325
tool edit 386
tool comment 447
tool fill-sign 508
tool redact 569
tool protect 630
# The rail scrolled to its end.
swipe 42 600 42 200; swipe 42 600 42 200
tool compare 256
tool certificates 378
tool batch 439
tool production 502
tool optimize 563
tool export 625
tool inspect 685
tool ocr 318
at 1104 501 5; shot ocr-running
sleep 75; shot ocr-done
swipe 42 200 42 600; swipe 42 200 42 600
tool read 205
at 400 150; shot page-panel-closed
at 112 150; shot page-panel-open
at 220 46 4; shot menu-view
adb shell input keyevent 4; sleep 2
# Turned upright and back: the same lines stay at the top of the page.
adb shell settings put system accelerometer_rotation 0
adb shell settings put system user_rotation 1; sleep 8; shot upright
adb shell settings put system user_rotation 0; sleep 8; shot turned-back
at 1150 93 5; keyboard search-keyboard
adb shell input text ring; sleep 2; adb shell input keyevent 66; sleep 4; shot search-results
adb shell input keyevent 111; sleep 3
at 63 93 8; shot saved
adb pull /sdcard/Download/scan.pdf "$OUT/scan-saved.pdf"
# Recognised text makes the file longer.
if [ "$(wc -c < "$OUT/scan-saved.pdf")" -le "$(wc -c < packaging/android/scan.pdf)" ]; then
  echo "The scan was not recognised" | tee -a "$OUT/problems.txt"
  exit 1
fi
tool measure-again 264
at 1117 406 45; shot scale-bar-found
[ "$pid" = "$(adb shell pidof $PKG)" ] || { echo "Glyphbind was started again" | tee -a "$OUT/problems.txt"; exit 1; }
if adb logcat -d | grep "ANR in $PKG"; then echo "Glyphbind hung" | tee -a "$OUT/problems.txt"; exit 1; fi
