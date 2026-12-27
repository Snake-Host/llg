# Rust-Native Client Overhaul Design

Date: 2026-12-27
Status: Approved / Implemented (2026-12-27)

## Intent and why

The client currently looks like a Rust app, but on Windows its core operations still
call PowerShell/CIM scripts, and the actual routing/proxy engine is Throne/ThroneCore
backed by a SQLite database. Starting Throne can take several minutes on customer PCs,
and LLG has no persistent logs to diagnose failures remotely.

This overhaul makes the LLG client a single Rust application that directly owns
configuration, process routing, WireGuard, UDPspeeder, `sing-box`, lifecycle control,
and diagnostic logging. The VPS server stack lives in the separate [Snake-Host/llg-server](https://github.com/Snake-Host/llg-server) repository; repository build scripts are out of scope.

## Goals

- Remove Throne, ThroneCore, Cronet, the Throne SQLite database, and all PowerShell/CIM
  usage from the client runtime.
- Remove all legacy client-side non-Rust code/assets and dead compatibility paths:
  embedded or checked-in PowerShell/scripts, Throne templates/databases/dummy configs,
  legacy migration branches, old `extra-core`/Throne-only code, and unused config/data
  files. The client runtime and its source tree contain only Rust plus declarative
  JSON/manifest/config data.
- Keep only the required external runtime components: `speederv2`, `sing-box`, and
  WireGuard for Windows (Linux uses the WireGuard implementation built into `sing-box`).
- Replace every Windows runtime shell/PowerShell operation with native Rust/Win32 APIs or
  direct process control.
- Make Start/Stop fast and predictable (target: Start reaches ready in a few seconds on a
  typical PC; no multi-minute wait).
- Provide structured local rolling logs, startup/operation timings, child-process output
  capture, strict secret/path redaction, and a one-click redacted diagnostics export.
- Keep existing user-facing capabilities: GUI, dependency setup/update with HTTPS +
  SHA-256 verification, WireGuard config import, app routing (program name / exact path),
  `C0..C7` upload and `T0..T7` download tiers, Start/Stop, status, and CLI fallback.
- Preserve both Windows and Linux client support and compatibility with the existing
  LLG VPS stack and tier ports.

## Non-goals

- Rewriting the VPS server stack, Dockerfiles, server scripts, or `rust/build.sh`.
- Implementing Throne-only advanced features (custom domain/IP rule editors,
  subscriptions, extra profiles, DNS/kill-switch UI).
- Automatic telemetry upload or remote log collection. Diagnostics stay local and are
  exported only when the user chooses to.
- Importing/migrating the old Throne SQLite database. Existing `wireguard.conf` is
  preserved and discovered automatically; app/tier defaults are created fresh.
- Removing the external `sing-box`, `speederv2`, or WireGuard for Windows dependencies.

## Constraints

- Client source and runtime tooling are Rust only; no PowerShell, CIM, WMI cmdlets, shell
  scripts, Python, or other source languages in the client runtime. Delete legacy
  non-Rust files rather than leaving them unused in the tree.
- Windows GUI continues to be elevated via UAC (manifest stays `asInvoker` for CLI
  flexibility). Linux TUN use keeps the existing CAP_NET_ADMIN/TUN permission guidance.
- WireGuard config files and private/pre-shared keys must never be logged.
- Existing config location (`client/config/wireguard.conf`) and sidecar discovery remain
  valid; server protocol/port expectations remain unchanged.
- Logging/export must be privacy-safe and work offline.

## Approaches considered

1. **LLG directly orchestrates WireGuard + `speederv2` + `sing-box` (chosen).** LLG owns
   a small JSON settings file and generates the `sing-box` TUN/process-routing config.
   All OS operations use native APIs. Removes Throne, SQLite, and PowerShell; keeps the
   proven components and protocol compatibility.
2. **Pure Rust routing engine without `sing-box`.** Requires implementing TUN/process
   routing and WireGuard networking in Rust, adding major security-sensitive scope and
   delaying the overhaul. Rejected.
3. **Native fast mode plus optional Throne mode.** Preserves Throne compatibility but
   keeps two routing paths, SQLite migration, and the slow/buggy Throne lifecycle alive.
   Rejected because no Throne-only features are required.

## Architecture

### Runtime data path

Windows:
```
selected app -> sing-box TUN (process rule)
             -> direct outbound bound to llg-wg
             -> WireGuard for Windows kernel tunnel (llg-wg)
             -> speederv2 (LAN IPv4:3333)
             -> VPS UDPspeeder tier port -> wg-easy
```

Linux:
```
selected app -> sing-box TUN (process rule)
             -> sing-box WireGuard endpoint (peer 127.0.0.1:3333)
             -> speederv2 (127.0.0.1:3333)
             -> VPS UDPspeeder tier port -> wg-easy
```

Non-selected apps go through a direct outbound bound to the normal default interface;
`sing-box` route `auto_detect_interface` prevents TUN loops.

### Component ownership

LLG is the sole supervisor of:

- generated `sing-box` config and the `sing-box` child process (TUN + routing),
- `speederv2` child process (FEC to VPS),
- WireGuard for Windows tunnel service `llg-wg` and `llg-wg.conf` (Windows only),
- app settings, tier selection, dependency state, and logs/diagnostics.

There is no Throne launch, extra-core indirection, profile database, or UI automation.
Child processes on Windows are placed in a Job object with kill-on-close; startup/stop
uses direct child handles and service/process APIs. Linux children are terminated via
their process group/PID handles.

### Supervision and CLI lifetime

- The process that starts the engine (the GUI or `llg run`) is the supervisor. There is no
  detached background daemon or tray mode.
- Closing the GUI, stopping successfully, or interrupting `llg run` stops the engine and
  cleans up sing-box, speederv2, and the Windows tunnel service. `llg run` stays in the
  foreground until stopped rather than returning immediately.
- A runtime state file records the supervisor PID/start time, child PIDs/start times, and
  the active config fingerprint so a separate `llg stop`/`llg status` can operate without
  IPC. Stop validates process identity before terminating anything; on Windows it
  self-elevates when service/process permissions require it. A single-instance lock
  prevents two supervisors from managing the same `LLG_HOME`; stale locks are detected
  via process identity and cleaned automatically.
- Orphan recovery on startup checks for a still-running `llg-wg` service or recorded/scoped
  components from a crashed supervisor, cleans them up, and then starts normally.

### Suggested Rust module layout

- `config.rs`: versioned `settings.json` (tier + apps), atomic save, validation.
- `engine.rs`: start/stop/readiness orchestration, child supervision, operation timings.
- `singbox_config.rs`: deterministic generation of `sing-box` JSON from settings,
  `wireguard.conf`, platform, and tier; `sing-box check` validation before launch.
- `wgconfig.rs`: WireGuard parsing/rendering for kernel config (Windows) and endpoint
  config (Linux); VPS address resolution and LAN IPv4 validation.
- `platform/windows.rs` plus focused helper modules: native process list/query/stop,
  SCM service control, Windows Firewall rules, IP Helper adapter/route handling, LAN
  IPv4 detection, elevation, console hiding.
- `platform/linux.rs`: `/proc` process inspect/stop, TUN permission guidance, process
  group lifecycle, Linux-specific paths.
- `logging.rs` / `diagnostics.rs`: tracing setup, rotation, redaction, child-output
  capture, panic hook, diagnostics bundle export.
- `deps.rs` / `manifest.rs`: unchanged HTTPS + SHA-256 verified downloads, now without
  Throne in manifests.
- `gui.rs` / `main.rs`: existing UI/CLI flows updated to call `engine`, add
  diagnostics export/log controls, remove Throne-specific labels/commands.
- Removed: `throne_db.rs`, `ops.rs` DB-era logic, `assets` Throne template/dummy config,
  `rusqlite`, Throne/ThroneCore manifest entries.

## Configuration and settings

`client/config/llg-settings.json` (or equivalent path under `LLG_HOME`) schema:

```json
{
  "schema": 1,
  "tier": { "client": 0, "server": 1 },
  "apps": [
    { "name": "CS2", "match": "program_name", "value": "cs2.exe" },
    { "name": "Firefox", "match": "program_name", "value": "firefox.exe" }
  ]
}
```

- Writes are atomic; invalid/missing file falls back to documented defaults.
- `wireguard.conf` remains the source of truth for private key, addresses, peer key,
  endpoint, and keepalive. `endpoint.json` and Throne DB files are no longer needed.
- Tier mapping stays: `C0..C7` -> `speederv2 -f 1:N`; `T0..T7` ->
  VPS ports `33820..33827`.
- Changing apps/tier requires the engine stopped (or applies on next start); simple
  validation rejects empty names/values and duplicates.
- `sing-box` config is generated into the runtime directory with restrictive file
  permissions (it contains the WireGuard private key for the Linux endpoint) and
  validated with `sing-box check` before launch.

## Start/stop lifecycle and performance

Start stages (each timed and logged):

1. Load/validate settings and `wireguard.conf`; verify dependency binaries/versions.
2. Ensure Windows firewall rules (single native API pass, idempotent, only when needed)
   and render/verify platform configs.
3. Start `speederv2`; start/ensure the Windows `llg-wg` service (or Linux endpoint
   config is part of sing-box).
4. Start `sing-box`; wait for readiness using process liveness and short bounded checks.
5. Mark running and report stage durations.

- No `powershell.exe`, CIM, WMI, `Get-Service`, or shell commands in this path.
- On any failure, clean up started components (stop sing-box, uninstall/stop tunnel if
  created, kill speederv2) and return an actionable error with log location.
- Stop tears down in reverse order (sing-box -> tunnel service -> speederv2), stops and
  uninstalls the Windows `llg-wg` tunnel service (no leftover registration is treated as
  normal), uses bounded waits, and cleans up orphaned tunnel/services safely on next
  detection. Start reinstalls/registers the service when missing or when its config path
  changed; service registration/start time is measured in the stage timings.
- Target: GUI startup is lightweight; Start to ready completes in a few seconds on a
  typical Windows 10/11 machine. Logs record per-stage milliseconds so slow customer PCs
  can be diagnosed without guesswork.

## Windows native implementation notes

- Process enumeration/filtering/stop: Win32 Toolhelp/process APIs, `QueryFullProcessImageNameW`,
  command-line inspection where needed, `TerminateProcess` with creation-time/PID
  revalidation. No CIM/PowerShell.
- Tunnel service: SCM APIs (`OpenSCManagerW`, `QueryServiceStatusEx`,
  `ChangeServiceConfigW`, `StartServiceW`, `ControlService`) and direct
  `wireguard.exe /installtunnelservice` / `/uninstalltunnelservice` only for tunnel
  registration; no PowerShell service cmdlets.
- Adapter/IP/route setup: IP Helper APIs (`GetAdaptersAddresses`, `GetIpAddrTable`,
  `GetIpForwardTable2`/`SetIpForwardEntry2` or equivalent) with bounded waits.
- Firewall: Windows Firewall COM API (`INetFwPolicy2`/`INetFwRule`) for exact-path inbound
  allow rules (`speederv2.exe`, `sing-box.exe`, WireGuard as needed), idempotent and
  path-updating; no `netsh`/PowerShell.
- Elevation/console: existing `ShellExecuteW` self-elevation, plus native console
  hiding only when attached to a console created solely for LLG.
- Unavailable APIs/errors produce typed errors and logged diagnostics; no silent
  conservative "running" guesses in status output.

## Linux implementation notes

- Existing `/proc` scanning and process-group/signal lifecycle, no shell invocations.
- `sing-box` config includes the WireGuard endpoint to local `speederv2`; TUN needs
  CAP_NET_ADMIN/TUN access.
- No root escalation. LLG detects TUN/permission failure or missing capability, logs it,
  and shows the exact remediation for the resolved dependency path (for example running
  `setcap cap_net_admin+ep` on the current versioned `sing-box` binary or running as
  root); because dependency updates replace the versioned path, the check is repeated on
  every start/setup/update and reports the current path rather than assuming a prior
  grant survives.

## Logging and diagnostics (local-only)

Use Rust structured logging (`tracing` + rolling JSON lines file layer) with:

- Location: `<LLG_HOME>/logs/`, size-bounded rolling files with retention (e.g. 5 files
  or 7 days, exact limits builder-decided), stderr mirrored when running interactively.
- Events: app/component versions, OS/arch, user/admin/elevation state, stage timings,
  dependency checks/download outcomes, service/process transitions, route/firewall
  outcomes, child stdout/stderr lines, errors with context, panic hook + backtrace when
  available.
- Redaction before file write: never log WireGuard keys (private/preshared/public), config
  file contents, auth tokens, or full paths under user home (replace prefixes with
  `<HOME>`/`<LLG_HOME>`; log executable basenames rather than full custom game paths).
  Endpoint/VPS/LAN IP addresses are omitted or masked in logs/diagnostics.
- GUI: "Open logs" and "Export diagnostics..." actions. CLI:
  `llg diagnostics export [PATH]` (and log-level control via env/CLI).
- Diagnostics bundle is a zip containing a metadata JSON (version, component versions,
  settings summary without secrets, tier, app match names/counts, timings, environment),
  recent redacted logs, and no automatic network upload.
- Logging is initialized before any dependency/engine work so startup failures are
  captured; fatal startup errors include the log file path.

## Dependencies, packaging, and cutover

- Runtime manifests drop `throne`; Windows keeps `sing-box`, `speederv2`, `wireguard`;
  Linux keeps `sing-box`, `speederv2`. Remove bundled Throne template DB/dummy socks and
  `rusqlite` from Cargo dependencies.
- Remove Throne-specific CLI (`extra-core`) and docs/mentions; new CLI commands:
  `setup`, `status`, `run`, `stop`, `diagnostics export [PATH]`, `--version/--help`.
- Keep existing download UX/events and verified SHA-256 storage layout.
- Old Throne DB/files may remain on disk untouched but are ignored; `wireguard.conf` and
  sidecar discovery remain compatible. A fresh `llg-settings.json` is seeded with CS2,
  Firefox, and C0/T1 defaults.
- Delete legacy client-side non-Rust files and dead code: Throne template DB, dummy
  socks config, legacy migration/Throne DB paths, old PowerShell helpers/scripts, and any
  other obsolete client scripts or data files. Do not keep dormant compatibility code.
- Update docs, third-party notices, manifests, and tests accordingly. No GitHub Actions
  workflow is reintroduced.

## Testing and verification

- Unit tests: settings schema/atomic save/validation; tier mapping; deterministic
  `sing-box` config generation for Linux/Windows (assert route rules, TUN, outbound
  binding, WireGuard endpoint, no leaks); WireGuard render/parse; log redaction;
  diagnostics bundle metadata; native parser helpers.
- Engine tests with fake/mock child commands and temporary homes: start ordering,
  failure rollback, stop order, orphan cleanup, timing spans, no shell calls.
- Logging tests: rotation, redaction of keys/paths/IPs, child output capture, panic
  recording, export zip contents.
- Linux `cargo test --locked`; Windows native `cargo test --locked` and cross-check/build.
- Manual Windows + Linux smoke test: fresh setup, import config, app picker, tier select,
  Start timing, verify WireGuard/TUN/FEC routing logs, Stop cleanup, diagnostics export
  contents. Target Start stage timing recorded in exported diagnostics.

## What is left to the builder

- Exact `windows`/`windows-sys` crate API choices and any wrapper module breakdown.
- Exact `sing-box` 1.14.11 config fields for TUN stack/DNS/interface binding, verified
  with `sing-box check` and a live smoke test on Windows/Linux.
- Log file size/retention numbers, diagnostics zip layout details, and exact log level
  environment variable names.
- Exact route-metric handling on Windows if IP Helper route changes are required.
- Final visual placement of diagnostics controls in the existing egui panel.
