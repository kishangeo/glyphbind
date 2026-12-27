#!/bin/sh
# Builds Glyphbind.app (Apple Silicon + Intel in one universal binary) and a .dmg.
# Run on a Mac from the project folder:   sh packaging/macos/build-macos.sh
# Signing and notarisation happen when these are set (otherwise the app is ad-hoc signed and
# users right-click → Open the first time):
#   MACOS_SIGN_IDENTITY   "Developer ID Application: Your Name (TEAMID)"
#   APPLE_ID, APPLE_TEAM_ID, APPLE_APP_PASSWORD   (an app-specific password) for notarytool
# Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
set -eu
cd "$(dirname "$0")/../.."
VERSION=$(tr -d '\r' < Cargo.toml | sed -n 's/^version *= *"\(.*\)"/\1/p' | head -n 1)
OUT=dist
APP="$OUT/Glyphbind.app"

for t in aarch64-apple-darwin x86_64-apple-darwin; do
  rustup target add "$t" >/dev/null
  cargo build --release --locked --target "$t" -p glyphbind-app -p glyphbind-cli
done

[ -f "$OUT/tesseract-macos/tesseract" ] || sh packaging/tesseract/build.sh macos "$OUT/tesseract-macos"

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/bin" "$APP/Contents/Helpers"
cp "$OUT/tesseract-macos/tesseract" "$APP/Contents/Helpers/tesseract"
cp -R "$OUT/tesseract-macos/tessdata" "$APP/Contents/Resources/tessdata"
cp "$OUT/tesseract-macos/LICENSES.txt" "$APP/Contents/Resources/LICENSES-tesseract.txt"
lipo -create -output "$APP/Contents/MacOS/glyphbind-app" \
  target/aarch64-apple-darwin/release/glyphbind-app target/x86_64-apple-darwin/release/glyphbind-app
# The command-line tool lives in Resources/bin: "glyphbind" and "Glyphbind" would be the same
# name in MacOS/ on a case-insensitive disk.
lipo -create -output "$APP/Contents/Resources/bin/glyphbind" \
  target/aarch64-apple-darwin/release/glyphbind target/x86_64-apple-darwin/release/glyphbind
sed "s/@VERSION@/$VERSION/g" packaging/macos/Info.plist > "$APP/Contents/Info.plist"
cp packaging/macos/glyphbind.icns "$APP/Contents/Resources/glyphbind.icns"
cp docs/*.pdf "$APP/Contents/Resources/" 2>/dev/null || true
cp assets/fonts/LICENSE-Inter.txt "$APP/Contents/Resources/"
python3 packaging/libreoffice/build.py "$APP/Contents/Resources"

if [ -n "${MACOS_SIGN_IDENTITY:-}" ]; then
  codesign --force --options runtime --timestamp --sign "$MACOS_SIGN_IDENTITY" "$APP/Contents/Resources/bin/glyphbind" "$APP/Contents/Helpers/tesseract"
  codesign --force --options runtime --timestamp --entitlements packaging/macos/entitlements.plist --sign "$MACOS_SIGN_IDENTITY" "$APP"
else
  codesign --force --deep --sign - "$APP"
fi

DMG="$OUT/Glyphbind-$VERSION-macos-universal.dmg"
STAGE="$OUT/dmg"
rm -rf "$STAGE" "$DMG"
mkdir -p "$STAGE"
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
hdiutil create -volname "Glyphbind $VERSION" -srcfolder "$STAGE" -ov -format UDZO "$DMG"
rm -rf "$STAGE"

if [ -n "${MACOS_SIGN_IDENTITY:-}" ]; then
  codesign --force --timestamp --sign "$MACOS_SIGN_IDENTITY" "$DMG"
  if [ -n "${APPLE_ID:-}" ] && [ -n "${APPLE_TEAM_ID:-}" ] && [ -n "${APPLE_APP_PASSWORD:-}" ]; then
    xcrun notarytool submit "$DMG" --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" --password "$APPLE_APP_PASSWORD" --wait
    xcrun stapler staple "$DMG"
  fi
fi
shasum -a 256 "$DMG" > "$DMG.sha256"
echo "Built $DMG"
