# Restart and Revert on Configuration Drift Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let users edit the routing tier and routed applications while LLG runs, and show Start, Stop, Restart, and Revert in a fixed footer that enables Restart/Revert only when those settings differ from the running configuration.

**Architecture:** The engine records the tier and apps it loaded only on a successful start and exposes that in-memory snapshot. The GUI compares the snapshot with current saved settings to compute drift, enables Restart/Revert only while running and drifted, runs Restart as a single stop-then-start action, and runs Revert as a settings write from the snapshot without stopping the engine.

**Tech Stack:** Rust 2021, egui/eframe 0.38, existing `serde`/`serde_json` settings persistence.

**Spec:** [docs/superpowers/specs/2026-12-29-restart-revert-config-design.md](../specs/2026-12-29-restart-revert-config-design.md)

## Global Constraints

- Drift covers only routing tier and routed applications (`RoutedApp` list), including Reset to defaults because it changes them.
- WireGuard config and dependencies never count as drift; `Action::ImportConfig` stays blocked while running.
- Applied snapshot lives in engine memory only, is set only after a successful start, and is cleared on stop, stale-child cleanup, and failed start.
- Footer contains `Start LLG`, `Stop LLG`, `Restart LLG`, and `Revert changes`; it is fixed at the bottom and visible on Config, Applications, and Traffic tabs.
- Restart/Revert enable only when not busy, running, and drifted; Restart also requires dependencies ready.
- Revert restores only tier and apps from the applied snapshot and never touches `wireguard.conf`.
- Keep existing egui 0.38 panel APIs, error wording style, background worker pattern, and project crates.

## Review Focus

- Clicking Restart/Revert repeatedly or while busy must not start concurrent stop/start/settings operations; test gating combinations in Task 2.
- Restart where stop succeeds but the new start fails must leave LLG stopped with no stale applied snapshot and still allow a later Start; test with a removed WireGuard config in Task 1.
- Editing an app rule or resetting defaults while running then reverting must restore exact applied tier/apps without touching the WireGuard file; test helper/drift behavior in Tasks 1 and 2.
- Reverting edits by hand (tier or app list returned to the snapshot, including app order/content) must disable both buttons; test `config_drifted` equality and inequality cases in Task 2.
- A failed initial start, a stop, or stale-child reconciliation must never leave drift enabled; assert `applied_config()` is `None` in Task 1 engine tests.

---

### Task 1: Applied configuration snapshot and engine restart

**Files:**
- Modify: `rust/src/settings.rs`
- Modify: `rust/src/engine.rs`
- Test: `rust/src/settings.rs` (`#[cfg(test)] mod tests`)

**Interfaces:**
- Consumes: existing `Settings`, `Tier`, `RoutedApp`.
- Produces:
  - `pub struct AppliedConfig { pub tier: Tier, pub apps: Vec<RoutedApp> }` deriving `Clone, Debug, PartialEq, Eq` in `settings.rs`.
  - `impl AppliedConfig { pub fn from_settings(settings: &Settings) -> Self; pub fn matches(&self, settings: &Settings) -> bool; pub fn apply_to(&self, settings: &mut Settings) }`
  - `Engine::applied_config(&self) -> Option<AppliedConfig>`
  - `Engine::restart(&self, manifest: &Manifest) -> Result<StartReport, String>`

- [ ] **Step 1: Write failing `AppliedConfig` tests** in `rust/src/settings.rs`:

```rust
#[test]
fn applied_config_matches_and_applies_tier_and_apps_only() {
    let mut settings = default_settings();
    settings.tier = Tier { client: 3, server: 5 };
    settings.apps.push(RoutedApp {
        name: "RustDesk".to_string(),
        match_kind: AppMatch::ExactPath,
        value: "/opt/rustdesk".to_string(),
    });
    let applied = AppliedConfig::from_settings(&settings);
    assert!(applied.matches(&settings));
    let mut changed = settings.clone();
    changed.tier = Tier { client: 1, server: 1 };
    assert!(!applied.matches(&changed));
    changed = settings.clone();
    changed.apps.pop();
    assert!(!applied.matches(&changed));
    changed.schema = 99;
    changed.tier = Tier::DEFAULT;
    changed.apps.clear();
    applied.apply_to(&mut changed);
    assert_eq!(changed.schema, 99);
    assert_eq!(changed.tier, settings.tier);
    assert_eq!(changed.apps, settings.apps);
}
```

Add failing engine assertions/tests in `rust/src/engine.rs`:

```rust
// In start_orders_components_and_records_timings after engine.start(...):
assert_eq!(
    engine.applied_config(),
    Some(crate::settings::AppliedConfig {
        tier: Tier { client: 3, server: 5 },
        apps: crate::settings::default_settings().apps,
    })
);
// After engine.stop().unwrap():
assert!(engine.applied_config().is_none());

#[test]
fn applied_config_tracks_restart_and_clears_on_stop_or_failed_restart() {
    let tmp = tempfile::TempDir::new().unwrap();
    let layout = test_layout(&tmp);
    let calls = Arc::new(Mutex::new(Vec::new()));
    let engine = Engine::with_backend(layout.clone(), Arc::new(FakeBackend::new(calls))).unwrap();
    assert!(engine.restart(&Manifest::embedded().unwrap()).is_err());

    let mut first = crate::settings::default_settings();
    first.tier = Tier { client: 2, server: 3 };
    save_settings(&layout, &first).unwrap();
    engine.start(&Manifest::embedded().unwrap()).unwrap();

    let mut second = first.clone();
    second.tier = Tier { client: 4, server: 6 };
    second.apps.push(crate::settings::RoutedApp {
        name: "Dota 2".to_string(),
        match_kind: crate::settings::AppMatch::ProgramName,
        value: "dota2".to_string(),
    });
    save_settings(&layout, &second).unwrap();
    assert_eq!(engine.applied_config().unwrap().tier, first.tier);

    let report = engine.restart(&Manifest::embedded().unwrap()).unwrap();
    assert_eq!(report.tier, second.tier);
    assert_eq!(report.apps, second.apps.len());
    assert_eq!(
        engine.applied_config(),
        Some(crate::settings::AppliedConfig::from_settings(&second))
    );

    fs::remove_file(layout.wireguard_conf()).unwrap();
    assert!(engine.restart(&Manifest::embedded().unwrap()).is_err());
    assert!(!engine.is_running());
    assert!(engine.applied_config().is_none());
}
```

In `start_failure_rolls_back_started_components` add `assert!(engine.applied_config().is_none());`. In `exited_children_are_reconciled_so_gui_can_restart`, after `assert!(!engine.is_running());` add `assert!(engine.applied_config().is_none());`.

- [ ] **Step 2: Run the tests to verify they fail.**

Run from `rust/`: `cargo test settings::tests::applied_config engine::tests::applied_config engine::tests::start_orders --locked`
Expected: FAIL because `AppliedConfig`, `applied_config`, and `restart` do not exist.

- [ ] **Step 3: Implement the snapshot and restart.**

- In `settings.rs`, add `AppliedConfig` and the three methods; `matches` compares only `tier` and `apps`; `apply_to` overwrites only `settings.tier` and `settings.apps` (not `schema`).
- In `engine.rs`, add `applied: Option<settings::AppliedConfig>` to `EngineInner`, initialized `None`. In `start`, store `Some(settings::AppliedConfig::from_settings(&settings))` only alongside assigning `inner.running = Some(...)` on success. Clear `inner.applied = None` in `stop()`, whenever `take_stale_children` takes stale children, and ensure failed starts leave it `None` (do not set before success).
- `Engine::applied_config` locks `inner` and returns `inner.applied.clone()`. Add `Engine::restart` that returns `Err("LLG is not running.".to_string())` when `!self.is_running()`, then calls `self.stop()?` and `self.start(manifest)`.

- [ ] **Step 4: Run the tests to verify they pass.**

Run from `rust/`: `cargo test settings engine --locked`
Expected: PASS.

- [ ] **Step 5: Commit.**

```bash
git add rust/src/settings.rs rust/src/engine.rs
git commit -m "Track applied routing config in the engine"
```

---

### Task 2: GUI drift, gating, restart, and revert actions

**Files:**
- Modify: `rust/src/gui.rs`

**Interfaces:**
- Consumes: Task 1 `settings::AppliedConfig::{from_settings, matches, apply_to}`, `Engine::applied_config`, `Engine::restart`.
- Produces (private unless noted):
  - `Action::RestartEngine`, `Action::RevertConfig`
  - `ActionOutcome::EngineRestarted(Vec<StageTiming>)`, `ActionOutcome::ConfigReverted`
  - `fn config_drifted(running: bool, applied: Option<&AppliedConfig>, current: &Settings) -> bool`
  - `fn restart_engine_enabled(busy: bool, deps_ready: bool, running: bool, drifted: bool) -> bool`
  - `fn revert_changes_enabled(busy: bool, running: bool, drifted: bool) -> bool`
  - `fn revert_settings_to_applied(layout: &Layout, applied: &AppliedConfig) -> Result<(), String>`
  - `LlgApp` field `applied_config: Option<AppliedConfig>` refreshed from `engine.applied_config()` when running, `None` otherwise.

- [ ] **Step 1: Write failing tests** in `rust/src/gui.rs`:

```rust
#[test]
fn config_drift_detects_tier_and_apps_and_clears_on_revert() {
    let settings = settings::default_settings();
    let applied = AppliedConfig::from_settings(&settings);
    assert!(!config_drifted(false, Some(&applied), &settings));
    assert!(!config_drifted(true, None, &settings));
    assert!(!config_drifted(true, Some(&applied), &settings));

    let mut tier_changed = settings.clone();
    tier_changed.tier = Tier { client: 2, server: 2 };
    assert!(config_drifted(true, Some(&applied), &tier_changed));
    let mut reverted = tier_changed.clone();
    applied.apply_to(&mut reverted);
    assert!(!config_drifted(true, Some(&applied), &reverted));

    let mut apps_changed = settings.clone();
    apps_changed.apps.pop();
    assert!(config_drifted(true, Some(&applied), &apps_changed));
    let mut order_changed = settings.clone();
    order_changed.apps.reverse();
    assert!(config_drifted(true, Some(&applied), &order_changed));
}

#[test]
fn restart_revert_gating_helpers() {
    assert!(restart_engine_enabled(false, true, true, true));
    assert!(!restart_engine_enabled(true, true, true, true));
    assert!(!restart_engine_enabled(false, false, true, true));
    assert!(!restart_engine_enabled(false, true, false, true));
    assert!(!restart_engine_enabled(false, true, true, false));
    assert!(revert_changes_enabled(false, true, true));
    assert!(!revert_changes_enabled(true, true, true));
    assert!(!revert_changes_enabled(false, false, true));
    assert!(!revert_changes_enabled(false, true, false));
}

#[test]
fn revert_settings_restores_applied_tier_and_apps() {
    let tmp = tempfile::TempDir::new().unwrap();
    let layout = layout(&tmp);
    let applied = AppliedConfig {
        tier: Tier { client: 2, server: 4 },
        apps: vec![RoutedApp {
            name: "CS2".to_string(),
            match_kind: AppMatch::ProgramName,
            value: "cs2".to_string(),
        }],
    };
    let mut changed = settings::default_settings();
    changed.tier = Tier { client: 7, server: 7 };
    changed.apps.clear();
    settings::save_settings(&layout, &changed).unwrap();
    let wg_before = fs::read(layout.wireguard_conf()).unwrap();

    revert_settings_to_applied(&layout, &applied).unwrap();
    let loaded = settings::load_settings(&layout).unwrap();
    assert_eq!(loaded.tier, applied.tier);
    assert_eq!(loaded.apps, applied.apps);
    assert_eq!(fs::read(layout.wireguard_conf()).unwrap(), wg_before);
}

#[test]
fn restart_and_revert_actions_require_running_engine() {
    let tmp = tempfile::TempDir::new().unwrap();
    let layout = layout(&tmp);
    let engine = Arc::new(Engine::new(layout.clone()).unwrap());
    let manifest = Manifest::embedded().unwrap();
    for action in [Action::RestartEngine, Action::RevertConfig] {
        let err = run_action_inner(action, &layout, &manifest, &engine, &mut |_| {}).unwrap_err();
        assert!(err.contains("not running"), "error was: {err}");
    }
}
```

- [ ] **Step 2: Run the tests to verify they fail.**

Run from `rust/`: `cargo test gui::tests::config_drift gui::tests::restart_revert gui::tests::revert_settings gui::tests::restart_and_revert --locked`
Expected: FAIL because the variants/helpers/field do not exist.

- [ ] **Step 3: Implement actions and state.**

- Add `RestartEngine` and `RevertConfig` to `Action`, and `EngineRestarted(Vec<StageTiming>)` / `ConfigReverted` to `ActionOutcome`.
- In `run_action_inner`: remove `ensure_not_running(engine)?;` from `ResetToDefaults`, `AddApp`, `RemoveApp`, and `SetTier`; keep it for `ImportConfig`. Add `RestartEngine` calling `engine.restart(manifest)?` and returning `EngineRestarted(report.stages)`. Add `RevertConfig` requiring `engine.applied_config().ok_or_else(|| "LLG is not running.".to_string())?`, then `revert_settings_to_applied(layout, &applied)?` and `ConfigReverted`.
- `revert_settings_to_applied` loads current settings, calls `applied.apply_to(&mut current)`, saves via `settings::save_settings`.
- Change `can_edit_routing` to `!self.busy` only.
- Add `applied_config: Option<AppliedConfig>` to `LlgApp`, initialize `None`, and in `refresh` set it to `self.engine.applied_config()` when `self.engine_status.running`, else `None`.
- Add the three free helper functions with the signatures above; `config_drifted` returns `running && applied.map(|a| !a.matches(current)).unwrap_or(false)`.
- Add outcome messages: `EngineRestarted(stages)` -> `"LLG restarted in {} ms."` with summed durations; `ConfigReverted` -> `"Changes reverted to the running configuration."`.

- [ ] **Step 4: Run the tests to verify they pass.**

Run from `rust/`: `cargo test gui::tests --locked`
Expected: PASS.

- [ ] **Step 5: Commit.**

```bash
git add rust/src/gui.rs
git commit -m "Add restart and revert actions with drift detection"
```

---

### Task 3: Shared footer controls, running-edit hints, and docs

**Files:**
- Modify: `rust/src/gui.rs`
- Modify: `README.md`
- Modify: `docs/linux-client.md`
- Modify: `docs/windows-client.md`
- Modify: `docs/quick-start.md`
- Modify: `docs/troubleshooting.md`

**Interfaces:**
- Consumes: Task 2 `config_drifted`, `restart_engine_enabled`, `revert_changes_enabled`, actions/outcomes, `LlgApp.applied_config`.
- Produces (private to `gui.rs`): `LlgApp::show_engine_footer(&mut self, ui: &mut egui::Ui, ctx: &egui::Context)`.

- [ ] **Step 1: Implement the footer and hint changes** in `rust/src/gui.rs`.

- In `eframe::App::ui`, after polling and before `CentralPanel::default().show(...)`, call `self.show_engine_footer(ui, &ctx)` (inside `ui` so the panel is added before the central panel).
- `show_engine_footer` uses `egui::Panel::bottom("engine_footer").show(ui, |ui| { ... })` with a horizontal row of buttons in this order: `Start LLG`, `Stop LLG`, `Restart LLG`, `Revert changes`.
- Button enablement: Start uses existing `start_engine_enabled(self.busy, ready, running)`; Stop uses existing `stop_engine_enabled(self.busy, running)`; Restart uses `restart_engine_enabled(self.busy, ready, running, drifted)`; Revert uses `revert_changes_enabled(self.busy, running, drifted)`, where `drifted = config_drifted(running, self.applied_config.as_ref(), &self.settings)`. Clicking calls `start_worker` with `StartEngine`, `StopEngine`, `RestartEngine`, or `RevertConfig` after the panel closure.
- Remove the Start/Stop button row from the Config tab's LLG group; keep the heading, running/not-running label, dependency hint, and prerequisite notes there.
- Change running hints in Config and Applications from `"Stop LLG to change tiers and applications."` to `"Changes apply after restarting LLG."`. In the Add application dialog change `"Stop LLG before adding applications."` to `"Wait for the current operation to finish."` since edits are now allowed while running and blocked only while busy.

- [ ] **Step 2: Run GUI tests and compile check.**

Run from `rust/`: `cargo test gui::tests --locked`
Expected: PASS.

- [ ] **Step 3: Update user documentation.**

Update wording that claims controls are disabled or edits require stopping LLG:
- `README.md`: mention the shared footer with Start, Stop, Restart, and Revert; tier/app edits can be made while running and applied with **Restart LLG**, or undone with **Revert changes**.
- `docs/linux-client.md`: replace the stopped-required tier/controls paragraphs and describe **Restart LLG**/**Revert changes** in the shared footer and the changed-tier flow.
- `docs/windows-client.md`: same updates for tier and application control wording, and mention the footer buttons across tabs.
- `docs/quick-start.md`: remove "Changing tiers, apps, or config needs LLG stopped" for tier/apps; state tier/app changes while running need **Restart LLG** (or **Revert changes** to undo), while WireGuard config import still needs LLG stopped.
- `docs/troubleshooting.md`: update both `"LLG is running. Stop LLG before changing settings." / controls disabled` entries to say tier/app changes are allowed while running but need **Restart LLG** to apply, while importing a WireGuard config still requires stopping LLG.

- [ ] **Step 4: Run full verification.**

From `rust/`:

```bash
cargo test --locked
cargo build --release --locked
```

Expected: all tests pass and release build succeeds. If `cargo-xwin` and the Windows target are available, also run `cargo xwin check --tests --locked --target x86_64-pc-windows-msvc`; otherwise note Windows compilation was not run locally.

- [ ] **Step 5: Commit.**

```bash
git add rust/src/gui.rs README.md docs/linux-client.md docs/windows-client.md docs/quick-start.md docs/troubleshooting.md
git commit -m "Add shared footer controls for restart and revert"
```
