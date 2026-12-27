# Windows Client Guide

> The Windows client currently uses the embedded single-file flow. The Linux-only GUI and portable dependency improvements are planned to be ported to Windows later.

## Requirements

- Windows 10/11 x86_64
- [WireGuard for Windows](https://www.wireguard.com/install/) installed (one time; LLG creates and starts its own `llg-wg` kernel tunnel)
- Administrator rights for the kernel tunnel and TUN mode
- Your own `wireguard.conf`

## First-time setup

1. Put `llg-windows-x86_64.exe` and `wireguard.conf` in the same folder.
2. Double-click `llg-windows-x86_64.exe`.
   - On first run it extracts its bundled components under `%LOCALAPPDATA%\LLG\` and configures Throne automatically.
   - Accept the **UAC** prompt.
   - If Windows Firewall or simplewall asks, click **Allow**.
3. Throne opens. Tick **Tun mode**, pick a **Server T0..T7** tab and `Cx-Sy` row, then click **Start**.
4. Open CS2 or Firefox. Click **Stop** or close Throne to stop LLG.

## Where files live

- `%LOCALAPPDATA%\LLG\` — LLG's data folder:
  - `llg.exe` — installed copy of the launcher
  - `client\config\wireguard.conf` — saved WireGuard config
  - `client\config\endpoint.json` — VPS address for Extra Core
  - `client\windows\Throne\` — bundled Throne
  - `client\windows\bin\` — bundled `speederv2.exe`, `sing-box.exe`, `sqlite3.exe`, `libcronet.dll`
  - `client\windows\llg-wg.conf` — generated kernel WireGuard config
  - `client\windows\run-throne-admin-error.log` — log if the tunnel failed to start

## Updating your WireGuard config

Close Throne completely, replace `wireguard.conf` next to the binary, then run:

```powershell
.\llg-windows-x86_64.exe setup
.\llg-windows-x86_64.exe run
```

`setup` backs up and replaces the Throne database from the template on Windows today. Keep custom routing edits in mind until the Windows port lands.

## Commands

```text
llg-windows-x86_64.exe                 configure if needed and start
llg-windows-x86_64.exe setup           configure Throne and kernel WireGuard
llg-windows-x86_64.exe run             request admin, start tunnel, launch Throne
llg-windows-x86_64.exe status          show paths and configuration
llg-windows-x86_64.exe extra-core Cx Ty  Extra Core launcher (used by Throne)
```

## Adding apps

In Throne → **Routing**, edit the **LLG** routing profile and add a process-name rule for the game's `.exe` (for example `EscapeFromTarkov.exe`), pointing to **llg-wg (kernel backend)**.
