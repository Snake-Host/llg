# Quick Start

LLG routes only selected apps (CS2 and Firefox by default) through your own WireGuard + UDPspeeder server. Everything else keeps using your normal internet connection.

![How LLG works](../dist/images/how-it-works.png)

You need your own WireGuard client config named `wireguard.conf`. It is not included in this repository — keep it private, it contains your private key.

## Linux (new)

1. Download `llg-linux-x86_64` and make it executable:
   ```bash
   chmod +x llg-linux-x86_64
   ./llg-linux-x86_64
   ```
   (Or double-click it from your file manager.)
2. The LLG window opens. If this is the first run, click **Set up LLG**. LLG downloads and verifies portable Throne, UDPspeeder (`speederv2`), and sing-box into its own folder — internet is needed for this first setup. You do **not** need to install Throne yourself.
3. Click **Import wireguard.conf...** and choose your WireGuard config file. LLG applies it without touching your custom Throne routing rules.
4. In the LLG window, choose your **Client (upload)** tier (`C0..C7`) and **Server (download)** tier (`T0..T7`) in the **Routing tier** dropdowns — the default is `C0-S1` (`C0` / `T1`). In **Applications**, add or remove the apps routed through LLG (defaults: CS2 and Firefox).
5. Click **Start Throne**. Throne opens on your chosen `Cx-Sy` profile and **auto-starts** it (Tun mode is already enabled) — you don't need to pick the Server tab, row, or click Start in Throne.
6. Open CS2 or Firefox. Click **Stop Throne** in the LLG window (or **Stop**/close Throne) to stop LLG.

> Changing tiers, apps, or config needs Throne closed; close Throne completely first (a timestamped database backup is made before each change).

> **TUN / WireGuard permissions:** LLG never asks for or uses root. If Throne cannot open the tunnel, your system needs permission to manage TUN/WireGuard interfaces — see [Troubleshooting](troubleshooting.md) and [Linux client](linux-client.md).

## Windows (GUI, requires Administrator)

1. Download `llg-windows-x86_64.exe` and double-click it. Accept the **UAC** prompt — LLG opens elevated (an Administrator account is required).
2. In the **LossLessGaming** window, click **Set up LLG**. LLG downloads and verifies portable Throne, UDPspeeder (`speederv2`), and sing-box, installs **WireGuard for Windows** automatically if it is missing, and adds scoped Windows Firewall allow rules for its components (`speederv2.exe`, `sing-box.exe`, `Throne.exe`, `ThroneCore.exe`) and WireGuard's `wireguard.exe` so Windows does not prompt on first start. Internet is needed for this first setup.
3. Click **Import wireguard.conf...** and choose your WireGuard config.
4. Choose your **Client (upload)** / **Server (download)** tiers under **Routing tier** (`C0..C7` / `T0..T7`, default `C0-S1`) and manage routed apps in **Applications**.
5. Click **Start Throne**. LLG prepares the `llg-wg` kernel tunnel and launches Throne, which opens on the chosen profile and **auto-starts** it (Tun mode enabled).
6. Open CS2 or Firefox. Click **Stop Throne** in the LLG window to close Throne and remove the tunnel service.

Details: [Windows client](windows-client.md).

> **Windows Administrator note:** the GUI always requests Administrator via UAC so it can manage WireGuard/kernel tunnel and install WireGuard when missing. Extra Core (`llg.exe extra-core Cx Ty`) still runs without elevation.

## Which apps use LLG?

By default LLG routes **CS2** and **Firefox**. Everything else goes **Direct** (normal internet).

Use the **Applications** section in the LLG window on both Linux and Windows. Click **Add application...** and pick a running app or **Browse for executable...**, choose **Program name** or **Exact path**, then click **Add**. Remove any listed app with **Remove**. Stop/close Throne first; LLG backs up the database before each change. (Windows system-directory processes are hidden; executable names include `.exe`.)

**Quick test:** open Firefox and visit <https://www.cloudflare.com/cdn-cgi/trace>. If it shows your VPS IP, LLG is working. A non-listed app shows your normal ISP IP.

## Choosing a tier

On both Linux and Windows, use the **Client (upload)** (`C0..C7`) and **Server (download)** (`T0..T7`, where `T1` = `S1`) dropdowns under **Routing tier**; **Start Throne** opens on that `Cx-Sy` profile and auto-starts it.

Start with **C0-S1** (the default) or **C0-S0** for the lightest setting. Upload `C` and download `S` are independent; see [FEC tiers](fec-tiers.md). Higher tiers multiply traffic and can make latency worse.

## Next steps

- [How LLG works](how-it-works.md)
- [FEC tiers](fec-tiers.md)
- [Linux client guide](linux-client.md)
- [Windows client guide](windows-client.md)
- [Troubleshooting](troubleshooting.md)
