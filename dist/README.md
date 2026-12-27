# LLG — Quick Start

LLG routes only selected apps through a faster, low-latency WireGuard + UDPspeeder tunnel. Everything else uses your normal internet.

![How LLG works](images/how-it-works.png)

You need your own WireGuard client config named `wireguard.conf` (rename your `.conf` file to `wireguard.conf`). Keep it private: it contains your private key. It is not included in this repository.

## Linux

1. Make the binary executable and run it (from a terminal or your file manager):
   ```bash
   chmod +x llg-linux-x86_64
   ./llg-linux-x86_64
   ```
2. The **LossLessGaming** window opens. Click **Set up LLG** on first run — LLG downloads and verifies portable Throne, UDPspeeder (`speederv2`), and sing-box into its own folder. Internet is needed for this step; you do **not** install Throne yourself.
3. Click **Import wireguard.conf...** and choose your WireGuard config.
4. Under **Routing tier**, choose **Client (upload)** (`C0..C7`) and **Server (download)** (`T0..T7`; default `C0-S1` = `C0` / `T1`). In **Applications**, add or remove the apps routed through LLG.
5. Click **Start Throne**. Throne opens on that `Cx-Sy` profile and **auto-starts** it (Tun mode is already enabled) — no need to pick a Server tab/row or click Start in Throne.
6. Open **CS2** or **Firefox**. Click **Stop Throne** in the LLG window (or **Stop**/close Throne) to stop LLG.

> Changing tiers, apps, or config needs Throne closed; close it completely first. A timestamped database backup is made before each change.

> Setup is per-user and needs no root. LLG never elevates itself; if Throne reports a TUN/WireGuard permission error, see the troubleshooting guide in the repository docs.

## Windows (requires Administrator)

1. **Double-click `llg-windows-x86_64.exe`** and accept the **UAC** prompt (sign in with your administrator account).
2. In the **LossLessGaming** window, click **Set up LLG** on first run — LLG downloads and verifies portable Throne, UDPspeeder (`speederv2`), and sing-box, installs **WireGuard for Windows** automatically if missing, and adds component firewall allow rules. Internet is needed for this step.
3. Click **Import wireguard.conf...** and choose your WireGuard config.
4. Under **Routing tier**, choose **Client (upload)** (`C0..C7`) and **Server (download)** (`T0..T7`; default `C0-S1` = `C0` / `T1`). In **Applications**, add or remove routed apps.
5. Click **Start Throne**. LLG prepares the `llg-wg` kernel tunnel and launches Throne, which opens on that `Cx-Sy` profile and **auto-starts** it (Tun mode enabled).
6. Open **CS2** or **Firefox**. Click **Stop Throne** in the LLG window to close Throne and remove the tunnel service.

## Which apps use LLG?

By default LLG routes **CS2** and **Firefox**. All other apps go **Direct**.

Use **Applications** in the LLG window on both platforms — **Add application...** lets you pick a running app or browse for an executable, choose **Program name** or **Exact path**, or remove listed apps. Stop/close Throne first (Windows hides system-directory processes and uses `.exe` names).

**Quick test:** open Firefox and visit <https://www.cloudflare.com/cdn-cgi/trace>. If it shows your VPS IP, LLG is working; a non-listed app shows your normal ISP IP.

## Choosing a tier

Choose **Client (upload)** `C0..C7` and **Server (download)** `T0..T7` (`T1` = `S1`) in the **Routing tier** dropdowns; **Start Throne** auto-starts the selected profile.

Start with **C0-S1** (default), or **C0-S0** for the lightest setting. Upload and download are independent; raise one direction at a time. Higher tiers multiply traffic and can make latency worse. Full tables: <https://github.com/Snake-Host/llg/blob/main/docs/fec-tiers.md>.

## If something does not work

- **Linux/Windows:** stop/close Throne before importing a new config, resetting, changing tiers, or adding/removing applications; use **Stop Throne** and **Reset to defaults** in the LLG window if needed (backups are created first and your WireGuard config is kept).
- **Windows:** accept the UAC prompt to open LLG; Set up LLG installs WireGuard for Windows automatically if missing. Check the error shown in the LLG window if a download, MSI install, or tunnel start fails.
- **Changed your WireGuard config?** Stop Throne, then click **Import wireguard.conf...** in the LLG window. On Linux/Windows CLI: `llg setup --wg-config PATH` then `llg run`.
- More help: <https://github.com/Snake-Host/llg/tree/main/docs>
