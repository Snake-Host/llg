#!/usr/bin/env bash
# Build the LLG single-file client binaries.
# On Linux this also cross-compiles the Windows x86_64 executable with cargo-xwin.
set -euo pipefail

cd "$(dirname "$0")"
ROOT="$(cd .. && pwd)"
DIST="$ROOT/dist"
mkdir -p "$DIST"

# Strip local build paths from binaries (avoids leaking the builder's username/home).
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=${HOME}=~ --remap-path-prefix=${ROOT}=."

cargo build --release
cp target/release/llg "$DIST/.llg-linux-x86_64.tmp"
mv -f "$DIST/.llg-linux-x86_64.tmp" "$DIST/llg-linux-x86_64"
echo "Built $DIST/llg-linux-x86_64"

if command -v cargo-xwin >/dev/null 2>&1 && rustup target list --installed 2>/dev/null | grep -qx 'x86_64-pc-windows-msvc'; then
    RUSTFLAGS="${RUSTFLAGS} -C target-feature=+crt-static -C link-arg=/IGNORE:4099" \
        cargo xwin build --release --target x86_64-pc-windows-msvc
    cp target/x86_64-pc-windows-msvc/release/llg.exe "$DIST/.llg-windows-x86_64.exe.tmp"
    mv -f "$DIST/.llg-windows-x86_64.exe.tmp" "$DIST/llg-windows-x86_64.exe"
    echo "Built $DIST/llg-windows-x86_64.exe"
else
    echo "Skipping Windows build (install with: rustup target add x86_64-pc-windows-msvc && cargo install cargo-xwin --locked)" >&2
    echo "On Windows, run: cargo build --release" >&2
fi
