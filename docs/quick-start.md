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
4. Click **Start Throne**.
5. In Throne, do these four steps:
   ![Throne dark theme — start in 4 steps](../dist/images/throne-dark.png)

   1. Tick **Tun mode**.
   2. Pick a **Server** tab (default: **Server T1**; T0–T7 all work).
   3. Pick a `Cx-Sy` row (default: **C0-S1**).
   4. Click **Start**.

6. Open CS2 or Firefox. Click **Stop** or close Throne to stop LLG.

> **TUN / WireGuard permissions:** LLG never asks for or uses root. If Throne cannot open the tunnel, your system needs permission to manage TUN/WireGuard interfaces — see [Troubleshooting](troubleshooting.md) and [Linux client](linux-client.md).

## Windows (current)

1. Install [WireGuard for Windows](https://www.wireguard.com/install/) (one time).
2. Put `llg-windows-x86_64.exe` and `wireguard.conf` in the same folder.
3. Double-click `llg-windows-x86_64.exe` and accept the UAC prompt.
4. In Throne: tick **Tun mode**, pick a **Server T1** tab and **C0-S1** row, then click **Start**.
5. Open CS2 or Firefox. Click **Stop** or close Throne to stop LLG.

Details: [Windows client](windows-client.md).

## Which apps use LLG?

By default LLG routes **CS2** and **Firefox**. Everything else goes **Direct** (normal internet).

To add another game or app, open Throne → **Routing**, edit the **LLG** routing profile, add a process-name rule for its `.exe` (for example `EscapeFromTarkov.exe` on Windows), and point it to **llg-wg (kernel backend)**.

**Quick test:** open Firefox and visit <https://www.cloudflare.com/cdn-cgi/trace>. If it shows your VPS IP, LLG is working. A non-listed app shows your normal ISP IP.

## Choosing a tier

Start with **C0-S1** (the default) or **C0-S0** for the lightest setting. Upload `C` and download `S` are independent; see [FEC tiers](fec-tiers.md). Higher tiers multiply traffic and can make latency worse.

## Next steps

- [How LLG works](how-it-works.md)
- [FEC tiers](fec-tiers.md)
- [Linux client guide](linux-client.md)
- [Windows client guide](windows-client.md)
- [Troubleshooting](troubleshooting.md)
