# Version Display and About Tab — Design

## Intent and why

Users should be able to see which LLG version they are running from the GUI, the command-line binaries, and the executable file metadata, and find app/license/component information in an About tab. After this change, run the final quick checks and publish the complete v0.2.3 release.

## Goals and non-goals

- Goals: show the compile-time version in the GUI window title, top heading, About tab, and `--help`; keep `--version` working on both binaries; embed Windows file version metadata; add an About tab with version, platform, description, license, and component credits; update docs; run tests and publish final v0.2.3.
- Non-goals: adding an update checker, network calls from the About tab, or changing runtime dependency manifests.
- Anti-goal: separate hard-coded version strings that can drift between GUI, CLI, and Windows file properties.

## Constraints

- Use `env!("CARGO_PKG_VERSION")` as the single runtime version source in Rust.
- Generate the Windows `VERSIONINFO` resource from the same package version in `build.rs` rather than hard-coding it in `llg.rc`.
- The About tab needs no network access; links are shown as text.
- Keep the existing shared footer on every tab, including About.
- Publish the complete release as `v0.2.3` (not a prerelease), replacing the RC series, with the standard binaries, checksums, licenses, quick-start, VERSIONS.txt, and refreshed runtime manifests.

## Approaches

1. **Single compile-time version + generated Windows resource (chosen).** Rust code reads `CARGO_PKG_VERSION`; `build.rs` generates the Windows VERSIONINFO from the same value. One source of truth, no runtime I/O.
2. **Hard-code the version in the GUI and resource file.** Simple but drifts whenever the package version changes; rejected.
3. **Read a version file at runtime.** Adds packaging/filesystem failure modes for static binaries; unnecessary; rejected.

## Decided behavior

- Window title and top heading show `LossLessGaming v<version>`.
- Tabs become Config, Applications, Traffic, About (About last). About shows app name/version, OS/architecture, short description, license summary, and credits/links for `sing-box`, `speederv2`/UDPspeeder, WireGuard, and the LLG repository.
- CLI `-V`/`--version`/`version` keeps printing `llg <version> (<os>)`; `--help` starts with the version.
- Windows executable gets `FILEVERSION`/`PRODUCTVERSION` and string FileVersion/ProductVersion from the Cargo version.
- Update README and client/quick-start docs for the About tab and version display.
- Final release: bump to `0.2.3`, tag `v0.2.3`, build Linux/Windows binaries, checksums/licenses, publish non-prerelease release, upload runtime manifests.

## Left to the builder

Exact About copy/layout, build-script resource generation details, tests for version strings/tab, documentation wording, and final release verification.
