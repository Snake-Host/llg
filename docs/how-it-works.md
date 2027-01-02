# How LLG Works

LLG combines two things to make lossy connections playable:

1. **A WireGuard tunnel to a nearby VPS outside your ISP's problematic path** — WireGuard encrypts your traffic and sends it to your own server over UDP.
2. **UDPspeeder Forward Error Correction (FEC)** between your PC and that VPS — extra recovery packets let the receiver rebuild lost packets without waiting for a retransmission.

Only the apps you select go through this path. Every other app keeps using your normal internet connection.

> **Important:** LLG improves your Internet connection only when the problem is between you and your VPS (the path from your PC/ISP to the VPS). It cannot fix packet loss or latency beyond the VPS, on the game server/destination network, or on your local PC/Wi-Fi/LAN. Keep the VPS close to you to limit added latency.

## Traffic flow

Windows:

```text
Selected game/app (e.g. CS2)
        │
        ▼
sing-box TUN inbound (process_name / process_path rules)
        │  only selected apps are routed to the llg-wg outbound
        ▼
Windows kernel WireGuard tunnel service llg-wg
        │  endpoint: local LAN IPv4:3333
        ▼
speederv2: adds FEC packets, forwards to VPS UDP port 33820..33827
        │
        ▼
Your VPS: UDPspeeder container -> wg-easy WireGuard (UDP 33819)
        │
        ▼
Game server / internet, with a shorter, cleaner route
```

Linux:

```text
Selected game/app (e.g. CS2)
        │
        ▼
sing-box TUN inbound (process_name / process_path rules)
        │  only selected apps are routed to the llg-wg outbound
        ▼
sing-box WireGuard endpoint
        │  peer: 127.0.0.1:3333
        ▼
speederv2: adds FEC packets, forwards to VPS UDP port 33820..33827
        │
        ▼
Your VPS: UDPspeeder container -> wg-easy WireGuard (UDP 33819)
        │
        ▼
Game server / internet, with a shorter, cleaner route
```

- **Windows** uses the native kernel WireGuard tunnel (`llg-wg`) plus a `sing-box` TUN inbound whose process rules bind only selected apps to `llg-wg`.
- **Linux** uses `sing-box`'s built-in WireGuard endpoint with a `sing-box` TUN inbound; the endpoint's peer is the local `speederv2` listener.
- LLG directly generates both the `sing-box` TUN/routing config and the Windows kernel WireGuard config, and supervises `speederv2`, `sing-box`, and the `llg-wg` service itself. There is no profile database or external scripting launcher.
- On both platforms LLG downloads and verifies only `speederv2` and `sing-box` (plus WireGuard for Windows on Windows) into its own data directory (`~/.local/share/llg` on Linux or `%LOCALAPPDATA%\LLG` on Windows, or `$LLG_HOME`).
- LLG starts `speederv2` with `--disable-obscure --disable-checksum`. `--disable-checksum` disables UDPspeeder's CRC32 to save CPU and bandwidth; **the VPS `speederv2` must also pass `--disable-checksum`**, otherwise packets are dropped. WireGuard still authenticates and integrity-checks the tunneled traffic.

## Settings and supervision

LLG keeps app and tier settings in a small JSON file (`client/config/llg-settings.json`):

```json
{
  "schema": 1,
  "tier": { "client": 0, "server": 1 },
  "apps": [
    { "name": "CS2", "match_kind": "program_name", "value": "cs2" },
    { "name": "Firefox", "match_kind": "program_name", "value": "firefox" }
  ]
}
```

The GUI process (or `llg run`) is the supervisor. Starting LLG runs timed stages: load settings and config, generate and validate the `sing-box` config, ensure firewall rules, start `speederv2`, prepare the Windows tunnel, and start `sing-box`. Stopping LLG (or closing the supervisor) tears them down in reverse order and removes the `llg-wg` service on Windows. Runtime state records process identities so `llg stop`/`llg status` work safely without a background daemon.

## Live traffic view

The GUI has five tabs: **Config** (default), **Applications**, **Traffic**, **Benchmarks**, and **About**. While LLG is running, the **Traffic** tab shows per-app upload and download rates before and after FEC, plus **Other routed** (routed connections not matched to a configured app) and **LLG total** rows. The window title, heading, and **About** tab show the LLG version.

## Benchmarking

The **Benchmarks** tab runs `iperf3` 3.22.2 (downloaded and SHA-256 verified on setup) against the VPS twice: **Direct** to the VPS public address and **Via LLG** through the active tunnel and FEC tier. Each path runs TCP upload/download and UDP upload/download tests; UDP tests report loss and jitter. The tests use one stream, a 1200-byte UDP payload (inside LLG's 1400-byte tunnel MTU), and a selectable 3/5/10-second duration (default 5 s). UDP runs after the TCP tests and automatically targets **95% of the slowest measured TCP path for each direction**, up to the configurable UDP max-rate ceiling (default 100 Mbps) and the tier/server cap, so a 30 Mbps upload link is tested at about 28.5 Mbps instead of a fixed low rate.

The VPS stack enforces a server-side **100 Mbps cap per outer client flow in each direction**, counting WireGuard, UDPspeeder FEC recovery packets, UDP/IP headers, and benchmark traffic on port `5201`. For benchmarks, LLG targets 95% of that cap for headroom: Direct TCP caps at 95 Mbps; Via LLG caps at `95 ÷ (N + 1)` Mbps for the active `C`/`S` tier's `1:N` FEC in each direction. UDP uses the same capped inner rate on both paths so loss/jitter compare equal offered load. This keeps high FEC tiers from flooding the connection/VPS and makes the displayed rates explainable. Results are shown in memory only; no history is written. Benchmarking requires the updated `llg-server` (public TCP/UDP `5201` open on the cloud firewall for Direct, `5201` on the WireGuard server address for tunnel tests) and LLG running for the Via LLG half.

## Updates

- On GUI startup, LLG checks GitHub Releases for a newer stable LLG version. If one exists, it asks with **Update now** / **Later**; nothing is installed without consent, and **Later** skips it for that session. The update downloads the platform binary and `SHA256SUMS`, verifies the exact SHA-256, replaces only the LLG executable, and restarts LLG. Config, settings, logs, and dependencies are kept.
- **Check dependency updates** (and the About tab's **Check for LLG updates**) are separate actions. Dependency updates come from the per-platform runtime manifest on the `runtime` release, which is updated independently of LLG releases. A compatibility guard compares remote versions with the manifest embedded in the running LLG: same-line patch/build updates are accepted (`1.14.11 -> 1.14.12`, `20261202.0 -> 20261202.1`), while a newer line such as `1.15.0` or an older `1.14.10` is ignored until a newer LLG release embeds it. Rolling back to the embedded version is allowed.

- **Before FEC per app is exact** app payload measured by `sing-box`. LLG enables a loopback-only Clash API (`127.0.0.1` on a per-run ephemeral port) protected by a random per-run bearer secret that is redacted and never logged, and polls its connection counters about every 500 ms.
- **After FEC per app is estimated** by scaling each app's before-FEC rate by the measured tunnel-wide ratio for that direction (`app_before * tunnel_after / tunnel_before`). It is marked `*` in the GUI, and shows `—` when no ratio exists (for example, when tunnel before rate is zero) rather than showing zero or NaN.
- **LLG total is exact** and comes from `speederv2 --report 1` cumulative original and FEC byte counters, giving the true tunnel-wide before/after rates. The difference between the LLG total and the app rows is tunnel/FEC overhead and other routed traffic.
- Rates use actual elapsed time between readings; the GUI refreshes about once per second, and either source is treated as stale after 3 seconds.

Short-lived connections can close between polls and be undercounted in per-app rows, while the exact LLG total still reflects them. Malformed `speederv2` report lines and counter resets are ignored or rebaselined rather than producing negative rates. Measurement failures are non-fatal and never block engine start, stop, or health. All per-app traffic statistics stay in memory only and are cleared when LLG stops; they are not written to settings, logs, or diagnostics.

## Why only selected apps?

Routing every app through a VPS adds latency and uses your VPS bandwidth. Gaming traffic is what benefits from the fixed route and FEC; normal browsing and downloads are usually fine direct. That is why LLG routes only the apps listed in **Applications** (CS2 and Firefox by default) and sends everything else through the normal default interface.

## Why UDPspeeder helps with packet loss

On a lossy link, when a UDP packet is dropped, the game waits for TCP/QUIC retransmission or the next game update — which shows up as rubber-banding, delayed hits, or lag spikes. FEC sends a number of recovery packets for every original packet (for example `1:1` sends one extra copy-equivalent per packet), so the far side can often reconstruct a lost packet immediately instead of waiting.

The tradeoff is bandwidth: higher tiers multiply traffic. That is why LLG defaults to light protection (`C0-S1`) and lets you raise only the direction that is actually losing packets. See [FEC tiers](fec-tiers.md).

## Logs and diagnostics

LLG writes local JSON-line rolling logs under `<LLG_HOME>/logs`, split by component: `llg.log` (LLG GUI/CLI/supervisor), `sing-box.log`, `speederv2.log`, and `wireguard.log` on Windows (Linux WireGuard runs inside `sing-box`). Each file rotates independently (up to 5 files × 5 MB). Logs redact WireGuard keys, config contents, tokens, full user-home paths, and endpoint/VPS/LAN IPs. **Open logs** opens the folder; **Export diagnostics...** or `llg diagnostics export` writes a local zip with `system-report.json` (OS/distro/version/build and kernel version), redacted component logs, and optional runtime state. Nothing is uploaded automatically. See [Security](security.md).

## The server side

The self-hostable VPS stack lives in [Snake-Host/llg-server](https://github.com/Snake-Host/llg-server) with **wg-easy** (WireGuard management UI + kernel WireGuard) and **UDPspeeder** listening on UDP ports `33820`–`33827` for download tiers S0–S7. Direct WireGuard tunnels use UDP `33819`. The VPS `speederv2` must also pass `--disable-checksum` to match the client.
