# Version Display and About Tab Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Show the LLG version in the GUI, CLI help/version output, and Windows executable metadata; add an About tab with clickable links; then test and publish release candidate v0.2.3-rc.2.

**Architecture:** Rust code uses `CARGO_PKG_VERSION` through `crate::VERSION`; `build.rs` generates the Windows VERSIONINFO resource from the same package version. The egui GUI adds an About tab and version-aware window title/heading while keeping the shared footer.

**Tech Stack:** Rust 2021, egui/eframe 0.38, existing build script with Windows RC resource compilation, GitHub CLI for release publication.

**Spec:** [docs/superpowers/specs/2026-12-29-version-about-design.md](../specs/2026-12-29-version-about-design.md)

## Global Constraints

- Use `env!("CARGO_PKG_VERSION")` as the single runtime version source; never hard-code the version in Rust UI/CLI strings.
- Generate Windows `VERSIONINFO` from `CARGO_PKG_VERSION` in `build.rs`; keep existing icon resource intact.
- About tab needs no content network calls; Project/Releases links are clickable and open the default browser via platform helper; shared footer remains visible on all tabs.
- About tab order: Config, Applications, Traffic, About.
- `-V`, `--version`, and `version` keep printing `llg <version> (<os>)`.
- Release is `v0.2.3-rc.2` (prerelease), with Linux/Windows binaries, `SHA256SUMS`, licenses, quick-start, `VERSIONS.txt`, and refreshed runtime manifests.

## Review Focus

- Window title/heading and About tab must show `v<CARGO_PKG_VERSION>` consistently after future version bumps; test helper strings in Task 1.
- `--help` and `--version` on both binaries must report the same Cargo version; test helper output and verify real binaries in Task 2.
- Windows executable file properties must report ProductVersion/FileVersion `0.2.3-rc.2`; verify on the Windows VM in Task 2.
- About tab must be selectable, its links clickable to open the default browser, and keep the footer with Start/Stop/Restart/Revert available; verify layout in Linux manual check.
- Release candidate must be published as prerelease `v0.2.3-rc.2` with all expected assets and runtime manifests refreshed; verify via `gh release view`.

---

### Task 1: Version display, Windows metadata, and About tab

**Files:**
- Modify: `rust/src/main.rs`
- Modify: `rust/src/gui.rs`
- Modify: `rust/build.rs`
- Modify: `rust/src/platform/linux.rs`, `rust/src/platform/windows.rs`, `rust/src/platform/windows_process.rs`
- Test: `rust/src/main.rs` and `rust/src/gui.rs` test modules

**Interfaces:**
- Consumes: existing `VERSION: &str = env!("CARGO_PKG_VERSION")`.
- Produces:
  - `pub(crate) const VERSION: &str` in `rust/src/main.rs`
  - `fn format_version() -> String` in `rust/src/main.rs` (returns `llg <VERSION> (<OS>)`)
  - `fn help_text() -> String` in `rust/src/main.rs` (first line includes `v<VERSION>`)
  - `Tab::About` in `rust/src/gui.rs`
  - `fn app_display_name() -> String` in `rust/src/gui.rs` (returns `LossLessGaming v<VERSION>`)
  - `fn about_lines() -> Vec<String>` in `rust/src/gui.rs`
  - `fn about_links() -> [(&'static str, &'static str); 2]` in `rust/src/gui.rs`
  - `platform::open_url(url: &str) -> Result<(), String>` using `xdg-open` on Linux and `ShellExecuteW` on Windows
  - `LlgApp::show_about_tab(&mut self, ui: &mut egui::Ui)` in `rust/src/gui.rs`

- [ ] **Step 1: Write failing tests** in `rust/src/main.rs`:

```rust
#[test]
fn version_and_help_text_include_compile_time_version() {
    assert_eq!(
        format_version(),
        format!("llg {} ({})", env!("CARGO_PKG_VERSION"), env::consts::OS)
    );
    let help = help_text();
    assert!(
        help.starts_with(&format!("LossLessGaming (LLG) client v{}", env!("CARGO_PKG_VERSION"))),
        "{help}"
    );
}
```

In `rust/src/gui.rs` add:

```rust
#[test]
fn gui_version_title_and_about_lines_include_compile_time_version() {
    let version = crate::VERSION;
    assert_eq!(app_display_name(), format!("LossLessGaming v{version}"));
    let lines = about_lines();
    assert!(lines.iter().any(|line| line.contains(&format!("v{version}"))));
    assert!(lines.iter().any(|line| line.contains(env::consts::OS)));
    assert!(lines.iter().any(|line| line.contains(env::consts::ARCH)));
    assert!(lines.iter().any(|line| line.contains("AGPL-3.0-or-later")));
    let links = about_links();
    assert!(links.iter().any(|(label, url)| {
        *label == "Project" && *url == "https://github.com/Snake-Host/llg"
    }));
    assert!(links.iter().any(|(label, url)| {
        *label == "Releases" && *url == "https://github.com/Snake-Host/llg/releases"
    }));
}
```

- [ ] **Step 2: Run the tests to verify they fail.**

Run from `rust/`: `cargo test version_and_help_text_include_compile_time_version --locked`
Expected: FAIL because `format_version`, `help_text`, and `pub(crate) VERSION` do not exist.

Run from `rust/`: `cargo test gui_version_title_and_about_lines --locked`
Expected: FAIL because `app_display_name`, `about_lines`, and `Tab::About` do not exist.

- [ ] **Step 3: Implement version display and About tab.**

- In `main.rs`: make `VERSION` `pub(crate)`. Add `fn format_version() -> String` returning `format!("llg {} ({})", VERSION, env::consts::OS)` and use it for `CliCommand::Version`. Move the existing help string into `fn help_text() -> String` whose first line is `LossLessGaming (LLG) client v{VERSION}` and have `print_help()` print `help_text()`.
- In `gui.rs`: add `Tab::About`, a fourth selectable tab labeled `About` after Traffic, and `Tab::About => self.show_about_tab(ui)` in the tab match. Use `app_display_name()` for the top heading and for the `eframe::run_native` window title.
- Add `about_lines()` returning: app name/version (`LossLessGaming (LLG) v{VERSION}`), `Platform: <OS> / <ARCH>`, short routing description, `License: AGPL-3.0-or-later or commercial license.`, runtime components (`sing-box`, `UDPspeeder (speederv2)`, `WireGuard for Windows`), and third-party notices note. Add `about_links()` returning `Project` -> `https://github.com/Snake-Host/llg` and `Releases` -> `https://github.com/Snake-Host/llg/releases`. `show_about_tab` renders an `About` heading, each line, and clickable `ui.link(url)` rows; clicking calls `platform::open_url(url)` and sets `self.error` on failure. Add `platform::open_url` on both platforms (`xdg-open <url>` / `ShellExecuteW("open", url)`); the About tab itself makes no network calls.
- In `build.rs`: extract RC tool discovery/compile into a helper usable for two `.rc` files. Keep compiling `windows/llg.rc` for the icon. Generate `llg-version.rc` in `OUT_DIR` with `VERSIONINFO`: numeric FILEVERSION/PRODUCTVERSION parsed from the numeric semver parts of `CARGO_PKG_VERSION` (0.2.3 -> `0,2,3,0`), StringFileInfo `040904B0` with `CompanyName "LossLessGaming"`, `FileDescription "LossLessGaming (LLG)"`, `FileVersion "<version>"`, `InternalName "llg"`, `OriginalFilename "llg-windows-x86_64.exe"`, `ProductName "LossLessGaming"`, `ProductVersion "<version>"`, and VarFileInfo Translation `0x409, 1200`; compile and link that resource on Windows.

- [ ] **Step 4: Run tests and cross-compile check.**

Run from `rust/`: `cargo test --locked`
Expected: PASS.

Run from `rust/`: `cargo xwin check --tests --locked --target x86_64-pc-windows-msvc`
Expected: PASS.

- [ ] **Step 5: Commit.**

```bash
git add rust/src/main.rs rust/src/gui.rs rust/build.rs rust/src/platform/linux.rs rust/src/platform/windows.rs rust/src/platform/windows_process.rs
git commit -m "Show version in GUI and add About tab"
```

---

### Task 2: Docs, v0.2.3-rc.2 tests, and release candidate

**Files:**
- Modify: `README.md`
- Modify: `docs/quick-start.md`
- Modify: `docs/linux-client.md`
- Modify: `docs/windows-client.md`
- Modify: `rust/Cargo.toml`, `rust/Cargo.lock`, `VERSIONS.txt` (release bump)
- Release assets: `dist/llg-linux-x86_64`, `dist/llg-windows-x86_64.exe`, `dist/SHA256SUMS`, `dist/LLG-licenses.zip`

**Interfaces:**
- Consumes: Task 1 GUI/CLI version display and About tab.
- Produces: `v0.2.3-rc.2` tag/prerelease and refreshed runtime manifests.

- [ ] **Step 1: Update and commit documentation for version display and About tab.**

Update the tab lists in `README.md`, `docs/quick-start.md`, `docs/linux-client.md`, and `docs/windows-client.md` from Config/Applications/Traffic to include **About**; mention the version appears in the window title, heading, and About tab, plus `--version`/`--help`. Then:
```bash
git add README.md docs/quick-start.md docs/linux-client.md docs/windows-client.md
git commit -m "Document version display and About tab"
```

- [ ] **Step 2: Merge the feature branch into main and bump the version.**

From the repo root after implementation and documentation commits are verified:
```bash
git switch main
git merge 2026-12-29-version-about
```
Set `rust/Cargo.toml` and `rust/Cargo.lock` package version to `0.2.3-rc.2`, update `VERSIONS.txt` title to `LossLessGaming (LLG) v0.2.3-rc.2 repository file hashes` and current UTC timestamp, then:
```bash
git add rust/Cargo.toml rust/Cargo.lock VERSIONS.txt
git commit -m "release v0.2.3-rc.2"
git tag -a v0.2.3-rc.2 -m "LLG v0.2.3-rc.2"
git push origin main v0.2.3-rc.2
```

- [ ] **Step 3: Run full and quick verification.**

From `rust/`: `cargo test --locked`, `cargo build --release --locked`, and `cargo xwin check --tests --locked --target x86_64-pc-windows-msvc`; expect all pass.
From the repo root run `./rust/build.sh`, compute `dist/SHA256SUMS`, rebuild `dist/LLG-licenses.zip`, and verify `./dist/llg-linux-x86_64 --version` prints `llg 0.2.3-rc.2 (linux)` and `--help` includes `v0.2.3-rc.2`.
Copy the final Windows binary to the Windows 11 VM over SSH and verify `llg-windows-x86_64.exe --version` prints `llg 0.2.3-rc.2 (windows)` and PowerShell `(Get-Item ...).VersionInfo` reports ProductVersion/FileVersion `0.2.3-rc.2`; if practical, quick-check the GUI title and About tab via RDP/Remmina (including clickable links) and confirm no LLG processes/tunnel remain afterward.

- [ ] **Step 4: Publish the release candidate and upload runtime manifests.**

Create release notes summarizing the version display, clickable About tab links, Windows metadata, and the restart/revert footer feature, then:
```bash
gh release create v0.2.3-rc.2 --verify-tag --prerelease --title "LossLessGaming (LLG) v0.2.3-rc.2" \
  --notes-file /tmp/llg-release-notes-0.2.3-rc.2.md \
  dist/llg-linux-x86_64 dist/llg-windows-x86_64.exe dist/SHA256SUMS \
  docs/quick-start.md VERSIONS.txt LICENSE LICENSE-COMMERCIAL.md THIRD_PARTY_NOTICES.md \
  dist/LLG-licenses.zip
gh release upload runtime rust/manifests/runtime-manifest.json \
  rust/manifests/runtime-manifest-windows.json --clobber
```
Verify with `gh release view v0.2.3-rc.2 --json tagName,isPrerelease,isDraft,assets,url` that it is non-draft, prerelease, and has all expected assets; verify `git status --short` clean and local/remote main/tag match.

- [ ] **Step 5: Clean up.**

Delete the merged feature branch (`git branch -d 2026-12-29-version-about`) and temporary test files; confirm `git status --short` is clean and main/tag are pushed.
