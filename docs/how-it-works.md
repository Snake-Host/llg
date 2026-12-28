# How LLG Works

LLG combines two things to make lossy connections playable:

1. **A WireGuard tunnel to a nearby VPS outside your ISP's problematic path** — WireGuard encrypts your traffic and sends it to your own server over UDP.
2. **UDPspeeder Forward Error Correction (FEC)** between your PC and that VPS — extra recovery packets let the receiver rebuild lost packets without waiting for a retransmission.

Only the apps you select go through this path. Every other app keeps using your normal internet connection.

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

## Why only selected apps?

Routing every app through a VPS adds latency and uses your VPS bandwidth. Gaming traffic is what benefits from the fixed route and FEC; normal browsing and downloads are usually fine direct. That is why LLG routes only the apps listed in **Applications** (CS2 and Firefox by default) and sends everything else through the normal default interface.

## Why UDPspeeder helps with packet loss

On a lossy link, when a UDP packet is dropped, the game waits for TCP/QUIC retransmission or the next game update — which shows up as rubber-banding, delayed hits, or lag spikes. FEC sends a number of recovery packets for every original packet (for example `1:1` sends one extra copy-equivalent per packet), so the far side can often reconstruct a lost packet immediately instead of waiting.

The tradeoff is bandwidth: higher tiers multiply traffic. That is why LLG defaults to light protection (`C0-S1`) and lets you raise only the direction that is actually losing packets. See [FEC tiers](fec-tiers.md).

## Logs and diagnostics

LLG writes local JSON-line rolling logs under `<LLG_HOME>/logs`, split by component: `llg.log` (LLG GUI/CLI/supervisor), `sing-box.log`, `speederv2.log`, and `wireguard.log` on Windows (Linux WireGuard runs inside `sing-box`). Each file rotates independently (up to 5 files × 5 MB). Logs redact WireGuard keys, config contents, tokens, full user-home paths, and endpoint/VPS/LAN IPs. **Open logs** opens the folder; **Export diagnostics...** or `llg diagnostics export` writes a local zip with `system-report.json` (OS/distro/version/build and kernel version), redacted component logs, and optional runtime state. Nothing is uploaded automatically. See [Security](security.md).

## The server side

The self-hostable VPS stack lives in [Snake-Host/llg-server](https://github.com/Snake-Host/llg-server) with **wg-easy** (WireGuard management UI + kernel WireGuard) and **UDPspeeder** listening on UDP ports `33820`–`33827` for download tiers T0–T7. Direct WireGuard tunnels use UDP `33819`.
