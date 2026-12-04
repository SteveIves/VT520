#!/bin/sh
# Make the macOS disk image: VT520.app (not signed or notarized, only ad-hoc signed, which Apple
# silicon needs in order to run it at all) and a shortcut to /Applications to drag it onto.
#
#   make-dmg.sh VERSION BINARY OUTPUT.dmg
#
# Run from the root of the repository, on a Mac. BINARY is the (universal) vt520 executable.
set -eu

version=$1
binary=$2
output=$3

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
app="$work/dmg/VT520.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"

cp "$binary" "$app/Contents/MacOS/vt520"
chmod 755 "$app/Contents/MacOS/vt520"
sed "s/@VERSION@/$version/g" packaging/macos/Info.plist > "$app/Contents/Info.plist"

# The icon, from the one PNG we have (256 pixels, so the larger sizes are left out).
iconset="$work/VT520.iconset"
mkdir "$iconset"
icon=crates/vt520/assets/icon.png
for size in 16 32 64 128 256; do
    sips -z "$size" "$size" "$icon" --out "$work/icon_$size.png" > /dev/null
done
cp "$work/icon_16.png" "$iconset/icon_16x16.png"
cp "$work/icon_32.png" "$iconset/icon_16x16@2x.png"
cp "$work/icon_32.png" "$iconset/icon_32x32.png"
cp "$work/icon_64.png" "$iconset/icon_32x32@2x.png"
cp "$work/icon_128.png" "$iconset/icon_128x128.png"
cp "$work/icon_256.png" "$iconset/icon_128x128@2x.png"
cp "$work/icon_256.png" "$iconset/icon_256x256.png"
iconutil -c icns "$iconset" -o "$app/Contents/Resources/VT520.icns"

cp LICENSE.md "$work/dmg/LICENSE.md"
codesign --force --deep --sign - "$app"
codesign --verify --verbose "$app"

ln -s /Applications "$work/dmg/Applications"
rm -f "$output"
hdiutil create -volname "VT520 $version" -srcfolder "$work/dmg" -ov -format UDZO "$output"
