# Version Display and About Tab — Design

## Intent and why

Users should be able to see which LLG version they are running from the GUI, the command-line binaries, and the executable file metadata, and find app/license/component information in an About tab with clickable project/release links. After this change, run the final quick checks and publish the next release candidate, v0.2.3-rc.2.

## Goals and non-goals

- Goals: show the compile-time version in the GUI window title, top heading, About tab, and `--help`; keep `--version` working on both binaries; embed Windows file version metadata; add an About tab with version, platform, description, license, component credits, and clickable Project/Releases links that open in the default browser; update docs; run tests and publish release candidate v0.2.3-rc.2.
- Non-goals: adding an update checker, fetching content in the About tab, or changing runtime dependency manifests.
- Anti-goal: separate hard-coded version strings that can drift between GUI, CLI, and Windows file properties.

## Constraints

- Use `env!("CARGO_PKG_VERSION")` as the single runtime version source in Rust.
- Generate the Windows `VERSIONINFO` resource from the same package version in `build.rs` rather than hard-coding it in `llg.rc`.
- The About tab itself makes no network calls; clicking a link opens the default browser via the platform helper (`xdg-open` on Linux, `ShellExecuteW` on Windows).
- Keep the existing shared footer on every tab, including About.
- Publish `v0.2.3-rc.2` as a prerelease with the standard binaries, checksums, licenses, quick-start, VERSIONS.txt, and refreshed runtime manifests.

## Approaches

1. **Single compile-time version + generated Windows resource (chosen).** Rust code reads `CARGO_PKG_VERSION`; `build.rs` generates the Windows VERSIONINFO from the same value. One source of truth, no runtime I/O.
2. **Hard-code the version in the GUI and resource file.** Simple but drifts whenever the package version changes; rejected.
3. **Read a version file at runtime.** Adds packaging/filesystem failure modes for static binaries; unnecessary; rejected.

## Decided behavior

- Window title and top heading show `LossLessGaming v<version>`.
- Tabs become Config, Applications, Traffic, About (About last). About shows app name/version, OS/architecture, short description, license summary, credits for `sing-box`, `speederv2`/UDPspeeder, WireGuard, and clickable links to the LLG Project and Releases pages that open in the default browser.
- CLI `-V`/`--version`/`version` keeps printing `llg <version> (<os>)`; `--help` starts with the version.
- Windows executable gets `FILEVERSION`/`PRODUCTVERSION` and string FileVersion/ProductVersion from the Cargo version.
- Update README and client/quick-start docs for the About tab and version display.
- Release candidate: bump to `0.2.3-rc.2`, tag `v0.2.3-rc.2`, build Linux/Windows binaries, checksums/licenses, publish prerelease, upload runtime manifests.

## Left to the builder

Exact About copy/layout, build-script resource generation details, tests for version strings/tab, documentation wording, and final release verification.
