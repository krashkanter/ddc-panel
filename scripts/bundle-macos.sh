#!/bin/sh
# Wraps an already built binary in ddc-panel.app.
# Usage: scripts/bundle-macos.sh [release folder, default target/release]
set -eu
cd "$(dirname "$0")/.."
out="${1:-target/release}"
app="$out/bundle/ddc-panel.app"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$out/ddc-panel" "$app/Contents/MacOS/"
cp assets/macos/ddc-panel.icns LICENSE "$app/Contents/Resources/"
sed "s/@VERSION@/$version/" assets/macos/Info.plist > "$app/Contents/Info.plist"
xattr -cr "$app"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
echo "$app"
