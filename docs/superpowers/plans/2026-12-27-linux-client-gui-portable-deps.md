# Linux GUI, Portable Dependencies, and In-Place Updates Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the embedded-payload Linux CLI with a small egui panel that downloads verified portable dependencies, applies WireGuard config updates in place without wiping Throne customisations, and launches portable Throne.

**Architecture:** A pinned JSON manifest (embedded, refreshable from the `runtime` GitHub release) drives a dependency store under `$LLG_HOME/deps/<name>/<version>/`. Linux-only modules own dependency installation, portable Throne paths/launch, and transactional SQLite patching via `rusqlite`. `ops.rs` holds shared high-level operations used by both CLI subcommands and the GUI; `main.rs` dispatches no-arg launches to the GUI. Windows code paths remain unchanged.

**Tech Stack:** Rust 2021, `egui`/`eframe`, `rfd` (xdg-desktop-portal), `ureq`, `sha2`, `zip`, `tar`, `flate2`, `serde`, existing `rusqlite` (Linux), `serde_json`, `chrono`. Cargo/Rust are at `$HOME/.cargo/bin`, so prefix commands with `export PATH="$HOME/.cargo/bin:$PATH"`.

**Spec:** `docs/superpowers/specs/2026-12-27-linux-gui-portable-deps-design.md`

## Global Constraints

- Linux x86_64 only for new behavior; the crate must still compile for Windows and Windows behavior/layout stays unchanged.
- GUI compiles into the single binary; no GTK/WebKit runtime dependency (`rfd` must use its `xdg-portal` backend).
- Downloads over HTTPS only; every artifact's SHA-256 is verified against the manifest before use or move into place.
- Secrets stay under `$LLG_HOME` with mode 0600; never log or commit `wireguard.conf`, keys, or generated DBs.
- Keep `LLG_HOME` override; default `$XDG_DATA_HOME/llg` or `$HOME/.local/share/llg`.
- Only GUI and `llg setup` download dependencies; `run` and `extra-core` fail fast with guidance; `status` is read-only.
- LLG never elevates itself or Throne and contains no package-manager code; missing system prerequisites produce plain guidance.
- Legacy Linux scripts and `client/linux/bin` are removed; Windows embedded payloads/scripts stay.
- Run `cargo test --locked` (after committing `Cargo.lock` updates) for every Rust task.

## Review Focus

1. Interrupted download, wrong hash, or corrupt/traversal archive: no half-installed version is recorded, the previous version keeps working, and extraction cannot write outside its temp directory (Task 2).
2. Throne is running while importing config or resetting: the operation refuses with a clear message and changes no files (Task 6).
3. Unusual-but-valid `wireguard.conf` (CRLF, bracketed IPv6 endpoint, no PresharedKey) works, and an invalid import leaves the previous config/DB untouched (Task 6).
4. Manifest fetch fails or serves bad JSON/schema/HTML, or the first component URL fails: embedded manifest remains usable, invalid manifests are rejected, and fallback URLs are tried in order (Tasks 1, 2).
5. Foreign, older-schema, or truncated database: apply fails cleanly without corrupting the file, and reset remains available (Task 4).

## File Structure

- Create `client/runtime-manifest.json` — pinned component manifest (schema 1).
- Create `rust/src/manifest.rs` — manifest types, validation, embedded/remote loading.
- Create `rust/src/deps.rs` — dependency status, download/verify/extract/install/update.
- Create `rust/src/linux.rs` — Linux portable Throne data dir, legacy migration, process check, launch command.
- Create `rust/src/throne_db.rs` — SQLite backup, in-place WireGuard apply, template reset, configured check.
- Create `rust/src/ops.rs` — shared import/reset/start/update/status operations for CLI and GUI.
- Create `rust/src/gui.rs` — egui thin panel, worker events, dispatch of `Action`.
- Modify `rust/src/assets.rs` — add `deps_dir()`, drop Linux embedded payloads/extraction.
- Modify `rust/src/main.rs` — module wiring, Linux dispatch and CLI refactor.
- Modify `rust/src/wgconfig.rs` — keep parsing; add tests for edge cases in Task 6.
- Modify `rust/Cargo.toml` / `rust/Cargo.lock` — new dependencies.
- Modify `.github/workflows/release.yml`, `rust/build.sh`, `VERSIONS.txt`, `CONTRIBUTING.md` — packaging/CI.
- Delete `client/linux/bin/speederv2`, `client/linux/bin/sing-box`, `client/linux/setup-linux.sh`, `client/linux/throne-udpspeeder`.

---

### Task 1: Runtime manifest module

**Files:**
- Create: `client/runtime-manifest.json`
- Create: `rust/src/manifest.rs`
- Modify: `rust/Cargo.toml`, `rust/src/main.rs` (`mod manifest;`)

**Interfaces:**
- Produces:
  ```rust
  pub const REMOTE_MANIFEST_URL: &str =
      "https://github.com/snake-host/llg/releases/download/runtime/runtime-manifest.json";

  #[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
  #[serde(rename_all = "lowercase")]
  pub enum ArchiveKind { Zip, TarGz }

  #[derive(Clone, Debug, serde::Deserialize)]
  pub struct Component {
      pub version: String,
      pub urls: Vec<String>,
      pub sha256: String,
      pub archive: ArchiveKind,
      pub paths: Vec<String>,
  }

  #[derive(Clone, Debug, serde::Deserialize)]
  pub struct Manifest {
      pub schema: u32,
      pub components: std::collections::BTreeMap<String, Component>,
  }

  impl Manifest {
      pub fn parse(text: &str) -> Result<Manifest, String>;
      pub fn embedded() -> Result<Manifest, String>;
      pub fn fetch(url: &str) -> Result<Manifest, String>;
  }
  ```

- [ ] **Step 1: Add manifest file and dependencies**

Add to `rust/Cargo.toml` dependencies: `serde = { version = "1", features = ["derive"] }`, `ureq = "3"`. Create `client/runtime-manifest.json` with schema 1 and components `throne`, `speederv2`, `sing-box`. Use these fields:

```json
{
  "schema": 1,
  "components": {
    "throne": {
      "version": "1.4.6",
      "urls": ["<verified upstream Linux release archive URL; pick latest compatible pinned version if 1.4.6 has no Linux archive>"],
      "sha256": "<64-hex sha256 of that archive>",
      "archive": "zip",
      "paths": ["Throne", "ThroneCore"]
    },
    "speederv2": {
      "version": "20261202.0",
      "urls": ["https://github.com/snake-host/llg/releases/download/runtime/llg-speederv2-linux-x86_64.tar.gz"],
      "sha256": "<64-hex sha256 of built speederv2 tar.gz; release CI refreshes this>",
      "archive": "targz",
      "paths": ["speederv2"]
    },
    "sing-box": {
      "version": "<verified pinned version>",
      "urls": ["<verified upstream Linux amd64 tar.gz URL>"],
      "sha256": "<64-hex sha256 of that archive>",
      "archive": "targz",
      "paths": ["sing-box"]
    }
  }
}
```

Note: `speederv2` is packaged by release CI as `llg-speederv2-linux-x86_64.tar.gz` containing `speederv2` at the archive root; use a 64-hex placeholder only in test strings, never in the checked-in manifest.

- [ ] **Step 2: Write failing tests in `rust/src/manifest.rs`**

Tests:
- `parse_accepts_valid_manifest`: parses a fixture with schema `1`, `speederv2` version `"20261202.0"`, `archive: "targz"`, asserts fields.
- `parse_rejects_bad_schema`: schema `2` returns `Err` mentioning `schema`.
- `parse_rejects_bad_sha256`: 63-char or non-hex hash returns `Err` mentioning `sha256`.
- `parse_rejects_non_https_url`: `http://` URL returns `Err` mentioning `https`.
- `parse_rejects_empty_components`: `components: {}` returns `Err`.
- `parse_rejects_invalid_json`: `"<html>"` returns `Err`.
- `embedded_manifest_parses`: `Manifest::embedded()` succeeds and has keys `throne`, `speederv2`, `sing-box` each with non-empty `paths` and 64-hex `sha256`.
- `fetch_rejects_non_https_url`: `Manifest::fetch("http://example.invalid/m.json")` returns `Err` without network access.

- [ ] **Step 3: Run tests to verify they fail**

Run: `export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test manifest::`
Expected: FAIL (module/functions missing).

- [ ] **Step 4: Implement `manifest.rs`**

Validate after deserializing: schema must equal 1; components non-empty; each component has non-empty `version` and `paths`; every URL starts with `https://`; `sha256` is exactly 64 ASCII hex chars; component name non-empty. `embedded()` uses `include_str!("../../client/runtime-manifest.json")`. `fetch` rejects non-https, performs a ureq GET with a short timeout (e.g., 15s) and a response-size cap (e.g., 256 KiB), then `parse`. Add `mod manifest;` to `main.rs`.

- [ ] **Step 5: Run tests to verify they pass**

Run: `export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test --locked`
Expected: PASS all manifest tests and existing tests.

- [ ] **Step 6: Commit**

```bash
git add client/runtime-manifest.json rust/Cargo.toml rust/Cargo.lock rust/src/manifest.rs rust/src/main.rs
git commit -m "add pinned runtime manifest module"
```

---

### Task 2: Dependency store and installation

**Files:**
- Create: `rust/src/deps.rs`
- Modify: `rust/Cargo.toml` (add `sha2`, `zip`, `tar`, `flate2`; dev-dep `tempfile = "3"`), `rust/src/main.rs` (`mod deps;`)

**Interfaces:**
- Consumes `manifest::{Component, Manifest, ArchiveKind}`, `assets::Layout`.
- Produces:
  ```rust
  #[derive(Clone, Debug, PartialEq, Eq)]
  pub enum InstallEvent {
      Started { component: String },
      Downloading { component: String, downloaded: u64, total: Option<u64> },
      Verifying { component: String },
      Extracting { component: String },
      Done { component: String },
  }

  pub fn deps_root(layout: &Layout) -> std::path::PathBuf;
  pub fn component_dir(layout: &Layout, name: &str, version: &str) -> std::path::PathBuf;
  pub fn installed_version(layout: &Layout, name: &str) -> Option<String>;
  pub fn component_exe(layout: &Layout, name: &str, rel: &str) -> Option<std::path::PathBuf>;
  pub fn verify_sha256(path: &std::path::Path, expected_hex: &str) -> Result<(), String>;
  pub fn extract_archive(archive_path: &std::path::Path, kind: ArchiveKind, dest: &std::path::Path) -> Result<(), String>;
  pub fn try_download(
      urls: &[String],
      dest: &std::path::Path,
      fetch: &mut dyn FnMut(&str, &std::path::Path) -> Result<(), String>,
  ) -> Result<(), String>;
  pub fn install_from_archive(
      layout: &Layout,
      name: &str,
      component: &Component,
      archive_path: &std::path::Path,
      on_event: &mut dyn FnMut(InstallEvent),
  ) -> Result<std::path::PathBuf, String>;
  pub fn ensure_installed_with_fetcher(
      layout: &Layout,
      manifest: &Manifest,
      names: &[&str],
      fetch: &mut dyn FnMut(&Component, &std::path::Path, &mut dyn FnMut(InstallEvent)) -> Result<(), String>,
      on_event: &mut dyn FnMut(InstallEvent),
  ) -> Result<(), String>;
  pub fn ensure_installed(
      layout: &Layout,
      manifest: &Manifest,
      names: &[&str],
      on_event: &mut dyn FnMut(InstallEvent),
  ) -> Result<(), String>;
  pub fn update_installed_with_fetcher(
      layout: &Layout,
      manifest: &Manifest,
      fetch: &mut dyn FnMut(&Component, &std::path::Path, &mut dyn FnMut(InstallEvent)) -> Result<(), String>,
      on_event: &mut dyn FnMut(InstallEvent),
  ) -> Result<Vec<String>, String>;
  pub fn update_installed(
      layout: &Layout,
      manifest: &Manifest,
      on_event: &mut dyn FnMut(InstallEvent),
  ) -> Result<Vec<String>, String>;
  ```
- Installed state file `$LLG_HOME/deps/installed.json`: `{"schema":1,"components":{"<name>":"<version>"}}`. A component is ready only when its recorded version equals the manifest version and every `paths` entry exists as a file inside `component_dir`.
- Production fetch downloads each URL in order to a temp file in the component's temp dir, streaming chunks and emitting `Downloading` events, then `install_from_archive` verifies hash before extraction.

- [ ] **Step 1: Write failing tests in `rust/src/deps.rs`**

Use a temp `Layout::new(tempdir.path().to_path_buf())` and build fixture archives in temp using `tar::Builder` + `GzEncoder` and `zip::ZipWriter`.
Tests:
- `verify_sha256_accepts_and_rejects`: known bytes hash passes; altered expected fails mentioning `sha256`.
- `extract_strips_single_top_dir`: `.tar.gz` with entries `pkg/speederv2` extracts to `dest/speederv2`; `.zip` with `Throne/Throne.exe` extracts to `dest/Throne.exe`.
- `extract_rejects_path_traversal`: entries `../evil` and `/abs/evil` for both zip and targz return `Err` and leave no file outside `dest`.
- `try_download_tries_fallback_and_reports_failure`: first URL closure fails, second writes `ok`; result `Ok` and dest contains `ok`. All-fail returns `Err` containing the last error.
- `install_happy_path_sets_modes_and_state`: install `speederv2` version `1.0` from targz; file is executable (mode `0o755` on unix), `installed_version` is `Some("1.0")`, `component_exe` returns the path, events end with `Done`.
- `install_removes_old_version_only_after_success`: install `1.0`, then `2.0`; `component_dir(...,"1.0")` gone, state is `2.0`; then install archive with wrong hash for `3.0` returns `Err`, `2.0` dir and state remain intact.
- `ensure_skips_ready_component_without_fetching`: pre-install `1.0`, call `ensure_installed_with_fetcher` with a fetcher that panics if called; returns `Ok`.
- `update_returns_only_changed_components`: manifest with two components; one at installed version, one bumped; `update_installed_with_fetcher` fetches only the bumped one and returns only its name.

- [ ] **Step 2: Run tests to verify they fail**

Run: `export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test deps::`
Expected: FAIL (module/functions missing).

- [ ] **Step 3: Implement `deps.rs`**

Implementation requirements:
- Verify SHA-256 by streaming file bytes through `sha2::Sha256`; compare lowercase hex.
- Extraction: reject entries whose path is absolute, contains `..`, or is a symlink/hardlink; strip a common single top-level directory when all entries share one; create parents; write files; `tar`/`zip` errors returned as plain messages.
- `install_from_archive`: verify first; extract into `$LLG_HOME/deps/<name>/.tmp-<version>-<pid>`; chmod each declared `paths` file `0o755`; rename to `component_dir` (remove existing target dir first if same version reinstall); update `installed.json` atomically (temp + rename, mode 0644); only after state update remove other version dirs of that component; emit `Verifying`, `Extracting`, `Done`.
- `ensure_installed_with_fetcher`: for each name, if ready per state+files skip; else create temp file path under `deps/<name>`, call fetcher(component, temp_archive, on_event), then `install_from_archive`, remove temp archive; errors mention component name.
- `update_installed_with_fetcher`: record versions before; run ensure for all manifest component names that are already tracked/needed? Iterate all manifest components; if before version != manifest version, install; return names whose version changed.
- `main` registers `mod deps;`. Add `assets::Layout::deps_dir(&self) -> PathBuf` in `assets.rs` returning `self.home.join("deps")` for `deps_root`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test --locked`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add rust/Cargo.toml rust/Cargo.lock rust/src/deps.rs rust/src/assets.rs rust/src/main.rs
git commit -m "add verified portable dependency store"
```

---

### Task 3: Linux portable Throne paths, migration, launch

**Files:**
- Create: `rust/src/linux.rs`
- Modify: `rust/src/assets.rs` (add `deps_dir` if not already), `rust/src/main.rs` (`#[cfg(target_os = "linux")] mod linux;`)

**Interfaces:**
- Consumes `assets::Layout`.
- Produces (all `#[cfg(target_os = "linux")]`):
  ```rust
  pub fn resolve_data_dir(layout: &Layout, throne_data_env: Option<&str>) -> std::path::PathBuf;
  pub fn default_portable_data_dir(layout: &Layout) -> std::path::PathBuf; // layout.home.join("throne")
  pub fn portable_data_dir(layout: &Layout) -> std::path::PathBuf; // reads THRONE_DATA_DIR via resolve_data_dir
  pub fn legacy_data_dir_from(
      throne_data_env: Option<&str>,
      xdg_config_home: Option<&str>,
      home: Option<&str>,
  ) -> Option<std::path::PathBuf>;
  pub fn legacy_throne_db_path() -> Option<std::path::PathBuf>; // Some only if config/throne.db exists
  pub fn portable_throne_db_path(layout: &Layout) -> std::path::PathBuf; // portable_data_dir(layout).join("config/throne.db")
  pub fn migrate_legacy_db(layout: &Layout, legacy_db: Option<&std::path::Path>) -> Result<bool, String>;
  pub fn throne_running() -> bool;
  pub fn throne_command(layout: &Layout, throne_exe: &std::path::Path) -> std::process::Command;
  pub fn launch_throne(layout: &Layout, throne_exe: &std::path::Path) -> Result<(), String>;
  ```
- Semantics: `THRONE_DATA_DIR` non-empty is the explicit data-dir override (used by both portable path and legacy lookup); otherwise portable data dir is `$LLG_HOME/throne`. `legacy_data_dir_from` falls back to `$XDG_CONFIG_HOME/Throne` then `$HOME/.config/Throne`. `migrate_legacy_db`: if portable db exists or `legacy_db` is `None`/missing → `Ok(false)`; otherwise create parent dirs, copy DB plus `-wal`/`-shm` if present, set DB mode `0o600`, return `Ok(true)`. `portable_throne_db_path` and `migrate_legacy_db` must not read `~/.config/Throne` implicitly except via `legacy_throne_db_path()` (caller passes it), keeping tests hermetic.
- `throne_command`: sets current dir to `throne_exe` parent, stdin/stdout/stderr null, and passes whatever invocation the pinned Throne release supports to use the stable portable data dir from `portable_data_dir(layout)` (verify with `Throne --help`/release docs; if it only supports data next to the executable, pass the supported flag such that config resolves to `portable_data_dir(layout).join("config/throne.db")` — record the verified choice as a comment). `launch_throne` spawns and returns.

- [ ] **Step 1: Write failing tests in `rust/src/linux.rs`**

Tests:
- `resolve_data_dir_prefers_env_override`: `Some("/tmp/x")` → `/tmp/x`; empty/None → `<home>/throne`.
- `legacy_data_dir_precedence`: THRONE_DATA_DIR wins; else XDG_CONFIG_HOME/Throne; else HOME/.config/Throne; returns `None` when all absent.
- `migrate_copies_once_and_preserves_existing`: temp dirs with legacy db containing `"legacy"`; first migrate returns `true` and portable db has content + mode 0600 (on unix); second migrate returns `false` and portable content unchanged even if legacy changed.
- `migrate_ignores_missing_legacy`: `None` or nonexistent path returns `false`, no file created.
- `throne_command_uses_portable_data` : command current_dir equals exe parent; env/args lead to the portable data dir (assert on the exact flag/env added during implementation).

- [ ] **Step 2: Run tests to verify they fail**

Run: `export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test linux::`
Expected: FAIL.

- [ ] **Step 3: Implement `linux.rs`** (move the `/proc` running scan from the old `main.rs` Linux helper; do not remove old functions from `main.rs` until Task 6).

- [ ] **Step 4: Run tests to verify they pass**

Run: `export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test --locked`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add rust/src/linux.rs rust/src/main.rs
git commit -m "add portable Linux Throne paths, migration, and launch"
```

---

### Task 4: In-place Throne database apply, reset, and status

**Files:**
- Create: `rust/src/throne_db.rs`
- Modify: `rust/src/main.rs` (`#[cfg(target_os = "linux")] mod throne_db;`)

**Interfaces:**
- Consumes `wgconfig::WgConfig`, `assets::set_file_mode`.
- Produces (`#[cfg(target_os = "linux")]`):
  ```rust
  pub fn backup_db(db_path: &std::path::Path) -> Result<Option<std::path::PathBuf>, String>;
  pub fn reset_to_template(
      db_path: &std::path::Path,
      template_path: &std::path::Path,
  ) -> Result<Option<std::path::PathBuf>, String>;
  pub fn apply_wireguard(
      db_path: &std::path::Path,
      endpoint_path: &std::path::Path,
      exe_path: &std::path::Path,
      wg: &WgConfig,
      vps_addr: &str,
  ) -> Result<(), String>;
  pub fn is_configured(db_path: &std::path::Path) -> bool;
  ```
- `backup_db`: if db missing return `Ok(None)`; copy to `<db>.backup-<YYYYMMDD-HHMMSS>` (chrono local like existing code) plus `-wal`/`-shm` if present; return backup path. Mode 0600 on copies.
- `reset_to_template`: backup existing DB first (return that backup path if any), remove stale `-wal`/`-shm`, copy template to db path with mode 0600.
- `apply_wireguard`: require DB exists and is valid SQLite. Inside one `IMMEDIATE` transaction:
  - Before backing up or mutating, open/validate SQLite and verify profile `id = 64` exists with `type = 'wireguard'` and there is at least one `type = 'extracore'` profile plus the `settings` table; if not return `Err` containing "Reset to defaults" with no backup and no mutation.
  - Backup DB next (copy db + sidecars; `backup_db`).
  - Update only profile 64's `outbound_json` via `json_set`/replace preserving unrelated keys (`type='wireguard'`, `tag='llg-wg'`, `system=true`, `address=<wg.address JSON array>`, `mtu=<wg.mtu>`, `private_key=<wg.private_key>`, `peers=[{address:"127.0.0.1",port:3333,public_key:<wg.public_key>,preshared_key:<wg.preshared_key>,persistent_keepalive_interval:<wg.keepalive>}]`) and `updated_at = strftime('%s','now')`.
  - Update `extra_core_path` in every `type='extracore'` profile's `outbound_json` to `exe_path` string (matching existing behavior).
  - Upsert/update settings only: `current_group='2'`, `remember_id='15'`, `tun_mode_enabled='true'`, `remote_dns=<wg.choose_doh_resolver()>`, `extra_core_paths=<JSON array [exe_path]>`. Leave every other setting, route profile, route rule, group, and profile untouched.
  - Commit transaction. Only after success write `endpoint.json` (`{"vps_addr":...,"wg_endpoint_host":...,"wg_endpoint_port":...}` pretty JSON + newline) atomically with mode 0600.
- `is_configured`: db is file, profile 64 has non-empty `private_key` and non-empty `peers` array, and `settings.extra_core_paths` is a non-empty JSON array; any error → `false`.

- [ ] **Step 1: Write failing tests in `rust/src/throne_db.rs`**

Use `client/config/throne-template.db` via `Path::new(env!("CARGO_MANIFEST_DIR")).join("../client/config/throne-template.db")`, copied into a temp dir. Build `snapshot()` helpers with `rusqlite` to read profile 64/outbound, settings, route rules.
Tests:
- `apply_patches_wg_fields_and_creates_endpoint`: seed a custom route rule `(route_profile_id=5, rule_order=99, name='Minecraft', process_name_json='["javaw.exe"]', outbound_id=64)` and set `settings.theme='Dark'`; apply fixture WgConfig with address `["10.0.0.2/32"]`, mtu 1400, keys, endpoint `vpn.example.com:51820`; assert profile 64 JSON fields, extracore `extra_core_path`, settings updated values, endpoint.json content and mode 0600, custom rule still present, `theme` still `Dark`, a backup file exists.
- `apply_updates_only_changed_values`: second apply with new private/preshared keys changes those in profile 64 and endpoint port, custom rule remains.
- `apply_rejects_foreign_db`: remove profile 64 or use a DB without `profiles` table → `Err` mentioning "Reset to defaults"; file bytes/content unchanged and no backup file created.
- `apply_rejects_corrupt_file`: non-SQLite text file → `Err`, file content unchanged.
- `is_configured_detects_applied_vs_template`: false on fresh template copy; true after apply.
- `reset_backs_up_and_restores_template`: apply/seed custom rule; reset returns backup path whose DB still contains the custom rule; restored DB has template values (no custom rule) and no stale wal/shm.

- [ ] **Step 2: Run tests to verify they fail**

Run: `export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test throne_db::`
Expected: FAIL.

- [ ] **Step 3: Implement `throne_db.rs`** using `rusqlite` (already a Linux dependency), `serde_json::json!`, `assets::set_file_mode`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test --locked`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add rust/src/throne_db.rs rust/src/main.rs
git commit -m "add in-place Throne config apply, reset, and status"
```

---

### Task 5: GUI shell and Linux no-arg dispatch

**Files:**
- Create: `rust/src/gui.rs`
- Modify: `rust/Cargo.toml` (add `eframe`, `egui`, `rfd` with xdg-portal backend and no GTK feature), `rust/src/main.rs`.

**Interfaces:**
- Consumes `assets::Layout`.
- Produces (`#[cfg(target_os = "linux")]`):
  ```rust
  pub fn require_display(display: Option<&str>, wayland: Option<&str>) -> Result<(), String>;
  pub fn run(layout: Layout) -> Result<(), String>;
  ```
- `require_display`: `Ok(())` if either var is `Some` and non-empty; otherwise `Err("No graphical session detected. Use `llg setup` then `llg run` in a terminal, or run the LLG app from your desktop.")`.
- `run`: call `require_display` with `DISPLAY`/`WAYLAND_DISPLAY` env; then launch `eframe::run_native` with a window titled `LossLessGaming` containing a thin panel skeleton (heading, placeholder sections "Dependencies", "WireGuard", "Throne", error/message line) and `ctx.request_repaint_after(Duration::from_millis(200))` in `update`.
- `main.rs`: for empty args on Linux, ensure config assets extracted (`assets::ensure_extracted` as it exists now) and call `gui::run(layout)`; Windows keeps old `auto_run`. First-run setup is now user-driven in the GUI, so remove the silent `setup_client` call from the Linux no-arg path.

- [ ] **Step 1: Write failing test in `rust/src/gui.rs`**

`require_display_guides_to_cli_when_headless`: `(None, None)` and `(Some(""), Some(" "))` return `Err` containing "`llg setup`" and "`llg run`"; `(Some(":0"), None)` and `(None, Some("wayland-0"))` return `Ok(())`.

- [ ] **Step 2: Run test to verify it fails**

Run: `export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test gui::`
Expected: FAIL.

- [ ] **Step 3: Implement shell + dispatch**

Use `rfd` without GTK: configure its `xdg-portal` feature (e.g., `default-features = false, features = ["xdg-portal"]`; add whatever async runtime feature `rfd` requires if its sync API needs one, keeping no GTK/WebKit link). File dialog wiring comes in Task 7. Add `#[cfg(target_os = "linux")] mod gui;` and the dispatch arm in `main.rs`.

- [ ] **Step 4: Run tests and check GUI compiles**

Run: `export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test --locked && cargo check --locked`
Expected: PASS. Ensure `ldd target/debug/llg | grep -iE 'gtk|webkit'` prints nothing.

- [ ] **Step 5: Commit**

```bash
git add rust/Cargo.toml rust/Cargo.lock rust/src/gui.rs rust/src/main.rs
git commit -m "add egui shell and Linux no-arg GUI dispatch"
```

---

### Task 6: Shared operations and Linux CLI refactor

**Files:**
- Create: `rust/src/ops.rs`
- Modify: `rust/src/assets.rs`, `rust/src/main.rs`, `rust/src/wgconfig.rs` (tests only)

**Interfaces:**
- Consumes manifest, deps, linux, throne_db, wgconfig, assets.
- Produces (`#[cfg(target_os = "linux")]`):
  ```rust
  pub struct ApplyOutcome {
      pub wg: wgconfig::WgConfig,
      pub vps_addr: String,
  }

  pub fn ensure_throne_closed(running: bool) -> Result<(), String>;
  pub fn import_wireguard_config(layout: &Layout, source: &std::path::Path) -> Result<ApplyOutcome, String>;
  pub fn reset_to_defaults(layout: &Layout) -> Result<Option<std::path::PathBuf>, String>;
  pub fn start_throne(layout: &Layout, manifest: &manifest::Manifest) -> Result<(), String>;
  pub fn ensure_deps_installed(
      layout: &Layout,
      manifest: &manifest::Manifest,
      on_event: &mut dyn FnMut(deps::InstallEvent),
  ) -> Result<(), String>;
  pub fn update_dependencies(
      layout: &Layout,
      manifest: &manifest::Manifest,
      on_event: &mut dyn FnMut(deps::InstallEvent),
  ) -> Result<Vec<String>, String>;
  pub fn config_summary(layout: &Layout) -> Option<wgconfig::WgConfig>;
  ```
- `ensure_throne_closed(true)` returns `Err("Throne is running. Close it completely, then try again.")`; false → `Ok`.
- `import_wireguard_config`: parse+validate source first (no writes on parse error); `ensure_throne_closed(linux::throne_running())`; copy source to `layout.wireguard_conf()` (mode 0600) and to binary sidecar as existing code does when writable (best-effort, secret mode); ensure config assets/template extracted; ensure portable data dir; if portable db missing, migrate legacy db if present via `linux::migrate_legacy_db(layout, linux::legacy_throne_db_path().as_deref())`, then if still missing create from template via `throne_db::reset_to_template` (returns None); call `throne_db::apply_wireguard(&db, &layout.endpoint_json(), &layout.self_exe, &wg, &vps_addr)` where `vps_addr = wg.resolve_vps_addr()`. `apply_wireguard` creates its own backup; return `ApplyOutcome { wg, vps_addr }`.
- `reset_to_defaults`: refuse if Throne running; `reset_to_template` on portable db; then if saved `layout.wireguard_conf()` exists, parse + `apply_wireguard` again so LLG stays usable (errors from saved config surfaced); return backup path.
- `start_throne`: require all deps ready (`deps::ensure_installed` must NOT be called; check ready via state/paths; missing → error "Dependencies are not installed. Run `llg setup` or use the LLG app's setup/update button first."), require `throne_db::is_configured(portable_db)`, resolve throne exe via `deps::component_exe(layout, "throne", "<path from manifest component.paths that is the Throne launcher>")` using manifest path list; spawn via `linux::launch_throne`.
- `ensure_deps_installed`: call `deps::ensure_installed` for `["throne", "speederv2", "sing-box"]`.
- `update_dependencies`: call `deps::update_installed`.
- `assets.rs`: delete `LINUX_SPEEDERV2`/`LINUX_SING_BOX` consts and Linux extraction block; keep config assets + Windows extraction; add `deps_dir()`. Remove `extra_core_binaries` if only Windows uses it (replace Windows call with explicit bin paths).
- `main.rs` Linux:
  - Remove old Linux helpers superseded by new modules (`throne_data_dir_linux`, `throne_db_path_linux`, old `setup_linux` wipe/apply, `throne_running_linux`, `sqlite_*_linux`).
  - `setup`: keep wg arg parsing; migrate/create/apply like `import_wireguard_config` but also install all three deps first with progress printed to stdout (`Started`/`Downloading`/`Done` lines); if existing DB has foreign schema, return error telling user to open the GUI and Reset to defaults; print summary (paths, versions, endpoint, next step: run `llg` or `llg run`).
  - `status`: read-only — do not call `assets::ensure_extracted`; print LLG version, deps root, installed vs manifest versions, config path/summary, portable db configured state, Throne running; never create files/dirs.
  - `run`: fail fast if deps not ready or db not configured; then `ops::start_throne`.
  - `extra-core`/tier args: resolve `speederv2`/`sing-box` via `deps::component_exe`; missing → error "missing speederv2/sing-box; run `llg setup` or open the LLG app"; keep process supervision logic unchanged; never download.
- `wgconfig.rs` tests: bracketed IPv6 endpoint `[2001:db8::1]:51820` parses host/port; CRLF config parses; missing `PresharedKey` yields empty string; config missing required field names the field.

- [ ] **Step 1: Write failing tests**

In `ops.rs`:
- `ensure_throne_closed_refuses_running_message`.
- `import_valid_config_creates_db_and_preserves_customisations`: temp `LLG_HOME` layout; copy template to portable db; seed custom rule; write valid conf (IPv6 endpoint/CRLF/no PSK); `import_wireguard_config` returns outcome; portable db configured; custom rule survives; saved conf exists mode 0600.
- `import_invalid_config_changes_nothing`: existing saved conf + db snapshot; import a conf missing PrivateKey → `Err` naming `PrivateKey`; saved conf bytes and DB bytes unchanged.
- `reset_restores_template_and_reapplies_saved_config`: after valid import + seeded rule, reset; custom rule gone; db configured again.
- `update_dependencies_reports_changes`: use local fixture archives via injected fetcher? `update_dependencies` calls real network; instead verify via `deps::update_installed_with_fetcher` already covered; add ops test only that `update_dependencies` delegates by using ready layout? Skip network; keep ops tests to local operations above.

In `wgconfig.rs`: four edge-case tests listed above.

- [ ] **Step 2: Run tests to verify they fail**

Run: `export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test ops:: wgconfig::`
Expected: FAIL.

- [ ] **Step 3: Implement `ops.rs`, refactor `assets.rs` and `main.rs` Linux paths**

Keep Windows `setup_windows`/`run_windows` and `win` module compiling (`#[cfg(target_os = "windows")]`). Verify with Windows target check if toolchain available: `cargo xwin check --target x86_64-pc-windows-msvc` (best effort; do not break `#[cfg]` gates).

- [ ] **Step 4: Run tests and CLI smoke checks**

Run:
```bash
export PATH="$HOME/.cargo/bin:$PATH"
cd rust && cargo test --locked
TMP=$(mktemp -d)
LLG_HOME="$TMP/home" ./target/debug/llg status
test ! -e "$TMP/home"   # status is read-only
LLG_HOME="$TMP/home" ./target/debug/llg run
test ! -e "$TMP/home"   # run fails fast without downloading or configuring
```
Expected: tests PASS; status prints a summary and creates nothing; `run` exits non-zero with guidance to run setup/open the GUI and creates nothing.

- [ ] **Step 5: Commit**

```bash
git add rust/src/ops.rs rust/src/assets.rs rust/src/main.rs rust/src/wgconfig.rs
git commit -m "refactor Linux CLI onto shared portable operations"
```

---

### Task 7: GUI actions — setup/update, start Throne, import/reset, status

**Files:**
- Modify: `rust/src/gui.rs`

**Interfaces:**
- Consumes `ops::*`, `deps::{ensure_installed, InstallEvent}`, `manifest::Manifest`, `linux::throne_running`.
- Produces:
  ```rust
  #[derive(Clone, Debug)]
  pub enum Action {
      InstallMissing,
      UpdateDependencies,
      StartThrone,
      ImportConfig(std::path::PathBuf),
      ResetToDefaults,
  }

  #[derive(Clone, Debug, PartialEq, Eq)]
  pub enum UiEvent {
      Install(deps::InstallEvent),
      Finished(ActionOutcome),
      Failed(String),
  }

  #[derive(Clone, Debug, PartialEq, Eq)]
  pub enum ActionOutcome {
      DepsInstalled,
      DepsUpdated(Vec<String>),
      ThroneStarted,
      ConfigImported,
      ResetDone,
  }

  pub fn run_action(
      action: Action,
      layout: &Layout,
      manifest: &manifest::Manifest,
      emit: &mut dyn FnMut(UiEvent),
  ) -> Result<ActionOutcome, String>;
  ```
- `run_action` executes synchronously on a spawned worker thread by the GUI, emitting only `UiEvent::Install` progress; the worker thread wraps its result and sends `Finished(outcome)` or `Failed(message)`. Actions:
  - `InstallMissing`: `ops::ensure_deps_installed(layout, manifest, &mut |e| emit(UiEvent::Install(e)))` → `DepsInstalled`.
  - `UpdateDependencies`: fetch `Manifest::fetch(manifest::REMOTE_MANIFEST_URL)`; on fetch/parse error return `Err("Could not check for updates: <err>. Installed components are unchanged.")`; on success call `ops::update_dependencies(layout, &remote_manifest, &mut |e| emit(UiEvent::Install(e)))` → `DepsUpdated(changed)`.
  - `StartThrone`: `ops::start_throne` → `ThroneStarted`.
  - `ImportConfig(path)`: `ops::import_wireguard_config` → `ConfigImported`.
  - `ResetToDefaults`: `ops::reset_to_defaults` → `ResetDone`.
- GUI state in `LlgApp`: `layout`, `manifest`, cached `Vec<DepRow>` (`name`, installed version, target version, ready), `Option<ConfigSummary>` from `ops::config_summary`, `db_configured`, `throne_running`, `busy: bool`, `message: Option<String>`, `error: Option<String>`, `pending_reset_confirmation: bool`, `worker_rx: Option<mpsc::Receiver<UiEvent>>`. `refresh()` recomputes cached state from disk.
- Rendering:
  - "Set up LLG" button when any dep missing → spawn worker running `Action::InstallMissing`; "Check for updates" → spawn worker running `Action::UpdateDependencies`; show per-component progress/status text from `UiEvent::Install`.
  - "Import wireguard.conf..." opens `rfd::FileDialog::new().add_filter("WireGuard", &["conf"]).pick_file()`; if chosen serialize action on worker. Show current config summary (addresses, endpoint, VPS) or "No WireGuard config imported yet".
  - "Start Throne" button (disabled while busy or deps missing; if missing shows inline hint); after success show "Throne started".
  - "Reset to defaults" button opens a confirmation modal ("This restores default Throne settings and routing. A backup is created first. Your WireGuard config is kept.") with Cancel/Reset; confirm spawns `ResetToDefaults`.
  - Poll `worker_rx` each frame; update progress/message/error, refresh on terminal events; keep `request_repaint_after(100ms)` while busy.
- Plain-language error wording; no secrets in messages (show config summary without private key).

- [ ] **Step 1: Write failing test in `rust/src/gui.rs`**

`run_action_import_config_emits_finished`: temp `LLG_HOME` layout with template copied to portable DB; write a valid temp `wireguard.conf`; call `run_action(Action::ImportConfig(path), &layout, &embedded_manifest, &mut |e| events.push(e))`; assert `Ok(ActionOutcome::ConfigImported)` and `throne_db::is_configured` true (events may be empty). Also `run_action_start_throne_fails_without_deps`: fresh temp layout → Err message mentions setup/update.

- [ ] **Step 2: Run tests to verify they fail**

Run: `export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test gui::`
Expected: FAIL.

- [ ] **Step 3: Implement actions, worker thread, UI sections**

File picker via `rfd` xdg-portal; do not block UI thread on network/disk: spawn `std::thread::spawn` moving cloned `layout`/`manifest`, send `UiEvent` through `mpsc::channel`. Ensure worker owns layout clone (Layout is Clone).

- [ ] **Step 4: Run tests and manual smoke check**

Run: `export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test --locked`
Manual smoke checklist (run on a machine with a display, using a temporary `LLG_HOME` and real network):
1. `LLG_HOME=/tmp/llg-smoke target/debug/llg` opens the LossLessGaming window with all dependencies listed as missing.
2. "Set up LLG" downloads and installs, shows progress, ends with all dependencies ready.
3. Import a `wireguard.conf`; summary appears; importing again with changed keys succeeds.
4. "Start Throne" launches the downloaded Throne from `$LLG_HOME/deps/throne/...`.
5. "Reset to defaults" asks for confirmation, backs up, keeps WireGuard config.

- [ ] **Step 5: Commit**

```bash
git add rust/src/ops.rs rust/src/gui.rs
git commit -m "add GUI setup, update, config import, reset, and start actions"
```

---

### Task 8: Packaging cleanup and release CI

**Files:**
- Modify: `.github/workflows/release.yml`, `VERSIONS.txt`, `CONTRIBUTING.md`
- Delete: `client/linux/bin/speederv2`, `client/linux/bin/sing-box`, `client/linux/setup-linux.sh`, `client/linux/throne-udpspeeder`
- Check/modify: `rust/build.sh` if needed (it should now produce a small Linux binary).

- [ ] **Step 1: Remove legacy Linux payloads and scripts**

```bash
git rm client/linux/bin/speederv2 client/linux/bin/sing-box client/linux/setup-linux.sh client/linux/throne-udpspeeder
```
Remove the corresponding Linux lines from `VERSIONS.txt` (keep template DB and Windows payload hashes). Remove validation commands referencing removed scripts from `.github/workflows/release.yml` and `CONTRIBUTING.md` (keep server script checks and `bash -n rust/build.sh server/vps-start.sh ...`).

- [ ] **Step 2: Update release workflow**

In `.github/workflows/release.yml`:
- Keep the `check` job testing `cargo check --locked` / `cargo test --locked` and remaining shell/python syntax checks.
- In the tag release job, before building LLG:
  1. Build `speederv2` from `server/LossLessGaming/udpspeeder/udpspeeder-20261202.0.tar.gz` following the Dockerfile recipe (extract with `--strip-components=1`, `touch git_version`, write `git_version.h` with version `20261202.0`, `sed -i 's/-ggdb//' makefile`, `sed -i 's/-static//' makefile`, `make`, install `speederv2`), package `dist/llg-speederv2-linux-x86_64` as a `.tar.gz` containing `speederv2` at archive root, and compute its SHA-256.
  2. Patch `client/runtime-manifest.json` `components.speederv2.sha256` with that hash (python3 one-liner) before `./rust/build.sh` so the embedded manifest matches.
  3. Upload `dist/llg-speederv2-linux-x86_64.tar.gz` and `client/runtime-manifest.json` to a rolling release tag `runtime` (create/update it, e.g. with `gh release upload` after `gh release view`/`create`, or a second release action with `tag_name: runtime`), so the URLs in the manifest and `REMOTE_MANIFEST_URL` resolve.
  4. Upload the LLG binaries, `SHA256SUMS`, `dist/README.md`, `VERSIONS.txt` to the version tag release as before.
- Note: the checked-in manifest URL must point to `runtime` tag assets; `speederv2` URL is `https://github.com/snake-host/llg/releases/download/runtime/llg-speederv2-linux-x86_64.tar.gz`.

- [ ] **Step 3: Verify packaging checks**

Run:
```bash
bash -n rust/build.sh server/vps-start.sh server/LossLessGaming/udpspeeder/container-start.sh server/LossLessGaming/wg-easy/entrypoint.sh
! grep -rn "include_bytes.*client/linux" rust/src
python3 -c "import json; json.load(open('client/runtime-manifest.json'))"
export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test --locked
```
Expected: all exit 0 / no matches; tests PASS.

- [ ] **Step 4: Commit**

```bash
git add .github/workflows/release.yml VERSIONS.txt CONTRIBUTING.md rust/build.sh
git commit -m "publish runtime dependencies separately and drop legacy Linux bundle"
```

---

## Self-review notes (recorded for executors)

- Spec coverage: manifest + portable deps (Tasks 1–2), portable Throne + migration (Task 3), in-place apply/reset/status (Task 4), thin GUI + headless handling (Tasks 5, 7), CLI sharing/fail-fast/read-only status (Task 6), legacy removal + release assets (Task 8). Docs are in the separate docs plan.
- Review Focus tests are placed in Tasks 1, 2, 4, and 6 as named above.
- Interfaces use consistent names: `Layout`, `Manifest`, `Component`, `ArchiveKind`, `InstallEvent`, `Action`, `UiEvent`, `ActionOutcome`; `ops::ensure_deps_installed` is defined in Task 6 before Task 7 consumes it; `run_action` emits only `Install` events while the GUI worker emits `Finished`/`Failed`.
