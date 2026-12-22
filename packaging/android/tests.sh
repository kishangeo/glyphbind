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
# Left out on Android, because they check something it does not have:
# a mouse or a keyboard (dragging without a tool selects text, holding Space, the hover toolbar);
SKIP="dragging_selects_text floating_toolbar_highlights holding_space_drags pointer_and_selection_stand_out zoomed_in_pages_scroll_sideways"
# the desktop's menu bar, wording and rows of mouse height (these click by position);
SKIP="$SKIP edit_history_jumps view_menu_opens search_results_sit_under comment_panel_keeps barcode_field_is_dragged certificate_encryption_round several_recent_files redact_marks_every_email one_measurement_can_be area_outline_closes"
# the Library and watched folders.
SKIP="$SKIP commands_are_unique a_rail_tool_is_pinned presets_copy_pages marquee_zoom_split"
args=""
for s in $SKIP; do args="$args --skip $s"; done
# Tesseract and its languages, beside the test programs.
adb push "$BIN/tesseract" "$D/" >/dev/null
adb shell "chmod 755 $D/tesseract/tesseract"
for t in "$BIN"/glyphbind_*; do
  n=$(basename "$t")
  adb push "$t" "$D/$n" >/dev/null
  adb shell "cd $D && chmod 755 $n && HOME=$D TMPDIR=$D/tmp ./$n --test-threads 3 $args; echo exit \$?" > "$LOG/$n.txt" 2>&1
  grep -E "FAILED|panicked|^test result|^exit" "$LOG/$n.txt"
  grep -q "^exit 0" "$LOG/$n.txt" || bad=1
done
exit $bad
