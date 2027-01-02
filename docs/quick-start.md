# Quick Start

LLG routes only selected apps (CS2 and Firefox by default) through your own WireGuard + UDPspeeder server. Everything else keeps using your normal internet connection.

> **Important:** LLG improves your Internet connection only when the problem is between you and your VPS (the path from your PC/ISP to the VPS). It cannot fix packet loss or latency beyond the VPS, on the game server/destination network, or on your local PC/Wi-Fi/LAN. Keep the VPS close to you to limit added latency.

![How LLG works](images/how-it-works.png)

You need your own WireGuard client config (a `.conf` file; any filename is accepted on import). It is not included in this repository — keep it private, it contains your private key. Release binary assets include the version in their filenames (`llg-<asset-version>-linux-x86_64` / `llg-<asset-version>-windows-x86_64.exe`, for example `llg-0.2.3-windows-x86_64.exe`); command examples below use short names for brevity.

## Linux (GUI)

1. Download `llg-<asset-version>-linux-x86_64` and make it executable:
   ```bash
   chmod +x llg-<asset-version>-linux-x86_64
   ./llg-<asset-version>-linux-x86_64
   ```
   (Or double-click it from your file manager.)
2. The LLG window opens. If this is the first run, click **Set up LLG**. LLG downloads and verifies UDPspeeder (`speederv2`) and sing-box into its own folder — internet is needed for this first setup.
3. Click **Import wireguard.conf...** and choose your WireGuard config file. Your config is saved under LLG's data directory with restrictive permissions.
4. In the LLG window, choose your **Client (upload)** tier (`C0..C7`) and **Server (download)** tier (`S0..S7`) in the **Routing tier** dropdowns — the default is `C0-S1` (`C0` / `S1`). In **Applications**, add or remove the apps routed through LLG (defaults: CS2 and Firefox).
5. Click **Start LLG**. LLG starts `speederv2` and `sing-box`; the selected apps follow the WireGuard + FEC path.
6. Open CS2 or Firefox. Click **Stop LLG** in the footer (or close the window) to stop all LLG components.

> The footer is visible on every tab with **Start LLG**, **Stop LLG**, **Restart LLG**, and **Revert changes**. Tier and app changes can be made while LLG is running; click **Restart LLG** to apply them or **Revert changes** to undo them. Importing a WireGuard config still needs LLG stopped. Settings are saved atomically to `client/config/llg-settings.json`.
>
> The GUI has **Config**, **Applications**, **Traffic**, **Benchmarks**, and **About** tabs. The version appears in the window title, heading, and **About** tab, and `--version`/`--help` report it in the CLI. On startup LLG checks for a newer stable LLG release and asks before updating; **Later** skips it for this session. **Check dependency updates** separately fetches the runtime manifest and accepts only compatible patch updates in the tested line (for example `1.14.11 -> 1.14.12`; `1.15.x` is ignored until a newer LLG release embeds it).

> **TUN / WireGuard permissions:** LLG checks the installed `sing-box` binary for `CAP_NET_ADMIN`. If it is missing, LLG requests privilege escalation (pkexec, graphical sudo dialog, or terminal sudo prompt) to apply `setcap cap_net_admin=ep` to that exact binary (and checks again after dependency updates). If the prompt is unavailable or cancelled, LLG shows the manual command as a fallback — see [Troubleshooting](troubleshooting.md) and [Linux client](linux-client.md).

## Windows (GUI, requires Administrator)

1. Download `llg-<asset-version>-windows-x86_64.exe` and double-click it. Accept the **UAC** prompt — LLG opens elevated (an Administrator account is required).
2. In the **LossLessGaming** window, click **Set up LLG**. LLG downloads and verifies UDPspeeder (`speederv2`) and sing-box, installs **WireGuard for Windows** automatically if it is missing, and adds scoped Windows Firewall allow rules for `speederv2.exe`, `sing-box.exe`, and WireGuard's `wireguard.exe` so Windows does not prompt on first start. Internet is needed for this first setup.
3. Click **Import wireguard.conf...** and choose your WireGuard config.
4. Choose your **Client (upload)** / **Server (download)** tiers under **Routing tier** (`C0..C7` / `S0..S7`, default `C0-S1`) and manage routed apps in **Applications**.
5. Click **Start LLG** in the footer. LLG prepares the `llg-wg` kernel tunnel and starts `speederv2` and `sing-box`; the selected apps follow the tunnel.
6. Open CS2 or Firefox. Click **Stop LLG** in the footer to stop the components and remove the `llg-wg` tunnel service.

> The same **About** tab and version display are available in the Windows GUI; executable file properties also show the LLG version.

Details: [Windows client](windows-client.md).

> **Windows Administrator note:** GUI, `llg setup`, `llg run`, and `llg stop` request Administrator via UAC. The executable manifest stays `asInvoker`; this is an internal launch detail, not a mode you need to run manually. `llg status` and `llg diagnostics export` are read-only and do not need elevation.

## CLI (Linux and Windows)

The GUI is the default when you run `llg` with no arguments. In a headless Linux session or for advanced use:

```text
llg setup [--wg-config PATH]   # Download deps, install firewall/WireGuard as needed, import config
llg run                        # Start LLG in the foreground (Ctrl+C stops it)
llg stop                       # Stop running LLG components and remove llg-wg
llg status                     # Read-only overview of deps/config/settings/runtime
llg diagnostics export [PATH]  # Write a redacted diagnostics zip
llg --help | --version
```

On Windows, run `llg-windows-x86_64.exe` with the same commands. `run` and `stop` request elevation via UAC when needed. Only the GUI and `llg setup` download dependencies; `run` fails with a clear message if deps or `wireguard.conf` are missing.

## Which apps use LLG?

By default LLG routes **CS2** and **Firefox**. Everything else goes **Direct** (normal internet).

Use the **Applications** tab in the LLG window on both Linux and Windows. Use **Add preset...** to add a built-in bundle in one go (Windows includes the **Escape from Tarkov** bundle), or click **Add application...** to pick a running app or **Browse for executable...**, choose **Program name** or **Exact path**, then click **Add**. Remove any listed app with **Remove**. Changes can be made while LLG is running; click **Restart LLG** in the footer to apply them or **Revert changes** to undo them. (Windows system-directory processes are hidden, except Windows PowerShell; executable names include `.exe`.)

**Quick test:** open Firefox and visit <https://www.cloudflare.com/cdn-cgi/trace>. If it shows your VPS IP, LLG is working. A non-listed app shows your normal ISP IP.

## Choosing a tier

On both Linux and Windows, use the **Client (upload)** (`C0..C7`) and **Server (download)** (`S0..S7`) dropdowns under **Routing tier**. **Server `Sy`** selects VPS UDP port `33820 + y`.

Start with **C0-S1** (the default) or **C0-S0** for the lightest setting. Upload `C` and download `S` are independent; see [FEC tiers](fec-tiers.md). Higher tiers multiply traffic and can make latency worse.

## Logs and diagnostics

- Logs live under `%LOCALAPPDATA%\LLG\logs` on Windows or `$LLG_HOME/logs` on Linux (default `~/.local/share/llg/logs`) and are split per component: `llg.log`, `sing-box.log`, `speederv2.log`, and `wireguard.log` on Windows.
- Use **Open logs** to open the log folder and **Export diagnostics...** to save a zip containing `system-report.json` (LLG version, OS/distro/version/build, kernel version, dependency status, tier, and app summary), redacted component logs, and optional runtime state.
- LLG update checks run in the background and stay quiet if offline/rate-limited; the **About** tab has **Check for LLG updates** to check on demand and show errors. If the folder containing the LLG executable is not writable, the update reports an error and leaves the current binary unchanged.
- CLI: `llg diagnostics export [PATH]`.
- Diagnostics stay local and are never uploaded automatically. Review the zip before sharing it; see [Security](security.md).

## Benchmarking

After setup and with LLG running, open **Benchmarks** and click **Run benchmark** (install `iperf3` with **Set up benchmark support** if prompted). It compares Direct vs Via LLG throughput, UDP loss, and jitter against your VPS. The server must run the updated `llg-server` stack with TCP/UDP `5201` open on its cloud firewall for Direct tests; no extra public port is needed for tunnel tests. The VPS caps each client at 100 Mbps per direction including FEC, so LLG targets 95% of that cap and shows reduced effective rates at higher FEC tiers. UDP loss/jitter tests automatically use 95% of the slowest measured TCP path for each direction (bounded by the UDP max-rate ceiling, default 100 Mbps). Results are in memory only.

## Next steps

- [How LLG works](how-it-works.md)
- [FEC tiers](fec-tiers.md)
- [Linux client guide](linux-client.md)
- [Windows client guide](windows-client.md)
- [Troubleshooting](troubleshooting.md)
- [Security and key rotation](security.md)
