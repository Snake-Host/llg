# Linux Client Guide

LLG on Linux is a small native graphical app (with a CLI fallback) that manages everything itself: it downloads and verifies UDPspeeder (`speederv2`) and `sing-box`, imports your `wireguard.conf`, generates a `sing-box` TUN config, and supervises both processes while the connection is active. No profile database or external scripting runtime is used. Setup does **not** need root; when `sing-box` is missing `CAP_NET_ADMIN`, LLG requests privilege escalation via pkexec or a graphical/terminal sudo prompt to apply it.

> **Important:** LLG improves your Internet connection only when the problem is between you and your VPS (the path from your PC/ISP to the VPS). It cannot fix packet loss or latency beyond the VPS, on the game server/destination network, or on your local PC/Wi-Fi/LAN. Keep the VPS close to you to limit added latency.

## First-time setup

1. Download the versioned Linux release asset `llg-<asset-version>-linux-x86_64` and make it executable:
   ```bash
   chmod +x llg-<asset-version>-linux-x86_64
   ./llg-<asset-version>-linux-x86_64
   ```
   You can also run it from your file manager.
2. In the **LossLessGaming** window, click **Set up LLG**. LLG downloads the pinned dependencies and shows per-component progress. Internet is needed for this step.
3. Click **Import wireguard.conf...** and pick your WireGuard config. If a `wireguard.conf` sits next to the executable, LLG offers to use it.
4. The GUI has **Config** (default), **Applications**, **Traffic**, **Benchmarks**, and **About** tabs. In **Config**, optionally choose your **Client (upload)** and **Server (download)** tiers under **Routing tier**; use the **Applications** tab to manage routed apps (see below). After starting, use the **Traffic** tab for live rates. The window title, heading, and **About** tab show the LLG version; `llg --version` reports it on the CLI.
5. Click **Start LLG** in the shared footer. LLG validates the generated `sing-box` config, starts `speederv2` and `sing-box`, and route rules send only the selected apps through the tunnel. Click **Stop LLG** (or close the window) to stop everything.

## Where files live

By default LLG uses `~/.local/share/llg` (or `$XDG_DATA_HOME/llg` if set). Set `LLG_HOME` to use a different folder.

- `deps/<component>/<version>/` — downloaded portable dependencies (`speederv2`, `sing-box`) plus `deps/installed.json`
- `client/config/wireguard.conf` — your saved WireGuard config (mode `0600`)
- `client/config/llg-settings.json` — tier and routed-app settings (mode `0644`)
- `client/config/llg-settings.json.backup-<timestamp>` — automatic backup made by **Reset to defaults**
- `client/config/llg-runtime.json` — supervisor/child process identities while running
- `client/config/llg.lock` — single-instance lock for this `LLG_HOME`
- `client/linux/sing-box.json` — generated routing/TUN config (mode `0600`; contains your WireGuard private key)
- `logs/llg.log`, `logs/sing-box.log`, `logs/speederv2.log` (each plus rotated `.1.log` … `.4.log`) — local per-component JSON-line logs; Linux WireGuard endpoint output is in `sing-box.log`
- `client/config/wireguard.conf` — LLG's saved copy of the imported config; importing leaves your original file in place and does not create a copy next to the executable. A pre-existing `wireguard.conf` next to the executable is still discovered if present.

Legacy routing-profile databases and files from older client builds are ignored; LLG has no migration path and does not read them. You can delete old files manually if you no longer need them.

## Routing tier

Under **Routing tier**, two dropdowns pick the profile:

- **Client (upload)** — `C0..C7` (FEC upload tier)
- **Server (download)** — `S0..S7` (`Sy` selects VPS UDP port `33820 + y`)

The summary line shows the resulting profile (for example `Selected profile: C0-S1 — upload C0 (1:0), download S1 (1:1)`). Selecting a tier saves `client/config/llg-settings.json`; the next **Start LLG** uses it. Tier changes can be made while LLG is running; the footer shows **Restart LLG** and **Revert changes** while the saved tier differs from the running tier.

## Starting and stopping

The GUI process (or `llg run`) is the supervisor. The shared footer is visible on every tab and contains **Start LLG**, **Stop LLG**, **Restart LLG**, and **Revert changes**. While LLG is running, Start is disabled and Stop is enabled. Restart and Revert are enabled only when the saved tier or routed apps differ from the running configuration; reverting the edits by hand, or clicking **Revert changes**, makes them equal again and disables both.

- **Start LLG** loads settings and `wireguard.conf`, generates and validates `sing-box.json` with `sing-box check`, starts `speederv2`, and starts `sing-box`. Each stage is timed and logged (`load`, `sing-box check`, `firewall`, `speederv2`, `tunnel`, `sing-box`). If any stage fails, previously started components are stopped and the error includes the log folder.
- **Stop LLG** terminates `sing-box` and `speederv2` with bounded waits, verifies process identities before signalling, and removes the runtime state. Closing the GUI window also stops the engine.
- **Restart LLG** stops and starts LLG in one action using the current saved tier and apps; **Revert changes** restores the tier and apps that are currently running without stopping LLG. Both are disabled while work is in progress or when there is no drift.
- On the next start, stale locks/runtime state from a crashed supervisor are detected via process identity and cleaned automatically.
- A separate terminal can run `llg stop` while `llg run` is active; both use the same runtime state and lock.

## Applications

The **Applications** tab lists the apps routed through LLG (by default CS2 and Firefox, plus anything you add). Use **Remove** to stop routing an app.

**Add preset...** lists built-in bundles available for the current platform; the **Escape from Tarkov** preset is Windows-only. Custom apps still use **Add application...**, which opens a dialog where you can:

1. Pick from the searchable list of currently running processes (use **Refresh** to rescan), or click **Browse for executable...** to choose a file.
2. Choose **Match by**: **Program name** (the default — matches the program wherever it is installed) or **Exact path** (matches only that executable file).
3. Check the preview and click **Add**.

Apps are stored in `client/config/llg-settings.json` and become `sing-box` process rules (`process_name` or `process_path`). Duplicate entries and empty names/values are rejected. App changes can be made while LLG is running; use **Restart LLG** in the footer to apply them or **Revert changes** to restore the running app list.

## About

The **About** tab shows the LLG version, platform/architecture, license summary, runtime component credits, and clickable Project/Releases links that open in the default browser. The same version appears in the window title and top heading; `llg --version` and `llg --help` report it in the CLI.

## Traffic

The **Traffic** tab shows live upload and download rates while LLG is running. Its table lists each configured app plus **Other routed** (routed traffic not matched to a configured app) and **LLG total**, with before-FEC and after-FEC columns. Per-app before-FEC values are exact; after-FEC values marked `*` are estimated from the measured LLG tunnel ratio and show `—` when that ratio is unavailable. **LLG total** is exact and includes tunnel/FEC overhead. When LLG is stopped the tab says to start LLG; after starting it shows **Measuring traffic...** until both sources report, and **Traffic measurement unavailable** if a source fails or becomes stale while LLG keeps running. Traffic statistics stay local and in memory only — they are not saved to disk or included in logs/diagnostics.

## Benchmarks

The **Benchmarks** tab measures the active LLG tunnel tier using bundled `iperf3` 3.22.2. It measures single-stream TCP upload/download throughput and UDP upload/download packet loss and jitter. You must import a config and start LLG to run it; click **Set up benchmark support** if `iperf3` is not installed. The updated `llg-server` stack is required, with `iperf3` reachable only through WireGuard at `10.6.0.1:5201` (not published publicly; do not open TCP/UDP `5201` on the cloud firewall), so only authenticated WireGuard clients can reach it. Set `C0-S0`, restart LLG, and run as the baseline, then raise tiers, restart LLG, and rerun; results accumulate in memory per tier and can be cleared. The server caps each outer client flow at 100 Mbps per direction including FEC/WireGuard overhead; LLG targets 95% of that cap, so effective TCP rates are `95 ÷ (N + 1)` Mbps for the active upload/download tier. UDP tests run after TCP and use 95% of the measured TCP throughput per direction (bounded by the UDP max-rate ceiling, default 100 Mbps). A cancel button stops a run without leaving `iperf3` running.

## Updating without wiping your settings

- **Importing a new WireGuard config** (a `.conf` file with any name) validates it and copies it into LLG's data directory as the saved config; the original file is left untouched and no copy is created next to the executable. Your app list and tier are preserved. If the config is invalid, nothing is changed.
- **LLG auto-update** checks GitHub Releases for a newer stable LLG version on GUI startup and asks **Update now** / **Later**. **Later** skips it for that session. **Update now** downloads and verifies the official LLG binary and `SHA256SUMS`, replaces only the LLG executable, and restarts LLG; your WireGuard config, settings, logs, and dependencies are kept. If the executable folder is not writable or the check is offline, LLG reports the error and leaves the current binary unchanged. Use **About** > **Check for LLG updates** to check on demand.
- **Check dependency updates** fetches the independently updated per-platform runtime manifest and downloads only components whose version changed. A compatibility guard accepts only versions in the running LLG's tested line with the same all-but-last version parts (for example `sing-box 1.14.11 -> 1.14.12`); `1.15.x` or older versions such as `1.14.10` are ignored until a newer LLG release embeds the new line, and rolling back to the embedded version is allowed. Every download is verified with SHA-256 before it is used; the previous version keeps working if a download or hash check fails. Because dependency paths include the version, re-check the TUN permission guidance after updating `sing-box`.
- **Reset to defaults** asks for confirmation, backs up `llg-settings.json` to `llg-settings.json.backup-<timestamp>`, and writes the default app list and tier (`C0-S1`, CS2, Firefox). Your `wireguard.conf` is kept.

If LLG is running, import/reset/tier/app changes stay disabled or are refused with a message telling you to stop LLG first.

## CLI fallback (headless / advanced)

The GUI is the default when you run `llg` with no arguments. If you are in a headless session (no `DISPLAY`/`WAYLAND_DISPLAY`), LLG prints guidance and you can use:

```text
llg setup [--wg-config PATH]   # downloads deps, imports config, seeds default settings
llg run                        # starts and supervises components in the foreground (Ctrl+C stops)
llg stop                       # stops a running llg run/GUI and cleans up
llg status                     # read-only overview of deps/config/settings/runtime
llg diagnostics export [PATH]  # writes a redacted diagnostics zip
```

`llg setup` uses `wireguard.conf` next to the executable when `--wg-config` is omitted. Only the GUI and `llg setup` download dependencies; `llg run` never downloads and fails with a clear message if setup has not been done. Set `LLG_LOG=error|warn|info|debug|trace` for more verbose logs.

## Permissions and system requirements

- Setup is per-user and needs no root by default. When `CAP_NET_ADMIN` is missing, LLG requests privilege escalation solely to run `setcap` on the installed `sing-box` binary, using `pkexec` if available, or a graphical password dialog/terminal `sudo` prompt (or direct `sudo` in a terminal). It does not call package managers or run arbitrary shell commands.
- `sing-box` TUN mode needs `CAP_NET_ADMIN` and a TUN device (`/dev/net/tun`). LLG checks the TUN device, the current process, and the installed `sing-box` binary's file capability. When `CAP_NET_ADMIN` is missing, LLG asks for privilege escalation to run `setcap cap_net_admin=ep <installed path>` and applies the permission automatically, both when starting LLG and after installing/updating dependencies.
- If the privilege prompt is cancelled or no escalation method (`pkexec`, graphical sudo dialog, terminal sudo, or `setcap`) is available, LLG shows the exact current installed `sing-box` path and the manual fallback:
  ```bash
  sudo setcap cap_net_admin=ep "$LLG_HOME/deps/sing-box/<version>/sing-box"
  ```
  The versioned path changes after dependency updates, but LLG checks and offers to apply the capability again automatically for the new binary. On distributions that split `setcap` into a package, install `libcap2-bin`/`libcap` or use your distro's equivalent.
- If `/dev/net/tun` is missing, enable TUN support or load the `tun` kernel module on your system.
- LLG does not call package managers or arbitrary shell commands; the only privilege escalation it requests is `setcap` on the installed `sing-box` binary via `pkexec`, a graphical sudo dialog, or a terminal `sudo` prompt.
- On Linux, starting the GUI installs a `llg.desktop` launcher entry and themed icons (`llg.png`) under `~/.local/share/applications` and `~/.local/share/icons/hicolor`, and sets the Wayland `app_id` to `llg`, so KDE/GNOME/X11 show the LLG icon and group the window correctly.

## Stopping and uninstalling

Click **Stop LLG** in the LLG window, press Ctrl+C in `llg run`, or run `llg stop`. To remove LLG, delete the data folder (`~/.local/share/llg` or your `$LLG_HOME`) and the `llg-linux-x86_64` binary. If you manually placed a sidecar `wireguard.conf` next to the binary for discovery, remove it too (it contains your private key); LLG does not create a sidecar copy when importing. Generated `sing-box.json` under `client/linux/` is deleted with the data folder.
