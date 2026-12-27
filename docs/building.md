# Building and Releasing

## Requirements

- Rust toolchain (stable) with Cargo
- For the Linux GUI build: a normal Linux desktop toolchain (no GTK/WebKit dev libraries are required — the GUI uses egui and `rfd` via xdg-desktop-portal)
- For Windows builds: `rustup target add x86_64-pc-windows-msvc` and `cargo install cargo-xwin --locked` (or build natively on Windows and run `cargo check --locked` / `cargo test --locked` there)

## Build locally

```bash
./rust/build.sh
```

This builds the Linux binary as `dist/llg-linux-x86_64` and, if the Windows target/cargo-xwin are available, cross-builds `dist/llg-windows-x86_64.exe`.

Both Linux and Windows binaries are small: neither embeds Throne, `speederv2`, or `sing-box`; those (and WireGuard for Windows on Windows) are downloaded/verified at runtime from the pinned platform manifests. The Windows executable manifest stays `asInvoker`; its GUI self-elevates via UAC while Extra Core runs unelevated. The Windows GUI uses `eframe`'s `wgpu` (DX12/WARP) renderer so it also runs on VMs without OpenGL.

## Tests and checks

```bash
cd rust
cargo check --locked
cargo test --locked
```

The test suite covers manifest validation, SHA-256 verification, archive extraction safety (path traversal/symlinks, single-root stripping), dependency install/rollback/state, portable Throne migration, in-place SQLite apply/reset/backup, and shared config operations.

## Runtime dependency manifest

Runtime dependencies are pinned in platform manifests compiled into the matching binary:

- `client/runtime-manifest.json` (Linux): `throne` 1.4.7, `speederv2` 20261202.0, `sing-box` 1.14.11 — upstream Linux archives with SHA-256.
- `client/runtime-manifest-windows.json` (Windows): `throne` 1.4.7, `speederv2` 20261202.0, `sing-box` 1.14.11 — upstream Windows archives with SHA-256, plus `wireguard` 1.1.1 official MSI (`archive: "msi"`, empty `paths`; installed via verified `msiexec /i ... /qn /norestart` if `C:\Program Files\WireGuard\wireguard.exe` is missing).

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
   (cd dist && sha256sum llg-linux-x86_64 llg-windows-x86_64.exe > SHA256SUMS)
   ```
4. Publish the version release and upload the runtime manifests:
   ```bash
   gh release create vX.Y.Z --verify-tag \
     dist/llg-linux-x86_64 dist/llg-windows-x86_64.exe dist/SHA256SUMS \
     dist/README.md VERSIONS.txt --title "LossLessGaming (LLG) vX.Y.Z"
   gh release upload runtime client/runtime-manifest.json \
     client/runtime-manifest-windows.json --clobber
   ```
   (The `runtime` release is a prerelease holding both platform manifests; if it does not exist yet, create it with `gh release create runtime ... --prerelease`.)

Both manifests point dependencies at their pinned upstream release archives, so first-run downloads work without extra LLG-hosted binary assets. `client/windows/` legacy payloads/scripts are removed.

## Repository layout

```text
llg/
  rust/                      Rust client (Linux + Windows GUI and CLI)
  client/runtime-manifest.json          Pinned Linux runtime dependency manifest
  client/runtime-manifest-windows.json  Pinned Windows runtime dependency manifest
  client/config/                        Scrubbed Throne template DB and dummy socks config
  docs/                      Markdown documentation and origin story
  dist/                      Quick-start README, images, built release binaries
  licenses/                  Third-party license texts
  VERSIONS.txt               SHA-256 hashes of bundled payloads
```

The VPS server stack lives in the separate [Snake-Host/llg-server](https://github.com/Snake-Host/llg-server) repository.

See [Contributing](../CONTRIBUTING.md) for the CLA and PR checklist.
