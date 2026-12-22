#!/bin/sh
# Adds Glyphbind's Java activity (MainActivity.java) and Tesseract to the APK that cargo-apk built,
# then aligns and signs the APK again with the same key:
#   sh crates/glyphbind-android/java/build.sh APK KEYSTORE PASSWORD ABI TESSERACT
# ABI is arm64-v8a or x86_64, TESSERACT the folder made by packaging/tesseract/build.sh for it.
# Needs a JDK (javac) and the Android SDK (ANDROID_HOME): a platform's android.jar and build-tools.
# Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
set -eu
APK=$1
KEYSTORE=$2
PASSWORD=$3
ABI=$4
TESSERACT=$(cd "$5" && pwd)
SDK=${ANDROID_HOME:-$ANDROID_SDK_ROOT}
TOOLS=$(ls -d "$SDK"/build-tools/* | sort -V | tail -1)
JAR=$(ls -d "$SDK"/platforms/android-* | sort -V | tail -1)/android.jar
HERE=$(cd "$(dirname "$0")" && pwd)
WORK=$(mktemp -d)
mkdir "$WORK/classes"
javac -source 8 -target 8 -Xlint:-options -bootclasspath "$JAR" -d "$WORK/classes" $(find "$HERE" -name '*.java')
"$TOOLS/d8" --release --min-api 26 --lib "$JAR" --output "$WORK" $(find "$WORK/classes" -name '*.class')
cp "$APK" "$WORK/in.apk"
# Tesseract goes among the libraries, under a library's name: programs elsewhere may not run.
mkdir -p "$WORK/lib/$ABI" "$WORK/assets"
cp "$TESSERACT/tesseract" "$WORK/lib/$ABI/libtesseract.so"
cp -R "$TESSERACT/tessdata" "$WORK/assets/tessdata"
cp "$TESSERACT/LICENSES.txt" "$WORK/assets/LICENSES-tesseract.txt"
(cd "$WORK" && zip -qr in.apk classes.dex lib assets)
"$TOOLS/zipalign" -f -p 4 "$WORK/in.apk" "$WORK/aligned.apk"
"$TOOLS/apksigner" sign --ks "$KEYSTORE" --ks-pass "pass:$PASSWORD" --out "$APK" "$WORK/aligned.apk"
"$TOOLS/apksigner" verify "$APK"
rm -rf "$WORK"
echo "Added classes.dex and Tesseract to $APK"
