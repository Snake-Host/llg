# LLG Auto-Update, UDPspeeder Checksum Option, Tier Naming, and Docs Clarity Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add LLG-only auto-update with user confirmation, guard dependency manifest updates to the tested compatibility line, pass `--disable-checksum` to `speederv2`, rename routing-tier `T0..T7` labels to `S0..S7`, and clarify the VPS-path limitation in docs.

**Architecture:** A new `rust/src/update.rs` handles GitHub release checks, SHA-256SUMS verification, staging, and platform-safe binary replacement; the existing GUI worker flow prompts the user and applies prepared updates. Dependency updates keep using the existing per-platform runtime manifest, filtered by a compatibility guard against the embedded manifest. Small changes update `speederv2` arguments, UI/CLI tier labels, and documentation.

**Tech Stack:** Rust 2021, egui/eframe 0.38, existing `ureq`/`serde_json`/`sha2`, existing Windows `windows` crate and platform process helpers.

**Spec:** [docs/superpowers/specs/2027-01-01-auto-update-and-consistency-design.md](../specs/2027-01-01-auto-update-and-consistency-design.md)

## Global Constraints

- Auto-update applies only to the LLG binary, never to runtime dependencies.
- Never install without user confirmation; **Later** dismisses for the session.
- Check stable releases only from `https://api.github.com/repos/Snake-Host/llg/releases/latest` with a `User-Agent`; failures are silent/logged for the automatic check.
- Verify the downloaded binary against the release's `SHA256SUMS` asset for the exact platform filename before any replacement.
- Download/checksum/stage before stopping the engine; failures after stopping attempt to restart the engine if the old process is still alive.
- Dependency updates remain the separate **Check dependency updates** action from the `runtime` manifest. Accept only versions at least the embedded tested version with the same all-but-last numeric components (`1.14.11 -> 1.14.12` allowed; `1.15.0` and `1.14.10` ignored; rollback to `1.14.11` allowed; `20261202.0 -> 20261202.1` allowed).
- Routing storage stays `Tier { client: u8, server: u8 }`; only labels/docs move from `T0..T7` to `S0..S7`.
- `--disable-checksum` is passed unconditionally to client `speederv2`, not exposed as an LLG flag; docs note the server must also enable it.
- Preserve `LLG_HOME` contents and existing settings schema during LLG updates.
- Keep `llg update` CLI out of scope for this implementation (internal `--apply-update-helper` mode is still required on Windows).

## Review Focus

- Download, checksum, or staging failure during LLG update leaves the old executable and running engine untouched, with no leftover staged artifact.
- Offline/rate-limited/malformed GitHub response never blocks GUI startup or shows an install prompt; manual check reports an error.
- Dependency manifest with newer minor (`1.15.0`), older same-line (`1.14.10`), or malformed version is ignored without changing installed deps, while `1.14.12` and rollback to embedded `1.14.11` work.
- Unwritable/missing executable directory or failed binary rename reports an error and leaves the old binary intact.
- Existing settings with `server: 5` still load and display as `S5` with no schema migration.

---

### Task 1: Dependency manifest compatibility guard

**Files:**
- Modify: `rust/src/manifest.rs`
- Modify: `rust/src/gui.rs`
- Test: `rust/src/manifest.rs` tests

**Interfaces:**
- Consumes: existing `Manifest`, `Component`, `Action::UpdateDependencies` in `gui.rs`.
- Produces:
  - `pub fn version_in_test_line(remote: &str, tested: &str) -> bool` in `manifest.rs`
  - `pub fn compatible_remote_manifest(embedded: &Manifest, remote: &Manifest) -> Manifest` in `manifest.rs`

- [ ] **Step 1: Write failing tests in `rust/src/manifest.rs`**

```rust
#[test]
fn version_in_test_line_accepts_only_same_line_newer_or_embedded() {
    assert!(version_in_test_line("1.14.12", "1.14.11"));
    assert!(version_in_test_line("1.14.11", "1.14.11"));
    assert!(!version_in_test_line("1.15.0", "1.14.11"));
    assert!(!version_in_test_line("1.14.10", "1.14.11"));
    assert!(version_in_test_line("20261202.1", "20261202.0"));
    assert!(!version_in_test_line("20261203.0", "20261202.0"));
    assert!(!version_in_test_line("1.14.x", "1.14.11"));
    assert!(!version_in_test_line("", "1.14.11"));
}

#[test]
fn compatible_remote_manifest_filters_incompatible_and_unknown_components() {
    let embedded = Manifest::parse(VALID).unwrap();
    let remote_text = VALID
        .replace("\"version\": \"20261202.0\"", "\"version\": \"20261202.1\"");
    let remote = Manifest::parse(&remote_text).unwrap();
    let filtered = compatible_remote_manifest(&embedded, &remote);
    assert_eq!(filtered.components["speederv2"].version, "20261202.1");
    assert!(!compatible_remote_manifest(&embedded, &embedded).components.is_empty());

    let incompatible = Manifest::parse(
        &VALID.replace("\"version\": \"20261202.0\"", "\"version\": \"20261203.0\""),
    )
    .unwrap();
    assert!(compatible_remote_manifest(&embedded, &incompatible)
        .components
        .is_empty());

    let mut extra = remote.clone();
    extra.components.insert(
        "other".to_string(),
        extra.components["speederv2"].clone(),
    );
    let filtered = compatible_remote_manifest(&embedded, &extra);
    assert!(!filtered.components.contains_key("other"));
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run from `rust/`: `cargo test manifest::tests::version_in_test_line --locked`
Expected: FAIL because `version_in_test_line` is not defined.

- [ ] **Step 3: Implement the guard in `rust/src/manifest.rs`**

Parse dot-separated numeric versions with at least two segments, rejecting any non-numeric segment. `version_in_test_line` requires equal segments except the last, and the remote numeric tuple `>=` the tested tuple. `compatible_remote_manifest` clones `remote`, retaining only components that exist in `embedded` and satisfy `version_in_test_line`.

- [ ] **Step 4: Integrate in `rust/src/gui.rs`**

In `Action::UpdateDependencies`, after `Manifest::fetch(...)`, replace the fetched manifest with `manifest::compatible_remote_manifest(manifest, &remote)`. If `compatible.components.is_empty()`, return `Ok(ActionOutcome::DepsUpdated(Vec::new()))` without calling `ops::update_dependencies`. Otherwise pass `&compatible` to `ops::update_dependencies`.

- [ ] **Step 5: Run tests and check**

Run from `rust/`: `cargo test manifest::tests --locked && cargo check --locked`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add rust/src/manifest.rs rust/src/gui.rs
git commit -m "Guard dependency updates to the embedded compatibility line"
```

---

### Task 2: LLG update check, verification, and binary replacement core

**Files:**
- Create: `rust/src/update.rs`
- Modify: `rust/src/main.rs` (add `mod update;`)
- Test: `rust/src/update.rs` tests

**Interfaces:**
- Consumes: `crate::VERSION`, `crate::assets::set_file_mode`, `crate::deps::verify_sha256`, `crate::platform::{process_identity, process_alive}`, `ureq`.
- Produces:
  - `pub const RELEASES_API_URL: &str`
  - `#[derive(Clone, Debug, PartialEq, Eq)] pub struct UpdateInfo { pub version: String, pub tag: String, pub release_url: String, pub asset_name: String, pub asset_url: String, pub checksums_url: String }`
  - `pub fn asset_version(version: &str) -> String`
  - `pub fn release_asset_name_for_os(version: &str, os: &str) -> String`
  - `pub fn is_version_newer(candidate: &str, current: &str) -> Result<bool, String>`
  - `pub fn parse_latest_release_for_os(body: &str, current: &str, os: &str) -> Result<Option<UpdateInfo>, String>`
  - `pub fn check_for_update(current: &str) -> Result<Option<UpdateInfo>, String>`
  - `pub fn parse_sha256sums(text: &str, asset_name: &str) -> Result<String, String>`
  - `pub fn verify_file_checksum(path: &Path, sums_text: &str, asset_name: &str) -> Result<(), String>`
  - `pub fn replace_binary(staged: &Path, target: &Path) -> Result<(), String>`
  - `pub struct PreparedUpdate { pub info: UpdateInfo, pub staged_path: PathBuf }`
  - `pub fn prepare_update_with_fetcher(info: &UpdateInfo, current_exe: &Path, fetch_text: &mut dyn FnMut(&str) -> Result<String, String>, fetch_file: &mut dyn FnMut(&str, &Path) -> Result<(), String>) -> Result<PreparedUpdate, String>`
  - `pub fn prepare_update(info: &UpdateInfo, current_exe: &Path) -> Result<PreparedUpdate, String>`
  - `pub fn install_prepared(prepared: PreparedUpdate, current_exe: &Path) -> Result<(), String>`
  - `pub fn cleanup_update_artifacts(current_exe: &Path)`
  - `pub fn maybe_run_update_helper(args: &[String]) -> Option<Result<(), String>>`

- [ ] **Step 1: Write failing tests in `rust/src/update.rs`**

Cover these exact cases:

```rust
#[test]
fn asset_names_match_build_sh_rules() {
    assert_eq!(asset_version("0.2.3"), "0.2.3");
    assert_eq!(asset_version("0.2.3-rc.4"), "0.2.3-rc4");
    assert_eq!(
        release_asset_name_for_os("0.2.4", "linux"),
        "llg-0.2.4-linux-x86_64"
    );
    assert_eq!(
        release_asset_name_for_os("0.2.4", "windows"),
        "llg-0.2.4-windows-x86_64.exe"
    );
}

#[test]
fn semver_comparison_handles_prereleases_and_no_downgrade() {
    assert!(is_version_newer("0.2.4", "0.2.3").unwrap());
    assert!(is_version_newer("0.2.3", "0.2.3-rc.4").unwrap());
    assert!(!is_version_newer("0.2.3-rc.4", "0.2.3").unwrap());
    assert!(is_version_newer("0.2.3-rc.10", "0.2.3-rc.2").unwrap());
    assert!(!is_version_newer("0.2.3", "0.2.3").unwrap());
    assert!(is_version_newer("bad", "0.2.3").is_err());
}

#[test]
fn parse_latest_release_finds_platform_asset_and_checksums() {
    let body = r#"{
        "tag_name": "v0.2.4",
        "html_url": "https://github.com/Snake-Host/llg/releases/tag/v0.2.4",
        "assets": [
            {"name": "llg-0.2.4-linux-x86_64", "browser_download_url": "https://example.invalid/llg-linux"},
            {"name": "llg-0.2.4-windows-x86_64.exe", "browser_download_url": "https://example.invalid/llg-win"},
            {"name": "SHA256SUMS", "browser_download_url": "https://example.invalid/SHA256SUMS"}
        ]
    }"#;
    let info = parse_latest_release_for_os(body, "0.2.3", "linux")
        .unwrap()
        .unwrap();
    assert_eq!(info.version, "0.2.4");
    assert_eq!(info.asset_name, "llg-0.2.4-linux-x86_64");
    assert_eq!(info.asset_url, "https://example.invalid/llg-linux");
    assert!(parse_latest_release_for_os(body, "0.2.4", "linux")
        .unwrap()
        .is_none());
    let missing = body.replace("SHA256SUMS", "OTHER");
    assert!(parse_latest_release_for_os(&missing, "0.2.3", "linux").is_err());
    assert!(parse_latest_release_for_os("{not json", "0.2.3", "linux").is_err());
}

#[test]
fn checksum_parsing_and_verification_reject_mismatch() {
    let tmp = tempfile::TempDir::new().unwrap();
    let file = tmp.path().join("asset.bin");
    std::fs::write(&file, b"hello").unwrap();
    let hash = {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(b"hello");
        hasher.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>()
    };
    let sums = format!("{hash}  asset.bin\n");
    assert_eq!(parse_sha256sums(&sums, "asset.bin").unwrap(), hash);
    verify_file_checksum(&file, &sums, "asset.bin").unwrap();
    let bad = format!("{}  asset.bin\n", "0".repeat(64));
    assert!(verify_file_checksum(&file, &bad, "asset.bin")
        .unwrap_err()
        .contains("sha256"));
    assert!(parse_sha256sums(&sums, "other.bin").is_err());
}

#[test]
fn prepare_failure_removes_staged_file_and_leaves_target_untouched() {
    let tmp = tempfile::TempDir::new().unwrap();
    let current = tmp.path().join("llg-linux-x86_64");
    std::fs::write(&current, b"old").unwrap();
    let info = UpdateInfo {
        version: "0.2.4".to_string(),
        tag: "v0.2.4".to_string(),
        release_url: "https://example.invalid/release".to_string(),
        asset_name: "llg-0.2.4-linux-x86_64".to_string(),
        asset_url: "https://example.invalid/llg".to_string(),
        checksums_url: "https://example.invalid/SHA256SUMS".to_string(),
    };
    let mut fetch_text = |_url: &str| Ok(format!("{}  llg-0.2.4-linux-x86_64\n", "0".repeat(64)));
    let mut fetch_file = |_url: &str, dest: &std::path::Path| std::fs::write(dest, b"new");
    let err = prepare_update_with_fetcher(&info, &current, &mut fetch_text, &mut fetch_file)
        .unwrap_err();
    assert!(err.contains("sha256"), "{err}");
    assert_eq!(std::fs::read(&current).unwrap(), b"old");
    let leftovers: Vec<_> = std::fs::read_dir(tmp.path())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains(".update-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn prepare_success_and_replace_binary_are_atomic() {
    let tmp = tempfile::TempDir::new().unwrap();
    let current = tmp.path().join("llg-linux-x86_64");
    std::fs::write(&current, b"old").unwrap();
    let new_bytes = b"new-binary";
    let hash = {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(new_bytes);
        h.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>()
    };
    let info = UpdateInfo {
        version: "0.2.4".to_string(),
        tag: "v0.2.4".to_string(),
        release_url: "https://example.invalid/release".to_string(),
        asset_name: "llg-0.2.4-linux-x86_64".to_string(),
        asset_url: "https://example.invalid/llg".to_string(),
        checksums_url: "https://example.invalid/SHA256SUMS".to_string(),
    };
    let mut fetch_text = |_url: &str| Ok(format!("{hash}  llg-0.2.4-linux-x86_64\n"));
    let mut fetch_file = |_url: &str, dest: &std::path::Path| std::fs::write(dest, new_bytes);
    let prepared = prepare_update_with_fetcher(&info, &current, &mut fetch_text, &mut fetch_file)
        .unwrap();
    assert_eq!(std::fs::read(&prepared.staged_path).unwrap(), new_bytes);
    replace_binary(&prepared.staged_path, &current).unwrap();
    assert_eq!(std::fs::read(&current).unwrap(), new_bytes);
    let err = replace_binary(&tmp.path().join("missing"), &current).unwrap_err();
    assert!(!err.is_empty());
    assert_eq!(std::fs::read(&current).unwrap(), new_bytes);
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run from `rust/`: `cargo test update::tests --locked`
Expected: FAIL because module `update` and its functions do not exist.

- [ ] **Step 3: Implement `rust/src/update.rs` and add `mod update;` to `rust/src/main.rs`**

Use `ureq` like `manifest::fetch` with `.https_only(true)`, a 15s/60s timeout, response size limit, and a `User-Agent` header derived from `crate::VERSION`. `check_for_update` requests `RELEASES_API_URL` with the current OS (`std::env::consts::OS`). `prepare_update_with_fetcher` requires HTTPS URLs, downloads `checksums_url`, parses the exact asset hash, downloads `asset_url` to a staged path, verifies SHA-256, and sets executable mode on Unix; remove the staged path on any error. Stage Linux files beside the target as `.<filename>.update-<pid>` so rename is same-filesystem; stage Windows files in `std::env::temp_dir()` as `llg-update-<pid>.exe`. `prepare_update` calls the fetcher version with real HTTP helpers.

`replace_binary` uses `std::fs::rename` and returns a descriptive error without modifying the target if the staged file is missing or rename fails.

`install_prepared`: on Linux call `replace_binary`, then spawn `current_exe` with no arguments; on Windows spawn the staged helper copy with `Command::new(&prepared.staged_path).arg("--apply-update-helper").arg(parent_pid).arg(parent_start_time).arg(parent_name).arg(current_exe)` and let the helper wait/replace/restart. On non-Windows `maybe_run_update_helper` returns `None`; on Windows it recognizes only the 5-argument helper mode, waits for the parent using `platform::process_alive`, backs up the target to `<filename>.old`, copies itself to the target, spawns the target, restores the backup on failure, and leaves best-effort cleanup to `cleanup_update_artifacts` (call at GUI startup) plus the helper.

- [ ] **Step 4: Run tests and check**

Run from `rust/`: `cargo test update::tests --locked && cargo check --locked`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add rust/src/update.rs rust/src/main.rs
git commit -m "Add LLG update check, verification, and replacement core"
```

---

### Task 3: GUI auto-update prompt, About check, and helper entry point

**Files:**
- Modify: `rust/src/gui.rs`
- Modify: `rust/src/main.rs`
- Test: `rust/src/gui.rs` tests

**Interfaces:**
- Consumes: Task 2 `update` module functions and `UpdateInfo`.
- Produces: GUI `Action::InstallLlgUpdate(update::UpdateInfo)`, `ActionOutcome::LlgUpdated`, startup check state, About check button, renamed dependency button, main internal helper dispatch.

- [ ] **Step 1: Add failing GUI helper test in `rust/src/gui.rs`**

Extract the update prompt decision helper so it is testable:

```rust
fn should_show_update_prompt(
    available: Option<&update::UpdateInfo>,
    dismissed: bool,
) -> bool {
    available.is_some() && !dismissed
}

#[test]
fn update_prompt_only_shows_when_available_and_not_dismissed() {
    let info = update::UpdateInfo {
        version: "0.2.4".to_string(),
        tag: "v0.2.4".to_string(),
        release_url: "https://example.invalid".to_string(),
        asset_name: "llg-0.2.4-linux-x86_64".to_string(),
        asset_url: "https://example.invalid/llg".to_string(),
        checksums_url: "https://example.invalid/SHA256SUMS".to_string(),
    };
    assert!(!should_show_update_prompt(None, false));
    assert!(should_show_update_prompt(Some(&info), false));
    assert!(!should_show_update_prompt(Some(&info), true));
}
```

- [ ] **Step 2: Run test to verify it fails**

Run from `rust/`: `cargo test gui::tests::update_prompt_only_shows_when_available_and_not_dismissed --locked`
Expected: FAIL because helper does not exist.

- [ ] **Step 3: Implement GUI update flow**

In `gui.rs`:
- Add `use crate::update;` and fields `available_update: Option<update::UpdateInfo>`, `update_prompt_dismissed: bool`, `update_check_started: bool`, `update_check_rx: Option<mpsc::Receiver<Result<Option<update::UpdateInfo>, String>>>`, `manual_update_check: bool`, `close_after_update: bool`, `about_status: Option<String>`.
- In `LlgApp::new` call `update::cleanup_update_artifacts(&current_exe)` best effort.
- Add `start_update_check(&mut self, ctx: &egui::Context, manual: bool)`: if a check is already running, set `manual_update_check |= manual` and return; otherwise spawn a thread calling `update::check_for_update(crate::VERSION)` and repaint. Call automatic check once from `ui()` when `!self.update_check_started`. Add `poll_update_check(&mut self)` called from `ui()` before rendering: on `Ok(Some(info))` set `available_update`, reset dismissal; on `Ok(None)` with manual set `about_status = Some("LLG is up to date.")`; on `Err(err)` with manual set `self.error = Some(err)`, otherwise log redacted warning and stay silent.
- Render a modal `egui::Window::new("Update available")` when `should_show_update_prompt(self.available_update.as_ref(), self.update_prompt_dismissed)`. Show current/available versions and clickable release link; **Update now** starts `Action::InstallLlgUpdate(info)` and dismisses; **Later** sets dismissed. Do not download on Later.
- Change `show_about_tab` to take `ctx: &egui::Context`, add an enabled-enabled-by-`!self.busy` **Check for LLG updates** button calling `start_update_check(ctx, true)`, and show `about_status` if any.
- Rename Config dependencies button text from `Check for updates` to `Check dependency updates`; its action stays `Action::UpdateDependencies`.
- Add `Action::InstallLlgUpdate(update::UpdateInfo)` and `ActionOutcome::LlgUpdated`. In `run_action_inner`: get `current_exe`, call `update::prepare_update(&info, &current_exe)` first; then `let was_running = engine.is_running(); if was_running { engine.stop()?; }`; call `update::install_prepared(prepared, &current_exe)`; on error, if `was_running` attempt `engine.start(manifest)` and include a restart failure note in the returned error. On success return `LlgUpdated`.
- In `finish_outcome`, `LlgUpdated` sets message and `close_after_update = true`. In `ui()`, when `close_after_update` is true, call `ctx.send_viewport_cmd(egui::ViewportCommand::Close)`.

- [ ] **Step 4: Wire Windows helper mode in `rust/src/main.rs`**

At the beginning of `main` after the Windows console hide call, collect raw args and call `update::maybe_run_update_helper(&args)`; if it returns `Some(result)`, exit with 0 or print error and exit 1 without opening logging/GUI. This path must execute before `parse_cli_command`.

- [ ] **Step 5: Run tests and cross-check**

Run from `rust/`: `cargo test --locked`
Expected: PASS.
Run from `rust/` if available: `cargo xwin check --tests --locked --target x86_64-pc-windows-msvc`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add rust/src/gui.rs rust/src/main.rs
git commit -m "Prompt for LLG updates in the GUI and add update helper entry"
```

---

### Task 4: Pass `--disable-checksum` to `speederv2`

**Files:**
- Modify: `rust/src/engine.rs`
- Test: `rust/src/engine.rs`

**Interfaces:**
- Consumes: `speed_startup_args`.
- Produces: client `speederv2` invocation including `--disable-checksum`.

- [ ] **Step 1: Add failing assertion in `engine.rs` test `start_orders_components_and_records_timings`**

Add next to the existing `--disable-color` assertion:

```rust
assert!(speed_call.contains("--disable-checksum"), "{speed_call}");
```

- [ ] **Step 2: Run test to verify it fails**

Run from `rust/`: `cargo test engine::tests::start_orders_components_and_records_timings --locked`
Expected: FAIL because the argument is missing.

- [ ] **Step 3: Add the flag in `speed_startup_args`**

Insert `"--disable-checksum".to_string(),` after `"--disable-obscure".to_string(),`.

- [ ] **Step 4: Run test**

Run from `rust/`: `cargo test engine::tests::start_orders_components_and_records_timings --locked`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add rust/src/engine.rs
git commit -m "Pass --disable-checksum to speederv2"
```

---

### Task 5: Show download tiers as `S0..S7`

**Files:**
- Modify: `rust/src/gui.rs`
- Modify: `rust/src/main.rs`
- Modify: `rust/src/settings.rs`
- Test: `rust/src/gui.rs`, `rust/src/settings.rs`

**Interfaces:**
- Consumes: existing `Tier { client, server }`.
- Produces: `fn server_tier_label(server: u8) -> String` in `gui.rs`; all user-facing tier labels use `S`.

- [ ] **Step 1: Write failing tests**

In `rust/src/gui.rs`:

```rust
#[test]
fn server_tier_labels_use_s_prefix() {
    assert_eq!(server_tier_label(0), "S0");
    assert_eq!(server_tier_label(7), "S7");
}
```

In `rust/src/settings.rs` validation test, assert the tier error uses the new range:

```rust
let err = validate_settings(&settings).unwrap_err();
assert!(err.contains("S0..S7"), "error was: {err}");
```

- [ ] **Step 2: Run tests to verify they fail**

Run from `rust/`: `cargo test server_tier_labels_use_s_prefix --locked`
Expected: FAIL because helper does not exist.
Run from `rust/`: `cargo test settings_validation_rejects_bad_schema_tier_empty_duplicate --locked`
Expected: FAIL because the range message still says `T0..T7`.

- [ ] **Step 3: Update labels and messages**

In `gui.rs`, add `fn server_tier_label(server: u8) -> String { format!("S{server}") }`, use it for `selected_text` and selectable labels, and keep the summary format `C{}-S{}`. In `main.rs`, change `C{}-T{}` and `Tier: C{} / T{}` to `C{}-S{}` and `Tier: C{} / S{}`. In `settings.rs`, change the validation message expected range to `C0..C7 / S0..S7`.

- [ ] **Step 4: Run tests**

Run from `rust/`: `cargo test server_tier_labels_use_s_prefix --locked`
Expected: PASS.
Run from `rust/`: `cargo test settings_validation_rejects_bad_schema_tier_empty_duplicate --locked`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add rust/src/gui.rs rust/src/main.rs rust/src/settings.rs
git commit -m "Label download routing tiers as S0..S7"
```

---

### Task 6: Update documentation

**Files:**
- Modify: `README.md`
- Modify: `docs/quick-start.md`
- Modify: `docs/how-it-works.md`
- Modify: `docs/story.md`
- Modify: `docs/troubleshooting.md`
- Modify: `docs/fec-tiers.md`
- Modify: `docs/linux-client.md`
- Modify: `docs/windows-client.md`
- Modify: `docs/security.md`

**Interfaces:**
- Consumes: implemented behaviors from Tasks 1-5.
- Produces: consistent docs for auto-update, dependency manifest guard, `--disable-checksum`, `S0..S7`, and the VPS-path limitation.

- [ ] **Step 1: Add the VPS-path limitation clearly**

Add a prominent note near the top of `README.md`, `docs/quick-start.md`, and `docs/how-it-works.md`, plus brief notes in `docs/story.md` and `docs/troubleshooting.md`, stating clearly: LLG improves your Internet connection only when the problem is between you and your VPS (your PC/ISP path to the VPS); it cannot fix loss/latency beyond the VPS, on the game server/destination network, or on your local PC/Wi-Fi/LAN. Keep the VPS close to you to limit added latency.

- [ ] **Step 2: Document auto-update and separate dependency updates**

In README and Linux/Windows client guides:
- State that LLG checks for newer stable LLG releases on GUI startup and asks before installing; **Later** skips for the session; the update downloads/verifies the official binary and keeps settings/config/dependencies.
- Rename references to the dependencies button as **Check dependency updates**; state dependencies stay on the independently updated per-platform runtime manifest and are not changed by LLG auto-update.
- Document the compatibility guard examples: `1.14.11 -> 1.14.12` accepted; `1.15.0` and older `1.14.10` ignored until a newer LLG release embeds the new line.
- In `docs/troubleshooting.md`, update `Check for updates` references and add brief guidance for failed/offline LLG update checks and non-writable install folder errors.

- [ ] **Step 3: Document `--disable-checksum`**

In `docs/how-it-works.md` and `docs/security.md`, note that LLG passes `--disable-obscure --disable-checksum` to client `speederv2`, that the VPS `speederv2` must also pass `--disable-checksum` or packets are dropped, and that this disables UDPspeeder's CRC32 to save CPU/bandwidth while WireGuard still authenticates/integrity-checks the tunneled traffic.

- [ ] **Step 4: Replace all `T0..T7` tier labels**

Update README, `docs/fec-tiers.md`, `docs/quick-start.md`, `docs/linux-client.md`, `docs/windows-client.md`, and `docs/how-it-works.md` so Server (download) is `S0..S7` everywhere, removing `T1 = S1` / `Server Ty` wording and updating example tables to `C0 / S0`, etc. Do not edit historical files under `docs/superpowers/`.

- [ ] **Step 5: Verify docs**

Run from repo root: `grep -RniE '\bT[0-7]\b|Server `?T|C0 / T' README.md docs/*.md rust/src`
Expected: no tier-selector `T` references (historical specs/plans excluded).
Run: `grep -Rni "between you and your VPS" README.md docs/*.md`
Expected: matches in the updated docs.

- [ ] **Step 6: Run full test suite and commit**

Run from `rust/`: `cargo test --locked`
Expected: PASS.

```bash
git add README.md docs/quick-start.md docs/how-it-works.md docs/story.md docs/troubleshooting.md docs/fec-tiers.md docs/linux-client.md docs/windows-client.md docs/security.md
git commit -m "Document LLG updates, checksum option, S tiers, and VPS-path limit"
```

---

## Final Verification

Run from `rust/`:
```bash
cargo test --locked
cargo check --locked
```
Expected: all tests pass and no warnings treated as errors.

If `cargo-xwin` and the Windows target are available, run from `rust/`:
```bash
cargo xwin check --tests --locked --target x86_64-pc-windows-msvc
```
Expected: PASS.

Review the final diff against the design doc, including that no dependency auto-update was added, `LLG_HOME` files are untouched by LLG replacement, and docs no longer mention `T0..T7` selectors.
