# Windows 11 Parity Port Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Port LLG's Linux GUI upgrades (portable downloaded/verified dependencies, GUI, in-place safe config apply, app routing management, tier selection + auto-start, Stop Throne) to Windows 11 x86_64, with elevated GUI, automatic WireGuard installation, and Windows-specific tunnel/process handling.

**Architecture:** Make `manifest`, `deps`, `throne_db`, `ops`, and `gui` cross-platform; move OS-specific behavior behind `platform::linux` / `platform::windows`. Add a pinned Windows runtime manifest, MSI component support for WireGuard, and Windows DB apply/validation/normalization plus Win32/PowerShell process and tunnel lifecycle helpers. Remove all embedded Windows payloads/scripts; update CI/docs and verify on the Windows 11 VM via RustDesk.

**Tech Stack:** Rust 2021, `eframe`/`egui` (glow + default_fonts on Windows; wayland/x11 on Linux), `rfd` (xdg-portal on Linux, native Windows dialog on Windows), `ureq`, `sha2`, `zip`, `tar`, `flate2`, `serde`, bundled `rusqlite` on both OS, existing PowerShell/Win32 FFI helpers for tunnel/admin/process control. Cargo at `$HOME/.cargo/bin`; prefix with `export PATH="$HOME/.cargo/bin:$PATH"`.

**Spec:** `docs/superpowers/specs/2026-12-27-windows-port-design.md`

## Global Constraints

- Windows x86_64 GUI parity; Linux behavior/tests (89 tests) must stay green.
- GUI requires Administrator: keep `rust/windows/llg.manifest` as `asInvoker`; Windows no-arg GUI launch self-elevates via UAC `runas` (`ShellExecuteW`), and Extra Core (`llg.exe extra-core Cx Ty`/tier args) never elevates. Assumes logged-in user is an administrator; separate admin-credential login unsupported.
- LLG installs all dependencies itself: Windows manifest components pinned to official releases — Throne 1.4.7 `Throne-1.4.7-windows64.zip` (`sha256 0d5934d6dcf7a380bcb7c27fdddc57203ef2617244396d6ff0ff2a790207d9d6`, paths `Throne.exe`, `ThroneCore.exe`), `speederv2.exe.tar.gz` 20261202.0 (`sha256 172b9cdf9bdd12184b0341a2df114a5ed14664f3488766ff41ab506b7cb30442`, path `speederv2.exe`), sing-box 1.14.11 `sing-box-1.14.11-windows-amd64.zip` (`sha256 8cccfc8e6c8f1fe5c52095f62140b86c0b507a94b94010db4281b7dec7c27405`, path `sing-box.exe`), and WireGuard official MSI `https://download.wireguard.com/windows-client/wireguard-amd64-1.1.1.msi` (SHA-256 pinned by builder after download) with `archive: "msi"`, empty `paths`.
- Per-platform manifests sharing schema: `client/runtime-manifest.json` (Linux) and `client/runtime-manifest-windows.json` (Windows); `Manifest::embedded()` and `REMOTE_MANIFEST_URL` are cfg-selected (`REMOTE_MANIFEST_URL` Windows = `https://github.com/snake-host/llg/releases/download/runtime/runtime-manifest-windows.json`).
- All downloads HTTPS-only and SHA-256 verified before use/execution including MSI; WireGuard MSI installed with `msiexec.exe /i <msi> /qn /norestart` (accept exit 0 or 3010) when `C:\Program Files\WireGuard\wireguard.exe` is missing; no secrets logged; no destructive cleanup of legacy user files.
- Paths Windows: `%LOCALAPPDATA%\LLG` default (existing `LLG_HOME` override), config `client\config\`, deps `deps\<component>\<version>\`, portable Throne data `throne\`, kernel config `client\windows\llg-wg.conf`, tunnel service name `llg-wg`.
- Portable Throne launched as `Throne.exe -appdata <LLG_HOME>\throne`; legacy DB `%LOCALAPPDATA%\LLG\client\windows\Throne\config\throne.db` copied (non-destructive) when new DB missing; sidecar `wireguard.conf` discovery preserved.
- In-place Windows apply: validate/backup then one `IMMEDIATE` transaction updating profile 64 to `{"type":"direct","tag":"llg-wg","bind_interface":"llg-wg"}`, Extra Core paths to `llg.exe`, standard `Cx-Sy` profiles' `extra_core_args` repaired to `"Cx Ty"` (non-standard/custom profiles/args preserved), bare `process_name_json` normalized with `.exe` (preserving custom rules/settings), settings preserve valid tier else `2`/`15`, set `remember_enable='true'`, `tun_mode_enabled='true'`, `remote_dns`, `extra_core_paths=[llg.exe]`; commit then convert `wireguard.conf` to `llg-wg.conf` via LAN IPv4 and write atomically; validation accepts fresh `wireguard` or applied `direct` llg-wg profile 64 (idempotent).
- Shared DB/tier/app rules: profile 5/outbound 64 app CRUD, Server Tn/Cx Ty tier mapping, read-only temp-copy/WAL behavior, backups, Throne-closed guards, exact-value dedupe; Stop/status scoped only to Throne using LLG's `-appdata` dir + its `ThroneCore.exe` children and LLG's `llg-wg` tunnel service.
- Start Throne on Windows ensures/refreshes `llg-wg.conf` + `llg-wg` tunnel service with Manual startup, then launches portable Throne; Stop closes/kills scoped Throne/Core and removes `llg-wg`; Stop is enabled whenever Throne is running OR `llg-wg` exists (orphan recovery); GUI disables tier/app edits while Throne or orphan tunnel exists with plain hint.
- Running-process picker on Windows: process names include `.exe`; filter `%SystemRoot%\` system paths, dedupe by `(name, path)`, sort case-insensitively by name then path; exact paths canonical Windows paths.
- Trust boundary: trusted single-user PC with inherited `%LOCALAPPDATA%` ACLs; no extra ACL hardening. Remove `client/windows` from repo; no `sqlite3.exe`; update docs/CI/notices.

## Review Focus

1. Elevation/Extra Core: Windows no-arg non-admin self-elevates via UAC and exits cleanly on refusal; elevated no-arg opens GUI; `llg.exe extra-core Cx Ty` never elevates and runs with `asInvoker` manifest from Throne's dropped token; CLI `status`/`extra-core` do not require admin (Task 6).
2. WireGuard install/update failures: existing WireGuard detected and adopted; missing installer hash mismatch/abort before msiexec; msiexec exit 0/3010 success, other codes clear error; failed install leaves deps state retryable and doesn't claim ready (Task 2).
3. Legacy Windows migration/apply: old PowerShell `extra_core_args` repaired for standard `Cx-Sy` only; custom args/rules/settings preserved; apply twice is idempotent (validation accepts direct profile); `.exe` normalization avoids double `.exe`; corrupt/foreign DB returns Reset hint and no mutation; Throne running refuses with no changes (Task 5).
4. Windows process/tunnel scoping: multiple LLG homes/Throne instances, quoted/forward-slash `-appdata`, ThroneCore child detection, other-user/unrelated processes untouched, orphan `llg-wg` service keeps Stop available; Start tunnel refresh failure does not launch Throne (Tasks 4, 6).
5. Missing/offline/slow dependency behavior: extra-core/run fail fast with clear message if deps missing, never download; GUI download failure keeps previous version; process scan filters system paths, dedupes/sorts, handles JSON single object vs array and null paths (Tasks 2, 3).
6. Cross-platform regression: Linux 89 tests and behavior unchanged; shared modules compile on both; Windows manifest parsing validated on Linux; Windows build/tests pass in CI/VM (Tasks 1–8).

## File Structure

- `client/runtime-manifest-windows.json` — pinned Windows components incl. WireGuard MSI.
- `rust/src/platform/mod.rs` — cfg re-exports; `platform/linux.rs` (from `linux.rs`), `platform/windows.rs`, `platform/windows_parse.rs` (cross-platform pure parsers).
- `rust/src/manifest.rs` — cfg-selected embedded manifest/remote URL; `ArchiveKind::Msi` validation.
- `rust/src/deps.rs` — shared dependency store; MSI install/ready handling; `InstallEvent::Installing`.
- `rust/src/throne_db.rs` — shared validation/CRUD/tier/apply; Windows apply helper + idempotent validation + configured check.
- `rust/src/ops.rs` — shared high-level operations using `platform::*`; Windows start/stop/tunnel hooks via platform.
- `rust/src/gui.rs` — cross-platform GUI (platform calls, WireGuard row, tunnel/orphan Stop state, display check cfg).
- `rust/src/main.rs` — shared dispatch/CLI; Windows GUI self-elevation; remove legacy Windows setup/run/sqlite code; keep `win` low-level helpers.
- `rust/Cargo.toml` — shared + per-OS deps (`eframe`/`egui`/`rfd` features, shared `rusqlite` etc.).
- Remove: `client/windows/` (payloads/scripts); update `.github/workflows/release.yml`, `rust/build.sh`, `VERSIONS.txt`, `THIRD_PARTY_NOTICES.md`, `rust/windows/llg.manifest` comment only (stay asInvoker).
- Docs: `docs/windows-client.md`, `docs/quick-start.md`, `docs/troubleshooting.md`, `docs/security.md`, `docs/building.md`, `README.md`, `dist/README.md`.

---

### Task 1: Windows runtime manifest and MSI schema support

**Files:**
- Create: `client/runtime-manifest-windows.json`
- Modify: `rust/src/manifest.rs`

**Interfaces:**
- Produces:
  ```rust
  pub enum ArchiveKind { Zip, TarGz, Msi }
  impl Manifest {
      pub fn embedded() -> Result<Manifest, String>; // cfg target_os file
      pub fn fetch(url: &str) -> Result<Manifest, String>;
  }
  pub const REMOTE_MANIFEST_URL: &str; // cfg target_os
  ```
- Behavior: `ArchiveKind::Msi` (serde `"msi"`) allowed only with empty `paths` (validation rejects empty paths for zip/targz; rejects non-empty paths for msi); Windows file components:
  - `throne`: version `1.4.7`, URL `https://github.com/throneproj/Throne/releases/download/1.4.7/Throne-1.4.7-windows64.zip`, sha256 `0d5934d6dcf7a380bcb7c27fdddc57203ef2617244396d6ff0ff2a790207d9d6`, archive `zip`, paths `["Throne.exe","ThroneCore.exe"]`.
  - `speederv2`: version `20261202.0`, URL `https://github.com/wangyu-/UDPspeeder/releases/download/20261202.0/speederv2.exe.tar.gz`, sha256 `172b9cdf9bdd12184b0341a2df114a5ed14664f3488766ff41ab506b7cb30442`, archive `targz`, paths `["speederv2.exe"]`.
  - `sing-box`: version `1.14.11`, URL `https://github.com/SagerNet/sing-box/releases/download/v1.14.11/sing-box-1.14.11-windows-amd64.zip`, sha256 `8cccfc8e6c8f1fe5c52095f62140b86c0b507a94b94010db4281b7dec7c27405`, archive `zip`, paths `["sing-box.exe"]`.
  - `wireguard`: version `1.1.1`, URL `https://download.wireguard.com/windows-client/wireguard-amd64-1.1.1.msi`, sha256 `<download MSI once and pin its actual 64-hex SHA-256>`, archive `msi`, paths `[]`.
- `embedded()` uses `include_str!("../../client/runtime-manifest-windows.json")` under `cfg(target_os="windows")`; `REMOTE_MANIFEST_URL` Windows `.../runtime/runtime-manifest-windows.json`. Linux constants unchanged.

- [ ] **Step 1: Write failing tests in `manifest.rs`**

- `parse_accepts_msi_component_with_empty_paths`: fixture `archive:"msi", paths:[]` parses as `ArchiveKind::Msi`.
- `parse_rejects_empty_paths_for_archive_components`: zip/targz with empty paths still Err mentioning paths; msi with non-empty paths Err.
- `windows_manifest_parses_on_all_hosts`: `Manifest::parse(include_str!("../../client/runtime-manifest-windows.json"))` succeeds; keys `throne`, `speederv2`, `sing-box`, `wireguard`; Throne/Sing-box paths end with `.exe`; wireguard archive Msi and 64-hex sha256; all URLs https.
- Existing manifest tests pass.

- [ ] **Step 2: Run tests to verify fail**

Run: `export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test manifest::`
Expected: FAIL (missing variant/file/validation).

- [ ] **Step 3: Implement per Interfaces** (serde `rename_all = "lowercase"` yields `"targz"`/`"zip"`/`"msi"`; keep existing validation messages; add cfg constants).

- [ ] **Step 4: Run tests**

Run: `export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test --locked`
Expected: PASS all.

- [ ] **Step 5: Commit**

```bash
git add client/runtime-manifest-windows.json rust/src/manifest.rs
git commit -m "add Windows runtime manifest and MSI component schema"
```

---

### Task 2: Dependency installer MSI support (WireGuard)

**Files:**
- Modify: `rust/src/deps.rs`

**Interfaces:**
- Consumes `manifest::ArchiveKind::Msi`.
- Produces:
  ```rust
  pub enum InstallEvent {
      Started { component: String },
      Downloading { component: String, downloaded: u64, total: Option<u64> },
      Verifying { component: String },
      Installing { component: String },
      Extracting { component: String },
      Done { component: String },
  }
  pub fn msi_install_args(msi_path: &std::path::Path) -> Vec<String>;
  pub fn msi_exit_code_success(code: i32) -> bool;
  pub fn msi_component_ready(name: &str, program_files: &std::path::Path) -> bool;
  ```
- Behavior:
  - `msi_install_args` → `["/i", "<msi path>", "/qn", "/norestart"]`; `msi_exit_code_success` true for `0` or `3010`.
  - `msi_component_ready("wireguard", program_files)` checks `program_files.join("WireGuard").join("wireguard.exe").is_file()`; other names false.
  - `is_ready` for `ArchiveKind::Msi`: on `cfg(windows)` calls `msi_component_ready(name, Path::new(r"C:\Program Files"))` (ignore installed-state version mismatch; existing install is adopted); on non-Windows returns false.
  - `install_from_archive`: verify SHA-256 first (always). For Msi emit `Verifying`, then on non-Windows return `Err("MSI components can only be installed on Windows")`; on Windows emit `Installing`, run `Command::new("msiexec.exe").args(msi_install_args(archive_path))`, wait, if `!msi_exit_code_success(code)` return clear error with code; on success update `installed.json` state atomically (without creating/renaming a version dir; record version), emit `Done`, return `deps_root(layout).join("installers")/name` or component dir? Return `component_dir(layout,name,version)` created empty? Simplest: create version dir and keep (no files) or return deps_root; choose return `component_dir` after creating it for consistent state; no executable perms. Do not extract archive.
  - `ensure_installed_with_fetcher`: unchanged flow; downloads MSI temp then install; fallback URL on failure; removes temp.

- [ ] **Step 1: Write failing tests in `deps.rs`**

- `msi_install_args_and_exit_codes`: args exact for `/tmp/wg.msi`; 0 and 3010 true; 1/1603 false.
- `msi_component_ready_checks_program_files`: temp dir with `WireGuard/wireguard.exe` → true for `"wireguard"`; false otherwise/missing.
- `msi_install_rejected_on_non_windows`: on `cfg(not(windows))`, build msi Component with valid sha of dummy msi file and `archive: Msi`; call `install_from_archive` → Err containing "only be installed on Windows" (and state untouched). (Guard test `#[cfg(not(target_os="windows"))]`.)
- Existing deps tests pass with new event variant/msi handling.

- [ ] **Step 2: Run tests to verify fail**

Run: `export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test deps::`
Expected: FAIL (missing variant/functions).

- [ ] **Step 3: Implement per Interfaces; update any exhaustive `InstallEvent` matches in `main.rs`/`gui.rs` (`Installing` → "component: installing...") so Linux build/tests compile.**

- [ ] **Step 4: Run tests**

Run: `export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test --locked`
Expected: PASS all 89+.

- [ ] **Step 5: Commit**

```bash
git add rust/src/deps.rs rust/src/main.rs rust/src/gui.rs
git commit -m "add MSI dependency installation support for WireGuard"
```

---

### Task 3: Extract Linux platform module behind `platform` interface

**Files:**
- Create: `rust/src/platform/mod.rs`, `rust/src/platform/linux.rs` (move from `rust/src/linux.rs`)
- Modify: `rust/src/main.rs`, `rust/src/ops.rs`, `rust/src/gui.rs`

**Interfaces (platform interface exported by `crate::platform`, both OS):**
  ```rust
  // Paths/migration
  pub fn default_portable_data_dir(layout: &Layout) -> PathBuf;
  pub fn portable_data_dir(layout: &Layout) -> PathBuf;
  pub fn portable_throne_db_path(layout: &Layout) -> PathBuf;
  pub fn legacy_throne_db_path() -> Option<PathBuf>;
  pub fn migrate_legacy_db(layout: &Layout, legacy_db: Option<&Path>) -> Result<bool, String>;
  // Process/tunnel lifecycle
  pub fn throne_running_for_layout(layout: &Layout) -> bool;
  pub fn any_throne_running() -> bool;
  pub fn tunnel_present_for_layout(layout: &Layout) -> bool; // Linux: false
  pub fn stop_throne_for_layout(layout: &Layout) -> Result<(), String>;
  pub fn launch_throne(layout: &Layout, throne_exe: &Path) -> Result<(), String>;
  pub fn prepare_throne_start(layout: &Layout) -> Result<(), String>; // Linux: Ok(())
  pub fn prerequisite_guidance() -> Vec<String>;
  pub fn lan_ipv4() -> Result<String, String>; // Linux: Err("not supported on Linux"); Windows: detect LAN IPv4
  // App picker
  pub fn app_name_from_path(path: &Path) -> Option<String>;
  pub fn running_processes() -> Vec<RunningProcess>; // RunningProcess defined in platform/mod.rs
  ```
- `platform/mod.rs` defines shared `RunningProcess { name, path }` and cfg re-exports; Linux module is current `linux.rs` (keep internal helpers/tests; re-export public function names; add `tunnel_present_for_layout -> false`, `prepare_throne_start -> Ok(())`, `lan_ipv4 -> Err("not supported on Linux")`; `prerequisite_guidance()` no layout arg matches current).
- `platform/mod.rs`: `#[cfg(target_os="linux")] mod linux; #[cfg(target_os="linux")] pub use linux::*;` and Windows arm added in Task 4; `RunningProcess` stays defined in `platform/mod.rs` for both.
- Replace all `crate::linux::`/`linux::` references with `crate::platform::`/`platform::`; remove old `linux.rs`; main `mod platform` instead of `mod linux`.
- Keep Linux modules `cfg(target_os="linux")` for now; no Windows behavior change in this task.

- [ ] **Step 1: Add small failing tests in Linux platform tests** for `tunnel_present_for_layout` false and `prepare_throne_start` Ok on temp layout (compile after move; this step can be combined with move; ensure existing 89 tests still listed).
- [ ] **Step 2: Move/rename file + update references; run `cargo test --locked`** Expected: all 91 tests pass.
- [ ] **Step 3: Verify Linux GUI/CLI still compile (`cargo build --locked`) and Windows legacy still checks (`cargo xwin check --locked --target x86_64-pc-windows-msvc`)**.
- [ ] **Step 4: Commit**

```bash
git add rust/src/platform rust/src/linux.rs rust/src/main.rs rust/src/ops.rs rust/src/gui.rs
git commit -m "extract Linux behavior behind platform module"
```

---

### Task 4: Windows platform implementation and cross-platform process parsing helpers

**Files:**
- Create: `rust/src/platform/windows_parse.rs`, `rust/src/platform/windows.rs`
- Modify: `rust/src/platform/mod.rs`

**Interfaces:**
- `platform/windows_parse.rs` (compiled on all OS for tests; no OS APIs):
  ```rust
  #[derive(Clone, Debug, PartialEq, Eq)]
  pub struct WinProcessInfo {
      pub pid: u32,
      pub parent_pid: u32,
      pub name: String,
      pub path: Option<String>,
      pub command_line: Option<String>,
  }
  pub fn parse_cim_processes(json: &str) -> Result<Vec<WinProcessInfo>, String>;
  pub fn select_throne_processes(processes: &[WinProcessInfo], data_dir: &Path) -> (Vec<u32>, Vec<u32>);
  pub fn collect_running_processes(processes: &[WinProcessInfo], system_root: &Path) -> Vec<crate::platform::RunningProcess>;
  pub fn app_name_from_path(path: &Path) -> Option<String>;
  pub fn normalize_win_path(path: &str) -> String; // slash-normalized lowercase for matching
  ```
  - `parse_cim_processes` accepts JSON object or array (powershell `ConvertTo-Json` single result); field names `ProcessId`, `ParentProcessId`, `Name`, `ExecutablePath`, `CommandLine` (tolerate casing, null fields); malformed JSON Err.
  - `select_throne_processes`: GUI PIDs = `name` equals `Throne.exe` (case-insensitive) and `command_line` contains normalized `data_dir` (normalize slashes + lowercase, strip surrounding quotes okay since contains); core PIDs = `ThroneCore.exe` whose `parent_pid` is in GUI PID set; sorted/deduped.
  - `collect_running_processes`: include entries with non-empty `Name` and `ExecutablePath`; skip path starting with normalized `system_root` (e.g. `c:/windows/`); map to `RunningProcess { name, path }`; dedupe by `(name,path)`; sort by `(name.to_ascii_lowercase(), name, path)`.
- `platform/windows.rs` (cfg windows) implements the full Task 3 platform interface:
  - Paths: `default_portable_data_dir = layout.home.join("throne")`; `portable_data_dir` respects `THRONE_DATA_DIR` override? Keep same env override semantics as Linux (`resolve_data_dir` helper; tests on Windows can test pure); `legacy_throne_db_path` = `<layout home>/client/windows/Throne/config/throne.db` when exists (LLG_HOME override respected; fall back `%LOCALAPPDATA%\LLG\...`; no separate `THRONE_DATA_DIR` legacy unless set); `migrate_legacy_db` copies DB + sidecars atomically/0600-style; `portable_throne_db_path`.
  - `running_processes`/`app_name_from_path` delegate to `windows_parse` + PowerShell CIM command:
    `Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,Name,ExecutablePath,CommandLine | ConvertTo-Json -Compress` via existing PowerShell runner helper; parse via `parse_cim_processes`.
  - `throne_running_for_layout` calls CIM query filtered Throne/ThroneCore and `select_throne_processes`; `any_throne_running` checks any Throne.exe/ThroneCore name.
  - `tunnel_present_for_layout`: PowerShell checks `Get-Service -Name 'WireGuardTunnel$llg-wg' -ErrorAction SilentlyContinue` (non-empty output → true).
  - `prepare_throne_start`: parse active WireGuard config (`layout.wireguard_conf()` or sidecar fallback? use `layout.wireguard_conf()`; error if missing), detect LAN IPv4 (reuse `win::lan_ipv4`), `wg.render_kernel_config(&peer)` (render function made cross-platform in Task 5 or duplicate call; coordinate: make `WgConfig::render_kernel_config` available cross-platform in Task 5 before using; alternatively put helper in Task 5 and task ordering: Task 4 can call it after Task 5? Tasks sequential: move render ungating to Task 4 or Task 5-before; specify in Task 4 make `render_kernel_config` non-cfg and add Linux test; or Windows platform calls a helper to be available. Do render ungating in Task 4 with test in wgconfig; simple). Write `llg-wg.conf` via `assets::write_if_changed` (or fs write); run/adapt existing `win::ensure_tunnel` logic (move PowerShell tunnel code into `platform/windows.rs` or call `crate::win::ensure_tunnel`), set service StartupType Manual via PowerShell `Set-Service -Name 'WireGuardTunnel$llg-wg' -StartupType Manual` after ensure; failure returns plain error.
  - `stop_throne_for_layout`: select PIDs; if empty and tunnel not present -> Err("Throne is not running."); close GUI processes via `Get-Process -Id ... | ForEach-Object { $_.CloseMainWindow() }` (or PowerShell) wait ~3s then `Stop-Process -Force` remaining GUI/Core; if tunnel service exists run `& 'C:\Program Files\WireGuard\wireguard.exe' /uninstalltunnelservice 'llg-wg'` (verify waits/removal); errors clear.
  - `launch_throne`: spawn `throne_exe` (`Throne.exe`) with `-appdata <portable_data_dir>` cwd executable dir stdio null; no elevation (GUI already admin).
  - `prerequisite_guidance`: empty on Windows (admin enforced; WireGuard dependency handled).
  - `lan_ipv4`: reuse/adapt existing `win::lan_ipv4` PowerShell helper.
- Tests in `windows_parse.rs` (run on Linux):
  - parse single object and array with nulls/casing; malformed JSON Err.
  - select_throne_processes matching data dir with backslash vs forward slash/case/quotes; ignores other data dir; includes ThroneCore child only of matched Throne; ignores unrelated Core.
  - collect_running_processes filters `C:\Windows\...`, skips null path/empty name, dedupes/sorts (reverse/case-mixed fixtures), keeps `C:\Program Files\...`.
  - normalize_win_path/app_name_from_path cases.
  - `render_kernel_config` test in wgconfig available cross-platform (uses IPv4 CIDR filtering etc; move existing cfg test? add test on Linux verifying output contains Endpoint peer:3333/MTU/AllowedIPs; keep Linux behavior).
  - Windows-only compile check: `cargo xwin check --locked --target x86_64-pc-windows-msvc` (Task 4 windows.rs compiles if main not cfg-gated? platform/mod cfg windows compiles windows.rs even if not used? yes module included under cfg windows; main has mod platform both, so xwin check compiles it; win module currently cfg windows exists with helpers used).

- [ ] **Step 1: Write failing `windows_parse`/wgconfig tests**, run `cargo test windows_parse` (FAIL).
- [ ] **Step 2: Implement `windows_parse.rs` + un-gate `render_kernel_config` in wgconfig.rs with test; run tests pass.**
- [ ] **Step 3: Implement `platform/windows.rs` and wire `platform/mod.rs`; run `cargo test --locked` and `cargo xwin check --locked --target x86_64-pc-windows-msvc`** (Expected PASS/check clean; adjust `win` module helper visibility/imports as needed).
- [ ] **Step 4: Commit**

```bash
git add rust/src/platform rust/src/wgconfig.rs rust/src/main.rs
git commit -m "add Windows platform implementation and process parsing"
```

---

### Task 5: Cross-platform DB/apply and shared ops

**Files:**
- Modify: `rust/Cargo.toml` (move shared deps from Linux target to common: `serde`, `ureq`, `sha2`, `tar`, `flate2`, `zip`, `rusqlite` bundled; keep `libc` Linux-only and GUI crates split Task 6)
- Modify: `rust/src/throne_db.rs`, `rust/src/ops.rs`, `rust/src/wgconfig.rs`, `rust/src/main.rs` (module cfgs)
- Create tests in `throne_db.rs`/`ops.rs`

**Interfaces:**
- `throne_db` compiled both OS:
  - Validation: `validate_expected_db` accepts profile 64 type `'wireguard'` (fresh template) OR `'direct'` whose outbound_json has `bind_interface == "llg-wg"` and `tag == "llg-wg"` (already-applied Windows DB); error messages keep "use Reset to defaults.".
  - Add cross-platform testable Windows apply helper:
    ```rust
    pub fn apply_wireguard_windows_with_peer(
        db_path: &Path,
        endpoint_path: &Path,
        exe_path: &Path,
        wg: &WgConfig,
        vps_addr: &str,
        peer_ipv4: &str,
    ) -> Result<(), String>;
    ```
    Behavior: validate via `open_valid_db` (accepts fresh/applied), backup, `IMMEDIATE` transaction:
    - profile 64: `type='direct'`, `name='llg-wg (kernel backend)'`, `outbound_json='{"type":"direct","tag":"llg-wg","bind_interface":"llg-wg"}'`, updated_at;
    - all `type='extracore'` profiles: `extra_core_path = exe_path` (forward-slash string? existing uses `replace('\\', "/")` for Windows exe_path; use given exe str), and for profiles whose `name` matches `^C[0-7]-S[0-7]$`, set `extra_core_args` to `"C{c} T{s}"` derived from name (preserve non-standard profiles/args);
    - `UPDATE route_rules SET process_name_json = ...` appending `.exe` when value lacks `.` and `*` (same semantics as old `rule_normalize_sql`, avoid double `.exe`);
    - upsert settings: preserve valid existing tier via read_tier_selection + lookup_tier_ids else `2`/`15`; `remember_enable='true'`, `tun_mode_enabled='true'`, `remote_dns=wg.choose_doh_resolver()`, `extra_core_paths=json([exe])`;
    - commit;
    - write kernel config text `wg.render_kernel_config(peer_ipv4)?` to `platform::kernel_wg_config_path(layout)`? Helper lacks layout; pass `kernel_conf_path: &Path` param instead of layout! Define signature with `kernel_conf_path: &Path` and write via `assets::write_if_changed` (or atomic write) to that path (may be outside DB dir; helper writes directly); write endpoint.json atomically after commit. Use explicit `kernel_conf_path` in tests temp.
    - Helper is compiled both OS and tested on Linux with template DB copies + temp kernel path.
  - Cross-platform `pub fn apply_config(layout: &Layout, wg: &WgConfig, vps_addr: &str) -> Result<(), String>`:
    - `#[cfg(target_os="linux")]` calls existing `apply_wireguard(&db, &endpoint, &exe, wg, vps_addr)`.
    - `#[cfg(target_os="windows")]` gets peer via `platform::lan_ipv4()?` (Task 4 interface) and calls `apply_wireguard_windows_with_peer(&db, &layout.endpoint_json(), &layout.self_exe, wg, vps_addr, &peer, &layout.kernel_wg_conf())`.
  - `check_configured_db`: Linux existing; Windows checks profile 64 type direct tag llg-wg/bind_interface llg-wg AND settings extra_core_paths non-empty/valid; add pure helper `check_configured_windows(db_path)` compiled both/tested on Linux.
  - `is_configured` uses shared validation + platform configured check.
  - Add platform interface functions `kernel_wg_conf_path(layout) -> PathBuf` (Windows `layout.kernel_wg_conf()`; Linux maybe unused/temp). Could keep in ops instead; specify `apply_config` handles path.
- Shared `ops` compiled both:
  - Replace all `linux::` with `platform::`.
  - `import_wireguard_config_with_running`: use `platform::portable_throne_db_path`, `platform::legacy_throne_db_path/migrate`, `platform::running` injected; migration/DB ensure; call `throne_db::apply_config(layout, &wg, &vps_addr)`; saved config writing cross-platform (`#[cfg(unix)]` unix permissions; Windows OpenOptions no mode; remove `use std::os::unix::fs::OpenOptionsExt` cfg).
  - `reset_to_defaults_with_running`: same `plugin` apply_config.
  - `start_throne`: deps ready; db configured; resolve Throne exe launcher: on Windows `component_primary_exe(layout, manifest, "throne")` paths `Throne.exe` (choose path whose file_name is Throne.exe; update selection to compare case-insensitively both `Throne`/`Throne.exe`); call `platform::prepare_throne_start(layout)?`; `platform::launch_throne`.
  - `stop_throne`: `platform::stop_throne_for_layout(layout)`.
  - `list/add/remove_routed_app`, `get/set_tier_selection`: portable db path + `platform::throne_running_for_layout`.
  - `prerequisite_guidance` used by `main status`/GUI via platform.
- Tests on Linux (new):
  - `windows_apply_updates_profile_and_normalizes`: temp template DB; seed custom rule Minecraft with process_name_json `["javaw.exe"]` & another bare `["cs2"]`, theme Dark; custom extracore profile? template standard C0-S1 + add custom profile? test legacy PowerShell args on standard profile C0-S1 set to wrapper string; call `apply_wireguard_windows_with_peer(..., temp llg-wg.conf, "192.168.1.10")`; assert profile 64 direct JSON, all standard extracore extra_core_path set, C0-S1 extra_core_args `"C0 T1"`, custom nonstandard profile args preserved, process_name_json normalized (`javaw.exe` stays, `cs2`→`cs2.exe`, wildcard `*.exe` untouched), settings remember_enable/tun true, extra_core_paths, custom rule/theme preserved, llg-wg.conf content contains `Endpoint = 192.168.1.10:3333`, `AllowedIPs = 0.0.0.0/0`, `MTU = 1400`, endpoint.json; backup exists.
  - `windows_apply_is_idempotent_and_preserves_tier`: set tier {3,5}, call apply twice; second succeeds (profile direct accepted), tier preserved Some(3,5), rules not double `.exe` (`cs2.exe` not `cs2.exe.exe`).
  - `check_configured_windows_detects_apply`: false on template, true after windows apply (test helper called from cfg windows? Make helper pub(crate) compiled both).
  - existing 89 tests pass unchanged.

- [ ] **Step 1: Write failing tests (above) in `throne_db.rs`; run `cargo test windows_apply` (FAIL).**
- [ ] **Step 2: Update Cargo.toml shared deps + implement validation/apply helpers/`apply_config`/configured check; run tests pass.**
- [ ] **Step 3: Refactor `ops.rs` to platform + shared `apply_config`/start/stop; update tests; run `cargo test --locked` (PASS) and `cargo xwin check --target x86_64-pc-windows-msvc` (compile check; expect some cfg/import fixes; if ops not yet compiled Windows due cfg linux, un-gate module in main for both in this task so check covers it; keep gui/main Linux GUI gating until Task 6; ops uses platform windows module already compiled? yes platform mod both).**
- [ ] **Step 4: Commit**

```bash
git add rust/Cargo.toml rust/Cargo.lock rust/src/throne_db.rs rust/src/ops.rs rust/src/wgconfig.rs rust/src/main.rs
git commit -m "make DB apply and shared operations cross-platform"
```

---

### Task 6: Cross-platform GUI, Windows elevation/CLI dispatch, remove legacy Windows runtime

**Files:**
- Modify: `rust/Cargo.toml`, `rust/src/gui.rs`, `rust/src/main.rs`, `rust/src/assets.rs`, `rust/src/platform/windows.rs`, `rust/src/platform/linux.rs`

**Interfaces:**
- Cargo: common deps include `rusqlite` etc; GUI deps:
  - `[target.'cfg(target_os="linux")'.dependencies]` `eframe` wayland/x11 + glow/default_fonts, `egui`, `rfd` xdg-portal, `libc`.
  - `[target.'cfg(target_os="windows")'.dependencies]` `eframe` glow/default_fonts, `egui`, `rfd` with Windows native dialog backend (no xdg-portal).
- `main.rs`: `mod manifest; mod deps; mod platform; mod ops; mod throne_db; mod gui;` unconditional (cfg only for Linux-only bits inside); remove `#[cfg(target_os="linux")]` module gates; remove old embedded Windows constants/extraction in `assets.rs` (`WIN_*` consts, Windows install_asset block, `extra_core_binaries`, `Layout::deps_dir` cfg linux → both); keep config extraction (`DUMMY_SOCKS`, `TEMPLATE_DB`, self-install) and `write_if_changed` (make non-cfg cross-platform used by Windows apply? if needed).
- `gui.rs`:
  - Replace `crate::linux::` with `crate::platform::`; `RunningProcess` from platform; `require_display` returns Ok(()) on Windows (cfg), Linux unchanged headless behavior/tests.
  - `dep_rows`: manifest components include `wireguard`; display installed version (or "detected" when ready with no version) and ready status; `deps_ready` requires all 4 ready; `ops::ensure_deps_installed` installs all manifest components (WireGuard MSI included through deps).
  - State adds `tunnel_present: bool` from `platform::tunnel_present_for_layout`; refreshed and synced in `sync_throne_state` poll along with `throne_running`; `can_edit_routing = !busy && !throne_running && !tunnel_present && db_configured`; hints: if config/db hint absent and `tunnel_present || throne_running` show "Close Throne to change tiers and applications." (or "Stop Throne/tunnel before changing tiers and applications." for tunnel-only; plain).
  - Throne section: Start enabled `!busy && ready && !throne_running` (allow if orphan tunnel? Start's `prepare_throne_start` can reuse tunnel; but Stop must be enabled if tunnel present); Stop enabled `!busy && (throne_running || tunnel_present)`; status line shows "Throne is running." / "LLG tunnel service is still running." / "Throne is not running."; Stop outcome "Throne stopped." clears both after refresh.
  - prerequisite guidance via `platform::prerequisite_guidance()` (no layout param).
  - `list_routed_apps`/`get_tier_selection`/migrate/new use platform functions; sidecar config discovery works Windows; file dialog uses rfd cross-platform compile.
  - `describe_install_event` handles `Installing` ("component: installing...").
- `platform::linux.rs` add `tunnel_present_for_layout -> false`; `main.rs` status prints platform guidance.
- `main.rs` Windows dispatch:
  - Empty args Windows: if `!win::is_admin()` { `win::elevate_self("")?; return Ok(());` } else `gui::run(layout)`; Linux unchanged (ensure extracted config assets? keep existing; Windows ensure config assets before GUI? `assets::ensure_extracted` only config/template/self; call before gui both OS? Linux no-args currently calls ensure_extracted then gui; keep; Windows same).
  - `setup` both OS shared setup function: install deps (progress via `deps::InstallEvent`, print lines incl Installing), validate/parse wg config, apply via shared `ops::import_wireguard_config_with_running`/same paths (or setup logic refactored shared); on Windows requires admin? `setup` can run elevated? If not admin Windows setup installs MSI needing admin → `if !win::is_admin() { elevate_self("setup ...")?; return Ok(()) }` or require admin; plan: setup on Windows self-elevates with args preserved (or error if not admin with instruction to run as admin; user wants easy; use UAC relaunch). `run` Windows if !admin elevate_self("run") else `ops::start_throne`; Linux existing. `status` shared read-only: deps (4 components), config summary, DB configured, Throne running, tunnel present, notes. `extra-core` shared: deps component paths via manifest (`component_primary_exe` for speederv2/sing-box; names path `speederv2.exe`/`sing-box.exe`), dummy socks config; no network; platform spawn config (Windows hide_console + Job, Linux pre_exec pdeathsig); never elevate.
  - Remove legacy Windows `setup_client`/`setup_windows`/`run_windows`/`print_status`/`check_throne_not_running`/`save_active_wg_config`/`write_endpoint_json`/`with_suffix`/`prepare_throne_db`/`exe_path_for_db`/`sql_lit`/`rule_normalize_sql`/`settings_sql` and `win::sqlite_exec/sqlite_scalar`; keep/adapt `win` module (admin/elevate/ShellExecute, hide_console, PowerShell runner, lan_ipv4, ensure_tunnel/Job) used by platform/windows.rs; keep `auto_run` removed.
  - `sidecar_wg_config` works both; `Layout::self_exe` etc.
- Tests: Linux 89+ tests pass; add GUI test for tunnel_present gating? On Linux tunnel_present false; add helper test for stop/start enabled logic maybe `stop_enabled(throne_running, tunnel_present)`? Optional. Windows code compiles via xwin check; `cargo xwin build --release` should build exe (may require cargo-xwin config; best effort; builder verify; if cross release build fails due tooling, report and rely on Windows CI/VM build? Ideally build in VM via RustDesk later maybe compile on Linux cross should work with cargo-xwin installed; clang/lld present? previously xwin check works).
- [ ] **Step 1: Write failing tests on Linux where applicable (e.g., platform-independent GUI helper for stop availability/deps row if extracted; update existing tests compile after module ungate) / run `cargo test` after edits? For pure TDD, add tests for `stop_available(throne_running, tunnel_present)` if helper introduced; otherwise rely on existing compile/test and new platform tests.**
- [ ] **Step 2: Implement Cargo/assets/ops/gui/main/platform changes; iterate `cargo test --locked` until all pass.**
- [ ] **Step 3: Run `cargo xwin check --locked --target x86_64-pc-windows-msvc` and attempt `cargo xwin build --release --locked --target x86_64-pc-windows-msvc`; fix Windows compile issues (Windows-only compile errors; use xwin check output).**
- [ ] **Step 4: Commit**

```bash
git add rust/Cargo.toml rust/Cargo.lock rust/src rust/windows
git commit -m "make GUI and CLI cross-platform with Windows elevation and lifecycle"
```

---

### Task 7: Remove embedded Windows payloads/scripts and update packaging/CI

**Files:**
- Delete: `client/windows/` (entire directory)
- Modify: `.github/workflows/release.yml`, `rust/build.sh`, `VERSIONS.txt`, `THIRD_PARTY_NOTICES.md`, `rust/src/assets.rs` if any remnants, `docs/security.md`? (docs task 8)

**Steps:**
- `git rm -r client/windows`; remove any remaining includes/references (`grep -rn "client/windows" rust/src`); ensure `assets.rs` no Windows payload constants; `VERSIONS.txt` remove Windows hashes (retain template DB + note runtime manifests per platform).
- `THIRD_PARTY_NOTICES.md`: Windows binaries no longer bundled; all components downloaded at runtime from upstream including WireGuard MSI (not redistributed; mention license/official source); remove Windows local paths, adjust versions (Throne Windows 1.4.7 runtime etc), Rust crates unchanged.
- `.github/workflows/release.yml`:
  - `check` job: keep Linux tests/script checks.
  - Add `windows-check` job on `windows-latest`: checkout, rust toolchain, `cargo test --locked` and `cargo check --locked` in `rust/` (tests Windows-only code; no Linux shell scripts).
  - `build-release`: upload both `client/runtime-manifest.json` and `client/runtime-manifest-windows.json` to `runtime` release; ensure Windows binary builds (if cargo-xwin cross-build fails for GUI deps, switch Windows build to native windows job artifact; builder verify by running local xwin build first; keep release outputs same `llg-windows-x86_64.exe`).
  - Validate both manifest JSON files in check.
- `rust/build.sh`: if Windows cross build remains, ensure it works with new deps; otherwise document/update; `rust/windows/llg.manifest` remains `asInvoker` (update comment only explaining GUI self-elevates).
- Verify: `bash -n rust/build.sh ...`; both manifests parse; `! grep -rn "client/windows" rust/src`; `cargo test --locked`; `cargo xwin check --target x86_64-pc-windows-msvc`; yaml parse; docs link check later.
- Commit.

```bash
git add .github/workflows/release.yml VERSIONS.txt THIRD_PARTY_NOTICES.md rust/build.sh rust/windows/llg.manifest
git commit -m "remove embedded Windows payloads and update release CI"
```

---

### Task 8: Windows documentation and Windows 11 VM verification

**Files:**
- Modify: `docs/windows-client.md`, `docs/quick-start.md`, `docs/troubleshooting.md`, `docs/security.md`, `docs/building.md`, `README.md`, `dist/README.md`

**Content requirements:**
- `docs/windows-client.md`: rewrite for GUI flow: requirements Windows 10/11 x86_64, Administrator account for UAC consent, internet first run; download `llg-windows-x86_64.exe`; accept UAC; Set up LLG installs Throne/speederv2/sing-box and WireGuard for Windows if missing (official MSI, verified); Import wireguard.conf; Routing tier C/T + auto-start; Applications manager; Start Throne ensures kernel tunnel `llg-wg` + launches Throne auto-starting chosen profile; Stop Throne closes Throne/Core + removes tunnel service; in-place config updates preserve custom rules/settings (`llg-wg` direct profile + `.exe` normalization + extra_core_args repair); Reset; where files live (`%LOCALAPPDATA%\LLG` deps/throne/config/llg-wg.conf/backups; old client/windows files untouched); migration; CLI fallback (`llg.exe setup/status/run/extra-core`) and asInvoker extra-core note; uninstall; trusted single-user ACL note.
- `docs/quick-start.md`: Windows steps mirror Linux GUI flow (download exe, UAC, Set up LLG, import, tier/apps, Start Throne auto-start, Stop Throne); Windows notes (Tun mode enabled by LLG; WireGuard auto-installed); keep/Linux unchanged.
- `docs/troubleshooting.md`: Windows section rewrite: UAC/Admin required; WireGuard auto-install failure; Start tunnel failure (`llg-wg` service/log location); Stop/Throne/tunnel orphan; Throne running hints; migration; old embedded flow changes; no `client/windows` cleanup implicit; keep Linux section.
- `docs/security.md`: Windows runtime downloads/verified MSI; Trusted single-user `%LOCALAPPDATA%` ACL note; secrets paths; key rotation Windows GUI flow now like Linux (close Throne, import in GUI, or CLI setup); backups include tier/app changes.
- `docs/building.md`: Windows build requirements (Rust + optional cargo-xwin, Windows test CI), two manifests/runtime release assets, removed client/windows payloads, WireGuard MSI pin.
- `README.md` / `dist/README.md`: Windows quick start GUI parity, remove old manual Throne/WireGuard-required claims (WireGuard auto-installed; administrator/UAC note), features/layout remove client/windows embedded payloads, docs links unchanged.
- Link check passes (no wiki links, relative links exist), Windows docs consistent with GUI labels ("Stop Throne", "Set up LLG", "Applications", "Routing tier", "Import wireguard.conf...", "Reset to defaults").

**VM verification (manual, via RustDesk Windows 11 VM):**
- Build `dist/llg-windows-x86_64.exe` (local cargo-xwin build or CI artifact); transfer to VM via RustDesk file transfer/shared folder.
- Fresh `%LOCALAPPDATA%\LLG` (or `LLG_HOME` temp): double-click exe → UAC consent (same admin user) → GUI opens elevated; Set up LLG downloads/verifies Throne 1.4.7, speederv2, sing-box, and installs WireGuard for Windows (verify `C:\Program Files\WireGuard\wireguard.exe` present if initially absent and status ready); Check for Updates fails gracefully offline/before release; Import test `wireguard.conf` (dummy) → profile 64 direct llg-wg, `llg-wg.conf`, rules normalized `.exe`, custom rule preserved, backup created; tier C3/T5 saved; Applications add running process/browse exe, exact path/program name, remove; Start Throne launches portable Throne from deps with `-appdata %LOCALAPPDATA%\LLG\throne` on Server T5, Tun mode on, auto-starts C3-S5 (expect connection failure with dummy config, but profile start attempt shown and kernel `llg-wg` tunnel service exists); Stop Throne closes Throne/Core and removes `llg-wg` service; controls re-enable; legacy DB migration from old `client\windows\Throne\config\throne.db` copy test with a temp backup; CLI `llg.exe status` read-only; `extra-core` invocation works without elevation prompt.
- Record results/rulings in ledger; if any runtime issue requires code fixes, fix with tests/build and re-verify before final review.

- [ ] **Step 1: Update docs and run link/content checks.**
- [ ] **Step 2: Full checks: `cargo test --locked`, `cargo xwin check --locked --target x86_64-pc-windows-msvc`, manifest JSON parse, bash -n, docs link check.**
- [ ] **Step 3: Build and run Windows 11 VM manual verification checklist; record outcomes.**
- [ ] **Step 4: Commit**

```bash
git add README.md dist/README.md docs/windows-client.md docs/quick-start.md docs/troubleshooting.md docs/security.md docs/building.md
git commit -m "document Windows GUI parity and update Windows guides"
```

---

## Self-review notes (recorded for executors)

- Spec coverage: Windows manifest+MSI (T1), deps/WireGuard MSI (T2), platform split Linux (T3), Windows platform+parsers (T4), cross-platform DB/apply+ops (T5), cross-platform GUI/main/elevation/legacy removal (T6), repo/CI/bundled removal (T7), docs+VM verification (T8).
- Review Focus tests map: T6 elevation/extra-core compile/VM + tests; T2 MSI hash/install tests; T5 Windows apply/idempotence/migration tests; T4 process/tunnel scoping parser tests + T6 GUI states; T2/T3 offline/fail-fast/process filters; all tasks preserve Linux tests.
- Interfaces: `platform::*` consumed by ops/gui; `throne_db::apply_config`/`apply_wireguard_windows_with_peer`; `deps::msi_*`/`InstallEvent::Installing`; `platform::tunnel_present_for_layout`/`prepare_throne_start`/`RunningProcess`; ensure `render_kernel_config` un-cfg in T4 before Windows platform uses it.
