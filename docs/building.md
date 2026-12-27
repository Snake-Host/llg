# Building and Releasing

## Requirements

- Rust toolchain (stable) with Cargo
- For the Linux GUI build: a normal Linux desktop toolchain (no GTK/WebKit dev libraries are required — the GUI uses egui and `rfd` via xdg-desktop-portal)
- Optional for Windows cross-builds: `rustup target add x86_64-pc-windows-msvc` and `cargo install cargo-xwin --locked`

## Build locally

```bash
./rust/build.sh
```

This builds the Linux binary as `dist/llg-linux-x86_64` and, if the Windows target/cargo-xwin are available, cross-builds `dist/llg-windows-x86_64.exe`.

The Linux binary is small because it no longer embeds Throne, `speederv2`, or `sing-box`; those are downloaded at runtime from the pinned manifest. The Windows binary still embeds its payloads until the Windows port.

## Tests and checks

```bash
cd rust
cargo check --locked
cargo test --locked
```

The test suite covers manifest validation, SHA-256 verification, archive extraction safety (path traversal/symlinks, single-root stripping), dependency install/rollback/state, portable Throne migration, in-place SQLite apply/reset/backup, and shared config operations.

## Runtime dependency manifest

Linux runtime dependencies are pinned in `client/runtime-manifest.json` (compiled into the binary):

- `throne` — upstream Linux amd64 zip (pinned version + SHA-256)
- `speederv2` — upstream Linux amd64 release tar.gz (pinned version + SHA-256)
- `sing-box` — upstream Linux amd64 tar.gz (pinned version + SHA-256)

Users install/update these through the GUI; `llg setup` does the same from the terminal.

## Release CI

On a `v*` tag, `.github/workflows/release.yml`:

1. Runs the check job (`cargo check --locked`, `cargo test --locked`, script syntax checks).
2. Builds the Linux and Windows LLG binaries with the embedded runtime manifest.
3. Publishes `client/runtime-manifest.json` to the rolling `runtime` release tag (created/updated by CI) so the GUI's "Check for updates" can fetch it.
4. Publishes `llg-linux-x86_64`, `llg-windows-x86_64.exe`, `SHA256SUMS`, `dist/README.md`, and `VERSIONS.txt` to the version release.

The checked-in manifest points `throne`, `speederv2`, and `sing-box` at their pinned upstream release archives, so first-run downloads work without any extra LLG-hosted binary assets.

## Repository layout

```text
llg/
  rust/                      Rust client (Linux GUI + CLI, Windows single-file flow)
  client/runtime-manifest.json  Pinned Linux runtime dependency manifest
  client/config/             Scrubbed Throne template DB and dummy socks config
  client/windows/            Windows embedded payloads (unchanged for now)
  server/                    Example VPS Compose stack (wg-easy + UDPspeeder)
  docs/                      Markdown documentation and origin story
  dist/                      Quick-start README, images, built release binaries
  licenses/                  Third-party license texts
  VERSIONS.txt               SHA-256 hashes of bundled payloads
```

See [Contributing](../CONTRIBUTING.md) for the CLA and PR checklist.
