#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
export MACOSX_DEPLOYMENT_TARGET=15.0
export CARGO_PROFILE_DEV_DEBUG=0
[[ "$(uname -m)" == x86_64 ]] || { echo "Build on an Intel Mac"; exit 1; }
# Keep local workspace and dependency paths out of Rust panic messages and C asserts.
cargo_home=${CARGO_HOME:-$HOME/.cargo}
rustup_home=${RUSTUP_HOME:-$HOME/.rustup}
export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }--remap-path-prefix=$cargo_home=/cargo --remap-path-prefix=$rustup_home=/rustup --remap-path-prefix=$PWD=/source"
export CFLAGS="${CFLAGS:+$CFLAGS }-ffile-prefix-map=$cargo_home=/cargo -ffile-prefix-map=$PWD=/source"
cargo build --locked -p remote-native --features remote-native/northstar
out=${OUT_DIR:-dist}
bundle="$out/Northstar.app/Contents"
mkdir -p "$bundle"/{MacOS,Resources}
swiftc -O -target x86_64-apple-macosx15.0 macOS/*.swift -o "$bundle/MacOS/Northstar"
install -m 755 target/debug/remote-native "$bundle/MacOS/remote-native"
# Render each standard point size at both display scales before signing.
icons=$(mktemp -d)
trap 'rm -rf "$icons"' EXIT
setdir="$icons/Northstar.iconset"
mkdir "$setdir"
for size in 16 32 128 256 512; do
    base="$setdir/icon_${size}x${size}"
    sips -z "$size" "$size" macOS/Northstar.png --out "$base.png" >/dev/null
    pixels=$((size * 2))
    sips -z "$pixels" "$pixels" macOS/Northstar.png --out "$base@2x.png" >/dev/null
done
iconutil -c icns "$setdir" -o "$bundle/Resources/Northstar.icns"
cp LICENSE "$bundle/Resources/LICENSE"
cp macOS/Info.plist "$bundle/Info.plist"
codesign -f -s - "$bundle/MacOS/remote-native"
xattr -d com.apple.FinderInfo "$out/Northstar.app" 2>/dev/null || true
codesign -f -s - "$out/Northstar.app"
codesign --verify --strict --deep "$out/Northstar.app"
