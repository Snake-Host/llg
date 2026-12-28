# Per-Component Logs and System Report Design

Date: 2026-12-28
Status: Approved

## Intent

Make local troubleshooting easier by separating logs per runtime component and
collecting richer host details in the exported diagnostics zip.

## User-facing outcome

- Logs under `<LLG_HOME>/logs/` are split into:
  - `llg.log` — LLG GUI, CLI, supervisor, and engine events (including timings/errors)
  - `sing-box.log` — `sing-box` child process stdout/stderr (including its Linux WireGuard endpoint)
  - `speederv2.log` — `speederv2` child process stdout/stderr
  - `wireguard.log` — Windows-only WireGuard service/tunnel/installer operations and output
- Each file uses the existing JSON-lines format, redaction-before-write rules, and
  bounded rotation (up to 5 files × 5 MB per component; active `<name>.log` plus
  rotated `<name>.1.log` … `<name>.4.log`).
- The diagnostics zip metadata file is renamed from `diagnostics.json` to
  `system-report.json`.
- `system-report.json` keeps `version`, `os`, `arch`, `deps`, `tier`, `apps`, and
  `config_present`, and adds:
  - `os_distro` — e.g. `Windows 11 Pro` or `CachyOS Linux`
  - `os_version` — e.g. Windows `24H2`; Linux version id when present
  - `os_build` — e.g. Windows `26100.xxxx`; Linux build id when present
  - `kernel_version` — e.g. Windows NT kernel `10.0.26100.xxxx`; Linux `uname -r`
- Diagnostics zips still include every `logs/*.log` file (now covering all
  component logs) and optional redacted `runtime.json`. Nothing is uploaded.

## Approaches

1. **Per-component rolling sinks in `logging.rs` (chosen).** Generalize the
   rolling file to a named stem, keep one shared redaction path, and route
   component output to explicit channels. LLG tracing events use the LLG sink;
   child-process lines and Windows service operations use their component sinks.
   Predictable, easy to test, and preserves redaction at write time.
2. **Filtered tracing layers by module target.** Awkward for raw child
   stdout/stderr and easier to misroute. Rejected.
3. **Raw child files with redaction only on export.** Would expose secrets and
   paths in on-disk logs. Rejected.

## Constraints

- Existing CLI/GUI commands, diagnostics zip path naming, `runtime.json`, and
  redaction guarantees remain unchanged.
- Linux has no separate WireGuard process; its WireGuard endpoint logs remain in
  `sing-box.log`. Windows adds the separate `wireguard.log`.
- Windows native system details use Win32/registry APIs; Linux uses uname and
  `/etc/os-release` parsing without new runtime dependencies beyond the Windows
  API features required for registry access.
- Documentation and tests are updated for per-component log files and
  `system-report.json`.

## Verification

- Unit tests: per-component log separation, per-component rotation, redaction on
  every sink, Windows service log routing helper, Linux os-release/uname parsing,
  Windows distribution/build formatting, diagnostics zip containing
  `system-report.json` and all component logs.
- Full Linux `cargo test --locked`, Windows `cargo xwin check --tests`/release
  build, and Linux trial smoke.
