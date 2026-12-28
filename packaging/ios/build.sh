#!/bin/bash
# Builds Glyphbind for iPhone and iPad on a Mac with Xcode 26 and Rust:
#   packaging/ios/build.sh sim [cargo options]     dist/ios-sim/Glyphbind.app, for the simulator
#   packaging/ios/build.sh device                  dist/Glyphbind-ios-unsigned.ipa
# The .ipa is not signed: an iPhone only runs it after signing with an Apple Developer account
# (set IOS_IDENTITY and IOS_PROFILE to sign here).
# Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
set -euo pipefail
cd "$(dirname "$0")/../.."
KIND=$1; shift
case $KIND in
  sim) TARGET=aarch64-apple-ios-sim SDK=iphonesimulator NAME=iPhoneSimulator ;;
  device) TARGET=aarch64-apple-ios SDK=iphoneos NAME=iPhoneOS ;;
  *) echo "sim or device"; exit 2 ;;
esac
export IPHONEOS_DEPLOYMENT_TARGET=16.0
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cargo build --release --locked -p glyphbind-ios --target $TARGET "$@"

APP=dist/ios-$KIND/Glyphbind.app
rm -rf "dist/ios-$KIND"
mkdir -p "$APP"
cp "target/$TARGET/release/glyphbind-ios" "$APP/Glyphbind"
sed "s/@VERSION@/$VERSION/" packaging/ios/Info.plist > "$APP/Info.plist"
cp packaging/ios/PrivacyInfo.xcprivacy "$APP/"

# The icon, from one 1024-pixel picture; actool also says what to add to Info.plist.
WORK=$(mktemp -d)
mkdir -p "$WORK/Assets.xcassets/AppIcon.appiconset"
cp packaging/ios/icon-1024.png "$WORK/Assets.xcassets/AppIcon.appiconset/"
echo '{"info":{"author":"xcode","version":1}}' > "$WORK/Assets.xcassets/Contents.json"
echo '{"images":[{"filename":"icon-1024.png","idiom":"universal","platform":"ios","size":"1024x1024"}],"info":{"author":"xcode","version":1}}' > "$WORK/Assets.xcassets/AppIcon.appiconset/Contents.json"
xcrun actool "$WORK/Assets.xcassets" --compile "$APP" --platform $SDK --minimum-deployment-target $IPHONEOS_DEPLOYMENT_TARGET \
  --target-device iphone --target-device ipad --app-icon AppIcon --output-partial-info-plist "$WORK/icon.plist"
plist() { /usr/libexec/PlistBuddy -c "$1" "$APP/Info.plist"; }
plist "Merge $WORK/icon.plist"
# What Xcode writes into every app, and the App Store asks for.
plist "Add :MinimumOSVersion string $IPHONEOS_DEPLOYMENT_TARGET"
plist "Add :CFBundleSupportedPlatforms array"
plist "Add :CFBundleSupportedPlatforms:0 string $NAME"
plist "Add :DTPlatformName string $SDK"
plist "Add :DTPlatformVersion string $(xcrun --sdk $SDK --show-sdk-version)"
plist "Add :DTSDKName string $SDK$(xcrun --sdk $SDK --show-sdk-version)"
plist "Add :DTSDKBuild string $(xcrun --sdk $SDK --show-sdk-build-version)"
plist "Add :DTXcodeBuild string $(xcodebuild -version | sed -n 's/Build version //p')"
plutil -convert binary1 "$APP/Info.plist"
printf 'APPL????' > "$APP/PkgInfo"
rm -r "$WORK"

if [ "$KIND" = device ]; then
  if [ -n "${IOS_IDENTITY:-}" ]; then
    cp "$IOS_PROFILE" "$APP/embedded.mobileprovision"
    security cms -D -i "$IOS_PROFILE" | plutil -extract Entitlements xml1 -o dist/ios-device/entitlements.plist -
    codesign --force --sign "$IOS_IDENTITY" --entitlements dist/ios-device/entitlements.plist "$APP"
  fi
  mkdir -p dist/ios-device/Payload
  mv "$APP" dist/ios-device/Payload/
  OUT=Glyphbind-ios$([ -n "${IOS_IDENTITY:-}" ] || echo -unsigned).ipa
  (cd dist/ios-device && zip -qry "../$OUT" Payload)
  ls -l "dist/$OUT"
else
  codesign --force --sign - "$APP"
  du -sh "$APP"
fi
