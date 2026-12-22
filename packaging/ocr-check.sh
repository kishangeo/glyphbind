#!/bin/sh
# Checks on an installed Glyphbind that every text recognition model is there and used where it
# should be, and that spelling works, with nothing else installed:
#   sh packaging/ocr-check.sh GLYPHBIND      (the command-line program)
# Prints "all read" at the end when everything is right.
# Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
set -u
G=$1
HERE=$(cd "$(dirname "$0")" && pwd)
SAMPLES=$HERE/../crates/glyphbind-core/assets/ocr/test
T=$(mktemp -d)
bad=0
wrong() { echo "WRONG: $1"; bad=1; }
"$G" doctor > "$T/doctor.txt"
grep -E "recognition|Tesseract|languages|Spelling" "$T/doctor.txt"
grep "Text recognition" "$T/doctor.txt" | grep -q "PP-OCRv6 small" || wrong "pages are not read with the larger model"
grep "Label recognition" "$T/doctor.txt" | grep -q "PP-OCRv6 tiny" || wrong "labels are not read with the tiny model"
grep "Tesseract OCR" "$T/doctor.txt" | grep -qi "glyphbind\|stage\|squashfs" || wrong "not Glyphbind's own Tesseract"
grep "Spelling" "$T/doctor.txt" | grep -q "en-" || wrong "no English spelling"
read_it() { # LANGUAGE WORD
  cp "$SAMPLES/$1.pdf" "$T/$1.pdf" && "$G" ocr "$T/$1.pdf" "$T/$1-read.pdf" --lang "$1+eng" >/dev/null && "$G" text "$T/$1-read.pdf" > "$T/$1.txt"
  if grep -q "$2" "$T/$1.txt"; then echo "$1: found $2"; else wrong "$1: no $2 in: $(head -c 300 "$T/$1.txt")"; fi
}
read_it rus рингвудит
read_it ukr мінерали
read_it ell Ορυκτά
read_it hin 1911
read_it ben খনিজ
read_it ara المعادن
read_it fas فشار
read_it kor 감람석은
rm -rf "$T"
[ $bad = 0 ] && echo "all read"
exit $bad
