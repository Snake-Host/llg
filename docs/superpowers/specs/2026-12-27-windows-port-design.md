# Windows 11 Parity Port Design

Date: 2026-12-27
Status: draft for review

## Intent and why

The Linux client recently gained a GUI, portable downloaded/verified dependencies, in-place Throne DB updates, application routing management, Client/Server tier selection with auto-start, and a Stop Throne button. Windows still uses the old embedded-binary CLI flow: Throne/sing-box/`speederv2`/`sqlite3` are baked into `llg.exe`, setup wipes the Throne DB from the template, there is no GUI, no app/tier controls, and stopping means closing Throne manually.

This ports all of those upgrades to Windows 11 x86_64 so a Windows user gets the same beginner-friendly LLG GUI, with Windows-specific handling for Administrator rights, the kernel WireGuard tunnel service, and WireGuard for Windows installation.

## Goals

- Windows GUI with full feature parity: dependencies setup/update, WireGuard config import/update, Routing tier dropdowns (C/T + auto-start), Applications manager (running process list + browse `.exe` + Match by Program name/Exact path + remove), Throne status, Start/Stop Throne, Reset to defaults.
- LLG downloads and verifies all user-space dependencies from their official releases (Throne 1.4.7 Windows, `speederv2` Windows, sing-box Windows) into `%LOCALAPPDATA%\LLG\deps\<component>\<version>\`; no embedded Windows payloads remain in `llg.exe`.
- LLG installs **WireGuard for Windows** itself when missing: download the official pinned MSI, verify its SHA-256, run `msiexec /i <msi> /qn /norestart` under LLG's admin rights, and report failure clearly.
- GUI requires Administrator rights all the time (Option C): when launched without arguments on Windows, if not elevated LLG re-launches itself via UAC `runas` and exits; the existing `asInvoker` executable manifest is kept so Throne's dropped-token `llg.exe extra-core Cx Ty` invocation still works. Extra Core invocation never elevates.
- In-place Throne DB updates on Windows preserving custom routing rules/settings, transactional with timestamped backups, using in-process `rusqlite` (no `sqlite3.exe`), with Windows-specific behavior: profile 64 becomes the `direct` `bind_interface: "llg-wg"` outbound, `llg-wg.conf` is rendered from the active WireGuard config + detected LAN IPv4, and bare process names get `.exe` normalization.
- Portable Throne data under `%LOCALAPPDATA%\LLG\throne` launched with `-appdata <dir>`; automatic migration of the old `%LOCALAPPDATA%\LLG\client\windows\Throne\config\throne.db` and discovery of sidecar/old `wireguard.conf`.
- Start Throne (elevated GUI) creates/refreshes the `llg-wg` kernel WireGuard tunnel service via WireGuard for Windows (configured with Manual startup so it does not auto-start on reboot), then launches portable Throne; selected tier auto-starts through the existing `remember_enable`/`remember_id` settings (Tun mode enabled).
- Stop Throne terminates the Throne/ThroneCore processes belonging to LLG's data directory and stops/removes the `llg-wg` tunnel service; never touches other Throne instances. **Stop is enabled whenever Throne is running OR the `llg-wg` tunnel service still exists** (e.g. after a Throne crash/reboot), so an orphaned tunnel can always be removed from the GUI.
- Windows docs, third-party notices, runtime manifests, and release CI updated; Linux behavior and tests stay intact.
- Manual verification performed on the Windows 11 VM reachable through RustDesk.

## Non-goals

- Changing Linux behavior or the server stack.
- Windows 10/32-bit/ARM64 support; Windows-only extras such as autostart, tray, installer/MSI packaging for LLG itself, code signing, or self-updating `llg.exe`.
- Removing or modifying the user's old `%LOCALAPPDATA%\LLG\client\windows` files (migration copies; no destructive cleanup).
- Auto-installing unrelated apps or editing non-app routing rules/other profiles.
- Per-action UAC prompts after the GUI is elevated.

## Anti-goals

- Any dependency binary embedded in `llg.exe` on Windows, or unverified downloads/installs.
- Wiping custom Throne routing/settings on config import/reset (reset remains explicit with backup).
- Killing Throne instances that use a different data directory or other users' processes.
- Requiring a terminal, manual Throne installation, manual WireGuard download, or a manual tab/row/Start selection in Throne.

## Constraints

- Windows x86_64, Rust 2021. Existing Windows executable manifest stays `asInvoker`; GUI no-arg path self-elevates. Extra Core (`llg.exe extra-core Cx Ty` or tier args) runs without elevation. **Requirement: the logged-in user is an administrator** who accepts a UAC consent prompt; entering separate admin credentials for another account is unsupported (elevated process would use that account's profile/paths). This is the normal single-user Windows 11 PC setup.
- Trust boundary: a trusted single-user personal PC. LLG data lives in the user's `%LOCALAPPDATA%\LLG` with inherited profile ACLs; no extra administrator-only ACL hardening of `%LOCALAPPDATA%` staging/dependency directories is in scope (documented for users who share a PC with untrusted accounts).
- Shared crates/modules compile for Linux and Windows: `manifest`, `deps`, `throne_db`, `ops`, `gui` become cross-platform; platform specifics live in a platform module (`linux`/`windows`). Linux behavior must not regress.
- Separate per-platform embedded manifests with the same schema: `client/runtime-manifest.json` (Linux) and `client/runtime-manifest-windows.json` (Windows), each with `REMOTE_MANIFEST_URL` per platform; release CI uploads both to the `runtime` release.
- Windows manifest components (initial pins): Throne 1.4.7 `Throne-1.4.7-windows64.zip` (`sha256 0d5934d6…207d9d6`, paths `Throne.exe`, `ThroneCore.exe`; zip has a single `Throne/` root containing `libcronet.dll` and `rule-sets/`), `speederv2.exe.tar.gz` 20261202.0 (`sha256 172b9cdf…b30442`, path `speederv2.exe`), sing-box 1.14.11 `sing-box-1.14.11-windows-amd64.zip` (`sha256 8cccfc8e…7c27405`, path `sing-box.exe`; archive also has `libcronet.dll`), and a WireGuard component for the official amd64 MSI (`https://download.wireguard.com/windows-client/wireguard-amd64-1.1.1.msi`; exact hash pinned by builder). Manifest schema gains an installer/`msi` archive kind (paths may be empty for installers).
- HTTPS downloads only; every artifact including the WireGuard MSI verified by SHA-256 before use/execution. No secrets logged; no user files deleted implicitly.
- Paths: `%LOCALAPPDATA%\LLG` default (existing `LLG_HOME` override kept); config stays in `client\config\`; deps in `deps\<component>\<version>\`; portable Throne data in `throne\`; kernel config `client\windows\llg-wg.conf` (or a new stable location under `LLG_HOME`) and tunnel service name `llg-wg`.
- DB mutations validate schema/integrity before backup, run in one `IMMEDIATE` transaction, keep `0600`-like secret handling best-effort on Windows (user profile ACLs), preserve unrelated rules/settings, and leave DB untouched on error; reads remain side-effect free on WAL copies; Throne-closed guards use LLG's data dir.
- Windows process rules: running-process names include `.exe`; exact paths use canonical Windows paths; template/legacy bare process names in `LLG` profile get `.exe` normalization during apply (preserving custom rules).
- Running-process picker filters Windows system paths (e.g. `%SystemRoot%` system directories) while keeping normal installed apps, dedupes by `(name, path)`, sorts case-insensitively by name then path.
- Stop/status scoping: only `Throne.exe` whose command line uses LLG's `-appdata` dir and its `ThroneCore.exe` child processes; only LLG's `llg-wg` tunnel service.
- No package-manager code; no external `sqlite3.exe`; existing Windows-only PowerShell/win32 tunnel helpers can be reused/adapted.

## Approaches considered

### Elevation and WireGuard handling

- **Option C (chosen by user):** GUI always runs elevated via self-elevation; LLG auto-downloads/installs WireGuard MSI and manages the kernel tunnel directly with no mid-session UAC prompts. Tradeoff: one UAC prompt on launch; all UI runs elevated. Keeps `asInvoker` manifest + self-relaunch to avoid breaking Throne Extra Core.
- **Option A/B:** un-elevated GUI with elevated helper only for Start/Stop and manual/auto WireGuard install. Rejected by user.

### Code structure

- **Unify modules + platform module (chosen):** make GUI/deps/manifest/DB/ops cross-platform and move OS-specific paths, process scan, tunnel/admin/process control behind `platform/linux.rs`/`platform/windows.rs`. Avoids two divergent copies of the GUI/DB logic; modest refactor of existing Linux-gated modules.
- **Duplicate Linux modules into Windows variants:** fastest initial copy but duplicates GUI/DB code and drifts; rejected.
- **Keep old Windows CLI and add a thin launcher window only:** not parity, misses in-place updates/apps/tiers/downloads; rejected.

### Dependency manifests

- **Separate per-platform manifest files (chosen):** same schema, platform-specific URLs/hashes/components; `Manifest::embedded()` and `REMOTE_MANIFEST_URL` choose by `cfg(target_os)`. Release CI uploads both manifests; Linux untouched; tests parse both files on any OS.
- **Combined schema with a `platforms` map:** one remote file but requires schema migration and refactors working Linux code; rejected for this port.

### Windows process discovery and stopping

- **Win32 APIs + PowerShell/CIM where needed (chosen):** running-process list via Toolhelp32/`QueryFullProcessImageNameW` (or `windows-sys` bindings); Throne/Core detection and Stop via CIM/PowerShell command-line query scoped to `-appdata <dir>` plus graceful close/force stop; tunnel stop via `wireguard.exe /uninstalltunnelservice llg-wg`. Elevated GUI avoids permission issues.
- **Reuse current global `Get-Process` check only:** rejected; doesn't scope to LLG's data dir and could kill other Throne instances.

## Design

### Module structure

- Shared (`cfg` both OS): `manifest.rs`, `deps.rs`, `throne_db.rs`, `ops.rs`, `gui.rs` (with `rfd` Windows native file dialog feature and `eframe` glow/default_fonts on Windows; Linux keeps wayland/x11 + xdg-portal).
- Platform:
  - `platform/linux.rs` = current `linux.rs` (paths, migration, `/proc` scan, running check, start/stop, prerequisite guidance, `-appdata`, kernel config helpers unchanged).
  - `platform/windows.rs` = Windows data paths (`%LOCALAPPDATA%\LLG\throne`, legacy DB path under `client\windows\Throne\config`), migration, running processes, Throne running/stop (scoped), Throne command with `-appdata <dir>`, admin check/self-elevation, LAN IPv4 detection, `llg-wg.conf` render/ensure tunnel/stop tunnel service, prerequisite guidance (WireGuard installed check after auto-install), Extra Core platform process setup (speederv2/sing-box deps paths + Job object kill-on-close).
- `main.rs`: platform dispatch; no args on Windows: if not admin elevate self (runas, no args) and exit; if admin open GUI. Linux no-args GUI as today. Subcommands (`setup`, `status`, `run`, `extra-core`/tier args) use shared ops/platform where applicable; `extra-core` never elevates and resolves deps paths from installed state; `run`/`setup` on Windows elevate when needed (existing behavior) and operate through same operations.
- Remove Windows embedded assets/constants/extraction (`client/windows` payloads/scripts, `assets.rs` Windows include_bytes, `sqlite3.exe` calls, legacy `setup_windows`/`run_windows`/`rule_normalize_sql`/`settings_sql` PowerShell sqlite funcs) and replace with shared implementations; keep `Job` and tunnel PowerShell logic adapted into platform/windows.
- Remove `client/windows/` from the repo; update build.sh/CI/VERSIONS/notices/docs (Windows binary becomes small; runtime manifest supplies deps).

### Dependency manager on Windows

- `runtime-manifest-windows.json` with `throne`, `speederv2`, `sing-box`, `wireguard` components (schema extension for `archive: "msi"` / empty `paths` allowed for installer; validation and tests cover both manifests).
- Generic archive components install/update exactly like Linux (verify hash, safe extraction, per-version dirs, state file, rollback). `wireguard` readiness is `C:\Program Files\WireGuard\wireguard.exe` existing (and recorded state; adopt existing install instead of forcing reinstall); missing → download MSI temp, verify SHA-256, run `msiexec /i <msi> /qn /norestart`, accept success codes 0/3010, map failures to plain guidance; record installed version.
- `ensure_deps_installed` on Windows installs/verifies all four; update checks only changed/missing components; `extra-core`/`run` fail fast if required deps missing, never download.

### Throne DB and config apply on Windows

- Shared `throne_db` schema/validation/backups/app CRUD/tier get-set/read-only WAL copy logic; Windows-specific apply path:
  - Render `llg-wg.conf` from active WireGuard config + LAN IPv4; write if changed (`layout.kernel_wg_conf`).
  - Transactionally verify DB, backup, update profile 64 to `direct` JSON `{"type":"direct","tag":"llg-wg","bind_interface":"llg-wg"}`, update all Extra Core `extra_core_path` to `layout.self_exe`, **rewrite legacy/standard Extra Core `extra_core_args` for profiles named `Cx-Sy` to canonical `"Cx Ty"`** (repairing old PowerShell wrapper args like `-NoProfile -ExecutionPolicy Bypass ... throne-udpspeeder.ps1 Cx Ty`; non-standard/custom profiles and custom args are left untouched), normalize bare `process_name_json` entries to `.exe` (same semantics as old `rule_normalize_sql`, preserving custom rules/settings), upsert settings `current_group`/`remember_id` (preserve existing valid tier, else `2`/`15`), `remember_enable='true'`, `tun_mode_enabled='true'`, `remote_dns`, `extra_core_paths=[self_exe]`; commit then atomically write `endpoint.json`.
  - `reset_to_defaults` creates template DB (backups/migrates as shared), re-applies saved config; migration from old Windows Throne DB when new portable DB missing and Throne not running; sidecar `wireguard.conf` discovery in GUI.
  - Shared app routing/tier functions operate identically on Windows DB (outbound 64/profile 5/Server Tn/Cx Ty mapping verified against Throne 1.4.7 Windows DB/template).

### GUI on Windows

- Same sections/content as Linux: Dependencies, WireGuard, Routing tier, Applications, Throne (Start/Stop Throne), Reset to defaults, Add application modal with running process search/Refresh/Browse executable/Match by Program name/Exact path/preview/duplicate validation.
- Platform-specific presentation/behavior: Windows shows admin/elevation state/errors plainly; no Linux CAP_NET_ADMIN guidance; dependencies list includes WireGuard (`detected` / `ready` / `needs install`); Start Throne requires deps ready + DB configured, ensures kernel tunnel service and launches Throne; Stop Throne enabled while running, terminates LLG's Throne/Core and stops/removes `llg-wg` service; live status polling scoped to LLG data dir; Throne-closed hint disables tier/app edits while running.
- File dialogs via `rfd`; window title "LossLessGaming"; same worker/action/state model (`Action::StopThrone` etc. shared).

### Start/Stop tunnel lifecycle on Windows

- Start Throne: ensure `llg-wg.conf` refreshed; `wireguard.exe /installtunnelservice` or equivalent existing `ensure_tunnel` logic (reuse/adapt `win::ensure_tunnel` PowerShell; ensure adapter up/address/route metric); launch Throne from deps dir with `-appdata <LLG_HOME>\throne`; if tunnel setup fails show error/log location and do not launch Throne.
- Stop Throne: close/kill scoped Throne.exe then child ThroneCore.exe (graceful window close first, wait, then force), then `wireguard.exe /uninstalltunnelservice llg-wg` (stop/remove tunnel service/adapter); report plain errors; refresh UI state.
- `status` CLI prints dependencies (incl. WireGuard detected), config summary, portable DB configured state, Throne running/tunnel service state; read-only.

### Docs / CI / distribution

- Rewrite `docs/windows-client.md` for new GUI flow; update `docs/quick-start.md` Windows steps (download exe, accept UAC, Set up LLG, import config, tiers/apps, Start Throne auto-start, Stop Throne), `docs/troubleshooting.md` Windows section (admin UAC, WireGuard auto-install failures, Stop, Throne running hints, logs), `docs/security.md` (deps verified, MSI verified, Windows storage), `docs/building.md` (Windows manifest/CI), README/dist README, `THIRD_PARTY_NOTICES.md` (no bundled Windows binaries; runtime downloads incl. WireGuard MIT? check license text/notice), `VERSIONS.txt` (no bundled payload hashes), remove `client/windows`.
- Release CI uploads both runtime manifests to the `runtime` release; add a `windows-latest` CI job running `cargo test --locked`/check so Windows-only code is compiled/tested; keep cross-build/release producing `llg-windows-x86_64.exe` (verify eframe/rfd Windows build).
- Windows VM manual smoke test via RustDesk: UAC/elevation, fresh setup downloads + WireGuard auto-install, config import preserving customizations + `.exe` normalization, running-process/browse app add/remove, tier selection + Start Throne auto-start/Tun, Stop Throne closes Throne/Core and `llg-wg` service, migration from old layout.

## What's left to the builder

- Exact WireGuard MSI version/hash and silent-install verification (msiexec exit codes, detection path) on the Windows VM.
- Exact Win32/PowerShell implementation details for running-process enumeration/path lookup, scoped Throne command-line detection/termination, and tunnel service stop/cleanup; whether to add `windows-sys`/`winapi` or raw FFI.
- Exact location of `llg-wg.conf` (keep old `client\windows\llg-wg.conf` path or move) and cleanup behavior for leftover old files.
- Exact PowerShell/Win32 calls for setting the `llg-wg` service StartupType to Manual and detecting/removing an orphaned service.
- Exact GUI wording for Windows admin/dependency hints and app/system path filters.
- Refactor boundary details for shared modules and platform traits/helpers; how much old Windows `win` module survives.
- Tests feasible on Linux vs Windows-only; exact new CI job YAML.

## Calls made during design

- GUI always elevated via self-relaunch while keeping `asInvoker` manifest so Extra Core launched by Throne keeps working.
- WireGuard for Windows is downloaded/verified/silently installed by LLG when missing (official pinned MSI, admin rights already present).
- Separate platform manifests (`runtime-manifest-windows.json`) sharing schema; MSI component special-cased in deps.
- Portable Throne at `%LOCALAPPDATA%\LLG\throne` with `-appdata`, old DB copied/migrated non-destructively; old `client\windows` files left on disk.
- Stop Throne closes scoped Throne/ThroneCore and uninstalls/stops the `llg-wg` tunnel service.
- Windows `.exe` normalization kept in apply; Linux behavior/tests unchanged; `client/windows` removed from repo.
- Assume the logged-in Windows user is an administrator (no separate-admin-credentials flow); trusted single-user PC trust boundary with inherited `%LOCALAPPDATA%` ACLs.
- Stop Throne is available whenever Throne is running or the `llg-wg` service exists; Start Throne configures the tunnel service with Manual startup so it doesn't resurrect after reboot; Stop removes it.
- Legacy PowerShell wrapper `extra_core_args` in standard `Cx-Sy` Extra Core profiles are rewritten to canonical `"Cx Ty"` during apply/migration; non-standard/custom profiles are preserved.
- `llg-wg.conf` and tunnel service logic will be adapted from the existing `win::ensure_tunnel` helper; exact reuse is a builder detail.
