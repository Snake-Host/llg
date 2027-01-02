# Troubleshooting

## First, test whether LLG is working

Open Firefox and visit <https://www.cloudflare.com/cdn-cgi/trace>. If the `ip=` line shows your VPS IP, LLG is routing correctly. An app not listed in **Applications** will show your normal ISP IP.

> **When LLG can help:** LLG improves your Internet connection only when the problem is between you and your VPS (your PC/ISP path to the VPS). It cannot fix packet loss or latency beyond the VPS, on the game server/destination network, or on your local PC/Wi-Fi/LAN. Keep the VPS close to you to limit added latency.

## Logs and diagnostics

LLG initializes logging before any setup or engine work so startup failures are captured.

- **Location:** `%LOCALAPPDATA%\LLG\logs` on Windows, or `$LLG_HOME/logs` on Linux (default `~/.local/share/llg/logs`).
- **Files:** per-component JSON lines: `llg.log` (LLG GUI/CLI/supervisor), `sing-box.log`, `speederv2.log`, and `wireguard.log` on Windows (Linux WireGuard is in `sing-box.log`). Each rotates independently (active `.log` plus `.1.log` … `.4.log`, up to 5 files × 5 MB per component).
- **Redaction:** keys, config contents, tokens, full user-home paths, and endpoint/VPS/LAN IPs are omitted or masked before writing.
- **Export:** in the LLG window click **Export diagnostics...** or **Open logs**; on the CLI run `llg diagnostics export [PATH]`. The zip contains `system-report.json` (LLG version, OS/distro/version/build, kernel version, architecture, dependency status, tier, app match summary), redacted per-component `logs/*.log`, and optional redacted `runtime.json`. Nothing is uploaded automatically.
- **Log level:** set `LLG_LOG=error|warn|info|debug|trace` before launching.
- **Start timings:** each start stage (`load`, `sing-box check`, `firewall`, `speederv2`, `tunnel`, `sing-box`) is logged with `duration_ms` and printed by `llg run`.
- **Unexpected component exit:** if `sing-box` or `speederv2` exits while `llg run` is supervising, LLG stops the remaining components, cleans up the tunnel/runtime, and exits non-zero with the component name and log path.

Always review a diagnostics zip before sharing it. See [Security](security.md).

## Benchmarks

- **Benchmark support needs `iperf3`** — open **Benchmarks** and click **Set up benchmark support** (or run `llg setup`). Verify the dependency row shows `iperf3 3.22.2` ready.
- **Cannot benchmark / Run disabled** — import a WireGuard config, start LLG, and make sure `iperf3` is installed. The comparison requires LLG running for the Via LLG path.
- **Connection refused or timed out on port 5201** — update the VPS to the current `llg-server` stack, confirm `llg-iperf3` is running, and open **TCP 5201 and UDP 5201 inbound** on the VPS cloud firewall for Direct tests. Tunnel tests use the server's WireGuard address (for example `10.6.0.1:5201`) and need no extra public port. A test can fail if another client is using the single `iperf3` server; wait and retry.
- **Very low Via LLG rates at high tiers** — expected: the server caps each client at 100 Mbps per direction including FEC, and LLG targets 95% of that cap, so `1:N` FEC scales the effective TCP payload rate by `95 ÷ (N + 1)` Mbps. UDP tests use 95% of the slowest measured TCP path per direction, bounded by the UDP max-rate ceiling and tier cap; use a lighter tier or check the effective rates shown in the tab.
- **Results show `—`** — that test failed (timeout, busy server, malformed output, or UDP unavailable); check the error lines under the table and the `llg.log` diagnostics. A canceled run discards partial results.

## Linux

**`llg` prints "No graphical session detected"**
You are in a headless session (SSH, no `DISPLAY`/`WAYLAND_DISPLAY`). Run from a desktop session, or use the CLI:
```bash
llg setup
llg run
```

**The window does not open**
Run `llg` from a terminal in your desktop session and read the error. Make sure you are on x86_64 Linux with a working X11/Wayland session. For GUI crashes or blank rendering, check the latest `logs/llg.log`.

**"Set up LLG" or "Check dependency updates" fails**
- First run needs internet access to download the pinned dependencies.
- A failed download or SHA-256 mismatch is reported in the window and logged; click the button again to retry. The previous working version is kept.
- **Check dependency updates** fetches the remote `runtime` release manifest over HTTPS; offline it reports that it could not check while **Set up LLG** uses the manifest built into the app. The compatibility guard ignores versions outside the tested line (for example `1.15.0` or an older `1.14.10`) without changing installed dependencies.
- LLG update checks run in the background and stay quiet if offline/rate-limited; use **About** > **Check for LLG updates** to check on demand and see errors. If the folder containing the LLG executable is not writable, the update reports an error and leaves the current binary unchanged; move LLG to a writable folder or download the release manually from the GitHub Releases page.

**Start fails / TUN or permission errors (`CAP_NET_ADMIN`)**
LLG checks the TUN device (`/dev/net/tun`), the current process, and the installed `sing-box` binary for the required `CAP_NET_ADMIN` capability. When it is missing, LLG requests privilege escalation (using `pkexec` if available, otherwise a graphical password dialog or terminal `sudo` prompt) to run `setcap cap_net_admin=ep` on the exact versioned binary; accept the prompt to continue. LLG also performs this check automatically after installing or updating dependencies.

If the prompt is cancelled or no privilege escalation method (`pkexec`, graphical sudo dialog, terminal sudo, or `setcap`) is available, LLG shows the manual fallback with the current installed `sing-box` path:
```bash
sudo setcap cap_net_admin=ep "$LLG_HOME/deps/sing-box/<version>/sing-box"
```
If `/dev/net/tun` is missing, enable TUN support or load the `tun` kernel module. If `setcap` is not installed, install your distro's `libcap`/`libcap2-bin` package or equivalent.

**"LLG is running. Stop LLG before changing settings." / controls disabled**
Tier and application changes (including **Reset to defaults**) are allowed while LLG is running; click **Restart LLG** in the footer to apply them or **Revert changes** to undo them. Importing a WireGuard config still requires LLG to be stopped. Click **Stop LLG** (or press Ctrl+C in `llg run`), then try again.

**Stop LLG says not running / leftover processes**
**Stop LLG** uses the runtime state for this `LLG_HOME` and verifies process identities before signalling. If it says not running, the supervisor already exited or components were not started by this `LLG_HOME`. On the next start, stale locks/runtime state from a crashed supervisor are cleaned automatically. Other `LLG_HOME` instances are never touched.

**Start fails with a missing config/dependency or exits immediately**
- Make sure **Set up LLG** completed and `client/config/wireguard.conf` is present (use **Import wireguard.conf...**).
- Run `llg status` to check dependency readiness, config presence, tier/apps, and runtime state.
- Check the error text (it includes the log folder) and the relevant file under `logs/` (`llg.log` for LLG orchestration, plus `sing-box.log`/`speederv2.log`).

**Import fails with "WireGuard config is missing required field(s): ..."**
The config must include `[Interface]` `PrivateKey`, `Address`, and `[Peer]` `PublicKey` and `Endpoint`. Export a fresh standard WireGuard client config and try again. Your previous config and settings are not changed.

**Settings are invalid / how do I reset?**
Click **Reset to defaults** in the LLG window (a timestamped `llg-settings.json.backup-<timestamp>` is created first; `wireguard.conf` is kept), or delete `client/config/llg-settings.json` to fall back to defaults.

**Lag or latency got worse after raising the tier**
Higher tiers send many more packets (for example `C3`/`S3` = 11× traffic) and can congest your connection. Go back one step at a time — start at `C0-S1` or `C0-S0`. See [FEC tiers](fec-tiers.md).

## Windows

**UAC / "Administrator required" issues**
GUI, `setup`, `run`, and `stop` request elevation via UAC and need an Administrator account. Accept the UAC prompt with the logged-in administrator account; entering credentials for a different administrator account is not supported. If UAC is declined, nothing is changed. `status` and `diagnostics export` are read-only and do not need admin.

**"Set up LLG" or "Check dependency updates" fails**
- First run needs internet access to download `speederv2`, `sing-box`, and the WireGuard MSI.
- A failed download or SHA-256 mismatch is reported in the window and logged; retry. The previous working version stays installed.
- If the WireGuard MSI install fails, the error includes the `msiexec` exit code; make sure `msiexec.exe` is available and retry from **Set up LLG**.
- LLG update checks run in the background and stay quiet if offline/rate-limited; use **About** > **Check for LLG updates** to check on demand and see errors. If the folder containing the LLG executable is not writable, the update reports an error and leaves the current binary unchanged; move LLG to a writable folder or download the release manually from the GitHub Releases page.

**Windows Firewall prompts**
LLG adds scoped inbound allow rules via the native Windows Firewall API for `speederv2.exe`, `sing-box.exe`, and WireGuard's `wireguard.exe` during **Set up LLG**, **Check dependency updates**, and start (elevated). Rule names start with `LLG <component> (<exe>)`, for example `LLG speederv2 (speederv2.exe)`. Check that the executables exist under `%LOCALAPPDATA%\LLG\deps\` and `C:\Program Files\WireGuard\wireguard.exe` exists. You can remove these rules in Windows Security → Firewall & network protection → Advanced settings.

**WireGuard for Windows is missing**
LLG installs WireGuard automatically from the pinned official MSI during **Set up LLG**/**Check dependency updates**. If installation fails, install [WireGuard for Windows](https://www.wireguard.com/install/) manually once and retry.

**Start LLG fails / tunnel service `llg-wg` problem**
LLG detects the LAN IPv4 address, renders `%LOCALAPPDATA%\LLG\client\windows\llg-wg.conf` from your saved WireGuard config, registers/starts the `llg-wg` kernel tunnel service, and then starts `sing-box`. Errors are shown in the window and logged (each start stage has a duration in the logs); check the WireGuard installation (`C:\Program Files\WireGuard\wireguard.exe`), your `wireguard.conf` (valid PrivateKey/Address/PublicKey/Endpoint), and network adapters. Previously started components are cleaned up if a later stage fails.

**Stop LLG says not running / leftover tunnel**
**Stop LLG** targets only the `llg-wg` tunnel service and processes recorded for this `LLG_HOME`, and is available whenever LLG is running or an orphaned `llg-wg` service is present. An orphaned tunnel after a crash/reboot can be removed with **Stop LLG** or `llg stop`. Other LLG installations using a different `LLG_HOME` are never touched.

**"LLG is running. Stop LLG before changing settings." / controls disabled**
Tier and application changes (including **Reset to defaults**) are allowed while LLG is running; click **Restart LLG** in the footer to apply them or **Revert changes** to undo them. Importing a WireGuard config still requires LLG and the `llg-wg` tunnel to be stopped. Click **Stop LLG**, then try again.

**Changed your WireGuard config?**
Stop LLG, then click **Import wireguard.conf...** in the LLG window (settings are preserved) or run:
```bat
llg-windows-x86_64.exe setup --wg-config C:\path\to\wireguard.conf
```

**Check paths and configuration (read-only)**
Run `llg-windows-x86_64.exe status` (no admin required).

**Legacy client files**
Old files from earlier LLG versions (routing-profile databases, old scripts, or legacy payload folders) are ignored by the current client. You can delete them manually if you no longer need them.

**Clean reset (Windows)**
Use **Reset to defaults** in the LLG window (settings backup first, WireGuard config kept), or delete `%LOCALAPPDATA%\LLG` and start again.

## Settings backups

On both platforms, **Reset to defaults** writes `llg-settings.json.backup-<timestamp>` next to `client/config/llg-settings.json` before restoring defaults. WireGuard configs and generated `sing-box.json` files are not included in settings backups.
