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

## Windows

1. **Install WireGuard for Windows first** (one time): <https://www.wireguard.com/install/>. Do not import a tunnel manually; LLG creates and starts its own kernel tunnel.
2. Put `llg-windows-x86_64.exe` and `wireguard.conf` in the same folder.
3. **Double-click `llg-windows-x86_64.exe`**, accept the **UAC** prompt, and allow it if Windows Firewall/simplewall asks.
4. In Throne, do these **4 steps**:

   ![Throne dark theme — start in 4 steps](images/throne-dark.png)

   1. Tick **Tun mode** (it must show a checkmark).
   2. Pick a **Server** tab (default: **Server T1**; T0–T7 all work).
   3. Pick a `Cx-Sy` row (default: **C0-S1**).
   4. Click **Start**.

5. Open **CS2** or **Firefox**. Click **Stop** or close Throne to stop LLG.

## Which apps use LLG?

By default LLG routes **CS2** and **Firefox**. All other apps go **Direct**.

- **Linux:** use **Applications** in the LLG window — **Add application...** lets you pick a running app or browse for an executable, choose **Program name** or **Exact path**, or remove listed apps. Close Throne first.
- **Windows:** open Throne → **Routing**, edit the **LLG** routing profile, add a process-name rule for its `.exe` (for example `EscapeFromTarkov.exe`), and point it to **llg-wg (kernel backend)**.

**Quick test:** open Firefox and visit <https://www.cloudflare.com/cdn-cgi/trace>. If it shows your VPS IP, LLG is working; a non-listed app shows your normal ISP IP.

## Choosing a tier

On Linux choose **Client (upload)** `C0..C7` and **Server (download)** `T0..T7` (`T1` = `S1`) in the **Routing tier** dropdowns; **Start Throne** auto-starts the selected profile. On Windows choose the `Server Ty` tab and `Cx-Sy` row in Throne.

Start with **C0-S1** (default), or **C0-S0** for the lightest setting. Upload and download are independent; raise one direction at a time. Higher tiers multiply traffic and can make latency worse. Full tables: <https://github.com/Snake-Host/llg/blob/main/docs/fec-tiers.md>.

## If something does not work

- **Linux:** close Throne before importing a new config, resetting, changing tiers, or adding/removing applications; use **Reset to defaults** in the LLG window if the Throne database is damaged or from an old setup (a backup is created first and your WireGuard config is kept).
- **Windows:** if Throne does not open, install WireGuard for Windows, run `llg-windows-x86_64.exe run` again, accept UAC, and check `%LOCALAPPDATA%\LLG\client\windows\run-throne-admin-error.log`.
- **Changed your WireGuard config?** On Linux import the new file in the LLG window; on Windows close Throne, replace `wireguard.conf` next to the binary, then run `setup` then `run`.
- More help: <https://github.com/Snake-Host/llg/tree/main/docs>
