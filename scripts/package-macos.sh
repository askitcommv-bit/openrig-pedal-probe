#!/bin/sh
# Builds the universal macOS app (Apple Silicon + Intel, macOS 11+) for OpenRig Pedal Probe:
#   dist/OpenRig-Pedal-Probe-v<version>-macOS.dmg
#   dist/OpenRig-Pedal-Probe-v<version>-macOS.zip
#   plus a .sha256 for each.
#
# Usage: sh scripts/package-macos.sh

set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
workspace=$(cd "$root/.." && pwd)

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | tr -d '\r' | head -n 1)
[ -n "$version" ] || { echo "No package version in Cargo.toml" >&2; exit 1; }
build=$(git rev-list --count HEAD 2>/dev/null || echo 1)

product="OpenRig Pedal Probe"
stem="OpenRig-Pedal-Probe-v$version-macOS"
exe=openrig-pedal-probe
export MACOSX_DEPLOYMENT_TARGET=11.0

cargo_home="${CARGO_HOME:-$HOME/.cargo}"
export RUSTFLAGS="--remap-path-prefix=$HOME=home --remap-path-prefix=$cargo_home=cargo --remap-path-prefix=$workspace=openrig"

for target in aarch64-apple-darwin x86_64-apple-darwin; do
    rustup target add "$target" >/dev/null
    env -u MACOS_SIGN_IDENTITY -u APPLE_ID -u APPLE_TEAM_ID -u APPLE_APP_PASSWORD \
        -u MACOS_CERT_P12_BASE64 -u MACOS_CERT_PASSWORD \
        cargo build --release --target "$target" --bin "$exe"
done

work="target/macos-package"
app="$work/$product.app"
rm -rf "$work"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"

lipo -create -output "$app/Contents/MacOS/$exe" \
    "target/aarch64-apple-darwin/release/$exe" \
    "target/x86_64-apple-darwin/release/$exe"

python3 scripts/scan_paths.py "$app/Contents/MacOS/$exe" fw/build/probe.bin

sed -e "s/@VERSION@/$version/" -e "s/@BUILD@/$build/" packaging/macos/Info.plist.in > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist" >/dev/null
printf 'APPL????' > "$app/Contents/PkgInfo"

iconset="$work/AppIcon.iconset"
mkdir -p "$iconset"
src=assets/logo/icon-512.png
for size in 16 32 128 256 512; do
    sips -s format png -z "$size" "$size" "$src" --out "$iconset/icon_${size}x${size}.png" >/dev/null
    double=$((size * 2))
    sips -s format png -z "$double" "$double" "$src" --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/AppIcon.icns"

notarize() {
    xcrun notarytool submit "$1" --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" \
        --password "$APPLE_APP_PASSWORD" --wait
}

if [ -n "${MACOS_SIGN_IDENTITY:-}" ]; then
    codesign --force --timestamp --options runtime \
        --sign "$MACOS_SIGN_IDENTITY" "$app"
else
    codesign --force --sign - "$app"
fi
codesign --verify --strict --verbose=2 "$app"

mkdir -p dist
zip="dist/$stem.zip"
dmg="dist/$stem.dmg"
rm -f "$zip" "$dmg"
ditto -c -k --sequesterRsrc --keepParent "$app" "$zip"

if [ -n "${MACOS_SIGN_IDENTITY:-}" ] && [ -n "${APPLE_ID:-}" ]; then
    notarize "$zip"
    xcrun stapler staple "$app"
    rm -f "$zip"
    ditto -c -k --sequesterRsrc --keepParent "$app" "$zip"
fi

dmgroot="$work/dmg"
mkdir -p "$dmgroot"
cp -R "$app" "$dmgroot/"
ln -s /Applications "$dmgroot/Applications"
cp "packaging/macos/Read Me First.txt" "$dmgroot/"
hdiutil create -volname "$product" -srcfolder "$dmgroot" -ov -format UDZO "$dmg" >/dev/null
if [ -n "${MACOS_SIGN_IDENTITY:-}" ]; then
    codesign --force --timestamp --sign "$MACOS_SIGN_IDENTITY" "$dmg"
    if [ -n "${APPLE_ID:-}" ]; then
        notarize "$dmg"
        xcrun stapler staple "$dmg"
    fi
fi

for f in "$zip" "$dmg"; do
    (cd dist && shasum -a 256 "$(basename "$f")" > "$(basename "$f").sha256")
    echo "Built $f ($(cut -c1-12 < "$f.sha256")...)"
done
lipo -info "$app/Contents/MacOS/$exe"
