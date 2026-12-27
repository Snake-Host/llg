# Linux GUI App Routing Management

Date: 2026-12-27
Status: draft for approval

## Intent and why

Today users can only choose which apps go through the LLG tunnel by editing the `LLG` routing profile inside Throne. The LLG GUI handles dependencies, WireGuard config, and launching Throne, but has no way to see or change the routed app list. This adds a Throne-style app picker to the LLG window so adding/removing routed apps never requires opening Throne's routing editor.

## Goals

- Show the apps currently routed by LLG's routing profile in the LLG window, including the default CS2 and Firefox rules, with a Remove button for each.
- Add an app via **Add application...**, either by picking from currently running processes or by browsing for an executable, with a **Match by: Program name (default) / Exact path** choice.
- Persist changes directly in Throne's SQLite route rules for profile `LLG` (id 5) targeting outbound 64, without requiring Throne to be open for editing; changes take effect when Throne next starts.
- Preserve all unrelated rules, custom Throne edits, and settings; create a timestamped DB backup before every add/remove; refuse when Throne is running for LLG's data dir; never invoke Throne UI or elevate.
- Linux GUI first; DB/ops helpers reusable by the future Windows GUI.

## Non-goals

- Editing non-app rules (domains, IPs, ports, rule sets) or other routing profiles.
- Changing the default outbound, creating new routing profiles, or reordering rules.
- Live-inserting rules into a running Throne instance.
- Windows GUI/CLI routing management, systemd/desktop integration, or app icons.

## Constraints

- Only rules in `route_rules` with `route_profile_id = 5`, `outbound_id = 64` and a non-empty `process_name_json` or `process_path_json` are considered LLG-managed app rules and shown/removable.
- New rules use `type = 0`, `name = app name`, `outbound_id = 64`, and a single-element JSON array in `process_name_json` or `process_path_json`; `rule_order` is `MAX(rule_order) + 1` within profile 5. Dots/commas in values are JSON-encoded, not split.
- Mutations validate the DB shape before backup/mutation (same expected profile 64 / route profile 5 checks), run in one `IMMEDIATE` transaction, commit, and leave the DB untouched on error.
- Reads (`list_routed_apps`) must be side-effect free on WAL databases like `is_configured` (inspect a temp copy with sidecars).
- Running-process discovery scans `/proc` directly (no Throne core API, no secrets): numeric PID dirs, `/proc/<pid>/comm` + `readlink /proc/<pid>/exe`, skip unreadable/kernel-thread/other-user entries, skip system helper paths (`/usr/lib*`, `/usr/libexec`, `/usr/sbin`, `/sbin`, `/lib*`, `/usr/lib/systemd`), keep normal app paths such as `/usr/bin`, dedupe by `(name, path)`, sort case-insensitively by name.
- `match by program name`: value is the process name (from running process `comm`, or browsed executable basename); `match by exact path`: value is the canonical absolute executable path (running process `exe`, or browsed file path).
- Duplicate rule values (same match kind + value) are rejected with a clear message; UI disables/filters duplicates where practical.
- No secrets in logs/messages; backups keep `0600` via existing backup helpers.

## Approaches considered

- **Selection sources:** (chosen) dialog with a searchable running-process list + Browse executable button, matching Throne's picker. Alternatives: browse-only (fails for discovering running names/Wine wrappers) and installed `.desktop` app scanning (extra Flatpak/Steam parsing for little benefit).
- **Match semantics:** (chosen) explicit Program name / Exact path radio in the add dialog, default Program name, matching Throne's picker. Alternatives: automatic by source (breaks path changes) and always program name (misses wrappers/scripts).
- **Persistence:** (chosen) direct transactional SQLite edits to profile 5 with backup and Throne-closed guard, reusing existing backup/validation helpers. Alternatives: writing a separate Throne import file (Throne does not auto-import) or driving Throne's UI (fragile, defeats purpose).

## GUI design

Main LLG window gains an **Applications** section between WireGuard and Throne:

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
- New worker `Action::AddApp { name, kind, value }` / `Action::RemoveApp { rule_order }` with outcomes `AppAdded` / `AppRemoved`, using injected `throne_running` for hermetic tests. After add/remove `refresh()` reloads routed apps.
- No Throne window is opened or required; status section still shows Throne running/stopped.

## Database / ops interface

In `throne_db.rs` (Linux):
- `pub enum AppMatchKind { ProgramName, ExactPath }` (Debug/Clone/Copy/PartialEq/Eq).
- `pub struct RoutedApp { pub rule_order: i64, pub name: String, pub kind: AppMatchKind, pub value: String }`.
- `pub fn list_routed_apps(db_path: &Path) -> Result<Vec<RoutedApp>, String>` (temp-copy read).
- `pub fn add_routed_app(db_path: &Path, name: &str, kind: AppMatchKind, value: &str) -> Result<(), String>` (validate, dedupe, backup, insert).
- `pub fn remove_routed_app(db_path: &Path, rule_order: i64) -> Result<(), String>` (validate, backup, delete matching LLG app rule; error if not found).

In `ops.rs` (Linux):
- `pub fn list_routed_apps(layout: &Layout) -> Result<Vec<RoutedApp>, String>` (empty if DB missing).
- `pub fn add_routed_app(layout: &Layout, name: &str, kind: AppMatchKind, value: &str) -> Result<(), String>` and `remove_routed_app(layout, rule_order)` checking Throne closed via `linux::throne_running_for_layout(layout)`; test variants accepting an injected running bool.

In `linux.rs` (Linux):
- `pub struct RunningProcess { pub name: String, pub path: String }`.
- `pub fn running_processes() -> Vec<RunningProcess>` and testable `collect_processes_from(proc_root: &Path) -> Vec<RunningProcess>` + `app_name_from_path(path: &Path) -> Option<String>`.

## Tests

- DB: default template lists CS2 (`program name: cs2`) and Firefox; add program-name rule uses next `rule_order`, correct JSON/outbound and creates a backup; add exact-path rule uses `process_path_json`; duplicate add rejected with DB unchanged; remove deletes only the target rule and creates backup; remove missing errors; non-app rules/other profiles untouched; foreign/corrupt DB rejected; list on WAL DB creates no sidecars.
- Ops: add/remove refuse when Throne running (injected true) and change nothing; list returns empty with missing DB; full add → list → remove flow via temp `LLG_HOME`.
- Process scan: fake `/proc` tree tests numeric filtering, comm/exe reading, system path filtering, dedupe, sorting; `app_name_from_path` basename/edge cases.
- GUI: `run_action_with_running` AddApp/RemoveApp outcomes with injected running state; egui rendering smoke manual (open dialog, running list, browse picker, add/remove, hint states).
- Full `cargo test --locked`, build, Windows cross-check unaffected, markdown link check after docs updates.

## Documentation

Update `docs/quick-start.md` ("Which apps use LLG?"), `docs/linux-client.md` (Applications section and Throne-closed/backup behavior), `dist/README.md` and `README.md` feature bullet to mention adding/removing routed apps from the LLG window. Keep `docs/story.md`/tiers unchanged.

## Calls made

- "Applications" section is placed between WireGuard and Throne.
- Remove is immediate with backup (no extra confirmation dialog); Add dialog is where validation/dedup is shown.
- Running-process list filters system helper paths but keeps `/usr/bin` apps; `/proc` scan is direct, no Throne API.
- Add dialog includes Match by radio (Throne-style), default Program name.
- Docs updates are included in this feature so GUI and documentation match.

## What's left to the builder

- Exact egui widget layout/labels and modal sizing.
- Exact phrasing of validation/hint messages.
- Whether to include process icons (not planned; plain text rows are fine).
