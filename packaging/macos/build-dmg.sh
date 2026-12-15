#!/bin/sh
# Builds dist/WireFerry-<version>.dmg on a Mac: one app for Apple-chip and
# Intel Macs (macOS 11 or newer), ad-hoc signed (not notarized). Run from the
# repository's top folder; .github/workflows/mac.yml runs it. See
# docs/mac.md#building.
set -eu

version=$(cargo pkgid -p wireferry-app | sed 's/.*[#@]//')
export MACOSX_DEPLOYMENT_TARGET=11.0

rustup target add aarch64-apple-darwin x86_64-apple-darwin
cargo build --release -p wireferry-app --target aarch64-apple-darwin
cargo build --release -p wireferry-app --target x86_64-apple-darwin

app=dist/WireFerry.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
lipo -create -output "$app/Contents/MacOS/wireferry" \
    target/aarch64-apple-darwin/release/wireferry \
    target/x86_64-apple-darwin/release/wireferry
sed "s/@VERSION@/$version/g" packaging/macos/Info.plist > "$app/Contents/Info.plist"

# The icon, from src/icon.rs: PNGs, compressed by sips, packed by iconutil.
work=$(mktemp -d)
cargo run --quiet --example mac_iconset -- "$work/wireferry.iconset"
for png in "$work"/wireferry.iconset/*.png; do
    sips -s format png "$png" --out "$png" > /dev/null
done
iconutil -c icns "$work/wireferry.iconset" -o "$app/Contents/Resources/wireferry.icns"

# Apple-chip Macs run nothing unsigned: an ad-hoc signature, which needs no
# developer account. Gatekeeper still asks the person once (Open Anyway).
codesign --force --deep --sign - "$app"
codesign --verify --deep --strict "$app"

# The disk image: the app and a link to Applications to drag it onto.
mkdir "$work/dmg"
cp -R "$app" "$work/dmg/"
ln -s /Applications "$work/dmg/Applications"
rm -f "dist/WireFerry-$version.dmg"
hdiutil create -volname WireFerry -srcfolder "$work/dmg" -ov -format UDZO \
    "dist/WireFerry-$version.dmg"
rm -rf "$work"
ls -l dist
