#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
export MACOSX_DEPLOYMENT_TARGET=15.0
export CARGO_PROFILE_DEV_DEBUG=0
[[ "$(uname -m)" == x86_64 ]] || { echo "Build on an Intel Mac"; exit 1; }
cargo build --locked -p remote-native
out=${OUT_DIR:-dist}
bundle="$out/Northstar.app/Contents"
mkdir -p "$bundle"/{MacOS,Resources}
swiftc -O -target x86_64-apple-macosx15.0 macOS/*.swift -o "$bundle/MacOS/Northstar"
install -m 755 target/debug/remote-native "$bundle/MacOS/remote-native"
cp LICENSE "$bundle/Resources/LICENSE"
cp macOS/Info.plist "$bundle/Info.plist"
codesign -f -s - "$bundle/MacOS/remote-native"
xattr -d com.apple.FinderInfo "$out/Northstar.app" 2>/dev/null || true
codesign -f -s - "$out/Northstar.app"
codesign --verify --strict --deep "$out/Northstar.app"
