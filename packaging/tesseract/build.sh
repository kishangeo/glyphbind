#!/bin/sh
# Builds the Tesseract that Glyphbind brings along for scripts its own reader does not know: one
# small program that needs no other files than its languages. Everything Glyphbind does not use is
# left out (training tools, viewer, other picture formats, downloads, the pre-2018 engine).
#   sh packaging/tesseract/build.sh TARGET OUTDIR
#   TARGET: windows-x64, windows-arm64 (Git Bash, Visual Studio), macos (universal),
#           linux (this machine's processor), android-arm64, android-x86_64 (needs ANDROID_NDK_ROOT)
# OUTDIR gets: tesseract[.exe], tessdata/ and LICENSES.txt. Needs git, cmake, curl, a C++ compiler.
# Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
set -eu
TARGET=$1
mkdir -p "$2"
OUT=$(cd "$2" && pwd)
HERE=$(cd "$(dirname "$0")" && pwd)
WORK=${TESSERACT_WORK:-$(mktemp -d)}
mkdir -p "$WORK"
cd "$WORK"
WORK=$(pwd -W 2>/dev/null || pwd) # Git Bash: C:/..., which cmake understands

# The exact versions: a tag that moved does not get in.
get() { # NAME URL TAG COMMIT
  [ -d "$1" ] || git -c advice.detachedHead=false clone -q --depth 1 --branch "$3" "$2" "$1"
  [ "$(git -C "$1" rev-parse HEAD)" = "$4" ] || { echo "$1 $3 is not commit $4"; exit 1; }
}
get zlib https://github.com/madler/zlib v1.3.1 51b7f2abdade71cd9bb0e7a373ef2610ec6f9daf
get libpng https://github.com/pnggroup/libpng v1.6.59 cd952f49f95bb27154ae77dbb103032d95f6e580
get leptonica https://github.com/DanBloomberg/leptonica 1.87.0 13275a278eb55b5746e33f95fbf5a2c8f604b3ab
get tesseract https://github.com/tesseract-ocr/tesseract 5.5.6 fd17c671c51d6f752f5497345b8cd789297042a6

one() { # NAME [cmake options]: builds everything into NAME/
  P=$WORK/$1
  B=$WORK/build-$1
  shift
  step() { # DIR [cmake options]
    d=$1
    shift
    cmake -S "$WORK/$d" -B "$B/$d" -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$P" -DCMAKE_PREFIX_PATH="$P" -DCMAKE_FIND_ROOT_PATH="$P" \
      -DCMAKE_POLICY_VERSION_MINIMUM=3.10 -DCMAKE_POLICY_DEFAULT_CMP0091=NEW "-DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded" -DBUILD_SHARED_LIBS=OFF "$@" >"$B-$d.log" 2>&1 \
      && cmake --build "$B/$d" --config Release --parallel >>"$B-$d.log" 2>&1 \
      && cmake --install "$B/$d" --config Release >>"$B-$d.log" 2>&1 || { tail -60 "$B-$d.log"; exit 1; }
  }
  step zlib -DZLIB_BUILD_EXAMPLES=OFF "$@"
  # zlib always builds a shared library as well: only the static one may be linked.
  Z=$(ls "$P"/lib/libz.a "$P"/lib/zlibstatic.lib 2>/dev/null | head -1)
  set -- "-DZLIB_LIBRARY=$Z" "-DZLIB_LIBRARY_RELEASE=$Z" "-DZLIB_INCLUDE_DIR=$P/include" "$@"
  step libpng -DPNG_SHARED=OFF -DPNG_TESTS=OFF -DPNG_TOOLS=OFF -DPNG_FRAMEWORK=OFF "$@"
  N=$(ls "$P"/lib/libpng16.a "$P"/lib/libpng16_static.lib 2>/dev/null | head -1)
  set -- "-DPNG_LIBRARY=$N" "-DPNG_LIBRARY_RELEASE=$N" "-DPNG_PNG_INCLUDE_DIR=$P/include" "$@"
  step leptonica -DSW_BUILD=OFF -DBUILD_PROG=OFF -DENABLE_ZLIB=ON -DENABLE_PNG=ON -DENABLE_GIF=OFF -DENABLE_JPEG=OFF -DENABLE_TIFF=OFF \
    -DENABLE_WEBP=OFF -DENABLE_OPENJPEG=OFF "$@"
  step tesseract -DSW_BUILD=OFF -DBUILD_TRAINING_TOOLS=OFF -DBUILD_TESTS=OFF -DDISABLED_LEGACY_ENGINE=ON -DGRAPHICS_DISABLED=ON -DDISABLE_ARCHIVE=ON \
    -DDISABLE_CURL=ON -DDISABLE_TIFF=ON -DOPENMP_BUILD=OFF -DENABLE_NATIVE=OFF -DINSTALL_CONFIGS=ON -DLEPT_TIFF_RESULT=1 -DLEPT_TIFF_RESULT__TRYRUN_OUTPUT= "-DLeptonica_DIR=$P/lib/cmake/leptonica" "$@"
}

# Windows: file names in UTF-8, so that folders with letters such as é, Ж or हि work.
cat > "$WORK/utf8.manifest" <<'XML'
<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly manifestVersion="1.0" xmlns="urn:schemas-microsoft-com:asm.v1"><application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings>
<activeCodePage xmlns="http://schemas.microsoft.com/SMI/2019/WindowsSettings">UTF-8</activeCodePage></windowsSettings></application></assembly>
XML
WIN="-DCMAKE_EXE_LINKER_FLAGS=/MANIFEST:EMBED /MANIFESTINPUT:$WORK/utf8.manifest"

EXE=tesseract
case "$TARGET" in
  windows-x64) EXE=tesseract.exe; one w64 -A x64 "$WIN" ;;
  windows-arm64) EXE=tesseract.exe; one warm -A ARM64 "$WIN" -DCMAKE_SYSTEM_NAME=Windows -DCMAKE_SYSTEM_PROCESSOR=ARM64 -DCMAKE_SYSTEM_VERSION=10.0 ;;
  linux) one lx "-DCMAKE_EXE_LINKER_FLAGS=-static-libstdc++ -static-libgcc" ;;
  macos)
    one mac-arm64 -DCMAKE_OSX_ARCHITECTURES=arm64 -DCMAKE_OSX_DEPLOYMENT_TARGET=11.0 -DCMAKE_SYSTEM_NAME=Darwin -DCMAKE_SYSTEM_PROCESSOR=arm64
    one mac-x86_64 -DCMAKE_OSX_ARCHITECTURES=x86_64 -DCMAKE_OSX_DEPLOYMENT_TARGET=11.0 -DCMAKE_SYSTEM_NAME=Darwin -DCMAKE_SYSTEM_PROCESSOR=x86_64
    lipo -create -output "$P/bin/tesseract" "$WORK/mac-arm64/bin/tesseract" "$WORK/mac-x86_64/bin/tesseract" ;;
  android-*)
    case "$TARGET" in *arm64) ABI=arm64-v8a ;; *) ABI=x86_64 ;; esac
    # Tesseract's build rules ask for Google's cpu_features, which its code then does not use.
    mkdir -p "$WORK/cpu"
    echo 'add_library(CpuFeatures::ndk_compat INTERFACE IMPORTED)' > "$WORK/cpu/CpuFeaturesNdkCompatConfig.cmake"
    # 16 KB pages: newer phones load nothing else.
    one "$ABI" "-DCMAKE_TOOLCHAIN_FILE=$ANDROID_NDK_ROOT/build/cmake/android.toolchain.cmake" -DANDROID_ABI=$ABI -DANDROID_PLATFORM=android-26 \
      -DANDROID_STL=c++_static "-DCpuFeaturesNdkCompat_DIR=$WORK/cpu" "-DCMAKE_EXE_LINKER_FLAGS=-Wl,-z,max-page-size=16384 -llog" ;;
  *) echo "unknown target $TARGET"; exit 1 ;;
esac
cp "$P/bin/$EXE" "$OUT/$EXE"
case "$TARGET" in
  linux) strip "$OUT/$EXE" ;;
  macos) strip -x "$OUT/$EXE" ;;
  android-*) "$(ls "$ANDROID_NDK_ROOT"/toolchains/llvm/prebuilt/*/bin/llvm-strip* | head -1)" "$OUT/$EXE" ;;
esac

# The languages (Tesseract's compact "fast" models). English goes with every other one.
mkdir -p "$OUT/tessdata/configs"
while read -r sum name; do
  f="$OUT/tessdata/$name"
  [ -f "$f" ] || curl -sfL --retry 5 --retry-all-errors -o "$f" "https://github.com/tesseract-ocr/tessdata_fast/raw/4.1.0/$name"
done < "$HERE/tessdata.sha256"
(cd "$OUT/tessdata" && tr -d '\r' < "$HERE/tessdata.sha256" | if command -v sha256sum >/dev/null; then sha256sum -c -; else shasum -a 256 -c -; fi)
echo "tessedit_create_tsv 1" > "$OUT/tessdata/configs/tsv"
echo "tessedit_create_pdf 1" > "$OUT/tessdata/configs/pdf"
cp "$HERE/../../crates/glyphbind-core/assets/ocr/glyphless.ttf" "$OUT/tessdata/pdf.ttf"

{
  echo "Glyphbind reads Russian, Hindi, Arabic and other scripts with the programs and data below, unchanged."
  for l in "Tesseract OCR 5.5.6 and its language data (Apache License 2.0)|tesseract/LICENSE" "Leptonica 1.87.0|leptonica/leptonica-license.txt" "libpng 1.6.59|libpng/LICENSE" "zlib 1.3.1|zlib/LICENSE"; do
    printf '\n==== %s ====\n\n' "${l%%|*}"
    cat "${l#*|}"
  done
} > "$OUT/LICENSES.txt"
ls -l "$OUT" "$OUT/tessdata"
