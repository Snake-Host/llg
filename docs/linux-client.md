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
4. Click **Start Throne**. In Throne, tick **Tun mode**, choose a **Server T0..T7** tab and a `Cx-Sy` row, then click **Start**.

## Where files live

By default LLG uses `~/.local/share/llg` (or `$XDG_DATA_HOME/llg` if set). Set `LLG_HOME` to use a different folder.

- `deps/<component>/<version>/` — downloaded portable dependencies (Throne, `speederv2`, `sing-box`) plus `installed.json`
- `client/config/wireguard.conf` — your saved WireGuard config (mode `0600`)
- `client/config/endpoint.json` — VPS address used by Extra Core (mode `0600`)
- `throne/config/throne.db` — portable Throne database (mode `0600`); lives under `$THRONE_DATA_DIR` instead if you set that override
- `throne/config/throne.db.backup-<timestamp>` — automatic backup made before each config apply/reset
- `wireguard.conf` next to the `llg-linux-x86_64` executable — on import LLG also keeps a copy here (best-effort, mode `0600`) when the selected source file is elsewhere

`THRONE_DATA_DIR`, when set, overrides the Throne data directory (including the legacy lookup). `XDG_CONFIG_HOME` is only consulted to find an old `~/.config/Throne` database for migration.

## Updating without wiping your settings

- **Importing a new `wireguard.conf`** updates only the WireGuard profile fields in Throne (address, MTU, private key, peer public/preshared key, keepalive), the Extracore binary paths, the remote DNS setting, and `endpoint.json`. Your custom routing rules, extra profiles, and other Throne settings are preserved. A timestamped backup of the database is created first.
- **Check for updates** fetches the latest pinned runtime manifest and downloads only components whose version changed. Every download is verified with SHA-256 before it is used; the previous version keeps working if a download or hash check fails.
- **Reset to defaults** asks for confirmation, backs up the database, restores the default Throne template, and re-applies your saved `wireguard.conf` so LLG stays usable.

If Throne is running, import/reset refuse and tell you to close Throne first.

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
- TUN mode / system WireGuard needs permission to manage network interfaces. LLG does not elevate itself; if Throne reports a privilege error, grant your user the required permission or run Throne with the privileges your distro expects. See [Troubleshooting](troubleshooting.md).
- If a kernel WireGuard tool is missing, install your distro's WireGuard tools package; LLG does not call package managers.

## Stopping and uninstalling

Stop the connection with **Stop** in Throne. To remove LLG, delete the LLG folder (`~/.local/share/llg` or your `$LLG_HOME`), the `llg-linux-x86_64` binary, and any `wireguard.conf` copy kept next to the binary (it contains your private key). If you set `THRONE_DATA_DIR`, also remove the Throne data directory there, including its `throne.db.backup-*` files.
