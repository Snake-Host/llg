# LLG Auto-Update, UDPspeeder Checksum Option, Tier Naming, and Docs Clarity — Design

## Intent and why

LLG should let users update the LLG binary itself when a newer stable release is published, without silently installing it: the user decides. Automatic updating applies **only to the LLG binary**. Runtime dependencies remain managed by the existing per-platform runtime manifest, published on the `runtime` release and updated independently of LLG releases; the existing dependency update action handles them.

This change also:
- passes `--disable-checksum` to the client `speederv2` process to save CPU/bandwidth on both sides of the UDPspeeder link (the server side must enable the same option);
- renames the GUI **Server (download)** routing-tier selector from `T0..T7` to `S0..S7` so both sides use `S` naming;
- makes the documentation explicit that LLG improves a connection only when the problem is on the path between the user and the VPS.

## Goals, non-goals, anti-goals

Goals:
- Check GitHub Releases for a newer stable LLG release on GUI startup, without blocking the UI.
- Show a prompt letting the user choose **Update now** or **Later**; never install without consent.
- Download the matching platform binary and `SHA256SUMS`, verify the exact asset hash, replace the binary, and relaunch the updated LLG on Linux and Windows.
- Keep the per-platform runtime manifests as the single source of dependency versions, refreshed independently via **Check for updates**; keep the compatibility guard so LLG 0.2.3 accepts 1.14.x patches but ignores 1.15.x.
- Pass `--disable-checksum` to `speederv2` on client start and document the required server-side flag.
- Display and document routing tiers as `C0..C7` / `S0..S7` (no more `T` labels), keeping stored settings compatible.
- Clarify the VPS-path limit of LLG's benefit in README and docs.

Non-goals:
- Auto-updating runtime dependencies (sing-box, speederv2, WireGuard) as part of the LLG auto-update flow.
- Automatically installing the update without user confirmation.
- Supporting prerelease/nightly LLG updates automatically.
- Updating the separate `Snake-Host/llg-server` repository; docs only note the server-side `--disable-checksum` requirement.
- Rewriting the runtime manifest into one combined Linux/Windows file; keep the existing per-platform manifest files.
- Migrating or rewriting `llg-settings.json` schema.

Anti-goals:
- Replacing the running binary before verifying the downloaded binary and checksum.
- Breaking existing settings that store `server` as a number (`0..7`).
- Depending on an unverified upstream binary directly without the maintained manifest's URLs and hashes.
- Letting LLG auto-update jump to an untested dependency line (for example sing-box 1.15.x from LLG 0.2.3).

## Constraints

- Cross-platform: Linux (`llg-<asset-version>-linux-x86_64`) and Windows (`llg-<asset-version>-windows-x86_64.exe`).
- Use the existing Rust dependencies (`ureq`, `serde_json`, `sha2`) where possible; no hosted CI exists.
- Stable LLG releases are discovered from `https://api.github.com/repos/Snake-Host/llg/releases/latest`; send a `User-Agent` header and validate response size. Prereleases are not offered by this endpoint; comparing semver prevents downgrading a prerelease to an older stable.
- The asset name is derived from the release version exactly as `rust/build.sh` does: core version plus prerelease suffix with periods removed, for example `0.2.3` -> `llg-0.2.3-...`, `0.2.3-rc.4` -> `llg-0.2.3-rc4-...`.
- The downloaded binary must be verified against the release's `SHA256SUMS` asset for the exact platform filename. Missing/malformed checksums or a hash mismatch abort before any replacement.
- The update check must fail silently (log only) when offline, rate-limited, or GitHub errors; normal use is unaffected.
- The application directory must be writable; otherwise report a clear error with the Releases link and leave the current installation untouched.
- Preserve `LLG_HOME` contents: WireGuard config, settings, logs, and installed dependencies are not removed during LLG update.
- `speederv2` `--disable-checksum` requires both client and server to use it; the pinned speederv2 `20261202.0` supports this option.
- Routing-tier storage remains `Tier { client: u8, server: u8 }`; only labels/docs change.

## Approaches

1. **Maintainer-published runtime manifest + LLG GitHub release, LLG-only auto-update (chosen).** LLG checks GitHub for a newer stable release and prompts; it downloads/verifies/replaces only the LLG binary. Dependencies stay on the per-platform runtime manifest published on the `runtime` release and are updated independently through the existing **Check for updates** action. The client keeps a compatibility guard against its embedded manifest so the independently updated manifest can deliver patch updates without untested version jumps. Trust stays with LLG's HTTPS GitHub releases; no upstream API parsing or release-time coupling.
2. **Discover dependency patches directly from upstream APIs.** Unnecessary because dependency updates remain manifest-driven and independently maintained; rejected to avoid upstream asset/version parsing.
3. **Bundle dependency versions into every LLG release.** Rejected because the user wants the dependency manifest updated independently of LLG releases.

## Decided behavior

### LLG auto-update (GUI)

- After the GUI opens, a background worker checks GitHub Releases. It does not block startup or the engine.
- Only stable releases from the latest release endpoint are considered. A newer version is offered only when it compares greater than `CARGO_PKG_VERSION` (semver numeric parts, prerelease lower than release, prerelease identifiers ordered).
- If a newer LLG version exists, show one prompt with the current version, available version, and clickable release/release-notes link, plus **Update now** and **Later**. **Later** closes it for that run; no persistence is required. Nothing is downloaded or installed until **Update now** is clicked.
- If no newer version exists, the check is silent. Errors are logged with redaction; the GUI remains usable.
- The About tab gets a **Check for LLG updates** button that runs the same check on demand and reports up-to-date/error status. The existing dependency button on Config is renamed **Check dependency updates** (it keeps the current remote-manifest update behavior and **Check for updates** semantics internally).
- During **Update now**: download the platform asset and `SHA256SUMS` to temporary files (in the executable's directory or a safe temp location), verify the exact hash, and stage the replacement before touching the running engine. Only stop the engine if running immediately before installing/restarting. If a download, checksum, or staging failure happens first, the engine keeps running. If a failure occurs after the engine was stopped but before the old process exits, attempt to restart the engine and report the error; otherwise leave it stopped and surface the failure.

### Replacing the binary and restarting

- **Linux:** write the verified file beside the current executable with mode `0755`, fsync, then atomically rename over the current executable path. Spawn the new executable with no arguments to reopen the GUI and exit the old process. If staging or rename fails, remove temp files and leave the old executable working.
- **Windows:** the running `.exe` cannot be overwritten in place. Stage the verified new executable and launch a helper process (an internal mode of the LLG binary) that waits for the current process to exit, replaces the executable path, and launches the new LLG. Keep a `.old` copy briefly and restore it if replacement/launch fails; clean up staged/helper files on success or failure. The helper inherits the elevated context of the running GUI.
- After a successful LLG update, dependencies are left untouched; if the new LLG needs different dependencies, the user updates them through **Check dependency updates**. Settings/config/logs are preserved.
- Optional CLI parity: `llg update` checks and prompts on the terminal (`--check` only reports), using the same verified staging/replacement core. It does not download dependencies.

### Dependency manifest updates (unchanged independence, guarded)

- The per-platform runtime manifests remain the only source of dependency versions/URLs/hashes; maintainers update them independently on the `runtime` release.
- **Check dependency updates** fetches that manifest and applies only components that are ready to install. Add a compatibility guard comparing each remote component version with the matching embedded manifest's tested version: accept only when the remote version is at least the embedded tested version and has the same all-but-last numeric components (`1.14.11 -> 1.14.12` allowed; `1.14.11 -> 1.15.0` ignored by LLG 0.2.3; `1.14.10` older than embedded is ignored; `20261202.0 -> 20261202.1` allowed). The manifest may still roll back to the embedded tested version. Incompatible/older/unknown version formats are ignored and logged, leaving installed components unchanged.
- Install behavior, SHA-256 verification, rollback, firewall rules, and permissions remain as today.
- Docs describe the guard: moving to a new compatibility line (for example sing-box 1.15.x) requires a newer LLG release that embeds/tests that line.

### `--disable-checksum` for UDPspeeder

- Add `--disable-checksum` unconditionally to the client `speederv2` startup arguments in `speed_startup_args`, next to `--disable-obscure`.
- This is not an LLG CLI flag or GUI toggle.
- Document that the VPS `speederv2` invocation must also pass `--disable-checksum`; mismatched sides drop packets. Note the resource saving and that UDPspeeder's CRC32 is disabled while WireGuard still authenticates/checks integrity of tunneled traffic. Update the engine startup-argument test.

### Routing tier display `S0..S7`

- Change the Config tab **Server (download)** dropdown labels and summary text from `T0..T7` to `S0..S7`.
- Internal tier numbers, server port mapping (`33820 + server`), settings schema, and saved settings are unchanged; existing settings display as `S<number>` without migration.
- Update README and all docs/tests/examples that refer to `T0..T7` / `T1 = S1` / `Server Ty`, including `fec-tiers.md`, quick-start, Linux/Windows guides, troubleshooting, and engine/UI test strings.

### Docs: when LLG can help

Add a clear, consistent note near the top of README, quick-start, how-it-works, story (brief), and troubleshooting:
- LLG improves your Internet connection only when the problem is between you and your VPS (the path from your PC through your ISP to the VPS).
- It cannot fix packet loss or latency beyond the VPS, problems on the game server/destination network, or local PC/Wi-Fi/LAN issues.
- Keep the VPS close to you to reduce latency; the VPS path itself still adds a hop.

Also update docs for LLG auto-update (prompt, binary-only, settings preserved, dependency updates separate), `--disable-checksum`, and `S0..S7`.

## Testing and verification

- Unit tests for semver comparison (stable/prerelease, no downgrade), asset-name derivation, SHA256SUMS parsing, manifest compatibility guard (accept/reject examples above), and platform-safe staging/swap helpers where testable with temp dirs.
- GUI/action tests for update prompt decisions and no install on **Later**, dependency button naming/behavior, and `S0..S7` labels.
- Engine test asserting `--disable-checksum` is passed to `speederv2`.
- Docs checks via search for stale `T0..T7` tier selectors and the new VPS-path note.
- `cargo test --locked`, `cargo check --locked`, and Windows cross-check (`cargo xwin check --tests --locked --target x86_64-pc-windows-msvc`) when available.
- Manual verification: launch with a newer version available, choose Later (nothing replaced), then Update (binary replaced/restarted); offline check is silent; dependency manifest patch updates and rejects a newer minor line.

## Builder calls settled in review

- Same-line but older manifest versions (older than the embedded tested version) are ignored; rolling back to the embedded tested version is allowed.
- Download, checksum, and staging happen before stopping the engine; failures before that point leave LLG running, and failures after stopping the engine attempt to restart it when the old process is still alive.

## Left to the builder

Exact wording/layout of the update prompt and About check status, Win32 helper implementation details, temporary/backup file naming, log messages, exact doc phrasing, and whether the optional `llg update` CLI is included in the first implementation. The builder may settle minor implementation details without changing the behavior above.
