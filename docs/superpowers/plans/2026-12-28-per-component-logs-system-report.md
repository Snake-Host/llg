# Per-Component Logs and System Report Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Split rolling logs per runtime component and replace `diagnostics.json` with a richer `system-report.json` in the diagnostics zip.

**Architecture:** Generalize `logging.rs` rolling files by channel stem and route LLG tracing events, `sing-box`/`speederv2` child output, and Windows WireGuard service output to separate redacted rolling files. Add native system-info collection in `platform` and put it in `system-report.json` inside diagnostics zips.

**Tech Stack:** Rust 2021, `tracing`/`tracing-subscriber` JSON logs, `serde_json`, `chrono`, `zip`, existing `windows` crate with registry API feature, Linux `libc::uname` and `/etc/os-release`.

**Spec:** `docs/superpowers/specs/2026-12-28-per-component-logs-system-report-design.md`

## Global Constraints

- Local-only logs: redact before writing; never log keys/config contents/tokens/full home paths/endpoint/LAN IPs.
- Each component rolling log uses active `<name>.log` plus rotated `<name>.1.log`…`<name>.4.log`, max 5 × 5 MB per channel.
- Component files: `llg.log` (GUI/CLI/engine), `sing-box.log`, `speederv2.log`, and `wireguard.log` on Windows. Linux WireGuard endpoint logs remain in `sing-box.log`.
- Diagnostics zip keeps its filename pattern `llg-diagnostics-<timestamp>.zip` and `runtime.json`; metadata file is named `system-report.json`.
- Existing CLI/GUI commands and no-upload behavior stay unchanged.

## Review Focus

- Component output must never fall back into `llg.log` or bypass redaction; test every sink with a secret/home path/IP.
- Rotation must rotate the correct component stem without deleting another component's files; test two channels with small rotation limits.
- `system-report.json` must be present and still redacted even when OS metadata is unavailable; use `unknown` fallbacks, never panic.
- Windows distribution/build formatting must report Windows 11 and edition correctly from Windows 10-branded registry product names when build ≥ 22000.
- Missing component logs (e.g., `wireguard.log` on Linux) must not break diagnostics export.

---

### Task 1: Per-component rolling log sinks

**Files:**
- Modify: `rust/src/logging.rs`
- Modify: `rust/src/engine.rs`
- Modify: `rust/src/platform/windows_service.rs`
- Modify: `rust/src/platform/windows_network.rs` (route logs if layout is available)
- Test: Rust unit tests in `rust/src/logging.rs`

**Interfaces:**
- Consumes: existing `Layout`, `redact_text`, `RollingFile`, `LoggingGuard`.
- Produces:
  - `RollingFile::new(dir: PathBuf, stem: &str, max_bytes: u64, max_files: usize) -> Result<Self, String>` (active `${stem}.log`, rotated `${stem}.${n}.log`)
  - `pub fn log_component_line(layout: &Layout, component: &str, line: &str)`
  - `pub fn log_child_line(layout: &Layout, component: &str, is_stderr: bool, line: &str)`
  - channel mapping: `"sing-box"`→`sing-box.log`, `"speederv2"`→`speederv2.log`, `"wireguard"`→`wireguard.log`, anything else→`llg.log`.
  - `pub fn init_logging(layout: &Layout, level: LogLevel) -> Result<LoggingGuard, String>` keeps signature; `LoggingGuard` flushes all channel files.

- [ ] **Step 1: Write failing logging tests**
  - Update `RollingFile::new` calls in existing tests to pass stem `"llg"`.
  - Add `component_logs_are_separate_and_redacted`: use temp `Layout`, a `LogStore`, append a line to `llg`, `sing-box`, `speederv2`, `wireguard` containing a registered secret, home path, IPv4/IPv6; assert each line exists only in its file and all are redacted.
  - Add `component_rotation_is_per_channel`: write enough lines for `sing-box` to rotate with max_files=3; assert `sing-box.log`/`sing-box.1.log`/`sing-box.2.log` exist and `llg.log` has no `sing-box.*` files.
- [ ] **Step 2: Run tests to verify fail**
  Run `cd rust && cargo test --locked component_logs_are_separate_and_redacted` and `cargo test --locked component_rotation_is_per_channel`; expected FAIL (new APIs absent).
- [ ] **Step 3: Implement channel sinks**
  - Add stem-aware `RollingFile`; introduce `LogStore` owning per-channel `Arc<Mutex<RollingFile>>`, lazy channel creation, shared `Layout`, max bytes/files, and flush-all; store an `Arc<LogStore>` in the global `OnceLock` set by `init_logging` (eagerly open `llg`).
  - Make the tracing subscriber writer target channel `"llg"`; route `log_child_line`/`log_component_line` to mapped channels with JSON line output (`timestamp`, `level`, `fields.message`, `fields.component`, optional `stderr`, target) and run `redact_text` before write.
  - Update `engine.rs` child capture calls to pass `&self.layout`; add lifecycle lines `"started pid <pid>"` to `sing-box`/`speederv2` channels after spawn.
  - Pass layout into Windows `run_wireguard` and log command args/output/status and tunnel prepare/stop status transitions to `"wireguard"` via `log_component_line`; keep `llg.log` error summaries.
- [ ] **Step 4: Run tests to verify pass**
  Run `cd rust && cargo test --locked logging`; expected PASS; run full `cargo test --locked`.
- [ ] **Step 5: Commit**
  ```bash
  git add rust/src/logging.rs rust/src/engine.rs rust/src/platform/windows_service.rs rust/src/platform/windows_network.rs
  git commit -m "split rolling logs per runtime component"
  ```

---

### Task 2: Native system information for the report

**Files:**
- Modify: `rust/src/platform/mod.rs`
- Modify: `rust/src/platform/linux.rs`
- Modify: `rust/src/platform/windows.rs`
- Modify: `rust/src/platform/windows_parse.rs`
- Modify: `rust/Cargo.toml` / `rust/Cargo.lock` (add `Win32_System_Registry` to Windows crate features)
- Test: Rust unit tests in `linux.rs`, `windows_parse.rs`

**Interfaces:**
- Consumes: `Layout` not needed; standard env consts, `libc::uname`, Windows registry.
- Produces:
  ```rust
  #[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
  pub struct SystemInfo {
      pub os: String,
      pub distro: String,
      pub version: String,
      pub build: String,
      pub kernel_version: String,
      pub arch: String,
  }
  pub fn system_info() -> SystemInfo;
  ```
  - Linux pure helpers: `parse_os_release(text: &str) -> BTreeMap<String, String>`, `system_info_from_parts(os_release: &str, uname_release: &str) -> SystemInfo` (or equivalent); distro = `PRETTY_NAME` → `NAME` → `Linux`; version = `VERSION_ID` → `VERSION` → `unknown`; build = `BUILD_ID` → `unknown`; kernel = `uname -r` → `unknown`.
  - Windows pure helpers in `windows_parse.rs`: `format_windows_distro(product_name: &str, edition_id: &str, build: u32) -> String`, `format_windows_build(current_build: &str, ubr: Option<u32>) -> String`, `format_windows_kernel(major: u32, minor: u32, build: &str, ubr: Option<u32>) -> String`.
  - Windows `system_info()` reads `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion` values: `ProductName`, `EditionID`, `DisplayVersion` (fallback `ReleaseId`), `CurrentBuildNumber` (fallback `CurrentBuild`), `UBR` (DWORD), `CurrentMajorVersionNumber`/`CurrentMinorVersionNumber` (DWORD, fallback 10/0); returns `os="windows"`, `arch=ARCH`; unknown fallbacks instead of errors.

- [ ] **Step 1: Write failing tests**
  - `parse_os_release_handles_quotes_and_fallbacks` with synthetic `PRETTY_NAME="CachyOS Linux"`, `BUILD_ID=rolling`, etc.; missing values → `unknown`.
  - `windows_distro_and_build_formatting`: product `"Windows 10 Pro"`, build `26100`, ubr `Some(4652)` → `"Windows 11 Pro"`, build `"26100.4652"`, kernel `"10.0.26100.4652"`; build `19045` stays `"Windows 10 ..."`; empty product falls back from edition `"Professional"` → `"Windows 11 Pro"` or generic `"Windows"`.
- [ ] **Step 2: Run tests to verify fail**
  Run `cd rust && cargo test --locked parse_os_release_handles_quotes_and_fallbacks` and `cargo test --locked windows_distro_and_build_formatting`; expected FAIL.
- [ ] **Step 3: Implement system-info helpers and Windows registry reader**
  - Add `SystemInfo`/`system_info()` in `platform/mod.rs` with cfg re-exports.
  - Linux implementation reads `/etc/os-release`, calls `libc::uname` safely, handles failure with `unknown`.
  - Windows implementation uses `windows::Win32::System::Registry` APIs added to features; pure formatting helpers in `windows_parse.rs`; verify Windows product-name mapping for Windows 11 build ≥22000.
- [ ] **Step 4: Run tests and cross-check**
  Run `cd rust && cargo test --locked` and `cargo xwin check --tests --locked --target x86_64-pc-windows-msvc`; expected PASS.
- [ ] **Step 5: Commit**
  ```bash
  git add rust/src/platform/mod.rs rust/src/platform/linux.rs rust/src/platform/windows.rs rust/src/platform/windows_parse.rs rust/Cargo.toml rust/Cargo.lock
  git commit -m "collect native OS and kernel details for diagnostics"
  ```

---

### Task 3: Rename metadata to `system-report.json`, enrich export, and update docs

**Files:**
- Modify: `rust/src/diagnostics.rs`
- Modify: docs: `docs/security.md`, `docs/troubleshooting.md`, `docs/how-it-works.md`, `docs/linux-client.md`, `docs/windows-client.md`, `docs/quick-start.md`, `docs/building.md`, `README.md`, `dist/README.md`
- Test: Rust tests in `rust/src/diagnostics.rs`

**Interfaces:**
- Consumes: `platform::system_info() -> SystemInfo`, existing `export_diagnostics(layout, manifest, settings, destination)`.
- Produces:
  - `DiagnosticsSummary` keeps `version`, `os`, `arch`, `deps`, `tier`, `apps`, `config_present`; adds `os_distro`, `os_version`, `os_build`, `kernel_version`.
  - zip metadata entry constant/name `"system-report.json"`; still includes all `logs/*.log` and optional `runtime.json`.
  - `default_export_path` and CLI/GUI commands unchanged.

- [ ] **Step 1: Write failing diagnostics tests**
  - Update `export_contains_metadata_and_redacted_logs` to open `system-report.json` (rename old `diagnostics.json` assertions), assert `os_distro`, `os_version`, `os_build`, `kernel_version` keys exist and are strings; keep redaction assertions.
  - Add `export_includes_component_logs`: create `logs/llg.log`, `logs/sing-box.log`, `logs/speederv2.log`, `logs/wireguard.log`; assert all four are present in the zip and redacted.
  - Ensure no `diagnostics.json` entry remains.
- [ ] **Step 2: Run tests to verify fail**
  Run `cd rust && cargo test --locked export_contains_metadata_and_redacted_logs` and `cargo test --locked export_includes_component_logs`; expected FAIL.
- [ ] **Step 3: Implement report fields and filename; update docs**
  - Add new fields to `DiagnosticsSummary` populated from `platform::system_info()`; write `system-report.json`.
  - Update all docs to describe per-component logs (`llg.log`, `sing-box.log`, `speederv2.log`, Windows `wireguard.log`), OS/kernel fields, and `system-report.json`; remove stale `diagnostics.json` references.
- [ ] **Step 4: Full verification**
  Run:
  ```bash
  cd rust && cargo test --locked
  cargo xwin check --tests --locked --target x86_64-pc-windows-msvc
  cargo xwin build --release --locked --target x86_64-pc-windows-msvc
  cd .. && bash -n rust/build.sh
  ```
  Also run Python relative-link check over README/dist/docs and grep docs for stale `diagnostics.json`.
  Expected PASS/clean.
- [ ] **Step 5: Commit**
  ```bash
  git add rust/src/diagnostics.rs README.md dist/README.md docs
  git commit -m "use system-report metadata and document per-component logs"
  ```
