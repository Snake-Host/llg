# LossLessGaming (LLG)

LLG is a portable **WireGuard + UDPspeeder (FEC)** launcher that reduces packet loss for selected games and apps while every other app keeps using your normal internet connection.

It ships a Rust client for Linux and Windows, plus a self-hostable VPS server stack with wg-easy and UDPspeeder.

[![License: AGPL-3.0-or-later](https://img.shields.io/badge/license-AGPL--3.0--or--later-blue.svg)](LICENSE) [![Commercial license available](https://img.shields.io/badge/license-commercial%20available-green.svg)](LICENSE-COMMERCIAL.md)

![How LLG works](dist/images/how-it-works.png)

## What it does

- Routes only selected apps (CS2, Firefox by default) through your WireGuard tunnel; everything else stays Direct.
- Uses **kernel WireGuard** on Windows and Linux for fast, native crypto.
- Adds optional **Forward Error Correction (FEC)** with UDPspeeder (`speederv2`) to recover from packet loss without waiting for retransmission.
- Lets you tune upload (`C0..C7`) and download (`S0..S7`) protection independently — on Linux, pick both tiers from the GUI and **Start Throne** auto-starts the chosen profile.
- On Linux, add or remove routed apps from the GUI (running-process picker or browse for executable) without editing Throne.
- Runs from one downloadable binary — on Linux, the GUI downloads and verifies portable Throne, UDPspeeder, and sing-box into LLG's own folder; no manual Throne install and no terminal needed.
- No Python or PowerShell launcher required.

## Quick start

You need your own WireGuard client config named **`wireguard.conf`**. It is not included in the repository.

### Linux (GUI)

1. Download `llg-linux-x86_64` and run it (make it executable with `chmod +x llg-linux-x86_64` if needed).
2. In the **LossLessGaming** window, click **Set up LLG** to download the portable dependencies, then **Import wireguard.conf...**.
3. Pick your Client/Server tier under **Routing tier**, adjust routed apps in **Applications** if needed, then click **Start Throne** — Throne opens on that `Cx-Sy` profile and auto-starts it (Tun mode is already enabled). Use **Stop Throne** in the LLG window to stop and close it.

Step-by-step with screenshots: [Quick Start guide](docs/quick-start.md) · Details: [Linux client guide](docs/linux-client.md).

### Windows (current single-file flow)

1. Install [WireGuard for Windows](https://www.wireguard.com/install/) (one time).
2. Put `llg-windows-x86_64.exe` and `wireguard.conf` in the same folder.
3. Double-click `llg-windows-x86_64.exe` and accept the UAC prompt.
4. In Throne: tick **Tun mode**, pick a **Server T1** tab and **C0-S1** row, then click **Start**.
5. Open CS2 or Firefox. Click **Stop** or close Throne to stop LLG.

Details: [Windows client guide](docs/windows-client.md).

## Choosing a tier

Each profile is named `Cx-Sy`:

- **`Cx` = upload tier** (`C0` off through `C7` maximum FEC).
- **`Sy` = download tier** (`S0` off through `S7` maximum FEC; selected with the `Server Ty` tab or the Linux GUI's **Server (download)** dropdown, where `T1` = `S1`).

On Linux choose both tiers in the GUI's **Routing tier** dropdowns; **Start Throne** auto-starts the selected profile. Start with **C0-S1** (default) or **C0-S0** for the lightest setting. Increase only the direction that has packet loss, one step at a time. Higher tiers multiply traffic and can make latency worse.

Full tables and examples: [UDPspeeder FEC tiers](docs/fec-tiers.md).

## Requirements

- **Linux:** x86_64 Linux with a graphical session (or use the CLI in a headless session), internet access on first run to download dependencies, and permission to manage WireGuard/TUN interfaces at runtime. No root needed for setup.
- **Windows:** Windows 10/11, WireGuard for Windows installed, Administrator rights for the kernel tunnel and TUN mode.
- **Server:** a VPS running the included wg-easy + UDPspeeder Compose stack (or your own compatible server). See [Server deployment](docs/server-deployment.md).
- **Client config:** your own `wireguard.conf` with private key, address, peer public key, and endpoint.

## Documentation

Everything lives in markdown under [`docs/`](docs/):

- [Why LLG exists](docs/story.md) — the origin story (Oran, Algeria evenings, CS2/EFT/PUBG packet loss)
- [Quick start](docs/quick-start.md) — setup for Linux GUI and Windows
- [How LLG works](docs/how-it-works.md) — traffic flow and why FEC helps
- [UDPspeeder FEC tiers](docs/fec-tiers.md) — `C0..C7` / `S0..S7` tables and guidance
- [Linux client guide](docs/linux-client.md) — files, in-place updates, dependency updates, reset, CLI
- [Windows client guide](docs/windows-client.md) — current embedded single-file flow
- [Server deployment](docs/server-deployment.md) — VPS Compose stack (wg-easy + UDPspeeder)
- [Troubleshooting](docs/troubleshooting.md) — common Linux/Windows issues
- [Security and key rotation](docs/security.md) — secrets, permissions, verified downloads
- [Building and releasing](docs/building.md) — local builds, tests, runtime manifest, release CI

## Repository layout

```text
llg/
  rust/                          Rust client (Linux GUI + CLI, Windows single-file flow)
  client/runtime-manifest.json   Pinned Linux runtime dependency manifest
  client/config/                 Scrubbed Throne template DB and dummy socks config
  client/windows/                Windows embedded payloads
  server/                        Example VPS Compose stack (wg-easy + UDPspeeder)
  docs/                          Markdown documentation (linked above)
  dist/                          Release quick-start README and images
  licenses/                      Third-party license texts
  VERSIONS.txt                   SHA-256 hashes of bundled payloads
```

## Contributing

Contributions are welcome. Please read [CONTRIBUTING.md](CONTRIBUTING.md) and the [Contributor License Agreement](CLA.md) before submitting a pull request. By submitting a contribution, you agree that your work will remain available under the AGPL-3.0-or-later and grant the maintainer the right to also distribute it under a separate commercial license.

## Security

Never commit your own `wireguard.conf`, `endpoint.json`, `llg-wg.conf`, Throne runtime databases, or server WireGuard state. They contain private keys and credentials. The template database in this repository is scrubbed and contains no real keys. See [Security and key rotation](docs/security.md).

## License

Original LLG source code is dual-licensed under the **GNU AGPL-3.0-or-later** or a separate **commercial license**. See [`LICENSE`](LICENSE) and [`LICENSE-COMMERCIAL.md`](LICENSE-COMMERCIAL.md).

Bundled third-party binaries (Throne, sing-box, UDPspeeder/speederv2, SQLite, Chromium Cronet) remain under their own licenses. See [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) and the [`licenses/`](licenses/) directory.
