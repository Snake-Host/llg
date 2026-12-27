# Windows Client Guide

LLG on Windows is a small graphical app that manages everything for you: it downloads and verifies portable Throne, UDPspeeder (`speederv2`), and sing-box, installs WireGuard for Windows automatically when missing, applies your `wireguard.conf` in place, manages routed applications and tiers, and starts/stops Throne and the `llg-wg` tunnel.

## Requirements

- Windows 10/11 x86_64
- An **Administrator** account (normal single-user PC setup). The LLG GUI requests Administrator rights via UAC when launched; accept the prompt. Entering credentials for a different administrator account is not supported.
- Internet access on first run to download the dependencies and WireGuard installer.
- Your own `wireguard.conf`.

## First-time setup

1. Download `llg-windows-x86_64.exe` and double-click it. Accept the UAC prompt — the LLG GUI opens elevated.
2. In the **LossLessGaming** window, click **Set up LLG**. LLG downloads and verifies Throne 1.4.7, `speederv2`, and sing-box into `%LOCALAPPDATA%\LLG\deps\`, and downloads/verifies/installs the official WireGuard for Windows MSI if `C:\Program Files\WireGuard\wireguard.exe` is missing. LLG also adds scoped Windows Firewall inbound allow rules for its own installed executables (`speederv2.exe`, `sing-box.exe`, `Throne.exe`, `ThroneCore.exe`) and WireGuard's `wireguard.exe`, so first starts do not prompt. The rules match the exact executable paths; LLG does not disable Windows Firewall.
3. Click **Import wireguard.conf...** and pick your WireGuard config. LLG applies it in place (see below) and writes `client\windows\llg-wg.conf`.
4. Under **Routing tier**, choose **Client (upload)** (`C0..C7`) and **Server (download)** (`T0..T7`; default `C0-S1` = `C0` / `T1`). In **Applications**, add or remove the routed apps (defaults: CS2 and Firefox).
5. Click **Start Throne**. LLG ensures the `llg-wg` kernel WireGuard tunnel service is running (configured with Manual startup so it does not auto-start on reboot), then launches portable Throne with `-appdata %LOCALAPPDATA%\LLG\throne`. Throne opens on the selected `Server Ty` tab / `Cx-Sy` profile and auto-starts it (Tun mode is enabled).
6. Open CS2, Firefox, or another routed app. Click **Stop Throne** in the LLG window to close Throne/ThroneCore and remove the `llg-wg` tunnel service, or use **Stop** in Throne.

> **Administrator / Extra Core note:** The executable manifest stays `asInvoker` on purpose. The GUI self-elevates via UAC for the tunnel, firewall rules, and WireGuard installation, while Throne's `llg.exe extra-core Cx Ty` invocations run without elevation so Throne can start Extra Core profiles reliably.

## Routing tier

Two dropdowns under **Routing tier** pick the profile:

- **Client (upload)** — `C0..C7` (FEC upload tier)
- **Server (download)** — `T0..T7` (`T1` means download tier `S1`; Throne shows this as the **Server T1** tab)

The summary line shows the resulting profile (for example `C0-S1`). Selecting a tier immediately updates Throne's `current_group`, `remember_id`, and `remember_enable` settings; **Start Throne** opens Throne on that profile and auto-starts it. Tier changes need Throne closed and create a timestamped database backup first. Importing a new WireGuard config preserves an existing valid tier selection.

## Applications

The **Applications** section lists the apps routed by LLG's `LLG` routing profile (by default CS2 and Firefox, plus anything you add). Use **Remove** to stop routing an app.

**Add application...** opens a dialog where you can:

1. Pick from the searchable list of currently running programs (use **Refresh** to rescan; Windows system directory processes are hidden), or click **Browse for executable...** to choose an `.exe`.
2. Choose **Match by**: **Program name** (default; matches the `.exe` wherever installed) or **Exact path**.
3. Check the preview and click **Add**.

Apps are stored as process rules in Throne's `LLG` routing profile (outbound `llg-wg`); changing the list needs Throne closed and creates a timestamped database backup. Non-app rules and rules in other profiles are left untouched. Controls are disabled with a **Stop Throne** hint while Throne or an orphaned `llg-wg` tunnel service is running.

## Where files live

By default LLG uses `%LOCALAPPDATA%\LLG`. Set `LLG_HOME` to override it.

- `deps\<component>\<version>\` — downloaded portable dependencies (Throne, `speederv2`, `sing-box`) plus `deps\installed.json`
- `throne\config\throne.db` — portable Throne database (and `throne.db.backup-<timestamp>` backups)
- `client\config\wireguard.conf` — saved WireGuard config
- `client\config\endpoint.json` — VPS address used by Extra Core
- `client\windows\llg-wg.conf` — generated kernel WireGuard config
- `wireguard.conf` next to `llg-windows-x86_64.exe` — also kept as a sidecar copy on import (best-effort)
- `%LOCALAPPDATA%\LLG\llg.exe` — installed copy of the launcher used by Throne Extra Core
- WireGuard for Windows itself is installed system-wide at `C:\Program Files\WireGuard\wireguard.exe` (official MSI)

## Updating without wiping your settings

- **Importing a new `wireguard.conf`** validates/applies in place: profile 64 becomes the `direct` `llg-wg` kernel backend, `llg-wg.conf` is regenerated from your config + detected LAN IPv4, Extra Core paths point at `llg.exe`, standard `Cx-Sy` profiles get canonical `"Cx Ty"` args (repairing legacy wrapper args), and bare process names are normalized with `.exe`. Custom routing rules, custom profiles, and other settings are preserved; a timestamped backup is created first.
- **Check for updates** fetches the Windows runtime manifest and downloads only changed components (every artifact is SHA-256 verified; WireGuard MSI verified too).
- **Reset to defaults** asks for confirmation, backs up the database, restores the template, and re-applies your saved config so LLG stays usable.
- **Stop Throne** is available whenever Throne is running **or** the `llg-wg` tunnel service still exists (for example after a crash/reboot); it closes Throne and removes the tunnel service.

If Throne is running, import/reset/tier/app changes refuse or stay disabled and tell you to stop Throne first.

## Migrating from the old Windows flow

On first run with LLG's new portable Throne data folder, if `%LOCALAPPDATA%\LLG\throne\config\throne.db` does not exist and the old `%LOCALAPPDATA%\LLG\client\windows\Throne\config\throne.db` exists, LLG copies it to the portable location (leaving the old file untouched). Old files under `%LOCALAPPDATA%\LLG\client\windows\` are not deleted automatically.

## CLI fallback (advanced)

```powershell
.\llg-windows-x86_64.exe setup [--wg-config PATH]   # requests admin, installs deps/WireGuard, applies config
.\llg-windows-x86_64.exe status                     # read-only overview (no admin needed)
.\llg-windows-x86_64.exe run                        # requests admin, ensures tunnel, starts Throne
.\llg-windows-x86_64.exe extra-core Cx Ty           # used by Throne; never elevates, never downloads
```

## Security note

LLG targets a trusted single-user personal PC: data lives under `%LOCALAPPDATA%\LLG` with inherited user-profile ACLs. If other untrusted accounts share the PC, restrict access to `%LOCALAPPDATA%\LLG` accordingly.

## Stopping and uninstalling

Use **Stop Throne** in the LLG window (or **Stop** in Throne). To remove LLG, delete `%LOCALAPPDATA%\LLG` and `llg-windows-x86_64.exe`; also remove the sidecar `wireguard.conf` next to the executable. To remove the kernel tunnel service, run **Stop Throne** first. WireGuard for Windows can be uninstalled separately from Settings → Apps if no longer needed.
