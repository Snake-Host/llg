# LLG — Quick Start

LLG routes only selected apps through a low-latency WireGuard + UDPspeeder tunnel. Everything else uses your normal internet.

![How LLG works](images/how-it-works.png)

You need your own WireGuard client config named `wireguard.conf` (rename your `.conf` file to `wireguard.conf`). Keep it private: it contains your private key. It is not included in this repository.

## Linux

1. Make the binary executable and run it (from a terminal or your file manager):
   ```bash
   chmod +x llg-linux-x86_64
   ./llg-linux-x86_64
   ```
2. The **LossLessGaming** window opens. Click **Set up LLG** on first run — LLG downloads and verifies UDPspeeder (`speederv2`) and sing-box into its own folder. Internet is needed for this step.
3. Click **Import wireguard.conf...** and choose your WireGuard config.
4. Under **Routing tier**, choose **Client (upload)** (`C0..C7`) and **Server (download)** (`T0..T7`; default `C0-S1` = `C0` / `T1`). In **Applications**, add or remove the apps routed through LLG.
5. Click **Start LLG**. LLG starts `speederv2` and `sing-box`, and the selected apps follow the WireGuard + FEC path.
6. Open **CS2** or **Firefox**. Click **Stop LLG** in the LLG window (or close the window) to stop all LLG components.

> Changing tiers, apps, or config needs LLG stopped; click **Stop LLG** first. Settings are saved atomically to `client/config/llg-settings.json`.

> Setup is per-user and needs no root. LLG never elevates itself. If `sing-box` cannot open the TUN tunnel, grant `CAP_NET_ADMIN` to the installed `sing-box` binary (prompted in the window/status output) — see the troubleshooting guide in the repository docs.

## Windows (requires Administrator)

1. **Double-click `llg-windows-x86_64.exe`** and accept the **UAC** prompt (sign in with your administrator account).
2. In the **LossLessGaming** window, click **Set up LLG** on first run — LLG downloads and verifies UDPspeeder (`speederv2`) and sing-box, installs **WireGuard for Windows** automatically if missing, and adds component firewall allow rules. Internet is needed for this step.
3. Click **Import wireguard.conf...** and choose your WireGuard config.
4. Under **Routing tier**, choose **Client (upload)** (`C0..C7`) and **Server (download)** (`T0..T7`; default `C0-S1` = `C0` / `T1`). In **Applications**, add or remove routed apps.
5. Click **Start LLG**. LLG prepares the `llg-wg` kernel tunnel and starts `speederv2` and `sing-box`; the selected apps follow the tunnel.
6. Open **CS2** or **Firefox**. Click **Stop LLG** in the LLG window to stop the components and remove the tunnel service.

## Which apps use LLG?

By default LLG routes **CS2** and **Firefox**. All other apps go **Direct**.

Use **Applications** in the LLG window on both platforms — **Add application...** lets you pick a running app or browse for an executable, choose **Program name** or **Exact path**, or remove listed apps. Stop LLG first (Windows hides system-directory processes and uses `.exe` names).

**Quick test:** open Firefox and visit <https://www.cloudflare.com/cdn-cgi/trace>. If it shows your VPS IP, LLG is working; a non-listed app shows your normal ISP IP.

## Choosing a tier

Choose **Client (upload)** `C0..C7` and **Server (download)** `T0..T7` (`T1` = `S1`) in the **Routing tier** dropdowns. **Server `Ty`** selects VPS UDP port `33820 + y`.

Start with **C0-S1** (default), or **C0-S0** for the lightest setting. Upload and download are independent; raise one direction at a time. Higher tiers multiply traffic and can make latency worse. Full tables: <https://github.com/Snake-Host/llg/blob/main/docs/fec-tiers.md>.

## Logs and diagnostics

LLG writes local, redacted per-component rolling logs under `%LOCALAPPDATA%\LLG\logs` (Windows) or `$LLG_HOME/logs` (Linux default `~/.local/share/llg/logs`): `llg.log`, `sing-box.log`, `speederv2.log`, and `wireguard.log` on Windows. Use **Open logs** or **Export diagnostics...** in the LLG window, or run:

```text
llg diagnostics export [PATH]
```

Each diagnostics zip includes `system-report.json` (LLG version, OS/distro/version/build, kernel version, dependency status, tier, and routed-app summary) plus redacted `logs/*.log` from all components. Diagnostics stay local and are never uploaded automatically; review the zip before sharing it.

## If something does not work

- **Linux/Windows:** stop LLG before importing a new config, resetting, changing tiers, or adding/removing applications; use **Stop LLG** and **Reset to defaults** in the LLG window if needed (a settings backup is created first and your WireGuard config is kept).
- **Linux permissions:** if the tunnel cannot open, grant TUN/network permission to the installed `sing-box` binary as reported by LLG (for example `sudo setcap cap_net_admin+ep <installed sing-box path>`).
- **Windows:** accept the UAC prompt to open LLG; **Set up LLG** installs WireGuard for Windows automatically if missing. Check the error shown in the LLG window and the logs if a download, MSI install, or tunnel start fails.
- **Changed your WireGuard config?** Stop LLG, then click **Import wireguard.conf...** in the LLG window. On Linux/Windows CLI: `llg setup --wg-config PATH` then `llg run`.
- **CLI:** `llg setup`, `llg run`, `llg stop`, `llg status`, `llg diagnostics export [PATH]`.
- More help: <https://github.com/Snake-Host/llg/tree/main/docs>

Third-party product names and trademarks (including WireGuard, sing-box, UDPspeeder, Windows, Linux, Firefox, and Counter-Strike 2/CS2) are the property of their respective owners. LLG is not affiliated with, sponsored by, or endorsed by them.
