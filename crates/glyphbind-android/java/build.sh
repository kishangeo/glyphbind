#!/bin/sh
# Adds Glyphbind's Java activity (MainActivity.java) to the APK that cargo-apk built, then aligns
# and signs the APK again with the same key:
#   sh crates/glyphbind-android/java/build.sh APK KEYSTORE PASSWORD
# Needs a JDK (javac) and the Android SDK (ANDROID_HOME): a platform's android.jar and build-tools.
# Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
set -eu
APK=$1
KEYSTORE=$2
PASSWORD=$3
SDK=${ANDROID_HOME:-$ANDROID_SDK_ROOT}
TOOLS=$(ls -d "$SDK"/build-tools/* | sort -V | tail -1)
JAR=$(ls -d "$SDK"/platforms/android-* | sort -V | tail -1)/android.jar
HERE=$(cd "$(dirname "$0")" && pwd)
WORK=$(mktemp -d)
mkdir "$WORK/classes"
javac -source 8 -target 8 -Xlint:-options -bootclasspath "$JAR" -d "$WORK/classes" $(find "$HERE" -name '*.java')
"$TOOLS/d8" --release --min-api 26 --lib "$JAR" --output "$WORK" $(find "$WORK/classes" -name '*.class')
cp "$APK" "$WORK/in.apk"
(cd "$WORK" && zip -q in.apk classes.dex)
"$TOOLS/zipalign" -f -p 4 "$WORK/in.apk" "$WORK/aligned.apk"
"$TOOLS/apksigner" sign --ks "$KEYSTORE" --ks-pass "pass:$PASSWORD" --out "$APK" "$WORK/aligned.apk"
"$TOOLS/apksigner" verify "$APK"
rm -rf "$WORK"
echo "Added classes.dex to $APK"
