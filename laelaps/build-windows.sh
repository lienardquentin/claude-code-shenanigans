#!/bin/bash
# Builds laelaps.exe and the Windows test executables from WSL, where the Rust toolchain lives, and copies them into
# target/ so Windows can run them. Run it in WSL from anywhere: bash laelaps/build-windows.sh
#
# Needs, once, in WSL: rustup target add x86_64-pc-windows-gnu; python3 -m pip install --user ziglang;
# cargo install --locked cargo-zigbuild
set -e
. "$HOME/.cargo/env"
export PATH="$HOME/.local/bin:$PATH"
cd "$(dirname "$0")"
# The Linux side of WSL builds much faster than /mnt/c.
export CARGO_TARGET_DIR="$HOME/laelaps-target"
T="$CARGO_TARGET_DIR/x86_64-pc-windows-gnu"

cargo zigbuild --target x86_64-pc-windows-gnu --release
cargo zigbuild --target x86_64-pc-windows-gnu --tests
cargo zigbuild --target x86_64-pc-windows-gnu

mkdir -p target/release target/win-tests
cp "$T/release/laelaps.exe" target/release/
cp "$T/debug/laelaps.exe" target/win-tests/
for t in store capture serve; do
    cp "$(ls -t "$T"/debug/deps/"$t"-*.exe | head -1)" "target/win-tests/$t.exe"
done
echo "built target/release/laelaps.exe and target/win-tests/"
