# Building and Releasing

## Requirements

- Rust toolchain (stable) with Cargo
- For the Linux GUI build: a normal Linux desktop toolchain (no GTK/WebKit dev libraries are required — the GUI uses egui and `rfd` via xdg-desktop-portal)
- For Windows builds: `rustup target add x86_64-pc-windows-msvc` and `cargo install cargo-xwin --locked` (or build natively on Windows; CI runs `cargo check/test` on `windows-latest`)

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

## Release CI

On a `v*` tag, `.github/workflows/release.yml`:

1. Runs the Linux check job (`cargo check --locked`, `cargo test --locked`, script syntax checks, both manifest JSON checks) and the `windows-check` job on `windows-latest` (`cargo check/test --locked`).
2. Builds the Linux and Windows LLG binaries with the embedded platform manifests (cross-build via `cargo-xwin` in `rust/build.sh`).
3. Publishes both `client/runtime-manifest.json` and `client/runtime-manifest-windows.json` to the rolling `runtime` release tag (created/updated by CI) so the GUI's "Check for updates" can fetch them.
4. Publishes `llg-linux-x86_64`, `llg-windows-x86_64.exe`, `SHA256SUMS`, `dist/README.md`, and `VERSIONS.txt` to the version release.

Both manifests point dependencies at their pinned upstream release archives, so first-run downloads work without extra LLG-hosted binary assets. `client/windows/` legacy payloads/scripts are removed.

## Repository layout

```text
llg/
  rust/                      Rust client (Linux + Windows GUI and CLI)
  client/runtime-manifest.json          Pinned Linux runtime dependency manifest
  client/runtime-manifest-windows.json  Pinned Windows runtime dependency manifest
  client/config/                        Scrubbed Throne template DB and dummy socks config
  server/                    Example VPS Compose stack (wg-easy + UDPspeeder)
  docs/                      Markdown documentation and origin story
  dist/                      Quick-start README, images, built release binaries
  licenses/                  Third-party license texts
  VERSIONS.txt               SHA-256 hashes of bundled payloads
```

See [Contributing](../CONTRIBUTING.md) for the CLA and PR checklist.
