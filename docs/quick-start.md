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

## Windows (current)

1. Install [WireGuard for Windows](https://www.wireguard.com/install/) (one time).
2. Put `llg-windows-x86_64.exe` and `wireguard.conf` in the same folder.
3. Double-click `llg-windows-x86_64.exe` and accept the UAC prompt.
4. In Throne: tick **Tun mode**, pick a **Server T1** tab and **C0-S1** row, then click **Start**.
   ![Throne dark theme — start in 4 steps](../dist/images/throne-dark.png)
5. Open CS2 or Firefox. Click **Stop** or close Throne to stop LLG.

Details: [Windows client](windows-client.md).

## Which apps use LLG?

By default LLG routes **CS2** and **Firefox**. Everything else goes **Direct** (normal internet).

- **Linux:** use the **Applications** section in the LLG window. Click **Add application...** and pick a running app or **Browse for executable...**, choose **Program name** or **Exact path**, then click **Add**. Remove any listed app with **Remove**. Close Throne first; LLG backs up the database before each change.
- **Windows:** open Throne → **Routing**, edit the **LLG** routing profile, add a process-name rule for its `.exe` (for example `EscapeFromTarkov.exe`), and point it to **llg-wg (kernel backend)**.

**Quick test:** open Firefox and visit <https://www.cloudflare.com/cdn-cgi/trace>. If it shows your VPS IP, LLG is working. A non-listed app shows your normal ISP IP.

## Choosing a tier

On Linux, use the **Client (upload)** (`C0..C7`) and **Server (download)** (`T0..T7`, where `T1` = `S1`) dropdowns under **Routing tier**; **Start Throne** opens on that `Cx-Sy` profile and auto-starts it. On Windows, pick the `Server Ty` tab and `Cx-Sy` row in Throne.

Start with **C0-S1** (the default) or **C0-S0** for the lightest setting. Upload `C` and download `S` are independent; see [FEC tiers](fec-tiers.md). Higher tiers multiply traffic and can make latency worse.

## Next steps

- [How LLG works](how-it-works.md)
- [FEC tiers](fec-tiers.md)
- [Linux client guide](linux-client.md)
- [Windows client guide](windows-client.md)
- [Troubleshooting](troubleshooting.md)
