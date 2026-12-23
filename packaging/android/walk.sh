#!/bin/sh
# Walks through Glyphbind on a phone emulator (412 points wide) as a person would, with a
# screenshot after each step:  sh packaging/android/walk.sh OUTDIR
# Every tool is opened; then a scan is recognised (OCR), searched and saved. The saved file is
# pulled to OUTDIR/scan-saved.pdf: it must contain the recognised text.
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
tool() { at 371 863; at "$2" "$3" 4; shot "tool-$1"; }

tool measure 188 486
tool organize 332 486
tool edit 188 532
tool redact 332 578
tool protect 188 624
tool compare 332 624
tool certificates 332 670
tool batch 188 716
tool production 332 716
tool optimize 188 762
tool export 332 762
tool inspect 188 808
at 123 863 4; shot tool-comment
at 288 863 4; shot tool-fill-sign
adb shell input keyevent 4; sleep 3; shot after-back
swipe 200 600 200 250; shot after-scroll
at 41 863 4; shot pages
adb shell input keyevent 4; sleep 2
tool ocr 188 670
at 205 765 5; shot ocr-running
sleep 75; shot ocr-done
adb shell input keyevent 4; sleep 2
at 335 118 4; shot search-keyboard
# "ring" on the on-screen keyboard's own keys, then its Enter key.
at 144 680 1; at 308 680 1; at 288 790 1; at 205 735 1
sleep 3; shot typed
at 390 845 4; shot search-results
adb shell input keyevent 4; sleep 2; adb shell input keyevent 4; sleep 2; shot after-two-backs
at 62 118 8; shot saved
adb pull /sdcard/Download/scan.pdf "$OUT/scan-saved.pdf"
# Recognised text makes the file longer.
if [ "$(wc -c < "$OUT/scan-saved.pdf")" -le "$(wc -c < packaging/android/scan.pdf)" ]; then
  echo "The scan was not recognised" | tee -a "$OUT/problems.txt"
  exit 1
fi
at 18 70 3; shot menu
at 54 217 4; shot menu-view
swipe 250 600 250 300; swipe 250 600 250 300; shot menu-view-end
adb shell input keyevent 4; sleep 2
# The scale bar is on page 1.
at 145 118 3; at 145 118 3
tool measure 188 486
at 190 673 45; shot scale-bar-found
adb shell input keyevent 4; sleep 2; adb shell input keyevent 4; sleep 2
adb shell input keyevent 4; sleep 3
adb shell dumpsys activity activities | grep -m1 -i "ResumedActivity" | tee "$OUT/after-leaving.txt"
adb shell am start -n "$PKG/.MainActivity"; sleep 6; shot back-in-the-app
