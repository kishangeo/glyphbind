#!/bin/sh
# Runs Glyphbind's test programs on the running emulator:  sh packaging/android/tests.sh BINDIR LOGDIR
# Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
set -u
BIN=$1
LOG=$2
D=/data/local/tmp/glyphbind
mkdir -p "$LOG"
adb wait-for-device
adb shell "mkdir -p $D/tmp"
bad=0
for t in "$BIN"/*; do
  n=$(basename "$t")
  adb push "$t" "$D/$n" >/dev/null
  adb shell "cd $D && chmod 755 $n && HOME=$D TMPDIR=$D/tmp ./$n --test-threads 3; echo exit \$?" > "$LOG/$n.txt" 2>&1
  grep -E "FAILED|panicked|^test result|^exit" "$LOG/$n.txt"
  grep -q "^exit 0" "$LOG/$n.txt" || bad=1
done
exit $bad
