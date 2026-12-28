#!/usr/bin/env bash
# Build the LLG single-file client binaries.
# The Linux binary is built inside a Debian 12 (bookworm) container by default
# so it links against glibc 2.36 or older and runs on Debian/Ubuntu/etc.
# Set LLG_LOCAL_BUILD=1 to build the Linux binary against the host glibc.
# On Linux this also cross-compiles the Windows x86_64 executable with cargo-xwin.
set -euo pipefail

cd "$(dirname "$0")"
ROOT="$(cd .. && pwd)"
DIST="$ROOT/dist"
mkdir -p "$DIST"

# Strip local build paths from binaries (avoids leaking the builder's username/home).
HOST_RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=${HOME}=~ --remap-path-prefix=${ROOT}=."

container_runtime=""
if [ "${LLG_LOCAL_BUILD:-0}" != "1" ]; then
    if command -v podman >/dev/null 2>&1; then
        container_runtime="podman"
    elif command -v docker >/dev/null 2>&1; then
        container_runtime="docker"
    fi
fi

if [ -n "$container_runtime" ]; then
    image="${LLG_LINUX_BUILD_IMAGE:-rust:1-bookworm}"
    if ! "$container_runtime" image inspect "$image" >/dev/null 2>&1; then
        echo "Pulling $image for glibc-compatible Linux build..."
        "$container_runtime" pull "$image"
    fi
    mkdir -p "$HOME/.cargo/registry"
    "$container_runtime" run --rm --user "$(id -u):$(id -g)" \
        -v "$ROOT:/work" \
        -v "$HOME/.cargo:/cargo" \
        -w /work/rust \
        -e CARGO_HOME=/cargo \
        -e CARGO_TARGET_DIR=/work/rust/target/bookworm \
        -e RUSTFLAGS="--remap-path-prefix=/work=. --remap-path-prefix=/cargo/registry=~/.cargo/registry" \
        "$image" cargo build --release --locked
    cp target/bookworm/release/llg "$DIST/.llg-linux-x86_64.tmp"
else
    if [ "${LLG_LOCAL_BUILD:-0}" = "1" ]; then
        echo "Building Linux binary against host glibc (LLG_LOCAL_BUILD=1)..." >&2
    else
        echo "Warning: podman/docker not found; building Linux binary against host glibc." >&2
        echo "This binary may not run on older distributions." >&2
    fi
    RUSTFLAGS="$HOST_RUSTFLAGS" cargo build --release --locked
    cp target/release/llg "$DIST/.llg-linux-x86_64.tmp"
fi
mv -f "$DIST/.llg-linux-x86_64.tmp" "$DIST/llg-linux-x86_64"
echo "Built $DIST/llg-linux-x86_64"

if command -v cargo-xwin >/dev/null 2>&1 && rustup target list --installed 2>/dev/null | grep -qx 'x86_64-pc-windows-msvc'; then
    RUSTFLAGS="${HOST_RUSTFLAGS} -C target-feature=+crt-static -C link-arg=/IGNORE:4099" \
        cargo xwin build --release --locked --target x86_64-pc-windows-msvc
    cp target/x86_64-pc-windows-msvc/release/llg.exe "$DIST/.llg-windows-x86_64.exe.tmp"
    mv -f "$DIST/.llg-windows-x86_64.exe.tmp" "$DIST/llg-windows-x86_64.exe"
    echo "Built $DIST/llg-windows-x86_64.exe"
else
    echo "Skipping Windows build (install with: rustup target add x86_64-pc-windows-msvc && cargo install cargo-xwin --locked)" >&2
    echo "On Windows, run: cargo build --release" >&2
fi
