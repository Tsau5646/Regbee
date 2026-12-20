#!/bin/sh
# Builds Regbee-<version>-x86_64.AppImage: one file, made executable, that runs the app.
#
#   packaging/linux/make-appimage.sh [GUI_BINARY] [OUT_DIR]
#
# Defaults: target/release/regbee-gui, dist. Needs appimagetool
# (https://github.com/AppImage/appimagetool) in PATH, or its path in $APPIMAGETOOL.
set -eu
cd "$(dirname "$0")/../.."

GUI=${1:-target/release/regbee-gui}
OUT=${2:-dist}
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)

WORK=$(mktemp -d)
DIR="$WORK/Regbee.AppDir"
mkdir -p "$DIR/usr/bin" "$DIR/usr/share/applications" "$DIR/usr/share/icons/hicolor/256x256/apps"
cp "$GUI" "$DIR/usr/bin/regbee-gui"
cp packaging/linux/regbee.desktop "$DIR/regbee.desktop"
cp packaging/linux/regbee.desktop "$DIR/usr/share/applications/"
cp assets/icon/regbee-256.png "$DIR/regbee.png"
cp assets/icon/regbee-256.png "$DIR/usr/share/icons/hicolor/256x256/apps/regbee.png"
ln -s regbee.png "$DIR/.DirIcon"
ln -s usr/bin/regbee-gui "$DIR/AppRun"

mkdir -p "$OUT"
ARCH=x86_64 "${APPIMAGETOOL:-appimagetool}" "$DIR" "$OUT/Regbee-$VERSION-x86_64.AppImage"
rm -rf "$WORK"
