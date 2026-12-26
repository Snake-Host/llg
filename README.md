# LossLessGaming (LLG)

LLG is a portable **WireGuard + UDPspeeder (FEC)** launcher that reduces packet loss for selected games and apps while every other app keeps using your normal internet connection.

It ships a single-file Rust client for Windows and Linux, plus a self-hostable VPS server stack with wg-easy and UDPspeeder.

[![License: AGPL-3.0-or-later](https://img.shields.io/badge/license-AGPL--3.0--or--later-blue.svg)](LICENSE) [![Commercial license available](https://img.shields.io/badge/license-commercial%20available-green.svg)](LICENSE-COMMERCIAL.md)

![How LLG works](dist/images/how-it-works.png)

## What it does

- Routes only selected apps (CS2, Firefox by default) through your WireGuard tunnel; everything else stays Direct.
- Uses **kernel WireGuard** on Windows and Linux for fast, native crypto.
- Adds optional **Forward Error Correction (FEC)** with UDPspeeder (`speederv2`) to recover from packet loss without waiting for retransmission.
- Lets you tune upload (`C0..C7`) and download (`S0..S7`) protection independently.
- Runs from a single executable: no Python or PowerShell launcher required, though the legacy script bundle is still included.

## Quick start

You need your own WireGuard client config named **`wireguard.conf`**. It is not included in the repository.

### Windows

1. Install [WireGuard for Windows](https://www.wireguard.com/install/) (one time).
2. Put `llg-windows-x86_64.exe` and `wireguard.conf` in the same folder.
3. Double-click `llg-windows-x86_64.exe` and accept the UAC prompt.
4. In Throne: tick **Tun mode**, pick a **Server T1** tab and **C0-S1** row, then click **Start**.
5. Open CS2 or Firefox. Click **Stop** or close Throne to stop LLG.

### Linux

1. Install **Throne 1.4.6** (expected at `/usr/bin/throne` or `/opt/Throne/Throne`).
2. Put `llg-linux-x86_64` and `wireguard.conf` in the same folder and make the binary executable if needed:
   ```bash
   chmod +x llg-linux-x86_64
   ./llg-linux-x86_64
   ```
3. In Throne: tick **Tun mode**, pick a **Server T1** tab and **C0-S1** row, then click **Start**.

For screenshots and step-by-step instructions, see the [Quick Start guide](dist/README.md).

## Choosing a tier

Each profile is named `Cx-Sy`:

- **`Cx` = upload tier** (`C0` off through `C7` maximum FEC).
- **`Sy` = download tier** (`S0` off through `S7` maximum FEC; selected with the `Server Ty` tab).

Start with **C0-S1** (default) or **C0-S0** for the lightest setting. Increase only the direction that has packet loss, one step at a time. Higher tiers multiply traffic and can make latency worse.

Full tables and examples: [UDPspeeder FEC Tiers](https://github.com/Snake-Host/llg/wiki/UDPspeeder-FEC-Tiers).

## Requirements

- **Windows:** Windows 10/11, WireGuard for Windows installed, Administrator rights for the kernel tunnel and TUN mode.
- **Linux:** x86_64 Linux, Throne 1.4.6 installed, permission to manage WireGuard/TUN interfaces.
- **Server:** a VPS running the included wg-easy + UDPspeeder Compose stack (or your own compatible server). See [Server Deployment](https://github.com/Snake-Host/llg/wiki/Server-Deployment).
- **Client config:** your own `wireguard.conf` with private key, address, peer public key, and endpoint.

## Documentation

- [Quick Start guide](dist/README.md) — illustrated end-user download and setup instructions.
- [Wiki](https://github.com/Snake-Host/llg/wiki) — all technical details:
  - [Architecture and Traffic Flow](https://github.com/Snake-Host/llg/wiki/Architecture-and-Traffic-Flow)
  - [Client Setup](https://github.com/Snake-Host/llg/wiki/Client-Setup)
  - [Single Binary Launcher](https://github.com/Snake-Host/llg/wiki/Single-Binary-Launcher)
  - [UDPspeeder FEC Tiers](https://github.com/Snake-Host/llg/wiki/UDPspeeder-FEC-Tiers)
  - [Server Deployment](https://github.com/Snake-Host/llg/wiki/Server-Deployment)
  - [Troubleshooting](https://github.com/Snake-Host/llg/wiki/Troubleshooting)
  - [Security and Key Rotation](https://github.com/Snake-Host/llg/wiki/Security-and-Key-Rotation)
  - [Building and Releasing](https://github.com/Snake-Host/llg/wiki/Building-and-Releasing)
  - [License and Third-Party Notices](https://github.com/Snake-Host/llg/wiki/License-and-Third-Party-Notices)

## Repository layout

```text
llg/
  rust/            Single-file Rust launcher, setup, and Extra Core logic
  client/          Windows/Linux payloads, legacy scripts, and scrubbed template DB
  server/          Example VPS Compose stack (wg-easy + UDPspeeder)
  dist/            End-user guide and release images (built binaries are release assets)
  licenses/        Third-party license texts
  VERSIONS.txt     SHA-256 hashes of bundled payloads
```

## Contributing

Contributions are welcome. Please read [CONTRIBUTING.md](CONTRIBUTING.md) and the [Contributor License Agreement](CLA.md) before submitting a pull request. By submitting a contribution, you agree that your work will remain available under the AGPL-3.0-or-later and grant the maintainer the right to also distribute it under a separate commercial license.

## Security

Never commit your own `wireguard.conf`, `endpoint.json`, `llg-wg.conf`, Throne runtime databases, or server WireGuard state. They contain private keys and credentials. The template database in this repository is scrubbed and contains no real keys. See [Security and Key Rotation](https://github.com/Snake-Host/llg/wiki/Security-and-Key-Rotation).

## License

Original LLG source code is dual-licensed under the **GNU AGPL-3.0-or-later** or a separate **commercial license**. See [`LICENSE`](LICENSE) and [`LICENSE-COMMERCIAL.md`](LICENSE-COMMERCIAL.md).

Bundled third-party binaries (Throne, sing-box, UDPspeeder/speederv2, SQLite, Chromium Cronet) remain under their own licenses. See [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) and the [`licenses/`](licenses/) directory.
