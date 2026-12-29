# Building and testing

Build on Debian 13 or newer, with Rust, [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild) and zig, and with `cmake clang nasm dpkg-dev pkgconf libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev libwayland-dev libxkbcommon-dev libgtk-4-dev libadwaita-1-dev` installed:

    packaging/build.sh amd64      # or arm64, on an arm64 computer

A second word, `server` or `desktop`, builds only that part. The release workflow builds the two side by side and keeps the dependencies' builds in GitHub's cache; a tag reads the cache that a run started by hand on `main` leaves.

For Arch Linux, then run `packaging/arch/build.sh` on an Arch system with `base-devel`, as an ordinary user. It makes its packages from the `.deb` files in `dist`.

To install what you built, copy `dist` and `packaging/install.sh` to the computer and run there:

    sudo UNIFI_REMOTE_FROM=./dist sh install.sh

## Tests

- Run `cargo test --locked --workspace` as an ordinary user. Account tests use Unix socket credentials, and the service refuses personal unlocks from root. Accounts, VPN and cloud requests use `crates/mock-console`, a stand-in for a UniFi site.
- `tests/e2e` runs whole sessions between the agent, a stand-in relay (`tests/mock`) and a browser.
- `tests/vm` installs the packages in virtual machines: Debian 13, Ubuntu 26.10 and Arch Linux, and the text console of Debian 13 on arm64.

The console latency tests in `tests/e2e/run.mjs` and `tests/e2e/link.mjs` alternate red and blue in the top left corner. They time the video callback that shows the expected colour. Still frames and unrelated updates do not count. A missing marker fails the run. The reports give the median and the nearest-rank 95th percentile. These times include the console, transport and browser. They do not measure desktop capture alone.

Run `node tests/e2e/link.mjs target/debug --recovery latency` only in a disposable test container with its own network namespace, `tc` and NET_ADMIN. Repeat with `balanced` and `quality`. The test constrains loopback, checks input and control delivery and waits for a new picture after the link recovers.

The Forge workflow checks formatting, locked dependencies and Clippy, then runs `cargo nextest run --locked --workspace -E 'not binary(vm)'` and the software HEVC test below. The two `vm` binaries need the disposable machine in `tests/net-files-vm`. They change network settings and mount network drives.

The ultrawide browser test in `tests/e2e/root.mjs` supplies a capable AV1 answer and checks both halves of a decoded frame, then checks the fallback with a restricted answer. The 5120×1440 fixture in `tests/mock/clips/wide.obu` is one black and white frame generated with FFmpeg and libaom. The test does not establish what a particular Site Manager version accepts. To check a software HEVC round trip with the GStreamer plugins x265enc and avdec_h265 installed, run `cargo test -p desktop --lib encode::tests::ultrawide_hevc_round_trip -- --ignored --exact`.

No test contacts Ubiquiti's servers. Where the code or the tests speak of the specification, they mean the author's own notes on how a client talks to a UniFi site.

A tag `v<version>` builds every package on GitHub and puts them in a draft release.
