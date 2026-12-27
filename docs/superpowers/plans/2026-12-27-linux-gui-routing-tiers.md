# Linux GUI App Routing and Tier Selection Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add a Throne-style Applications manager (running-process picker + browse executable + add/remove) and Client/Server tier dropdowns with auto-start to the Linux LLG GUI.

**Architecture:** Extend `throne_db.rs` with transactional, backed-up CRUD for LLG app rules (`route_rules` profile 5/outbound 64) and tier selection (`settings` current_group/remember_id/remember_enable + finding the matching group/profile rows); expose Throne-closed-guarded wrappers in `ops.rs`; add `/proc` process discovery in `linux.rs`; wire worker actions, modal picker, dropdowns, and cached state into `gui.rs`. Docs are updated in the final task and auto-start is validated against portable Throne 1.4.7.

**Tech Stack:** Rust 2021, existing `rusqlite`, `serde_json`, `eframe`/`egui`, `rfd` (xdg-portal), `tempfile` dev-dep. Cargo/Rust are at `$HOME/.cargo/bin`, prefix commands with `export PATH="$HOME/.cargo/bin:$PATH"`.

**Spec:** `docs/superpowers/specs/2026-12-27-linux-gui-app-routing-design.md`

## Global Constraints

- Linux x86_64 GUI only for this feature; Windows code paths must keep compiling and behave unchanged.
- LLG-managed app rules are only rows in `route_rules` with `route_profile_id = 5`, `outbound_id = 64`, and non-empty `process_name_json` or `process_path_json`; non-app/other-profile rules remain untouched.
- New app rules: `type = 0`, `name = app name`, `outbound_id = 64`, single-element JSON array in `process_name_json` or `process_path_json`; `rule_order = MAX(rule_order) + 1` within profile 5.
- Tier mapping: group `Server T{n}` (template id `n + 1`) and profile in that group with `extra_core_args = "C{c} T{n}"`; valid `c` and `n` are `0..=7`; selecting writes `current_group`, `remember_id`, `remember_enable = 'true'`.
- `apply_wireguard` also sets `remember_enable = 'true'`.
- Mutations validate DB shape/integrity first, create a timestamped `0600` backup, run in one `IMMEDIATE` transaction, and leave the DB untouched on error. Reads use a temp copy including `-wal`/`-shm` and never create sidecars in the real directory.
- Require Throne closed for LLG's portable data dir (`linux::throne_running_for_layout(layout)`) for app/tier changes; errors say "Throne is running. Close it completely, then try again."; GUI disables controls with a plain hint.
- Running-process scan reads `/proc` directly: numeric PID dirs, `comm` + `readlink exe`, skip unreadable/missing, skip system helper prefixes (`/usr/lib/`, `/usr/lib64/`, `/usr/libexec/`, `/usr/sbin/`, `/sbin/`, `/lib/`, `/lib64/`), keep `/usr/bin` etc., dedupe by `(name, path)`, sort case-insensitively by name then path.
- No secrets in messages/logs; no Throne UI required; no elevation/package-manager code. Run `cargo test --locked` for every Rust task.

## Review Focus

1. Throne running while add/remove/set-tier runs: refuses with "Throne is running. Close it completely, then try again." and changes no files/backup; GUI shows hint and disables controls (Tasks 1, 2, 4).
2. Duplicate/empty/malformed app input: duplicate program-name or exact-path values and empty name/value rejected without mutation; malformed/empty existing rule JSON ignored; non-app rules in profile 5 or other profiles preserved; remove deletes only the targeted LLG app rule (Task 1).
3. Tier edge cases: out-of-range C/T, missing `Server Tn` group/profile, DB pointing at `WireGuard backend`/invalid `remember_id`: get returns `None`, set fails with Reset hint leaving DB unchanged; WAL read-only side effects absent (Task 2).
4. `/proc` scan robustness: non-numeric/missing entries, unreadable links, system helper paths, duplicates/threads, long/empty names: no panics, stable sorted/deduped list (Task 3).
5. Missing/foreign/corrupt DB or not-yet-configured GUI: list/get return empty/`None`; controls disabled with hint; mutations reject with "Reset to defaults" and no backup/mutation (Tasks 1, 2, 4).
6. Auto-start integration: after selecting a tier, launching Throne opens `Server Ty` and automatically starts `Cx-Sy` with TUN mode; Stop still works; no hang or double-start (Task 5).

## File Structure

- `rust/src/throne_db.rs` — add shared DB read/validation helpers, app-rule CRUD, tier get/set, `remember_enable` in apply.
- `rust/src/ops.rs` — Throne-closed wrappers (`list/add/remove_routed_app`, `get/set_tier_selection`) + test-injected variants.
- `rust/src/linux.rs` — `RunningProcess`, `/proc` scan (`running_processes`, `collect_processes_from`), `app_name_from_path`.
- `rust/src/gui.rs` — worker actions/outcomes, cached apps/tier/process/dialog state, Routing tier section, Applications section, Add application modal.
- `README.md`, `dist/README.md`, `docs/quick-start.md`, `docs/linux-client.md`, `docs/fec-tiers.md`, `docs/troubleshooting.md` — feature documentation.

---

### Task 1: App routing DB operations and ops wrappers

**Files:**
- Modify: `rust/src/throne_db.rs` (types, helpers, CRUD, tests)
- Modify: `rust/src/ops.rs` (wrappers + tests)

**Interfaces:**
- Consumes existing `backup_db`, `open`/`Connection`, `validate_expected_db`, temp-copy read logic from `is_configured`.
- Produces in `throne_db.rs`:
  ```rust
  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  pub enum AppMatchKind { ProgramName, ExactPath }

  #[derive(Clone, Debug, PartialEq, Eq)]
  pub struct RoutedApp {
      pub rule_order: i64,
      pub name: String,
      pub kind: AppMatchKind,
      pub value: String,
  }

  pub fn list_routed_apps(db_path: &Path) -> Result<Vec<RoutedApp>, String>;
  pub fn add_routed_app(db_path: &Path, name: &str, kind: AppMatchKind, value: &str) -> Result<(), String>;
  pub fn remove_routed_app(db_path: &Path, rule_order: i64) -> Result<(), String>;
  ```
- Produces in `ops.rs`:
  ```rust
  pub fn list_routed_apps(layout: &Layout) -> Result<Vec<throne_db::RoutedApp>, String>;
  pub fn add_routed_app(layout: &Layout, name: &str, kind: AppMatchKind, value: &str) -> Result<(), String>;
  pub(crate) fn add_routed_app_with_running(layout: &Layout, name: &str, kind: AppMatchKind, value: &str, throne_running: bool) -> Result<(), String>;
  pub fn remove_routed_app(layout: &Layout, rule_order: i64) -> Result<(), String>;
  pub(crate) fn remove_routed_app_with_running(layout: &Layout, rule_order: i64, throne_running: bool) -> Result<(), String>;
  ```
- Behavior:
  - Private `with_db_copy<T>(db_path: &Path, f: impl FnOnce(&Path) -> Result<T, String>) -> Result<T, String>` copies db + sidecars to a unique temp dir, runs `f`, cleans up; `is_configured` uses it; `list_routed_apps` uses it (missing DB → `Err("Throne database not found: ...")`).
  - Private `open_valid_db(db_path) -> Result<Connection, String>` opens DB, runs `PRAGMA integrity_check`, `validate_expected_db`, and verifies `route_rules`/`route_profiles` tables exist and `route_profiles` has id 5; errors mention "use Reset to defaults." `apply_wireguard` reuses it.
  - `list_routed_apps` queries `route_profile_id = 5`, `outbound_id = 64`, non-empty `process_name_json`/`process_path_json`, ordered by `rule_order`; parses JSON string arrays; prefers `process_name_json` if non-empty (kind `ProgramName`), else `process_path_json` (`ExactPath`); joins multiple values with `", "`; skips rows with empty/unparseable JSON instead of failing.
  - `add_routed_app`: trim name/value, reject empty name/value (`"application name cannot be empty"` / `"application match value cannot be empty"`); validate DB; reject duplicate same kind+value with `"That application is already routed."`; `backup_db`; `IMMEDIATE` transaction; `INSERT INTO route_rules (route_profile_id, rule_order, name, type, process_name_json | process_path_json, outbound_id) VALUES (5, ?order, ?name, 0, ?json_single, 64)` where order is `SELECT COALESCE(MAX(rule_order), -1) + 1 FROM route_rules WHERE route_profile_id = 5`; commit.
  - `remove_routed_app`: validate DB; verify a row matches `route_profile_id = 5 AND rule_order = ? AND outbound_id = 64` and has non-empty process_name/process_path JSON (else `Err("Routed application rule not found (order {rule_order})")`) before backup; backup; `IMMEDIATE` transaction `DELETE ... WHERE route_profile_id = 5 AND rule_order = ? AND outbound_id = 64`; assert one row deleted; commit.
  - Ops wrappers: `ensure_throne_closed(running)?`; `list_routed_apps` returns `Ok(Vec::new())` if portable DB missing; add/remove use portable DB path, errors if DB missing; `_with_running` variants take injected bool.

- [ ] **Step 1: Write failing tests in `throne_db.rs` and `ops.rs`**

Use temp template copies. Add tests:
- `list_routed_apps_lists_defaults`: returns `[CS2 ProgramName "cs2" order 0, Firefox ProgramName "firefox" order 1]`.
- `list_skips_empty_or_malformed_json_rules`: seed profile 5/outbound 64 rows with `process_name_json = 'not-json'`, `process_name_json = '[]'`, and empty `process_path_json = '[]'`; list still returns exactly the two defaults; add/remove still works alongside them.
- `add_routed_app_program_name`: add `("Dota 2", ProgramName, "dota2")`; list includes it at `rule_order = 2`; DB row has `outbound_id = 64`, `process_name_json == "[\"dota2\"]"`, `process_path_json` empty/null, `type = 0`, and backup file count increased.
- `add_routed_app_exact_path`: add `("My App", ExactPath, "/opt/My App/run")`; row has `process_path_json == "[\"/opt/My App/run\"]"`, `process_name_json` null/empty; listed with kind `ExactPath`.
- `app_routing_preserves_custom_rules_and_other_profiles`: seed a domain rule in profile 5 (`rule_order 50, name 'Custom', domain_json '["example.com"]', outbound_id 64`) and a process rule in profile 1; add/remove app; both custom rows still exist.
- `add_rejects_duplicates_and_invalid_input`: duplicate `ProgramName "cs2"` → Err contains "already routed"; after adding ExactPath, duplicate path → Err; empty name and empty value → Err; DB bytes and backup count unchanged for these rejections.
- `remove_deletes_only_target_and_errors_when_missing`: remove order 0; list is only Firefox; backup created; remove order 99 → Err contains "not found", DB bytes/backups unchanged.
- `list_and_mutate_reject_foreign_or_corrupt_db`: DB with no profile 5/route_profiles or corrupt file → Err contains "Reset to defaults" (or DB not found for missing); bytes unchanged, no backup.
- `list_routed_apps_wal_readonly`: WAL-mode DB copy; snapshot directory names before/after `list_routed_apps`; unchanged.
- Ops tests: `list_routed_apps_missing_db_is_empty`; `app_routing_ops_flow_requires_throne_closed` (temp layout with template copied to portable db; `add_routed_app_with_running(..., true)` → Err exact running message and DB unchanged; with `false`: add, list includes, remove, list back to defaults) and `add_routed_app_missing_db_errors`.

- [ ] **Step 2: Run tests to verify they fail**

Run: `export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test routed_app`
Expected: FAIL (types/functions missing).

- [ ] **Step 3: Implement helpers, CRUD, and wrappers per Interfaces**

Keep `apply_wireguard` passing existing tests; preserve error text "use Reset to defaults.".

- [ ] **Step 4: Run tests to verify they pass**

Run: `export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test --locked`
Expected: PASS all existing + new tests.

- [ ] **Step 5: Commit**

```bash
git add rust/src/throne_db.rs rust/src/ops.rs
git commit -m "add transactional LLG app routing DB operations"
```

---

### Task 2: Tier selection DB operations, auto-start setting, and ops wrappers

**Files:**
- Modify: `rust/src/throne_db.rs` (types, get/set, apply setting, tests)
- Modify: `rust/src/ops.rs` (wrappers + tests)

**Interfaces:**
- Consumes `with_db_copy`, `open_valid_db`, `backup_db` from Task 1.
- Produces in `throne_db.rs`:
  ```rust
  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  pub struct TierSelection {
      pub client: u8, // C0..C7 (upload)
      pub server: u8, // T0..T7 (download, Server Tn group id n+1)
  }

  pub fn get_tier_selection(db_path: &Path) -> Result<Option<TierSelection>, String>;
  pub fn set_tier_selection(db_path: &Path, selection: TierSelection) -> Result<(), String>;
  ```
- Produces in `ops.rs`:
  ```rust
  pub fn get_tier_selection(layout: &Layout) -> Result<Option<throne_db::TierSelection>, String>;
  pub fn set_tier_selection(layout: &Layout, selection: TierSelection) -> Result<(), String>;
  pub(crate) fn set_tier_selection_with_running(layout: &Layout, selection: TierSelection, throne_running: bool) -> Result<(), String>;
  ```
- Behavior:
  - `apply_wireguard` settings upserts add `("remember_enable", "true")` alongside existing keys.
  - `get_tier_selection`: `with_db_copy`; read `settings.current_group`, `settings.remember_id`; if missing/not integers return `Ok(None)`; look up `groups.name` for current_group → must be `"Server T{n}"` with n 0..=7; look up `profiles.outbound_json` for remember_id → parse JSON, `extra_core_args` must match `"C{c} T{n}"` with c 0..=7 and same n; return `Some(TierSelection{client:c, server:n})`; any mismatch/invalid → `Ok(None)`. DB missing/corrupt → `Err`.
  - `set_tier_selection`: reject `client > 7 || server > 7` with `"Tier values must be between 0 and 7"`; `open_valid_db`; find group `SELECT id FROM groups WHERE name = ?1` for `Server T{server}` (missing → Err mentioning "use Reset to defaults."); find profile `SELECT id FROM profiles WHERE gid = ?1 AND type = 'extracore' AND json_extract(outbound_json, '$.extra_core_args') = ?2` for `C{client} T{server}` (missing → Err mentioning "use Reset to defaults."); `backup_db`; `IMMEDIATE` transaction upsert settings `current_group = group_id.to_string()`, `remember_id = profile_id.to_string()`, `remember_enable = "true"`; commit.
  - Ops: `get_tier_selection` returns `Ok(None)` if portable DB missing; `set_tier_selection` wrapper calls `ensure_throne_closed(linux::throne_running_for_layout(layout))?` via `_with_running` variant; if DB missing, `set_tier_selection` / injected variant error from DB.

- [ ] **Step 1: Write failing tests in `throne_db.rs` and `ops.rs`**

- `apply_wireguard_sets_remember_enable`: extend `apply_patches_wg_fields_and_creates_endpoint` assertion `setting(&db, "remember_enable") == "true"`.
- `get_tier_selection_defaults_and_values`: fresh template → `get_tier_selection` `Ok(None)`; after `apply_wireguard` → `Some(TierSelection{client:0, server:1})`; after `set_tier_selection(TierSelection{client:3, server:5})` → `Some(3,5)`.
- `set_tier_selection_updates_settings_and_backup`: from template, set `{3,5}`; `current_group == "6"` (query group id for Server T5 and compare), `remember_id` equals the queried profile id for `C3 T5`, `remember_enable == "true"`; backup created; route rules/other settings preserved (`theme` seeded `'Dark'`).
- `set_tier_selection_rejects_out_of_range_and_missing_rows`: `{8,0}` and `{0,8}` Err; delete group/rename `Server T7` or delete profile C3-S5 in temp DB → setting `{3,5}` Err contains "Reset to defaults", DB bytes/backups unchanged.
- `get_tier_selection_wal_readonly`: WAL DB copy; directory snapshot unchanged after get.
- Ops tests: `tier_ops_missing_db_returns_none`; `tier_ops_require_throne_closed`: temp layout template db; `set_tier_selection_with_running(..., true)` Err running message/no change; `false` with `{2,4}` succeeds, `get_tier_selection` returns `Some(2,4)`.

- [ ] **Step 2: Run tests to verify they fail**

Run: `export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test tier_selection`
Expected: FAIL (missing types/functions/assertion).

- [ ] **Step 3: Implement tier helpers, apply setting change, and ops wrappers**

- [ ] **Step 4: Run tests to verify they pass**

Run: `export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test --locked`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add rust/src/throne_db.rs rust/src/ops.rs
git commit -m "add tier selection operations and auto-start setting"
```

---

### Task 3: Running process discovery for the app picker

**Files:**
- Modify: `rust/src/linux.rs` (struct + functions + tests)

**Interfaces:**
- Produces (`#[cfg(target_os = "linux")]`):
  ```rust
  #[derive(Clone, Debug, PartialEq, Eq)]
  pub struct RunningProcess {
      pub name: String,
      pub path: String,
  }

  pub fn app_name_from_path(path: &Path) -> Option<String>;
  pub fn collect_processes_from(proc_root: &Path) -> Vec<RunningProcess>;
  pub fn running_processes() -> Vec<RunningProcess>; // collect_processes_from(Path::new("/proc"))
  ```
- Behavior:
  - `app_name_from_path`: `path.file_name()` as UTF-8 string, trimmed; `None` if empty or no file name.
  - `collect_processes_from`: iterate `fs::read_dir(proc_root)` entries whose name is all ASCII digits; read `comm` trimmed (skip empty); `fs::read_link(entry.path().join("exe"))` (skip on error); path string lossy; skip if path starts with any system helper prefix `/usr/lib/`, `/usr/lib64/`, `/usr/libexec/`, `/usr/sbin/`, `/sbin/`, `/lib/`, `/lib64/`; skip if `name` or `path` empty; dedupe by `(name, path)` preserving first; sort by `(name.to_ascii_lowercase(), name, path)`.

- [ ] **Step 1: Write failing tests in `rust/src/linux.rs`**

Using a temp fake `/proc` directory with numeric/non-numeric subdirs, `comm` files and `exe` symlinks:
- `app_name_from_path_handles_paths`: `/usr/bin/firefox` → `Some("firefox")`; `/home/u/My Game/game.exe` → `Some("game.exe")`; `/` → `None`.
- `collect_processes_filters_dedupes_and_sorts`: create `101/comm "firefox\n"` + `exe -> /usr/bin/firefox`; `102/comm "firefox"` + duplicate exe; `103/comm "helper"` + `exe -> /usr/lib/x/helper` (filtered); `104/comm "game"` + `exe -> /home/u/Game/game.exe`; `105/comm "z"` with no exe (skipped); `self/comm` non-numeric (skipped); assert result equals sorted deduped `[RunningProcess{name:"firefox", path:"/usr/bin/firefox"}, RunningProcess{name:"game", path:"/home/u/Game/game.exe"}]`.
- `collect_processes_handles_all_filtered`: fake proc with only system/missing entries returns empty vec.

- [ ] **Step 2: Run tests to verify they fail**

Run: `export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test collect_processes`
Expected: FAIL (missing struct/functions).

- [ ] **Step 3: Implement using `std::os::unix`-independent std APIs** (`fs::read_link`, `Path::file_name`; Linux module already gated by caller).

- [ ] **Step 4: Run tests to verify they pass**

Run: `export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test --locked`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add rust/src/linux.rs
git commit -m "add running process discovery for app picker"
```

---

### Task 4: GUI tier dropdowns, Applications section, and Add application dialog

**Files:**
- Modify: `rust/src/gui.rs`

**Interfaces:**
- Consumes `ops::{list_routed_apps, add_routed_app_with_running, remove_routed_app_with_running, get_tier_selection, set_tier_selection_with_running}`, `throne_db::{AppMatchKind, RoutedApp, TierSelection}`, `linux::{RunningProcess, running_processes, app_name_from_path}`.
- Produces:
  ```rust
  pub enum Action {
      // existing variants...
      AddApp { name: String, kind: throne_db::AppMatchKind, value: String },
      RemoveApp { rule_order: i64 },
      SetTier(throne_db::TierSelection),
  }

  pub enum ActionOutcome {
      // existing variants...
      AppAdded,
      AppRemoved,
      TierSet,
  }
  ```
  `run_action_inner` handles new actions via ops injected-running variants; outcomes map as above. Add private helper:
  ```rust
  fn tier_fec_label(index: u8) -> &'static str; // ["1:0","1:1","1:5","1:10","1:20","1:50","1:100","1:200"]
  fn filter_processes<'a>(processes: &'a [RunningProcess], query: &str) -> Vec<&'a RunningProcess>;
  ```
- `LlgApp` state adds: `routed_apps: Vec<RoutedApp>`, `tier_selection: TierSelection` (default `TierSelection { client: 0, server: 1 }`), `add_dialog_open: bool`, `process_list: Vec<RunningProcess>`, `process_search: String`, `selected_process: Option<usize>`, `browsed_path: Option<PathBuf>`, `match_kind: AppMatchKind` (default `ProgramName`).
- `refresh()` loads `routed_apps` via `ops::list_routed_apps(&self.layout).unwrap_or_default()` and `tier_selection` via `ops::get_tier_selection(&self.layout).ok().flatten().unwrap_or(TierSelection { client: 0, server: 1 })`.
- Messages for new outcomes: `AppAdded => "Application added."`, `AppRemoved => "Application removed."`, `TierSet => format!("Tier set to C{}-S{}. Start Throne will auto-start it.", c, s)`.
- Rendering order: heading → Dependencies → WireGuard → **Routing tier** → **Applications** → Throne → Reset.
  - `let can_edit = !self.busy && !self.throne_running && self.db_configured;` (hint text: !db_configured → "Import a WireGuard config first."; else throne_running → "Close Throne to change tiers and applications."; disabled controls wrapped in `ui.add_enabled_ui(can_edit, ...)` and guarded clicks).
  - Routing tier: `Client (upload): [C{c} ▾]` (`ComboBox::from_id_salt("client_tier")`, selectable labels `C0..C7`), `Server (download): [T{s} ▾]` (`from_id_salt("server_tier")`, labels `T0..T7`); selecting a different value spawns `Action::SetTier(TierSelection { client, server })`; summary `format!("Selected profile: C{c}-S{s} — upload C{c} ({}), download S{s} ({})", tier_fec_label(c), tier_fec_label(s))`.
  - Applications: list rows `"{name} — {program name|path}: {value}"` with `Remove` button spawning `Action::RemoveApp { rule_order }`; "No applications routed yet." when empty; `Add application...` button opens modal, resets search/selection/browse/match kind to ProgramName, sets `process_list = linux::running_processes()`.
  - Add application modal (`egui::Window` title "Add application", collapsible/resizable false, `.open(&mut open)`): search text edit; Refresh button rescans; scrollable selectable list of `filter_processes(&self.process_list, &self.process_search)` showing `name` + `path`; selecting sets `selected_process = Some(original_index)`, clears `browsed_path`; Browse button uses `rfd::FileDialog::new().pick_file()` → sets `browsed_path`, clears `selected_process`; radio `Program name`/`Exact path` bound to `match_kind`; candidate computed from selected process (name = process.name, path = process.path) or browsed path (name = `app_name_from_path(path)`, exact path = canonicalized path string); preview line; duplicate check against `routed_apps` (same kind + value); Add button enabled only when candidate valid, not duplicate, `can_edit`, not busy; clicking spawns `Action::AddApp { name, kind: self.match_kind, value }` and closes modal; Cancel closes.

- [ ] **Step 1: Write failing tests in `rust/src/gui.rs`**

- `tier_fec_label_and_process_filter`: labels for 0..7 equal `["1:0","1:1","1:5","1:10","1:20","1:50","1:100","1:200"]`; `filter_processes` matches case-insensitive name and path and returns empty for no match.
- `run_action_add_remove_app_and_set_tier`: temp `LLG_HOME` layout with template copied to portable db; call `run_action_with_running(Action::AddApp { name: "Dota 2".into(), kind: ProgramName, value: "dota2".into() }, &layout, &manifest, false, ...)` → `Ok(ActionOutcome::AppAdded)`; `ops::list_routed_apps` contains Dota 2; call `Action::RemoveApp { rule_order }` with its order → `Ok(AppRemoved)`; call `Action::SetTier(TierSelection { client: 3, server: 5 })` → `Ok(TierSet)`; `ops::get_tier_selection` == `Some(TierSelection { client: 3, server: 5 })` and DB `remember_enable == "true"`.
- `run_action_app_and_tier_refuse_when_throne_running`: same setup with `throne_running = true` for `AddApp`/`SetTier` → `Err` exact "Throne is running. Close it completely, then try again." and routed apps/tier unchanged.
- `app_refresh_caches_apps_and_tier`: after adding a rule and setting tier via ops (injected false), `LlgApp::new_with_sources(layout, manifest, None, None, false)` has `routed_apps` with 3 entries (defaults + added) and `tier_selection == TierSelection { client: 3, server: 5 }`.

- [ ] **Step 2: Run tests to verify they fail**

Run: `export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test gui::`
Expected: FAIL (missing variants/fields/helpers).

- [ ] **Step 3: Implement Actions, state, helpers, sections, and modal**

Keep existing GUI sections/actions/tests working; keep messages/errors plain and secret-free.

- [ ] **Step 4: Run tests and build**

Run: `export PATH="$HOME/.cargo/bin:$PATH" && cd rust && cargo test --locked && cargo build --locked`
Expected: PASS all tests (existing 51 + new), no warnings; `cargo xwin check --locked --target x86_64-pc-windows-msvc` still passes (GUI is Linux-gated).

- [ ] **Step 5: Commit**

```bash
git add rust/src/gui.rs
git commit -m "add GUI routing tier controls and application manager"
```

---

### Task 5: Documentation updates and functional auto-start verification

**Files:**
- Modify: `README.md`, `dist/README.md`, `docs/quick-start.md`, `docs/linux-client.md`, `docs/fec-tiers.md`, `docs/troubleshooting.md`

**Content requirements:**
- `docs/quick-start.md` Linux flow: after import, choose Client/Server tier dropdowns in LLG and add/remove apps in Applications; clicking **Start Throne** opens Throne on the selected tier and auto-starts it (Tun mode enabled by LLG); in Throne just check it connected / click Stop to stop; remove the "pick Server tab + row + Start" instruction for the Linux GUI path (keep Windows flow unchanged and mention Throne tabs if manually using Throne).
- `docs/linux-client.md`: document Routing tier section (dropdowns map to Cx-Sy, writes current_group/remember_id/remember_enable; auto-start), Applications section (list defaults, add running/browse, Match by Program name/Exact path, remove), requirement Throne closed with backup, DB backups include these changes; note Throne opens visible and can be stopped normally; update uninstall/backup notes if needed.
- `docs/fec-tiers.md`: add note that LLG GUI selects client C / server T tiers and auto-starts the profile in Throne; tables still describe FEC values.
- `docs/troubleshooting.md`: update Linux flow references (no need to pick tab/row in Throne); add "Start Throne opens but does not connect" guidance (TUN permission, dummy/invalid config, check Throne logs/tier); "Close Throne to change tiers and applications" hint; Windows unchanged.
- `dist/README.md` and `README.md`: mention choosing tier dropdowns and managing apps in Applications in the LLG window; update Linux steps accordingly; keep Windows steps unchanged.

- [ ] **Step 1: Update docs content per requirements**

- [ ] **Step 2: Run docs/link verification**

Run:
```bash
python3 - <<'EOF'
import pathlib, re, sys
root = pathlib.Path('.').resolve()
files = [pathlib.Path('README.md'), pathlib.Path('dist/README.md')] + sorted(pathlib.Path('docs').glob('*.md'))
bad = []
for f in files:
    text = f.read_text()
    if 'github.com' in text and '/wiki' in text:
        bad.append((str(f), 'wiki link'))
    for m in re.finditer(r'!?\[[^\]]*\]\(([^)]+)\)', text):
        target = m.group(1).strip().split('#')[0]
        if not target or '://' in target or target.startswith('mailto:'):
            continue
        if not (f.parent / target).resolve().exists():
            bad.append((str(f), target))
if bad:
    print('\n'.join(f'{f}: {t}' for f, t in bad)); sys.exit(1)
print('all links ok')
EOF
```
Expected: `all links ok`.

- [ ] **Step 3: Functional auto-start verification with portable Throne 1.4.7**

Run full checks (`cd rust && cargo test --locked && cargo build --locked && timeout 240 cargo xwin check --locked --target x86_64-pc-windows-msvc`).
Then with a temporary `LLG_HOME` (e.g. `/tmp/llg-gui-controls-test`) and dummy `wireguard.conf`:
1. Use the GUI to add an app (from running processes or browse) and remove one default app; confirm list updates, DB rows/backup change, and a custom non-app rule survives.
2. Set Client tier `C3` and Server tier `T5`; confirm message and DB settings `current_group=6`, `remember_id` = C3-S5 profile id, `remember_enable='true'`.
3. With Throne closed, click **Start Throne**; confirm Throne 1.4.7 opens on the **Server T5** tab/profile and attempts to auto-start `C3-S5` (with dummy config it will show connecting/error; no manual Start click). Check `throne.log`/process args include `-appdata <LLG_HOME>/throne` and no crash/hang; click Stop or close Throne to finish. If Throne does not auto-start, fix the setting/launch behavior and record a ruling in the ledger.
4. With Throne open, confirm tier dropdowns/Add/Remove are disabled with the "Close Throne to change tiers and applications." hint.

- [ ] **Step 4: Commit**

```bash
git add README.md dist/README.md docs/quick-start.md docs/linux-client.md docs/fec-tiers.md docs/troubleshooting.md
git commit -m "document GUI tier selection and application routing"
```

---

## Self-review notes (recorded for executors)

- Spec coverage: app routing DB/ops (Task 1), tier selection + auto-start settings (Task 2), `/proc` discovery (Task 3), GUI sections/modal/dropdowns/worker actions (Task 4), docs + functional auto-start check (Task 5).
- Review Focus tests are placed in Tasks 1, 2, 3, 4; auto-start functional check in Task 5.
- Interfaces use consistent names: `AppMatchKind`, `RoutedApp`, `TierSelection`, `RunningProcess`, `Action::AddApp/RemoveApp/SetTier`, `ActionOutcome::AppAdded/AppRemoved/TierSet`, `ops::*_with_running` injected variants matching existing `import/reset` pattern.
- GUI state defaults to `C0-S1` (`TierSelection { client: 0, server: 1 }`) when DB has no valid selection, matching template/apply defaults.
