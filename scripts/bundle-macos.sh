#!/bin/sh
# Wraps a built binary in dist/efmig.app, so that it gets an icon and opens without a terminal.
# Usage: scripts/bundle-macos.sh <binary>
set -eu
binary=$1
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
app=dist/efmig.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$binary" "$app/Contents/MacOS/efmig"

iconset=$(mktemp -d)/efmig.iconset
mkdir "$iconset"
for size in 16 32 128 256 512; do
    sips -s format png -Z $size assets/icon.svg --out "$iconset/icon_${size}x${size}.png" >/dev/null
    sips -s format png -Z $((size * 2)) assets/icon.svg --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/efmig.icns"
rm -r "$(dirname "$iconset")"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key><string>efmig</string>
    <key>CFBundleIconFile</key><string>efmig</string>
    <key>CFBundleIdentifier</key><string>io.github.stil.efmig</string>
    <key>CFBundleName</key><string>efmig</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>LSMinimumSystemVersion</key><string>11.0</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST

# Ad-hoc signature: required to run on Apple silicon, but not notarized.
codesign --force --sign - "$app"
echo "$app"
