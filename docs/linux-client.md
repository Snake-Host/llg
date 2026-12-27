# Linux Client Guide

LLG on Linux is a small graphical app that manages everything for you: it downloads portable Throne, UDPspeeder (`speederv2`), and sing-box, verifies them, applies your `wireguard.conf`, and launches Throne. No terminal needed for normal use, and setup does **not** need root.

## First-time setup

1. Download `llg-linux-x86_64` and make it executable:
   ```bash
   chmod +x llg-linux-x86_64
   ./llg-linux-x86_64
   ```
   You can also run it from your file manager.
2. In the **LossLessGaming** window, click **Set up LLG**. LLG downloads the pinned dependencies and shows per-component progress. Internet is needed for this step.
3. Click **Import wireguard.conf...** and pick your WireGuard config.
4. Optionally choose your **Client (upload)** and **Server (download)** tiers in **Routing tier** and manage routed apps in **Applications** (see below).
5. Click **Start Throne**. Throne opens on the selected `Cx-Sy` profile and auto-starts it (Tun mode is already enabled). Click **Stop Throne** in the LLG window to close Throne and stop LLG.

## Where files live

By default LLG uses `~/.local/share/llg` (or `$XDG_DATA_HOME/llg` if set). Set `LLG_HOME` to use a different folder.

- `deps/<component>/<version>/` — downloaded portable dependencies (Throne, `speederv2`, `sing-box`) plus `installed.json`
- `client/config/wireguard.conf` — your saved WireGuard config (mode `0600`)
- `client/config/endpoint.json` — VPS address used by Extra Core (mode `0600`)
- `throne/config/throne.db` — portable Throne database (mode `0600`); lives under `$THRONE_DATA_DIR` instead if you set that override
- `throne/config/throne.db.backup-<timestamp>` — automatic backup made before each config apply/reset
- `wireguard.conf` next to the `llg-linux-x86_64` executable — on import LLG also keeps a copy here (best-effort, mode `0600`) when the selected source file is elsewhere

`THRONE_DATA_DIR`, when set, overrides the Throne data directory (including the legacy lookup). `XDG_CONFIG_HOME` is only consulted to find an old `~/.config/Throne` database for migration.

## Routing tier

Under **Routing tier**, two dropdowns pick the profile:

- **Client (upload)** — `C0..C7` (FEC upload tier)
- **Server (download)** — `T0..T7` (`T1` means download tier `S1`; Throne shows this as the **Server T1** tab)

The summary line shows the resulting profile (for example `Selected profile: C0-S1 — upload C0 (1:0), download S1 (1:1)`). Selecting a tier immediately updates Throne's `current_group`, `remember_id`, and `remember_enable` settings; **Start Throne** then opens Throne on that profile and auto-starts it. Changing the tier needs Throne closed and creates a timestamped database backup first.

`apply_wireguard` also enables `remember_enable`, so after importing a config the default (`C0-S1`) or previously saved tier auto-starts when you click **Start Throne**.

## Stopping Throne

While Throne is running for LLG's data directory, **Start Throne** is disabled and **Stop Throne** is enabled. Stop closes Throne and its `ThroneCore` child (falling back to a forced kill if they do not exit within a few seconds); it never touches Throne windows using another data directory and never elevates. Stopping voids the "Close Throne to change tiers and applications." block so the tier and application controls become editable again.

## Applications

The **Applications** section lists the apps routed by LLG's `LLG` routing profile (by default CS2 and Firefox, plus anything you add). Use **Remove** to stop routing an app.

**Add application...** opens a dialog where you can:

1. Pick from the searchable list of currently running processes (use **Refresh** to rescan), or click **Browse for executable...** to choose a file.
2. Choose **Match by**: **Program name** (the default — matches the program wherever it is installed) or **Exact path** (matches only that executable file).
3. Check the preview and click **Add**.

Apps are stored as process rules in Throne's `LLG` routing profile (outbound `llg-wg`); changing the list needs Throne closed and creates a timestamped database backup first. Non-app rules (domains, IPs, etc.) and rules in other profiles are left untouched. When Throne is running the controls are disabled with a "Close Throne to change tiers and applications." hint.

## Updating without wiping your settings

- **Importing a new `wireguard.conf`** updates only the WireGuard profile fields in Throne (address, MTU, private key, peer public/preshared key, keepalive), the Extracore binary paths, the remote DNS setting, and `endpoint.json`. Your custom routing rules, extra profiles, and other Throne settings are preserved. A timestamped backup of the database is created first.
- **Check for updates** fetches the latest pinned runtime manifest and downloads only components whose version changed. Every download is verified with SHA-256 before it is used; the previous version keeps working if a download or hash check fails.
- **Reset to defaults** asks for confirmation, backs up the database, restores the default Throne template, and re-applies your saved `wireguard.conf` so LLG stays usable.

If Throne is running, import/reset/tier/app changes refuse or stay disabled and tell you to close Throne completely first.

## Existing Throne users

On first import, if LLG's portable database does not exist yet and an old Throne database is found under `$THRONE_DATA_DIR`, `$XDG_CONFIG_HOME/Throne`, or `~/.config/Throne`, LLG copies it into the portable location (leaving the original untouched) so your existing profiles and routing rules carry over.

## CLI fallback (headless / advanced)

The GUI is the default when you run `llg` with no arguments. If you are in a headless session (no `DISPLAY`/`WAYLAND_DISPLAY`), LLG prints guidance and you can use:

```bash
llg setup [--wg-config PATH]   # downloads deps, imports/applies config in place
llg status                     # read-only overview of deps/config/Throne
llg run                        # starts Throne; fails fast if deps/config are missing
llg extra-core Cx Ty           # used by Throne to run speederv2 + sing-box
```

Only the GUI and `llg setup` download dependencies. `run` and `extra-core` never download; they fail with a clear message if setup has not been done.

## Permissions and system requirements

- Setup is per-user and needs no root.
- TUN mode / system WireGuard needs permission to manage network interfaces. LLG does not elevate itself; if Throne reports a privilege error (including when auto-starting the selected tier), grant your user the required permission or run Throne with the privileges your distro expects. See [Troubleshooting](troubleshooting.md).
- If a kernel WireGuard tool is missing, install your distro's WireGuard tools package; LLG does not call package managers.

## Stopping and uninstalling

Click **Stop Throne** in the LLG window to close Throne and stop the connection (it sends Throne a termination signal and waits for Throne and its core to exit). You can also use **Stop** or close Throne directly. To remove LLG, delete the LLG folder (`~/.local/share/llg` or your `$LLG_HOME`), the `llg-linux-x86_64` binary, and any `wireguard.conf` copy kept next to the binary (it contains your private key). If you set `THRONE_DATA_DIR`, also remove the Throne data directory there, including its `throne.db.backup-*` files.
