# How LLG Works

LLG combines two things to make lossy connections playable:

1. **A WireGuard tunnel to a nearby VPS outside your ISP's problematic path** — WireGuard encrypts your traffic and sends it to your own server over UDP.
2. **UDPspeeder Forward Error Correction (FEC)** between your PC and that VPS — extra recovery packets let the receiver rebuild lost packets without waiting for a retransmission.

Only the apps you select go through this path. Every other app keeps using your normal internet connection.

## Traffic flow

```text
Selected game/app (e.g. CS2)
        │
        ▼
Throne with TUN mode + llg-wg outbound
        │
        ▼
Extra Core profile (Cx-Sy) started through llg
        ├── speederv2: adds FEC packets, sends to VPS UDP 33820..33827
        └── sing-box: local SOCKS bridge used by Throne
        │
        ▼
Your VPS: wg-easy WireGuard (UDP 33819) + UDPspeeder container
        │
        ▼
Game server / internet, with a shorter, cleaner route
```

- **Windows** uses the kernel WireGuard tunnel (`llg-wg`) plus the bundled Extra Core processes whenever Throne starts a `Cx-Sy` profile.
- **Linux** uses Throne's system WireGuard integration and portable Extra Core binaries. On Linux, LLG itself downloads and manages portable Throne, `speederv2`, and `sing-box` under its own data directory (`~/.local/share/llg` by default, or `$LLG_HOME`).

## Why only selected apps?

Routing every app through a VPS adds latency and uses your VPS bandwidth. Gaming traffic is what benefits from the fixed route and FEC; normal browsing and downloads are usually fine direct. That is why LLG ships a routing profile that sends only the chosen apps through `llg-wg`.

## Why UDPspeeder helps with packet loss

On a lossy link, when a UDP packet is dropped, the game waits for TCP/QUIC retransmission or the next game update — which shows up as rubber-banding, delayed hits, or lag spikes. FEC sends a number of recovery packets for every original packet (for example `1:1` sends one extra copy-equivalent per packet), so the far side can often reconstruct a lost packet immediately instead of waiting.

The tradeoff is bandwidth: higher tiers multiply traffic. That is why LLG defaults to light protection (`C0-S1`) and lets you raise only the direction that is actually losing packets. See [FEC tiers](fec-tiers.md).

## The server side

LLG ships an example self-hostable VPS stack in `server/` with **wg-easy** (WireGuard management UI + kernel WireGuard) and **UDPspeeder** listening on UDP ports `33820`–`33827` for download tiers T0–T7. Direct WireGuard tunnels use UDP `33819`. See [Server deployment](server-deployment.md).
