# LossLessGaming (LLG)

LLG is a portable **WireGuard + UDPspeeder (FEC)** client that reduces packet loss for selected games and apps while every other app keeps using your normal internet connection.

It ships a native Rust client for Linux and Windows. The self-hostable VPS server stack (wg-easy + UDPspeeder) lives in [Snake-Host/llg-server](https://github.com/Snake-Host/llg-server).

> **Important:** LLG improves your Internet connection only when the problem is between you and your VPS (the path from your PC/ISP to the VPS). It cannot fix packet loss or latency beyond the VPS, on the game server/destination network, or on your local PC/Wi-Fi/LAN. Keep the VPS close to you to limit added latency.

[![License: AGPL-3.0-or-later](https://img.shields.io/badge/license-AGPL--3.0--or--later-blue.svg)](LICENSE) [![Commercial license available](https://img.shields.io/badge/license-commercial%20available-green.svg)](LICENSE-COMMERCIAL.md)

![How LLG works](docs/images/how-it-works.png)

## What it does

- Routes only selected apps (CS2 and Firefox by default) through your WireGuard tunnel; everything else stays Direct.
- Runs the routing engine itself with `sing-box` TUN + process rules, `speederv2` for FEC, and **kernel WireGuard** on Windows (the `llg-wg` tunnel service). On Linux, `sing-box` uses a WireGuard endpoint to the local `speederv2` process.
- Lets you tune upload (`C0..C7`) and download (`S0..S7`) FEC independently from the GUI — the shared footer has **Start LLG**, **Stop LLG**, **Restart LLG**, and **Revert changes** on every tab. Tier and app edits can be made while running, then applied with **Restart LLG** or undone with **Revert changes**.
- Add or remove routed apps from the GUI (running-process picker or browse for executable) on Linux and Windows, matched by **Program name** or **Exact path**.
- Splits the GUI into **Config** (default), **Applications**, **Traffic**, **Benchmarks**, and **About** tabs. The **Traffic** tab shows live per-app upload/download before FEC, estimated after FEC from the measured tunnel ratio, and exact LLG tunnel totals. The **Benchmarks** tab runs authenticated, tunnel-only `iperf3` speed/loss/jitter tests against the active LLG tier while LLG is running, with a manual C0-S0 baseline ladder. The version is shown in the window title, heading, and **About** tab, and by `llg --version`/`llg --help`.
- Runs from one downloadable binary. The client downloads and verifies portable `speederv2` and `sing-box` into LLG's own folder; Windows also installs WireGuard for Windows and scoped firewall rules automatically. No profile database or external scripting runtime is needed.
- Checks GitHub Releases for a newer stable LLG version on GUI startup and asks before updating; **Later** skips it for the session. LLG auto-update replaces only the LLG binary and keeps your config, settings, logs, and dependencies. **Check dependency updates** is separate: it fetches the independently updated per-platform runtime manifest and accepts only compatible patch updates in the tested line (for example `sing-box 1.14.11 -> 1.14.12`; `1.15.x` and older versions are ignored until a newer LLG release embeds the new line).
- Passes `--disable-checksum` to client `speederv2` (alongside `--disable-obscure`) to save CPU/bandwidth; the server-side `speederv2` must also enable `--disable-checksum`.
- Writes local, redacted per-component rolling logs (`llg.log`, `sing-box.log`, `speederv2.log`, and `wireguard.log` on Windows) and lets you export a diagnostics zip containing `system-report.json` with **Export diagnostics...** or `llg diagnostics export`. Nothing is uploaded automatically.

## Quick start

You need your own WireGuard client config (a `.conf` file; any filename is accepted on import). It is not included in the repository. Release binary assets include the version in their filenames (`llg-<asset-version>-linux-x86_64` / `llg-<asset-version>-windows-x86_64.exe`, for example `llg-0.2.3-windows-x86_64.exe`); examples below use short names for brevity.

### Linux (GUI)

1. Download `llg-<asset-version>-linux-x86_64` and run it (make it executable with `chmod +x` if needed).
2. In the **LossLessGaming** window, click **Set up LLG** to download the portable dependencies, then **Import wireguard.conf...**.
3. Pick your Client/Server tier under **Routing tier**, adjust routed apps in **Applications** if needed, then click **Start LLG**. Use **Stop LLG** in the LLG window (or close the window) to stop.
4. If the tunnel cannot open, LLG checks the required `CAP_NET_ADMIN` capability and requests privilege escalation (pkexec or a graphical/terminal sudo prompt) to grant it to the installed `sing-box` binary; see [Linux client](docs/linux-client.md).

Step-by-step: [Quick Start guide](docs/quick-start.md) · Details: [Linux client guide](docs/linux-client.md).

### Windows (GUI, requires Administrator)

1. Double-click `llg-<asset-version>-windows-x86_64.exe` and accept the UAC prompt (LLG requests Administrator for the GUI).
2. In the **LossLessGaming** window, click **Set up LLG** to download and verify portable dependencies, install WireGuard for Windows if missing, and add component firewall allow rules, then **Import wireguard.conf...**.
3. Pick your Client/Server tier under **Routing tier**, adjust routed apps in **Applications** if needed, then click **Start LLG** — LLG prepares the `llg-wg` kernel tunnel, `speederv2`, and `sing-box`. Use **Stop LLG** to stop everything and remove the `llg-wg` tunnel service.

Details: [Windows client guide](docs/windows-client.md).

### CLI fallback

```bash
llg setup [--wg-config PATH]   # Download deps, install firewall/WireGuard as needed, import config
llg run                        # Start LLG in the foreground (Ctrl+C stops it)
llg stop                       # Stop running LLG components and remove llg-wg
llg status                     # Read-only overview of deps/config/settings/runtime
llg diagnostics export [PATH]  # Write a redacted diagnostics zip
llg --help | --version
```

With no arguments, `llg` opens the GUI. On Linux, use the CLI in a headless session. On Windows, `setup`, `run`, and `stop` request Administrator via UAC; `status` and `diagnostics export` are read-only.

## Choosing a tier

Each profile is named `Cx-Sy`, where:

- **`Cx` = upload tier** (`C0` off through `C7` maximum FEC).
- **`Sy` = download tier** (`S0` off through `S7` maximum FEC; selected directly in the **Server (download)** dropdown as `S0..S7`).

Choose both tiers in the GUI's **Routing tier** dropdowns. Start with **C0-S1** (default) or **C0-S0** for the lightest setting. Increase only the direction that has packet loss, one step at a time. Higher tiers multiply traffic and can make latency worse.

Full tables and examples: [UDPspeeder FEC tiers](docs/fec-tiers.md).

## Requirements

- **Linux:** x86_64 Linux with a graphical session (or use the CLI in a headless session), internet access on first run to download dependencies, and permission to manage TUN/WireGuard interfaces at runtime (`CAP_NET_ADMIN` on the installed `sing-box` binary). No root is needed for setup; when the capability is missing, LLG requests privilege escalation via pkexec or a graphical/terminal sudo prompt to apply it.
- **Windows:** Windows 10/11, an Administrator account (LLG requests UAC elevation for GUI/`run`/`setup`/`stop`; WireGuard for Windows is installed automatically when missing), internet on first run for downloads/installer.
- **Server:** a VPS running the [LLG server stack](https://github.com/Snake-Host/llg-server) (wg-easy + UDPspeeder) or your own compatible server.
- **Client config:** your own `wireguard.conf` with private key, address, peer public key, and endpoint.

## Benchmarking

The **Benchmarks** tab measures the active LLG tunnel tier with a bundled, verified `iperf3` 3.22.2. `iperf3` is reachable only through the WireGuard tunnel; it is not published publicly, and only authenticated WireGuard clients can reach it. Click **Set up benchmark support** if `iperf3` is not installed; start LLG to enable testing.

- **Manual tier ladder:** set **C0-S0** in Config, click **Restart LLG**, and run the benchmark as your baseline. Then raise tiers (for example `C1-S1`, `C2-S2`, …), restart LLG, and rerun. Results accumulate in memory for the session, keyed by tier; **Clear results** resets them. Pending tier changes must be applied with **Restart LLG** before benchmarking.
- The VPS must run the updated `llg-server` stack, which exposes `iperf3` on TCP/UDP `5201` only on the WireGuard server address and caps every outer client flow at **100 Mbps upload and 100 Mbps download separately, including WireGuard/FEC/header overhead**. Do not open TCP/UDP `5201` on the cloud firewall; remove any rule that was opened for the old public endpoint.
- TCP tests target 95% of the tier/server cap (`95 ÷ (N + 1)` Mbps for the active direction's `1:N` FEC tier). UDP tests run after TCP and target **95% of the measured TCP throughput for each direction**, bounded by the UDP max-rate ceiling (default 100 Mbps) and the tier/server cap; the tab shows the effective rates.
- Loss and jitter are measured after FEC, as routed game traffic sees it; throughput includes tunnel/FEC overhead. A missing/outdated server or busy endpoint reports an error instead of a misleading result. Results stay in memory only and are not saved or uploaded.

## Documentation

Everything lives in markdown under [`docs/`](docs/):

- [Why LLG exists](docs/story.md) — the origin story (Oran, Algeria evenings, CS2/EFT/PUBG packet loss)
- [Quick start](docs/quick-start.md) — setup for Linux GUI, Windows, and CLI
- [How LLG works](docs/how-it-works.md) — traffic flow, components, and why FEC helps
- [UDPspeeder FEC tiers](docs/fec-tiers.md) — `C0..C7` / `S0..S7` tables and guidance
- [Linux client guide](docs/linux-client.md) — files, tiers/apps, permissions, logs, CLI, updates
- [Windows client guide](docs/windows-client.md) — GUI flow, Administrator/UAC, WireGuard, files, CLI, updates
- [Server deployment](https://github.com/Snake-Host/llg-server) — VPS Compose stack (wg-easy + UDPspeeder, separate repo)
- [Troubleshooting](docs/troubleshooting.md) — common Linux/Windows issues and diagnostics
- [Security and key rotation](docs/security.md) — secrets, permissions, redaction, verified downloads
- [Building and releasing](docs/building.md) — local builds, tests, runtime manifest, manual releases

## Repository layout

```text
llg/
  rust/                                        Rust client (Linux + Windows GUI and CLI)
    manifests/runtime-manifest.json            Pinned Linux runtime dependency manifest
    manifests/runtime-manifest-windows.json    Pinned Windows runtime dependency manifest
  docs/                                        Markdown documentation and images
  licenses/                                    Third-party license texts
  VERSIONS.txt                                 Release metadata
```

`client/config/wireguard.conf` and `client/config/llg-settings.json` are created at runtime under LLG's data directory; no generated config or routing-profile database is stored in the repository.

## Contributing

Contributions are welcome. Please read [CONTRIBUTING.md](CONTRIBUTING.md) and the [Contributor License Agreement](CLA.md) before submitting a pull request. By submitting a contribution, you agree that your work will remain available under the AGPL-3.0-or-later and grant the maintainer the right to also distribute it under a separate commercial license.

## Security

Never commit your own `wireguard.conf`, `llg-wg.conf`, generated `sing-box.json`, diagnostic exports, or server WireGuard state. They can contain private keys and credentials. Logs and diagnostics are redacted locally and never uploaded automatically; review any zip before sharing it. See [Security and key rotation](docs/security.md).

## License

Original LLG source code is dual-licensed under the **GNU AGPL-3.0-or-later** or a separate **commercial license**. See [`LICENSE`](LICENSE) and [`LICENSE-COMMERCIAL.md`](LICENSE-COMMERCIAL.md).

Third-party binaries downloaded at runtime (sing-box, UDPspeeder/speederv2, Chromium Cronet shipped inside the sing-box archive, WireGuard for Windows) remain under their own licenses. See [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) and the [`licenses/`](licenses/) directory.

Third-party product names and trademarks (including WireGuard, sing-box, UDPspeeder, Windows, Linux, Firefox, and Counter-Strike 2/CS2) are the property of their respective owners. LLG is not affiliated with, sponsored by, or endorsed by them.
