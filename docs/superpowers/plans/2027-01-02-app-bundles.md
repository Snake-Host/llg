# Built-in Application Bundles Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ship a built-in Escape from Tarkov application preset that adds all six routed components as ordinary app entries in one action, while keeping custom application editing unchanged.

**Architecture:** A JSON preset catalog embedded in the binary is parsed and validated by a new `presets` module. A pure merge helper appends missing rules using the existing duplicate key, and an `Action::AddPreset` worker saves once. The Applications tab gets an **Add preset...** modal that previews component counts and dispatches the action; settings schema and existing custom-app flow stay unchanged.

**Tech Stack:** Rust, serde_json, eframe/egui, existing settings/worker framework.

**Spec:** `docs/superpowers/specs/2027-01-02-app-bundles-design.md`

## Global Constraints

- Keep `llg-settings.json` schema `1` and `RoutedApp { name, match_kind, value }`; do not add bundle identity or grouping state.
- Preset components must be ordinary flat entries and remain individually removable.
- Existing **Add application...** behavior and custom application rules must remain unchanged.
- Preset duplicate detection must use the existing `(match_kind, trimmed value)` key.
- Adding a preset must preserve existing rule order and save through `settings::save_settings` once.
- The Tarkov preset is Windows-only, id `escape-from-tarkov`, name `Escape from Tarkov`, and contains exactly: `BEService.exe`, `BsgLauncher.exe`, `EscapeFromTarkov.exe`, `EscapeFromTarkov_BE.exe`, `Vuplex WebView.vuplex`, `powershell.exe`, all `program_name` with value equal to name.
- Presets are embedded offline; no network fetch or settings schema migration.
- Adding `powershell.exe` only happens when the user chooses the Tarkov preset or adds it manually.

## Review Focus

- Existing manual/custom Tarkov rules are skipped without duplicates or reordering when the preset is added.
- Adding the same preset twice is idempotent and reports zero added with all components skipped.
- Invalid catalog data (bad schema, duplicate preset ids, empty or duplicate app rules, invalid platform name) is rejected at parse time.
- The Windows-only Tarkov preset appears for Windows and is hidden for Linux.
- Adding an unknown preset id fails without changing saved settings.

---

### Task 1: Embedded preset catalog and Tarkov bundle

**Files:**
- Create: `rust/assets/app-presets.json`
- Create: `rust/src/presets.rs`
- Modify: `rust/src/main.rs` (add `mod presets;` in alphabetical module list)
- Test: inline `#[cfg(test)] mod tests` in `rust/src/presets.rs`

**Interfaces:**
- Consumes: `crate::settings::{AppMatch, RoutedApp, Settings}`
- Produces:
  - `pub struct AppPreset { pub id: String, pub name: String, pub platforms: Vec<String>, pub apps: Vec<RoutedApp> }`
  - `pub struct PresetCatalog` with `pub fn parse(text: &str) -> Result<Self, String>`, `pub fn presets(&self) -> &[AppPreset]`, `pub fn available_for(&self, os: &str) -> Vec<&AppPreset>`, `pub fn find(&self, id: &str) -> Option<&AppPreset>`
  - `pub fn builtin_catalog() -> &'static PresetCatalog`
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub struct PresetMerge { pub added: usize, pub skipped: usize }` (used by Task 2; define type here)

- [ ] **Step 1: Write failing catalog tests in `rust/src/presets.rs`**

Create the module with tests that reference the API above. Use this exact Tarkov expectation:

```rust
#[test]
fn builtin_catalog_contains_tarkov_preset_with_all_components() {
    let catalog = PresetCatalog::parse(include_str!("../assets/app-presets.json")).unwrap();
    let preset = catalog.find("escape-from-tarkov").unwrap();
    assert_eq!(preset.name, "Escape from Tarkov");
    assert!(!catalog.available_for("windows").is_empty());
    assert!(!catalog.available_for("windows").iter().any(|p| p.id != "escape-from-tarkov"));
    assert!(catalog.available_for("linux").is_empty());
    assert_eq!(preset.apps, vec![
        RoutedApp { name: "BEService.exe".into(), match_kind: AppMatch::ProgramName, value: "BEService.exe".into() },
        RoutedApp { name: "BsgLauncher.exe".into(), match_kind: AppMatch::ProgramName, value: "BsgLauncher.exe".into() },
        RoutedApp { name: "EscapeFromTarkov.exe".into(), match_kind: AppMatch::ProgramName, value: "EscapeFromTarkov.exe".into() },
        RoutedApp { name: "EscapeFromTarkov_BE.exe".into(), match_kind: AppMatch::ProgramName, value: "EscapeFromTarkov_BE.exe".into() },
        RoutedApp { name: "Vuplex WebView.vuplex".into(), match_kind: AppMatch::ProgramName, value: "Vuplex WebView.vuplex".into() },
        RoutedApp { name: "powershell.exe".into(), match_kind: AppMatch::ProgramName, value: "powershell.exe".into() },
    ]);
    assert_eq!(builtin_catalog().find("escape-from-tarkov").unwrap().name, "Escape from Tarkov");
}
```

Also add `catalog_parse_rejects_bad_schema_duplicate_ids_and_invalid_apps` covering: schema `2`, duplicate preset id, unknown platform, empty preset name, empty app value, and duplicate app `(match_kind, value)` within one preset.

- [ ] **Step 2: Run the catalog test to verify it fails**

Run: `PATH="$HOME/.cargo/bin:$PATH" cargo test presets::tests::builtin_catalog_contains_tarkov_preset_with_all_components -- --nocapture` from `rust/`
Expected: FAIL to compile because `presets` is not yet wired into the crate.

- [ ] **Step 3: Add the embedded preset JSON and `presets.rs` implementation**

Create `rust/assets/app-presets.json` with schema `1` and the single Windows preset containing the six `program_name` entries from Step 1 in that exact order.

Implement `PresetCatalog::parse` with serde parsing plus validation:

- schema must be `1`
- preset `id` and `name` trimmed non-empty and ids unique
- platforms may be empty or contain only `windows` / `linux`
- apps non-empty; each app `name` and `value` trimmed non-empty; duplicate `(match_kind, trimmed value)` rejected using `HashSet`
- `available_for(os)` returns presets whose `platforms` is empty or contains `os`
- `find(id)` returns the matching preset by exact id
- `builtin_catalog()` uses `OnceLock` over `include_str!("../assets/app-presets.json")`

Add `mod presets;` to `rust/src/main.rs`.

- [ ] **Step 4: Run the catalog tests to verify they pass**

Run: `PATH="$HOME/.cargo/bin:$PATH" cargo test presets::tests -- --nocapture` from `rust/`
Expected: PASS for all presets tests.

- [ ] **Step 5: Commit**

```bash
git add rust/assets/app-presets.json rust/src/presets.rs rust/src/main.rs
git commit -m "Add built-in app preset catalog"
```

---

### Task 2: Preset merge helper and add action

**Files:**
- Modify: `rust/src/presets.rs`
- Modify: `rust/src/gui.rs`
- Test: `rust/src/presets.rs` tests and `rust/src/gui.rs` tests module

**Interfaces:**
- Consumes: Task 1 `AppPreset`, `PresetCatalog`, `PresetMerge`, `builtin_catalog`
- Produces:
  - `pub fn preview_preset(preset: &AppPreset, apps: &[RoutedApp]) -> PresetMerge`
  - `pub fn merge_preset(settings: &mut Settings, preset: &AppPreset) -> PresetMerge`
  - `Action::AddPreset { id: String }`
  - `ActionOutcome::PresetAdded { name: String, added: usize, skipped: usize }`
  - `fn preset_added_message(name: &str, added: usize, skipped: usize) -> String`

- [ ] **Step 1: Write failing merge, action, and message tests**

In `rust/src/presets.rs`, add:

```rust
#[test]
fn merge_preset_skips_existing_preserves_order_and_is_idempotent() {
    let preset = builtin_catalog().find("escape-from-tarkov").unwrap();
    let mut settings = Settings {
        schema: 1,
        tier: crate::settings::Tier::DEFAULT,
        apps: vec![
            RoutedApp { name: "Custom".into(), match_kind: AppMatch::ProgramName, value: "custom.exe".into() },
            RoutedApp { name: "EscapeFromTarkov.exe".into(), match_kind: AppMatch::ProgramName, value: "EscapeFromTarkov.exe".into() },
        ],
    };
    let first = merge_preset(&mut settings, preset);
    assert_eq!(first, PresetMerge { added: 5, skipped: 1 });
    assert_eq!(settings.apps[0].value, "custom.exe");
    assert_eq!(settings.apps[1].value, "EscapeFromTarkov.exe");
    assert_eq!(settings.apps.iter().filter(|a| a.value == "EscapeFromTarkov.exe").count(), 1);
    let before = settings.apps.clone();
    let second = merge_preset(&mut settings, preset);
    assert_eq!(second, PresetMerge { added: 0, skipped: 6 });
    assert_eq!(settings.apps, before);
    assert_eq!(preview_preset(preset, &settings.apps), second);
}
```

In `rust/src/gui.rs` tests module, add `add_preset_action_merges_components_and_is_idempotent` that runs `Action::AddPreset { id: "escape-from-tarkov".to_string() }` against a temp layout and embedded manifest:

- Expect `ActionOutcome::PresetAdded { name: "Escape from Tarkov".into(), added: 6, skipped: 0 }`.
- Load saved settings and assert default apps are preserved before the six Tarkov rules.
- Run the action a second time and expect `added: 0, skipped: 6`; saved apps unchanged.
- Run unknown id `"missing"` and assert error contains `unknown preset`.

Also add to `rust/src/gui.rs` tests:

```rust
#[test]
fn preset_added_message_reports_counts_and_pluralizes() {
    assert_eq!(
        preset_added_message("Escape from Tarkov", 1, 5),
        "Added 1 component for Escape from Tarkov (5 already routed)."
    );
    assert_eq!(
        preset_added_message("Escape from Tarkov", 4, 2),
        "Added 4 components for Escape from Tarkov (2 already routed)."
    );
    assert_eq!(
        preset_added_message("Escape from Tarkov", 0, 6),
        "Added 0 components for Escape from Tarkov (6 already routed)."
    );
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `PATH="$HOME/.cargo/bin:$PATH" cargo test merge_preset_skips_existing_preserves_order_and_is_idempotent -- --nocapture`, `PATH="$HOME/.cargo/bin:$PATH" cargo test gui::tests::add_preset_action_merges_components_and_is_idempotent -- --nocapture`, and `PATH="$HOME/.cargo/bin:$PATH" cargo test gui::tests::preset_added_message_reports_counts_and_pluralizes -- --nocapture` from `rust/`
Expected: FAIL because the helpers, action variant, and outcome variant do not exist.

- [ ] **Step 3: Implement merge helpers and action handling**

In `rust/src/presets.rs`:

- `preview_preset` builds the existing `(match_kind, trimmed value)` set from `apps`, iterates `preset.apps` in order, and counts added vs skipped without mutating.
- `merge_preset` uses the same key rule to append only missing preset rules to `settings.apps`, returning the same counts; existing order must not change.
- Use `AppMatch` with `Hash` already derived; trim values exactly as settings validation does.

In `rust/src/gui.rs`:

- Add `fn preset_added_message(name: &str, added: usize, skipped: usize) -> String` using singular `component` only when `added == 1`.
- Add `AddPreset { id: String }` to `Action` and `PresetAdded { name: String, added: usize, skipped: usize }` to `ActionOutcome`.
- In `run_action_inner`, look up `id` in `presets::builtin_catalog().find(&id)`, returning `unknown preset '<id>'` if missing. Load settings, call `presets::merge_preset`, save once via `settings::save_settings` when `added > 0`, and return `PresetAdded`.
- Add the `PresetAdded` arm in `finish_outcome` using `preset_added_message`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `PATH="$HOME/.cargo/bin:$PATH" cargo test merge_preset_skips_existing_preserves_order_and_is_idempotent -- --nocapture`, `PATH="$HOME/.cargo/bin:$PATH" cargo test gui::tests::add_preset_action_merges_components_and_is_idempotent -- --nocapture`, and `PATH="$HOME/.cargo/bin:$PATH" cargo test gui::tests::preset_added_message_reports_counts_and_pluralizes -- --nocapture` from `rust/`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add rust/src/presets.rs rust/src/gui.rs
git commit -m "Add app preset merge action"
```

---

### Task 3: Add preset picker UI and outcome message

**Files:**
- Modify: `rust/src/gui.rs`
- Test: `rust/src/gui.rs` tests module

**Interfaces:**
- Consumes: Task 1 `builtin_catalog().available_for(env::consts::OS)`, `preview_preset`; Task 2 `Action::AddPreset`, `PresetMerge`
- Produces:
  - `fn preset_status_text(merge: presets::PresetMerge) -> String`
  - `fn preset_add_enabled(can_edit: bool, busy: bool, merge: presets::PresetMerge) -> bool`
  - `struct LlgApp` field `preset_dialog_open: bool`
  - `fn show_preset_dialog(&mut self, ctx: &egui::Context)`

- [ ] **Step 1: Write failing dialog-helper tests**

Add to `rust/src/gui.rs` tests:

```rust
#[test]
fn preset_dialog_helpers_report_status_and_gate_add() {
    assert_eq!(
        preset_status_text(presets::PresetMerge { added: 0, skipped: 6 }),
        "All components already routed."
    );
    assert_eq!(
        preset_status_text(presets::PresetMerge { added: 4, skipped: 2 }),
        "4 new, 2 already routed"
    );
    assert!(!preset_add_enabled(true, false, presets::PresetMerge { added: 0, skipped: 6 }));
    assert!(preset_add_enabled(true, false, presets::PresetMerge { added: 1, skipped: 5 }));
    assert!(!preset_add_enabled(false, false, presets::PresetMerge { added: 1, skipped: 5 }));
    assert!(!preset_add_enabled(true, true, presets::PresetMerge { added: 1, skipped: 5 }));
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `PATH="$HOME/.cargo/bin:$PATH" cargo test gui::tests::preset_dialog_helpers_report_status_and_gate_add -- --nocapture` from `rust/`
Expected: FAIL because the helpers do not exist.

- [ ] **Step 3: Implement the preset dialog**

In `rust/src/gui.rs`:

- Add `fn preset_status_text(merge: presets::PresetMerge) -> String` returning `All components already routed.` when `added == 0`, else `"{added} new, {skipped} already routed"`.
- Add `fn preset_add_enabled(can_edit: bool, busy: bool, merge: presets::PresetMerge) -> bool` returning `can_edit && !busy && merge.added > 0`.
- Add `preset_dialog_open: bool` to `LlgApp` and initialize `false` in `LlgApp::new`.
- In `show_applications_tab`, add an **Add preset...** button next to **Add application...**, enabled only when `!self.busy && can_edit && !self.add_dialog_open && !self.preset_dialog_open`. Disable **Add application...** while `self.preset_dialog_open` is true.
- In `LlgApp::ui`, call `self.show_preset_dialog(&ctx)` when `self.preset_dialog_open`.
- Implement `show_preset_dialog` as an `egui::Window::new("Add preset")` with `.open(&mut open)`:
  - List `presets::builtin_catalog().available_for(env::consts::OS)`.
  - For each preset show name, each component as `"{name} — program name: {value}"` (or `path` for exact-path rules), and status from `preset_status_text(preview_preset(preset, &self.settings.apps))`.
  - Its **Add** button uses `preset_add_enabled(can_edit, self.busy, merge)`.
  - Clicking **Add** starts `Action::AddPreset { id }` on the worker, closes the dialog, and sets `preset_dialog_open = false`.
  - A **Close** button and window close set `preset_dialog_open = false`. If no presets apply, show `No built-in presets are available for this platform.`

- [ ] **Step 4: Run tests and build checks to verify they pass**

Run from `rust/`:
- `PATH="$HOME/.cargo/bin:$PATH" cargo test gui::tests::preset_dialog_helpers_report_status_and_gate_add -- --nocapture`
- `PATH="$HOME/.cargo/bin:$PATH" cargo test --locked`

Expected: all tests PASS.

- [ ] **Step 5: Commit**

```bash
git add rust/src/gui.rs
git commit -m "Add built-in preset picker to applications tab"
```

---

### Task 4: Documentation and final verification

**Files:**
- Modify: `docs/windows-client.md`
- Modify: `docs/linux-client.md`
- Modify: `docs/quick-start.md`

**Interfaces:**
- Consumes: completed Tasks 1-3 behavior and UI labels
- Produces: user-facing documentation for presets

- [ ] **Step 1: Update documentation**

In `docs/windows-client.md` Applications section, document **Add preset...** and the built-in **Escape from Tarkov** preset listing its six components including `powershell.exe` (noting PowerShell is needed so its traffic shares the Tarkov path). Explain that adding the preset appends missing components as ordinary editable app entries, skips already-routed rules, and that **Add application...** remains available for custom apps.

In `docs/linux-client.md` Applications section, add a short note that **Add preset...** shows built-in presets applicable to the current platform (the Tarkov preset is Windows-only) and that custom apps still use **Add application...**.

In `docs/quick-start.md` "Which apps use LLG?" paragraph, mention using **Add preset...** for built-in bundles (including the Windows Tarkov bundle) in addition to **Add application...** for custom apps.

- [ ] **Step 2: Run full verification**

Run from repo root/rust:

```bash
git diff --check
cd rust
PATH="$HOME/.cargo/bin:$PATH" cargo test --locked
PATH="$HOME/.cargo/bin:$PATH" cargo xwin check --tests --locked --target x86_64-pc-windows-msvc
PATH="$HOME/.cargo/bin:$PATH" RUSTFLAGS="--remap-path-prefix=$HOME=~ --remap-path-prefix=/home/snake/Projects/llg=. -C target-feature=+crt-static -C link-arg=/IGNORE:4099" cargo xwin build --release --locked --target x86_64-pc-windows-msvc
```

Expected: `git diff --check` clean, all tests pass (including new preset tests), Windows checks/build succeed.

- [ ] **Step 3: Commit**

```bash
git add docs/windows-client.md docs/linux-client.md docs/quick-start.md
git commit -m "Document built-in app presets"
```
