#!/bin/sh
# Installs the APK on the running emulator and saves screenshots of Glyphbind:
#   sh packaging/android/screens.sh APK OUTDIR "x,y" "x,y;x,y"
# The first point is the start screen's "Open a PDF" card: it is tapped, and the sample PDF is
# chosen in the system's document picker (found by its text with uiautomator). The optional taps
# after it are made on the opened document, with a screenshot after each.
# Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
set -u
APK=$1
OUT=$2
OPEN_AT=$3
TAPS=${4:-}
PKG=in.kishantiwari.glyphbind
SAMPLE=scan.pdf
mkdir -p "$OUT"
adb wait-for-device
adb install -r "$APK"
adb shell mkdir -p /sdcard/Download
adb push packaging/android/scan.pdf "/sdcard/Download/$SAMPLE"
adb push crates/glyphbind-core/assets/ocr/test/rus.pdf /sdcard/Download/russian.pdf
adb shell wm size > "$OUT/screen-size.txt"
adb shell wm density >> "$OUT/screen-size.txt"
shot() {
  adb exec-out screencap -p > "$OUT/$1.png"
}
tap() {
  adb shell input tap "$(echo "$1" | cut -d, -f1)" "$(echo "$1" | cut -d, -f2)"
}
# Taps the centre of the first view whose text or description is $1; false when there is none.
tap_text() {
  adb shell uiautomator dump /sdcard/ui.xml >/dev/null 2>&1
  b=$(adb shell cat /sdcard/ui.xml | tr '>' '\n' | grep -E "(text|content-desc)=\"$1\"" | head -1 | sed -n 's/.*bounds="\[\([0-9]*\),\([0-9]*\)\]\[\([0-9]*\),\([0-9]*\)\]".*/\1 \2 \3 \4/p')
  [ -n "$b" ] || return 1
  set -- $b
  adb shell input tap $((($1 + $3) / 2)) $((($2 + $4) / 2))
}
calm() {
  adb shell am broadcast -a android.intent.action.CLOSE_SYSTEM_DIALOGS >/dev/null 2>&1 || true
}
# The emulator draws in software (no graphics card): no "isn't responding" dialogs over the
# screenshots, and time for the app to start.
adb shell settings put global hide_error_dialogs 1 || true
adb shell settings put global anr_show_background 0 || true
# Fifteen starts, each from nothing: every one must draw its first frame (the app writes
# "frame 0 end" to the log). One that hangs leaves the state of its threads in OUTDIR.
adb root >/dev/null 2>&1; sleep 3; adb wait-for-device
bad=0
for i in $(seq 1 15); do
  adb shell am force-stop "$PKG"
  adb logcat -c
  adb shell am start -n "$PKG/.MainActivity" >/dev/null
  s=0
  until adb logcat -d | grep -q "frame 0 end"; do
    s=$((s + 1))
    if [ $s -gt 60 ]; then
      echo "start $i drew nothing in 60 s" | tee -a "$OUT/problems.txt"
      adb shell debuggerd -b "$(adb shell pidof $PKG | tr -d '\r')" > "$OUT/hang-$i.txt" 2>&1
      adb logcat -d > "$OUT/hang-$i-log.txt"
      bad=1
      break
    fi
    sleep 1
  done
  adb logcat -d | grep -E "ms  (main|window and|fonts|app state|frame)" | sed "s/.*: //" | tr '\n' ';' >> "$OUT/starts.txt"
  echo " <- start $i ($s s)" >> "$OUT/starts.txt"
done
cat "$OUT/starts.txt"
[ $bad = 0 ] || exit 1
sleep 10
calm
sleep 2
shot 01-start
# The app must be running: a release waits for this check.
if [ -z "$(adb shell pidof "$PKG" | tr -d '\r')" ]; then
  echo "Glyphbind did not start" | tee "$OUT/problems.txt"
  adb logcat -d | grep -iE "glyphbind|RustStdoutStderr|AndroidRuntime|DEBUG" | tee "$OUT/log.txt" | tail -60
  exit 1
fi
adb shell dumpsys package "$PKG" | grep -i "permission" > "$OUT/permissions.txt" || true

# Open a PDF: the system's picker, then the sample in Downloads.
tap "$OPEN_AT"
sleep 8
shot 02-picker
if ! tap_text "$SAMPLE"; then
  tap_text "Show roots" || true
  sleep 3
  tap_text "Downloads" || tap_text "Download" || true
  sleep 4
  shot 03-picker-downloads
  tap_text "$SAMPLE" || echo "sample not found in the picker" >> "$OUT/problems.txt"
fi
sleep 30
calm
shot 04-opened-with-picker
n=5
if [ -n "$TAPS" ]; then
  echo "$TAPS" | tr ';' '\n' | while IFS=, read -r x y; do
    [ -n "$x" ] || continue
    adb shell input tap "$x" "$y"
    sleep 12
    calm
    shot "$(printf '%02d' "$n")-after-tap-$x-$y"
    n=$((n + 1))
  done
fi

# Is Glyphbind offered for PDFs ("Open with")?
adb shell cmd package query-activities --brief -a android.intent.action.VIEW -t application/pdf > "$OUT/pdf-handlers.txt" 2>&1 || true
# The walk through every tool, on the phone and on the tablet.
case "$(adb shell wm size)" in
  *1080x2400*) sh packaging/android/walk.sh "$OUT" || exit 1 ;;
  *2560x1600*) sh packaging/android/walk-tablet.sh "$OUT" || exit 1 ;;
esac
# Text recognition by the Tesseract in the APK: a Russian page.
case "$(adb shell wm size)" in *1080x2400*)
  adb shell am force-stop "$PKG"; adb shell am start -n "$PKG/.MainActivity" >/dev/null; sleep 15
  tap "$OPEN_AT"; sleep 8
  tap_text russian.pdf || echo "russian.pdf not found in the picker" >> "$OUT/problems.txt"
  sleep 12; shot 70-russian
  D=$(adb shell wm density | tail -1 | grep -o '[0-9]*' | tail -1)
  at() { adb shell input tap $(($1 * D / 160)) $(($2 * D / 160)); sleep "${3:-3}"; }
  at 371 863; at 188 670 4; shot 71-ocr-panel
  # Open the list of scripts, tick Russian, close the list, Recognize text, save.
  at 100 667; shot 72-other-scripts
  at 235 765; shot 73-russian-ticked
  at 100 667; at 205 765 30; shot 74-russian-read
  adb shell input keyevent 4; sleep 2
  at 62 118 8; shot 75-russian-saved
  adb pull /sdcard/Download/russian.pdf "$OUT/russian-saved.pdf"
  # Recognised text makes the file longer.
  if [ "$(wc -c < "$OUT/russian-saved.pdf")" -le "$(wc -c < crates/glyphbind-core/assets/ocr/test/rus.pdf)" ]; then
    echo "Russian was not recognised" | tee -a "$OUT/problems.txt"
    exit 1
  fi ;;
esac
PID=$(adb shell pidof "$PKG" | tr -d '\r')
adb logcat -d --pid="$PID" > "$OUT/log.txt" 2>/dev/null || true
adb logcat -d -s AndroidRuntime:E ActivityManager:W > "$OUT/system-log.txt" 2>/dev/null || true
ls -l "$OUT"
