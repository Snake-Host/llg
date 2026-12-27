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

**Throne does not open**
Install [WireGuard for Windows](https://www.wireguard.com/install/), then run `llg-windows-x86_64.exe run` again, accept UAC, and check `%LOCALAPPDATA%\LLG\client\windows\run-throne-admin-error.log`.

**Firewall / simplewall popup**
Allow the extracted copies under `%LOCALAPPDATA%\LLG\`:
- `llg.exe`
- `client\windows\bin\speederv2.exe`
- `client\windows\bin\sing-box.exe`
- `client\windows\Throne\ThroneCore.exe`

**Tun mode**
Always start Throne through the LLG binary and make sure **Tun mode** is ticked before clicking **Start**.

**Changed your WireGuard config?**
Close Throne, replace `wireguard.conf` next to the binary, then run:
```powershell
.\llg-windows-x86_64.exe setup
.\llg-windows-x86_64.exe run
```

**Check paths and configuration**
Run `llg-windows-x86_64.exe status`.

**Clean reset (Windows)**
Delete `%LOCALAPPDATA%\LLG`, keep your `wireguard.conf` next to the binary, then run `llg-windows-x86_64.exe` again.

## Logs and backups

- Linux: database backups are written next to the portable Throne database as `throne.db.backup-<timestamp>` under `~/.local/share/llg/throne/config/` (or `$LLG_HOME`). Config files are created with mode `0600`.
- Windows: see `%LOCALAPPDATA%\LLG\client\windows\run-throne-admin-error.log` for tunnel start errors.
