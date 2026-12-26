# LossLessGaming (LLG) — VPS server backup

This is an example VPS deployment of the **LossLessGaming (LLG)** Podman Compose project.

## Project layout (VPS: `/opt/LossLessGaming`)

- `docker-compose.yml` — single compose file with `name: LossLessGaming` containing both **wg-easy** and **udpspeeder**.
  - `wg-easy` publishes UDP **`33819:33819/udp`** on the host for direct WireGuard tunnels, is reachable on the internal `losslessgaming_wg` network (`10.42.42.42:33819`), and uses the `proxy` network for its admin UI. Set `ListenPort = 33819` in its persistent `wg0.conf`.
  - `udpspeeder` publishes UDP **`33820`–`33827`** on the host and forwards internally to `10.42.42.42:33819`.
  - Tiers inside the single `udpspeeder` container (tmux session `udpspeeder`, windows T0–T7):
    - T0 `33820` `1:0`
    - T1 `33821` `1:1`
    - T2 `33822` `1:5`
    - T3 `33823` `1:10`
    - T4 `33824` `1:20`
    - T5 `33825` `1:50`
    - T6 `33826` `1:100`
    - T7 `33827` `1:200`
- `udpspeeder/` — Dockerfile, container entrypoint, tmux config, source tarball.
- `wg-easy/etc_wireguard/` — persistent WireGuard config/database (`wg0.conf`, `wg-easy.db`; generated on the VPS, contains private keys — keep secret and never commit).
- `wg-easy/entrypoint.sh` — container entrypoint wrapper that prefers the proxy/admin network route for VPN egress regardless of interface ordering.
- `../vps-start.sh` — VPS startup helper (`/opt/vps-start.sh`).

## Network/NAT notes

- `wg-easy` runs with kernel WireGuard and mounts the `losslessgaming_wg` network at static `10.42.42.42` plus the external `proxy` network for the admin UI. Its kernel `wg0` MTU is set to **1400** (instead of 1420) to leave room for UDPspeeder encapsulation over a 1492-byte path.
- The `wg-easy` database hooks were updated so MASQUERADE applies on all outbound interfaces except `wg0` (`! -o wg0`), and `entrypoint.sh` prefers the proxy-network default route. This avoids dependence on container interface naming/route ordering.
- `proxy` is an external Podman network created by the separate `/opt/admin` stack (nginx-proxy-manager). Start `/opt/admin/docker-compose.yml` first or ensure `proxy` exists.
- Keep your own backups of server WireGuard state; never store backups in this repository.

## Recreating on a VPS

1. Install Podman and its Compose provider.
2. Ensure the external `proxy` network exists (start `/opt/admin/docker-compose.yml`).
3. Copy this `LossLessGaming/` directory to `/opt/LossLessGaming/` and place your own persistent WireGuard state in `wg-easy/etc_wireguard/` (never commit it).
4. Run:
   ```bash
   podman compose -f /opt/LossLessGaming/docker-compose.yml up -d --build
   ```
5. Verify:
   ```bash
   podman ps
   podman exec wg-easy wg show
   podman exec udpspeeder tmux list-windows -t udpspeeder
   podman top udpspeeder -eo pid,args
   ```
   `wg-easy` should publish `0.0.0.0:33819->33819/udp` (admin UI exposed only on internal networks); `udpspeeder` should publish `0.0.0.0:33820-33827->33820-33827/udp`.

Attach to the in-container tmux session with:

```bash
podman exec -it udpspeeder tmux attach -t udpspeeder
```

The prefix inside that session is `Ctrl-a`; detach with `Ctrl-a d`.

The client UDPspeeder tiers connect to your VPS address (for example `203.0.113.10`) on ports `33820` (T0) and `33821–33827` (T1–T7). Direct WireGuard tunnels use host UDP `33819`; wg-easy and udpspeeder talk internally over `10.42.42.42:33819`.
