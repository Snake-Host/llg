# Linux GUI App Routing and Tier Selection

Date: 2026-12-27
Status: draft for approval

## Intent and why

Today users control which apps go through the LLG tunnel and which FEC tier runs only inside Throne: adding an app means editing Throne's `LLG` routing profile by hand, and choosing a tier means picking a Server tab and `Cx-Sy` row. The LLG GUI handles dependencies, WireGuard config, and launching Throne, but not these two controls.

This adds two things to the LLG window:
1. A Throne-style **Applications** manager so routed apps can be added/removed without opening Throne.
2. **Client** and **Server** tier dropdowns that save the chosen `Cx-Sy` profile and make **Start Throne** launch Throne and auto-start that profile.

## Goals

### App routing

- Show the apps currently routed by LLG's routing profile in the LLG window, including the default CS2 and Firefox rules, with a Remove button for each.
- Add an app via **Add application...**, either by picking from currently running processes or by browsing for an executable, with a **Match by: Program name (default) / Exact path** choice.
- Persist changes directly in Throne's SQLite route rules for profile `LLG` (id 5) targeting outbound 64, without requiring Throne to be open for editing; changes take effect when Throne next starts.
- Preserve all unrelated rules, custom Throne edits, and settings; create a timestamped DB backup before every add/remove; refuse when Throne is running for LLG's data dir; never invoke Throne UI or elevate.

### Tier selection

- Add **Client tier** (`C0..C7`, upload) and **Server tier** (`T0..T7`, download / Throne `Server Ty`) dropdowns in the LLG window.
- Selecting tiers stores `current_group` (Server Ty group), `remember_id` (the `Cx-Sy` profile) and `remember_enable = 'true'` in Throne's database, so **Start Throne** opens on that tier and Throne auto-starts the selected profile.
- `apply_wireguard` also sets `remember_enable = 'true'` so the default/persisted tier auto-starts after config import/reset; `set_tier_selection` sets all three settings together.
- Show the chosen profile (e.g. `C0-S1`) and clear feedback; require Throne closed and back up the DB before changes, like app routing.
- If no valid tier is stored yet (e.g. old/foreign DB), display the default `C0-S1` in the dropdowns; selecting a tier saves and validates against the DB profiles.

## Non-goals

- Editing non-app rules (domains, IPs, ports, rule sets) or other routing profiles.
- Changing the default outbound, creating new routing profiles, or reordering rules.
- Live-inserting rules or tiers into a running Throne instance.
- Starting/stopping the tunnel from LLG itself; Throne remains the engine/window (and Stop control), though it auto-starts the selected tier on launch.
- Windows GUI/CLI routing/tier management, systemd/desktop integration, or app icons.

## Constraints

- Only rules in `route_rules` with `route_profile_id = 5`, `outbound_id = 64` and a non-empty `process_name_json` or `process_path_json` are considered LLG-managed app rules and shown/removable.
- New rules use `type = 0`, `name = app name`, `outbound_id = 64`, and a single-element JSON array in `process_name_json` or `process_path_json`; `rule_order` is `MAX(rule_order) + 1` within profile 5. Dots/commas in values are JSON-encoded, not split.
- Tier mapping: group `Server T{n}` (template group id `n + 1`) and profile in that group with `extra_core_args = "C{c} T{n}"` / name `C{c}-S{n}`; valid `c` and `n` are `0..=7`.
- Mutations validate the expected DB shape before backup/mutation, run in one `IMMEDIATE` transaction, commit, and leave the DB untouched on error.
- Reads (`list_routed_apps`, `get_tier_selection`) must be side-effect free on WAL databases like `is_configured` (inspect a temp copy with sidecars).
- Running-process discovery scans `/proc` directly (no Throne core API, no secrets): numeric PID dirs, `/proc/<pid>/comm` + `readlink /proc/<pid>/exe`, skip unreadable/kernel-thread/other-user entries, skip system helper paths (`/usr/lib*`, `/usr/libexec`, `/usr/sbin`, `/sbin`, `/lib*`, `/usr/lib/systemd`), keep normal app paths such as `/usr/bin`, dedupe by `(name, path)`, sort case-insensitively by name.
- `match by program name`: value is the process name (from running process `comm`, or browsed executable basename); `match by exact path`: value is the canonical absolute executable path (running process `exe`, or browsed file path).
- Duplicate rule values (same match kind + value) are rejected with a clear message; UI disables/filters duplicates where practical.
- No secrets in logs/messages; backups keep `0600` via existing backup helpers.

## Approaches considered

### App routing

- **Selection sources:** (chosen) dialog with a searchable running-process list + Browse executable button, matching Throne's picker. Alternatives: browse-only (fails for discovering running names/Wine wrappers) and installed `.desktop` app scanning (extra Flatpak/Steam parsing for little benefit).
- **Match semantics:** (chosen) explicit Program name / Exact path radio in the add dialog, default Program name, matching Throne's picker. Alternatives: automatic by source (breaks path changes) and always program name (misses wrappers/scripts).
- **Persistence:** (chosen) direct transactional SQLite edits to profile 5 with backup and Throne-closed guard, reusing existing backup/validation helpers. Alternatives: writing a separate Throne import file (Throne does not auto-import) or driving Throne's UI (fragile, defeats purpose).

### Tier selection

- **Tier persistence:** (chosen) write Throne's `current_group`, `remember_id`, and `remember_enable` directly in the DB with backup/validation, mirroring app routing. Alternative: talk to Throne's local API (requires Throne running, API secret, startup wait) or run headless core separately (larger scope, loses Throne GUI controls).
- **Auto-start behavior:** (chosen, per user) enable Throne's remember/auto-resume setting so launching Throne starts the chosen `Cx-Sy` profile automatically. Alternative was preselect-only (user still clicks Start in Throne), rejected by user. Throne's `remember_enable` is what triggers resume of `remember_id` on launch; `tun_mode_enabled` stays `true` from config apply so TUN is used.

## GUI design

Main LLG window order: heading, Dependencies, WireGuard, **Routing tier**, **Applications**, Throne, Reset to defaults.

### Routing tier section (between WireGuard and Applications)

```text
Routing tier
  Client (upload):   [ C0 ▾ ]    Server (download): [ T1 ▾ ]
  Selected profile: C0-S1 — upload C0 (off), download S1 (1:1)
  (hint: Close Throne to change tiers. / Import a WireGuard config first.)
```

- Two egui `ComboBox` widgets: client `C0..C7`, server `T0..T7`; changing one immediately applies the combined selection via a worker action (disabled while busy, while Throne is running for LLG's profile, or before the DB is configured).
- Summary line shows `Cx-Sy` and the FEC labels (from existing tier mapping: `1:0`, `1:1`, `1:5`, `1:10`, `1:20`, `1:50`, `1:100`, `1:200`); server `T` maps to download `S`.
- On success show message like "Tier set to C1-S3. Start Throne will auto-start it."; on error show the error and keep previous displayed selection.

### Applications section

```text
Applications
  CS2        program name: cs2                  [Remove]
  Firefox    program name: firefox              [Remove]
  [ Add application... ]
  (hint: Close Throne to change applications. / Import a WireGuard config first.)
```

- List rows show the rule's `name` and `kind: value`; Remove is disabled while busy, while Throne is running for LLG's profile, or before the DB is configured. Removing a row goes through the worker action, creates a backup, updates the list and shows a message.
- **Add application...** opens an egui modal:
  - Search field filtering the running process list by name/path; Refresh rescans `/proc`.
  - Scrollable selectable list of running processes (name + path); selecting one pre-fills candidate name/path.
  - **Browse for executable...** opens `rfd` file picker; selecting a file pre-fills candidate name (basename) / path (absolute).
  - **Match by:** radio `Program name` (default) / `Exact path`.
  - Preview of the exact rule to add and a duplicate/empty validation message; **Add** spawns the worker action and closes on success, **Cancel** closes.
- No Throne window is opened or required for managing apps or tiers; status section still shows Throne running/stopped.

## Database / ops interface

In `throne_db.rs` (Linux):
- `pub enum AppMatchKind { ProgramName, ExactPath }` (Debug/Clone/Copy/PartialEq/Eq).
- `pub struct RoutedApp { pub rule_order: i64, pub name: String, pub kind: AppMatchKind, pub value: String }`.
- `pub fn list_routed_apps(db_path: &Path) -> Result<Vec<RoutedApp>, String>` (temp-copy read).
- `pub fn add_routed_app(db_path: &Path, name: &str, kind: AppMatchKind, value: &str) -> Result<(), String>` (validate, dedupe, backup, insert).
- `pub fn remove_routed_app(db_path: &Path, rule_order: i64) -> Result<(), String>` (validate, backup, delete matching LLG app rule; error if not found).
- `pub struct TierSelection { pub client: u8, pub server: u8 }` (0..=7, C/S indexing; server corresponds to T).
- `pub fn get_tier_selection(db_path: &Path) -> Result<Option<TierSelection>, String>` (temp-copy read from settings/group/profile).
- `pub fn set_tier_selection(db_path: &Path, selection: TierSelection) -> Result<(), String>` (validate range + rows exist, backup, upsert `current_group`, `remember_id`, `remember_enable='true'`).

`throne_db::apply_wireguard` also sets `remember_enable = 'true'`.

In `ops.rs` (Linux):
- `pub fn list_routed_apps(layout: &Layout) -> Result<Vec<RoutedApp>, String>` (empty if DB missing).
- `pub fn add_routed_app(layout: &Layout, name: &str, kind: AppMatchKind, value: &str) -> Result<(), String>` and `remove_routed_app(layout, rule_order)` checking Throne closed via `linux::throne_running_for_layout(layout)`; test variants accepting an injected running bool.
- `pub fn get_tier_selection(layout: &Layout) -> Result<Option<TierSelection>, String>`.
- `pub fn set_tier_selection(layout: &Layout, selection: TierSelection) -> Result<(), String>` with injected-running test variant.

In `linux.rs` (Linux):
- `pub struct RunningProcess { pub name: String, pub path: String }`.
- `pub fn running_processes() -> Vec<RunningProcess>` and testable `collect_processes_from(proc_root: &Path) -> Vec<RunningProcess>` + `app_name_from_path(path: &Path) -> Option<String>`.

In `gui.rs`:
- `Action::AddApp { name, kind, value }`, `Action::RemoveApp { rule_order }`, `Action::SetTier(TierSelection)` with outcomes `AppAdded`, `AppRemoved`, `TierSet`.
- `LlgApp` caches `routed_apps`, `tier_selection`, process list/dialog state; `refresh()` reloads them; forms share busy/Throne-running/configured guards.

## Tests

- DB app routing: default template lists CS2 (`program name: cs2`) and Firefox; add program-name rule uses next `rule_order`, correct JSON/outbound and creates a backup; add exact-path rule uses `process_path_json`; duplicate add rejected with DB unchanged; remove deletes only the target rule and creates backup; remove missing errors; non-app rules/other profiles untouched; foreign/corrupt DB rejected; list on WAL DB creates no sidecars.
- DB tiers: `get_tier_selection` returns `C0-S1` after template/apply; `set_tier_selection(C3, T5)` updates `current_group` to group Server T5, `remember_id` to the C3-S5 profile id, `remember_enable='true'`, and creates a backup; out-of-range values rejected; missing group/profile rejected with DB unchanged; WAL read-only sidecar check; `apply_wireguard` sets `remember_enable='true'`.
- Ops: add/remove/set tier refuse when Throne running (injected true) and change nothing; list/get return sensible results with missing DB; full add → list → remove and get → set → get flows via temp `LLG_HOME`.
- Process scan: fake `/proc` tree tests numeric filtering, comm/exe reading, system path filtering, dedupe, sorting; `app_name_from_path` basename/edge cases.
- GUI: `run_action_with_running` AddApp/RemoveApp/SetTier outcomes with injected running state; egui rendering smoke manual (open dialog, running list, browse picker, add/remove, tier dropdowns, hint states).
- Manual/functional: launch portable Throne after setting a tier with `remember_enable=true` to confirm it opens on `Server Ty` and auto-starts the chosen `Cx-Sy` profile; full `cargo test --locked`, build, Windows cross-check unaffected, markdown link check after docs updates.

## Documentation

Update `docs/quick-start.md` (tier dropdowns + auto-start on Start Throne; "Which apps use LLG?" using Applications section), `docs/linux-client.md` (Routing tier + Applications sections, Throne-closed/backup behavior, thumbnails not required), `docs/fec-tiers.md` (note LLG GUI selects tiers and auto-starts; tiers table still applies), `docs/troubleshooting.md` (auto-start/TUN permission notes; remove "pick a Server tab/row in Throne" where superseded), `dist/README.md`, and `README.md` feature bullets. Keep `docs/story.md` unchanged.

## Calls made

- "Routing tier" section placed between WireGuard and Applications; Applications between tier and Throne.
- Tier dropdown changes apply immediately (no Save button); each change backs up the DB.
- `remember_enable='true'` is set by `apply_wireguard` as well as tier selection, so Start Throne always auto-starts the selected tier (per user's choice of preselect + auto-start).
- LLG still does not connect directly; Throne opens visibly and starts the profile (Stop remains in Throne).
- Remove is immediate with backup (no extra confirmation dialog); Add dialog is where validation/dedup is shown.
- Running-process list filters system helper paths but keeps `/usr/bin` apps; `/proc` scan is direct, no Throne API.
- Add dialog includes Match by radio (Throne-style), default Program name.
- Docs updates are included in this feature so GUI and documentation match.

## What's left to the builder

- Exact egui widget layout/labels and modal sizing; combo labels/summary wording.
- Exact phrasing of validation/hint/error messages.
- Whether to include process icons (not planned; plain text rows are fine).
- Whether Throne's auto-start needs any extra delay/flag; verify with Throne 1.4.7 during implementation.
