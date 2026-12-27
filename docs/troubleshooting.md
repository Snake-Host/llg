# Troubleshooting

## First, test whether LLG is working

Open Firefox and visit <https://www.cloudflare.com/cdn-cgi/trace>. If the `ip=` line shows your VPS IP, LLG is routing correctly. An app not listed in LLG's routing profile will show your normal ISP IP.

## Linux

**`llg` prints "No graphical session detected"**
You are in a headless session (SSH, no `DISPLAY`/`WAYLAND_DISPLAY`). Run from a desktop session, or use the CLI:
```bash
llg setup
llg run
```

**The window does not open**
Run `llg` from a terminal in your desktop session and read the error. Make sure you are on x86_64 Linux with normal OpenGL support (for example a working X11/Wayland session).

**"Set up LLG" or "Check for updates" fails**
- First run needs internet access to download the pinned dependencies.
- A failed download or SHA-256 mismatch is reported in the window; click the button again to retry. The previous working version is kept.
- "Check for updates" needs the LLG `runtime` release manifest to exist; before the first tagged release it reports that it could not check, while **Set up LLG** uses the manifest built into the app.

**Throne will not start / tunnel permission errors**
LLG launches Throne as your normal user and never runs `sudo` for you. TUN mode needs permission to manage TUN/WireGuard interfaces on your system (for example a system-level WireGuard/TUN requirement or capability). Check Throne's error message; grant the needed permission according to your distro, or install the missing kernel WireGuard tools package. See [Linux client](linux-client.md).

**"Throne is running. Close it completely, then try again."**
Importing, resetting, changing tiers, or adding/removing applications requires Throne to be closed. Quit Throne completely (including any tray/background process), then try again.

**Stop Throne does not close Throne / says not running**
**Stop Throne** only targets Throne processes using LLG's portable data directory (`$LLG_HOME/throne` or `$THRONE_DATA_DIR`). If it says not running, Throne was not started by LLG or already exited. If it fails to close Throne, close Throne manually and try again; LLG tries `SIGTERM` first and escalates after a few seconds.

**Start Throne opens but does not connect (auto-start fails)**
LLG launches Throne on the selected tier and asks Throne to auto-start it. If it does not connect: make sure the selected Client/Server tier is valid, your `wireguard.conf` is a working config, and your user has TUN/WireGuard permissions (see the permission note above). In Throne, check that **Tun mode** is enabled and read the log at the bottom; click **Start** manually there if needed to see the error. Close Throne, choose the tier again to refresh settings, and retry.

**Import fails with "WireGuard config is missing required field(s): ..."**
The config must include `[Interface]` `PrivateKey`, `Address`, and `[Peer]` `PublicKey` and `Endpoint`. Export a fresh standard WireGuard client config and try again. Your previous config and database were not changed.

**"Throne database does not look like LLG's expected setup ... use Reset to defaults."**
The database is from an unknown/older schema, foreign, or damaged. Click **Reset to defaults** in the LLG window (a backup is created first; your `wireguard.conf` is kept). Reset is also the recovery path if the database fails its integrity check.

**Lag or latency got worse after raising the tier**
Higher tiers send many more packets (for example `C3`/`S3` = 11× traffic) and can congest your connection. Go back one step at a time — start at `C0-S1` or `C0-S0`. See [FEC tiers](fec-tiers.md).

## Windows

**UAC / "Administrator required" issues**
The LLG GUI always runs elevated. Accept the UAC prompt with the logged-in administrator account; entering credentials for a different administrator account is not supported. If UAC is declined, the app exits and nothing is changed.

**"Set up LLG" or "Check for updates" fails**
- First run needs internet access to download Throne, `speederv2`, sing-box, and the WireGuard MSI.
- A failed download or SHA-256 mismatch is reported in the window; retry. The previous working version stays installed.
- If the WireGuard MSI install fails, the error shows the `msiexec` exit code; make sure `msiexec.exe` is available and retry from **Set up LLG**.

**Windows Firewall prompts**
LLG adds scoped inbound allow rules for `speederv2.exe`, `sing-box.exe`, `Throne.exe`, `ThroneCore.exe`, and WireGuard's `wireguard.exe` during **Set up LLG**, **Check for updates**, and **Start Throne** (elevated GUI/CLI). Rule names start with `LLG <component> (<exe>)`, for example `LLG speederv2 (speederv2.exe)`. If a prompt appears, accept it or rerun **Start Throne** as Administrator; check that the component executables exist under `%LOCALAPPDATA%\LLG\deps\` and `C:\Program Files\WireGuard\wireguard.exe` exists.

**WireGuard for Windows is missing**
LLG installs WireGuard automatically from the pinned official MSI during **Set up LLG**/**Check for updates**. If installation fails, install [WireGuard for Windows](https://www.wireguard.com/install/) manually once and retry.

**Start Throne fails / tunnel service `llg-wg` problem**
LLG renders `%LOCALAPPDATA%\LLG\client\windows\llg-wg.conf` from your saved WireGuard config and a detected LAN IPv4, then ensures the `llg-wg` kernel tunnel service. Errors are shown in the LLG window; check the WireGuard installation (`C:\Program Files\WireGuard\wireguard.exe`), your `wireguard.conf` (valid PrivateKey/Address/PublicKey/Endpoint), and network adapters. Throne is not launched when the tunnel cannot be prepared.

**Stop Throne says not running / leftover tunnel**
**Stop Throne** targets only Throne/ThroneCore processes using LLG's `-appdata` directory and the `llg-wg` tunnel service. It is enabled when either is present, so an orphaned tunnel after a crash/reboot can be removed by clicking **Stop Throne**. Other Throne installations using a different data directory are never touched.

**"Throne is running. Close it completely, then try again." / controls disabled**
Importing, resetting, changing tiers, or adding/removing applications requires Throne and the `llg-wg` tunnel service to be stopped. Click **Stop Throne** (or close Throne completely), then try again.

**Changed your WireGuard config?**
Stop Throne, then click **Import wireguard.conf...** in the LLG window (in-place apply preserves routing/settings and keeps a valid tier) or run:
```powershell
.\llg-windows-x86_64.exe setup --wg-config C:\path\to\wireguard.conf
```

**Check paths and configuration (read-only)**
Run `llg-windows-x86_64.exe status` (no admin required).

**Old embedded Windows files**
Old files under `%LOCALAPPDATA%\LLG\client\windows\` are copied from during first migration but are left untouched; they are no longer used by the new GUI. You can delete them manually if you no longer need the old flow.

**Clean reset (Windows)**
Use **Reset to defaults** in the LLG window (backup first, WireGuard config kept), or delete `%LOCALAPPDATA%\LLG` and start again.

## Logs and backups

- Linux: database backups are written next to the portable Throne database as `throne.db.backup-<timestamp>` under `~/.local/share/llg/throne/config/` (or `$LLG_HOME`). Config files are created with mode `0600`.
- Windows: database backups are written next to `%LOCALAPPDATA%\LLG\throne\config\throne.db` as `throne.db.backup-<timestamp>`. Tunnel/start errors are shown in the LLG window (and `%LOCALAPPDATA%\LLG\client\windows\run-throne-admin-error.log` is no longer used).
