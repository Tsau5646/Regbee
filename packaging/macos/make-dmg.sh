#!/bin/sh
# Builds Regbee.app and a disk image to drag it into Applications.
#
#   packaging/macos/make-dmg.sh [GUI_BINARY] [CLI_BINARY] [OUT_DIR]
#
# Defaults: target/release/regbee-gui, target/release/regbee, dist.
# Universal binaries (lipo) give a DMG for every Mac. The app is signed ad hoc, without an Apple
# developer account: macOS asks to confirm the first launch (see README, macOS install).
set -eu
cd "$(dirname "$0")/../.."

GUI=${1:-target/release/regbee-gui}
CLI=${2:-target/release/regbee}
OUT=${3:-dist}
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
ARCHS=$(lipo -archs "$GUI")
case "$ARCHS" in
  *x86_64*arm64* | *arm64*x86_64*) ARCH=universal ;;
  *) ARCH=$ARCHS ;;
esac

APP="$OUT/Regbee.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
sed "s/@VERSION@/$VERSION/g" packaging/macos/Info.plist > "$APP/Contents/Info.plist"
printf 'APPL????' > "$APP/Contents/PkgInfo"
cp "$GUI" "$APP/Contents/MacOS/regbee-gui"
cp "$CLI" "$APP/Contents/MacOS/regbee"
cp assets/icon/Regbee.icns "$APP/Contents/Resources/"
for l in en fr; do
  mkdir -p "$APP/Contents/Resources/$l.lproj"
  cp "packaging/macos/$l.lproj/InfoPlist.strings" "$APP/Contents/Resources/$l.lproj/"
done
plutil -lint "$APP/Contents/Info.plist" "$APP"/Contents/Resources/*.lproj/InfoPlist.strings

# Ad-hoc signature: the command-line tool first, then the bundle (which seals everything).
# Extended attributes (Finder info, quarantine…) copied with the files make codesign fail.
xattr -cr "$APP" 2>/dev/null || true  # some attributes are protected by the system: codesign says if one matters
codesign --force --sign - --identifier io.github.tsau5646.regbee.cli "$APP/Contents/MacOS/regbee"
codesign --force --sign - "$APP"
codesign --verify --deep --strict --verbose=2 "$APP"

# Disk image: the app next to a link to Applications.
STAGE=$(mktemp -d)
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
DMG="$OUT/Regbee-$VERSION-macos-$ARCH.dmg"
rm -f "$DMG"
# hdiutil sometimes fails with "Resource busy" on build machines: try again
for i in 1 2 3; do
  if hdiutil create -volname "Regbee $VERSION" -srcfolder "$STAGE" -fs HFS+ -format UDZO -ov "$DMG"; then break; fi
  [ "$i" = 3 ] && exit 1
  sleep 5
done
rm -rf "$STAGE"
echo "$DMG"
