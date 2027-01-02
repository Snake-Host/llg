# Windows Client Guide

LLG on Windows is a small native graphical app (with a CLI fallback) that manages everything itself: it downloads and verifies UDPspeeder (`speederv2`) and `sing-box`, installs WireGuard for Windows automatically when missing, imports your `wireguard.conf`, generates a `sing-box` TUN config plus the `llg-wg` kernel WireGuard config, and supervises the components and the `llg-wg` service. No profile database or external scripting runtime is used. All Windows operations use native Win32 APIs and direct process control.

> **Important:** LLG improves your Internet connection only when the problem is between you and your VPS (the path from your PC/ISP to the VPS). It cannot fix packet loss or latency beyond the VPS, on the game server/destination network, or on your local PC/Wi-Fi/LAN. Keep the VPS close to you to limit added latency.

## Requirements

- Windows 10/11 x86_64
- An **Administrator** account (normal single-user PC setup). GUI, `setup`, `run`, and `stop` request Administrator rights via UAC; accept the prompt. Entering credentials for a different administrator account is not supported.
- Internet access on first run to download the dependencies and WireGuard installer.
- Your own `wireguard.conf`.

## First-time setup

1. Download the versioned Windows release asset `llg-<asset-version>-windows-x86_64.exe` and double-click it. Accept the UAC prompt — the LLG GUI opens elevated. (Examples below use `llg-windows-x86_64.exe` for brevity.)
2. In the **LossLessGaming** window, click **Set up LLG**. LLG downloads and verifies `speederv2` and `sing-box` into `%LOCALAPPDATA%\LLG\deps\`, and downloads/verifies/installs the official WireGuard for Windows MSI if `C:\Program Files\WireGuard\wireguard.exe` is missing. LLG also adds scoped Windows Firewall inbound allow rules for its own installed executables (`speederv2.exe`, `sing-box.exe`) and WireGuard's `wireguard.exe`, so first starts do not prompt. The rules match the exact executable paths; LLG does not disable Windows Firewall.
3. Click **Import wireguard.conf...** and pick your WireGuard config. Your app list and tier are preserved; the config is copied to LLG's data directory and `client\windows\sing-box.json` is regenerated on start.
4. The GUI has **Config** (default), **Applications**, **Traffic**, **Benchmarks**, and **About** tabs. On **Config**, choose **Client (upload)** (`C0..C7`) and **Server (download)** (`S0..S7`; default `C0-S1` = `C0` / `S1`) under **Routing tier**. On the **Applications** tab, add or remove the routed apps (defaults: CS2 and Firefox). The window title, heading, and **About** tab show the LLG version; `llg-windows-x86_64.exe --version` reports it on the CLI.
5. Click **Start LLG** in the shared footer. LLG ensures the `llg-wg` kernel WireGuard tunnel service is running (configured with Manual startup so it does not auto-start on reboot), then starts `speederv2` and `sing-box`. The generated kernel config points WireGuard at the local `speederv2` listener, which forwards FEC traffic to your VPS.
6. Open CS2, Firefox, or another routed app. Use the **Traffic** tab for live rates. Click **Stop LLG** in the LLG window to stop `sing-box` and `speederv2` and remove the `llg-wg` tunnel service.

> **Administrator note:** The executable manifest stays `asInvoker` for launch flexibility, and LLG self-elevates via UAC for GUI, `setup`, `run`, and `stop`. `status` and `diagnostics export` are read-only and do not request elevation.

## Routing tier

Two dropdowns under **Routing tier** pick the profile:

- **Client (upload)** — `C0..C7` (FEC upload tier)
- **Server (download)** — `S0..S7` (`Sy` selects VPS UDP port `33820 + y`)

The summary line shows the resulting profile (for example `C0-S1`). Selecting a tier saves `client\config\llg-settings.json`; the next **Start LLG** uses it. Tier changes can be made while LLG is running; the footer shows **Restart LLG** and **Revert changes** while the saved tier differs from the running tier.

## Applications

The **Applications** tab lists the apps routed through LLG (by default CS2 and Firefox, plus anything you add). Use **Remove** to stop routing an app.

**Add preset...** offers built-in bundles for the current platform. On Windows this includes **Escape from Tarkov**, which adds its six components as ordinary app entries: `BEService.exe`, `BsgLauncher.exe`, `EscapeFromTarkov.exe`, `EscapeFromTarkov_BE.exe`, `Vuplex WebView.vuplex`, and `powershell.exe` (needed so PowerShell traffic shares the Tarkov route). Adding the preset appends only missing rules and skips components already routed; every component remains individually removable.

**Add application...** remains available for custom apps. It opens a dialog where you can:

1. Pick from the searchable list of currently running programs (use **Refresh** to rescan; Windows system-directory processes are hidden, except Windows PowerShell), or click **Browse for executable...** to choose an `.exe`.
2. Choose **Match by**: **Program name** (default; matches the `.exe` wherever installed) or **Exact path**.
3. Check the preview and click **Add**.

Apps are stored in `client\config\llg-settings.json` and become `sing-box` process rules (`process_name` or `process_path`). Duplicate entries and empty names/values are rejected. App changes can be made while LLG is running; use **Restart LLG** in the footer to apply them or **Revert changes** to restore the running app list.

## About

The **About** tab shows the LLG version, platform/architecture, license summary, runtime component credits, and clickable Project/Releases links that open in the default browser. The same version appears in the window title and top heading, and Windows file properties report the executable version; `llg-windows-x86_64.exe --version` and `--help` report it in the CLI.

## Traffic

The **Traffic** tab shows live upload and download rates while LLG is running. Its table lists each configured app plus **Other routed** (routed traffic not matched to a configured app) and **LLG total**, with before-FEC and after-FEC columns. Per-app before-FEC values are exact; after-FEC values marked `*` are estimated from the measured LLG tunnel ratio and show `—` when that ratio is unavailable. **LLG total** is exact and includes tunnel/FEC overhead. When LLG is stopped the tab says to start LLG; after starting it shows **Measuring traffic...** until both sources report, and **Traffic measurement unavailable** if a source fails or becomes stale while LLG keeps running. Traffic statistics stay local and in memory only — they are not saved to disk or included in logs/diagnostics.

## Benchmarks

The **Benchmarks** tab measures the active LLG tunnel tier using bundled `iperf3` 3.22.2. It measures single-stream TCP upload/download throughput and UDP upload/download packet loss and jitter. You must import a config and start LLG to run it; click **Set up benchmark support** if `iperf3` is not installed. The updated `llg-server` stack is required, with `iperf3` reachable only through WireGuard at `10.6.0.1:5201` (not published publicly; do not open TCP/UDP `5201` on the cloud firewall), so only authenticated WireGuard clients can reach it. Set `C0-S0`, restart LLG, and run as the baseline, then raise tiers, restart LLG, and rerun; results accumulate in memory per tier and can be cleared. The server caps each outer client flow at 100 Mbps per direction including FEC/WireGuard overhead; LLG targets 95% of that cap, so effective TCP rates are `95 ÷ (N + 1)` Mbps for the active upload/download tier. UDP tests run after TCP and use 95% of the measured TCP throughput per direction (bounded by the UDP max-rate ceiling, default 100 Mbps). A cancel button stops a run without leaving `iperf3` running.

## Where files live

By default LLG uses `%LOCALAPPDATA%\LLG`. Set `LLG_HOME` to override it.

- `deps\<component>\<version>\` — downloaded portable dependencies (`speederv2`, `sing-box`) plus `deps\installed.json`
- `client\config\wireguard.conf` — saved WireGuard config
- `client\config\llg-settings.json` — tier and routed-app settings
- `client\config\llg-settings.json.backup-<timestamp>` — automatic backup made by **Reset to defaults**
- `client\config\llg-runtime.json` — supervisor/child process identities and tunnel service name while running
- `client\config\llg.lock` — single-instance lock for this `LLG_HOME`
- `client\windows\sing-box.json` — generated routing/TUN config
- `client\windows\llg-wg.conf` — generated kernel WireGuard config for the `llg-wg` service
- `logs\llg.log`, `logs\sing-box.log`, `logs\speederv2.log`, `logs\wireguard.log` (each plus rotated `.1.log` … `.4.log`) — local per-component JSON-line logs
- WireGuard for Windows itself is installed system-wide at `C:\Program Files\WireGuard\wireguard.exe` (official MSI)

LLG imports a WireGuard config into `client\config\wireguard.conf` inside `%LOCALAPPDATA%\LLG` and leaves the original file untouched; it does not create a copy next to `llg-windows-x86_64.exe`. A pre-existing sidecar `wireguard.conf` next to the executable is still discovered by the GUI/CLI if present.

Old files from earlier LLG versions (routing-profile databases, old scripts, or legacy payload folders) are ignored; LLG has no migration path and does not read them. You can delete old files manually if you no longer need them.

## Starting and stopping

The GUI process (or `llg-windows-x86_64.exe run`) is the supervisor. Windows child processes are placed in a Job object with kill-on-close so they stop if the supervisor exits, and the `llg-wg` service is registered with Manual startup. The shared footer is visible on every tab and contains **Start LLG**, **Stop LLG**, **Restart LLG**, and **Revert changes**; Restart and Revert are enabled only while running with tier/app drift and are disabled again when the saved settings match the running ones or via **Revert changes**.

- **Start LLG** loads settings and `wireguard.conf`, generates and validates `sing-box.json` with `sing-box check`, ensures the component firewall rules, starts `speederv2`, prepares/starts the `llg-wg` kernel tunnel service, and starts `sing-box`. Each stage is timed and logged (`load`, `sing-box check`, `firewall`, `speederv2`, `tunnel`, `sing-box`). If any stage fails, previously started components and the tunnel are cleaned up and the error includes the log folder.
- **Stop LLG** stops `sing-box`, stops and uninstalls the `llg-wg` tunnel service, and stops `speederv2` with bounded waits, verifying process and service identities before acting. Closing the GUI window also stops the engine.
- On the next start, stale locks/runtime state and recorded/orphaned components from a crashed supervisor are cleaned up safely. An orphaned `llg-wg` service can be removed with **Stop LLG** or `llg stop`.
- `llg stop` from another elevated terminal uses the runtime state and lock. Tunnel stop/uninstall verifies the service's registered config path belongs to this `LLG_HOME`; a service registered to another `LLG_HOME` is left untouched and reported as an ownership mismatch.

## Updating without wiping your settings

- **Importing a new WireGuard config** (a `.conf` file with any name) validates it and replaces the saved config inside LLG's data directory; the original file is left untouched and no copy is created next to the executable. Your app list and tier are preserved. The generated `sing-box.json`/`llg-wg.conf` are rewritten on the next start. If the config is invalid, nothing is changed.
- **LLG auto-update** checks GitHub Releases for a newer stable LLG version on GUI startup and asks **Update now** / **Later**. **Later** skips it for that session. **Update now** downloads and verifies the official LLG binary and `SHA256SUMS`, replaces only the LLG executable via a helper process after the old window exits, and restarts LLG; your WireGuard config, settings, logs, and dependencies are kept. If the executable folder is not writable or the check is offline, LLG reports the error and leaves the current binary unchanged. Use **About** > **Check for LLG updates** to check on demand.
- **Check dependency updates** fetches the independently updated per-platform runtime manifest and downloads only changed components (every artifact is SHA-256 verified; WireGuard MSI verified too). A compatibility guard accepts only versions in the running LLG's tested line with the same all-but-last version parts (for example `sing-box 1.14.11 -> 1.14.12`); `1.15.x` or older versions such as `1.14.10` are ignored until a newer LLG release embeds the new line, and rolling back to the embedded version is allowed. The previous version keeps working if a download or hash check fails.
- **Reset to defaults** asks for confirmation, backs up `llg-settings.json` to `llg-settings.json.backup-<timestamp>`, and writes the default app list and tier (`C0-S1`, CS2, Firefox). Your `wireguard.conf` is kept.

Tier, app, and **Reset to defaults** changes can be made while LLG is running; use **Restart LLG** to apply them or **Revert changes** to restore the running tier and app list. Importing a WireGuard config still requires LLG to be stopped and is refused with a message telling you to stop LLG first.

## CLI fallback (advanced)

```text
llg-windows-x86_64.exe setup [--wg-config PATH]   # requests admin, installs deps/WireGuard, imports config
llg-windows-x86_64.exe status                     # read-only overview (no admin needed)
llg-windows-x86_64.exe run                        # requests admin, supervises in foreground (Ctrl+C stops)
llg-windows-x86_64.exe stop                       # requests admin, stops components and removes llg-wg
llg-windows-x86_64.exe diagnostics export [PATH]  # read-only redacted diagnostics zip
```

`llg-windows-x86_64.exe` with no arguments opens the GUI. Only the GUI and `setup` download dependencies; `run` never downloads and fails with a clear message if deps or `wireguard.conf` are missing.

## Security note

LLG targets a trusted single-user personal PC: data lives under `%LOCALAPPDATA%\LLG` with inherited user-profile ACLs. If other untrusted accounts share the PC, restrict access to `%LOCALAPPDATA%\LLG` accordingly. Logs and diagnostics are redacted locally and never uploaded automatically; see [Security](security.md).

## Stopping and uninstalling

Use **Stop LLG** in the LLG window or `llg-windows-x86_64.exe stop`. To remove LLG, delete `%LOCALAPPDATA%\LLG` and `llg-windows-x86_64.exe`; if you manually placed a sidecar `wireguard.conf` next to the executable, remove it too. To remove the `llg-wg` kernel tunnel service, run **Stop LLG**/`stop` first. WireGuard for Windows can be uninstalled separately from Settings → Apps if no longer needed. Remove the `LLG ...` firewall rules in Windows Security → Firewall & network protection → Advanced settings if you want to clean those up too.
