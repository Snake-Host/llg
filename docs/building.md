# Building and Releasing

## Requirements

- Rust toolchain (stable) with Cargo
- For the Linux GUI build: a normal Linux desktop toolchain (no GTK/WebKit dev libraries are required — the GUI uses egui and `rfd` via xdg-desktop-portal)
- For Windows builds: `rustup target add x86_64-pc-windows-msvc` and `cargo install cargo-xwin --locked` (or build natively on Windows and run `cargo check --locked` / `cargo test --locked` there)
- For portable Linux release binaries: `podman` or `docker` (used automatically to build inside `rust:1-bookworm` against Debian 12's glibc 2.36, so the binary runs on Debian 13 and other older-glibc distributions)

## Build locally

```bash
./rust/build.sh
```

This builds the Linux binary as `dist/llg-<asset-version>-linux-x86_64` inside `rust:1-bookworm` by default (pulling the image if needed) and, if the Windows target/cargo-xwin are available, cross-builds `dist/llg-<asset-version>-windows-x86_64.exe` on the host. `<asset-version>` is the Cargo package version with periods removed from the pre-release suffix (for example `0.2.3-rc.4` becomes `0.2.3-rc4`). Set `LLG_LOCAL_BUILD=1` to build the Linux binary against the host glibc instead (for local testing only). `LLG_LINUX_BUILD_IMAGE` can override the container image.

Both Linux and Windows binaries are small: neither embeds `speederv2`, `sing-box`, or other runtime binaries; those (and WireGuard for Windows on Windows) are downloaded/verified at runtime from the pinned platform manifests. The Windows executable manifest stays `asInvoker`; LLG self-elevates via UAC for GUI, `setup`, `run`, and `stop` while `status`/`diagnostics export` remain read-only. The Windows GUI uses `eframe`'s `wgpu` (DX12/WARP) renderer so it also runs on VMs without OpenGL.

## Tests and checks

```bash
cd rust
cargo check --locked
cargo test --locked
```

For Windows compilation checks from Linux, with `cargo-xwin` installed:

```bash
cargo xwin check --tests --locked --target x86_64-pc-windows-msvc
cargo xwin build --release --locked --target x86_64-pc-windows-msvc
```

The test suite covers manifest validation, SHA-256 verification, archive extraction safety (path traversal/symlinks, single-root stripping), dependency install/rollback/state, WireGuard parsing/rendering, deterministic `sing-box` config generation, settings validation/atomic save, tier mapping, redacted per-component rolling logs and rotation, OS/kernel system-info parsing, `system-report.json` diagnostics contents, native process/network helper parsing, engine start ordering/rollback/stop/identity-safe external stop, traffic report parsing and collector/rate estimation, Windows tunnel service/firewall helpers, and GUI/CLI actions.

The client tree is Rust-only: legacy profile databases, external scripting helpers, and old payload assets have been removed. Embedded-manifest tests in `cargo test` also assert that only the current runtime components are present.

## Runtime dependency manifest

Runtime dependencies are pinned in platform manifests compiled into the matching binary:

- `rust/manifests/runtime-manifest.json` (Linux): `speederv2` 20261202.0 and `sing-box` 1.14.11 — upstream Linux archives with SHA-256.
- `rust/manifests/runtime-manifest-windows.json` (Windows): `speederv2` 20261202.0 and `sing-box` 1.14.11 — upstream Windows archives with SHA-256, plus `wireguard` 1.1.1 official MSI (`archive: "msi"`, empty `paths`; installed via verified `msiexec /i ... /qn /norestart` if `C:\Program Files\WireGuard\wireguard.exe` is missing).

Users install/update these through the GUI; `llg setup` (Windows elevated) does the same from the terminal.

## Manual releases

Releases are built and published locally (there is no hosted CI workflow):

1. Run the checks above on Linux and, for Windows changes, natively on Windows.
2. Update the version in `rust/Cargo.toml`, `rust/Cargo.lock`, and `VERSIONS.txt`, then commit and tag:
   ```bash
   git tag -a vX.Y.Z -m "LLG vX.Y.Z"
   git push origin main vX.Y.Z
   ```
3. Build the binaries and checksums:
   ```bash
   ./rust/build.sh
   (cd dist && sha256sum llg-<asset-version>-linux-x86_64 llg-<asset-version>-windows-x86_64.exe > SHA256SUMS)
   ```
4. Publish the version release and upload the runtime manifests:
   ```bash
   zip -r -q dist/LLG-licenses.zip LICENSE LICENSE-COMMERCIAL.md THIRD_PARTY_NOTICES.md licenses
   gh release create vX.Y.Z --verify-tag \
     dist/llg-<asset-version>-linux-x86_64 dist/llg-<asset-version>-windows-x86_64.exe dist/SHA256SUMS \
     docs/quick-start.md VERSIONS.txt LICENSE LICENSE-COMMERCIAL.md THIRD_PARTY_NOTICES.md \
     dist/LLG-licenses.zip --title "LossLessGaming (LLG) vX.Y.Z"
   gh release upload runtime rust/manifests/runtime-manifest.json \
     rust/manifests/runtime-manifest-windows.json --clobber
   ```
   (The `runtime` release is a prerelease holding both platform manifests; if it does not exist yet, create it with `gh release create runtime ... --prerelease`.)

Both manifests point dependencies at their pinned upstream release archives, so first-run downloads work without extra LLG-hosted binary assets. There is no legacy payload directory. Build artifacts are written to the gitignored `dist/` directory.

## Repository layout

```text
llg/
  rust/                      Rust client (Linux + Windows GUI and CLI)
    manifests/               Pinned Linux/Windows runtime dependency manifests
  docs/                      Markdown documentation, quick start, origin story, and images
  licenses/                  Third-party license texts
  VERSIONS.txt               Release metadata
```

The VPS server stack lives in the separate [Snake-Host/llg-server](https://github.com/Snake-Host/llg-server) repository.

See [Contributing](../CONTRIBUTING.md) for the CLA and PR checklist.
