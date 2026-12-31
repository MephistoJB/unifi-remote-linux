# Northstar for Intel Macs

Experimental, unofficial Remote Desktop host for macOS 15 on x86_64.
Linux keeps the upstream application. Both targets compile the same Rust
pairing, relay, WebRTC, session and video packetization sources. The Mac
target uses SwiftUI, ScreenCaptureKit, VideoToolbox and Quartz events.
The Mac build only implements Remote Desktop.

## Build and check

Use an Intel Mac with the macOS 15 SDK, Swift 6, current stable Rust,
CMake and Python 3. Run from the repository root in a local directory.

```sh
export MACOSX_DEPLOYMENT_TARGET=15.0 CARGO_PROFILE_DEV_DEBUG=0
cargo build --locked -p mock --bin mock
cargo test --locked -p remote-native -p proto -p source
out=$(mktemp -d)
OUT_DIR="$out" bash macOS/build.sh
python3 macOS/smoke.py "$out/Northstar.app"
open "$out/Northstar.app"
```

The bundle is signed ad hoc for local development. Move it to Applications
before granting permissions. Rebuilding may require granting permissions again.

## Use and limits

Grant Screen Recording for video and Accessibility for input. Pair with a
Remote Desktop setup code for this device from Site Manager. Pairing trusts
the administrators authorized through the site. There is no additional
per-account filter or local confirmation for each session. Use view-only
mode to disable input, pause access temporarily or quit to stop the host.
Pairing state persists in ~/Library/Application Support/Northstar.

Keep the app open in an unlocked user session. Only the main display is
supported. There is no login service, clipboard sync or lock-screen control.

Automated tests cover local mock registration and signaling through the
WebRTC offer, plus synthetic H.264 encoding. A live test still needs a real
site to accept the macOS registration, a viewer to answer and a check of
video, pointer and keyboard input, view-only mode and disconnection.
