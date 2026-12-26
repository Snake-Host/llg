# LossLessGaming (LLG) — Portable Throne + WireGuard + UDPspeeder (kernel WireGuard)

This folder is the portable copy of the **LossLessGaming (LLG)** client setup and the merged LLG VPS server configuration.

> **Security note:** never commit your own `wireguard.conf`, `endpoint.json`, `llg-wg.conf`, Throne runtime databases, or server WireGuard state. They contain private keys and credentials. The template database in this repository is scrubbed and contains no real keys.

## Traffic path (kernel WireGuard, single routing profile)

```text
CS2 / Firefox (rule-matched apps)
  -> Throne TUN (process rules)
  -> routing rule sends matched traffic to profile 64 "llg-wg (kernel backend)"
       Windows: Direct outbound bound to the kernel WireGuard adapter llg-wg (bind_interface = llg-wg)
                -> WireGuard for Windows kernel driver (WireGuardNT / wireguard.sys), tunnel "llg-wg"
                   peer endpoint = this PC's LAN IP:3333 (local speederv2)
       Linux:   Throne WireGuard profile (system: true -> wg0), peer endpoint = 127.0.0.1:3333
  -> selected Extra Core profile Cx-Sy (Server Ty tab, row Cx-Sy)
       - speederv2 client: local 0.0.0.0:3333 (Windows) / 127.0.0.1:3333 (Linux)
         -> VPS <VPS_ADDRESS>:<port for server tier Ty>
         -> client FEC value from client tier Cx
       - placeholder local sing-box SOCKS 127.0.0.1:1081 (required by Throne Extra Core)
  -> speederv2 -> VPS udpspeeder container -> wg-easy 10.42.42.42:33819
  -> game/internet server
```

On Windows, WireGuard runs in **kernelspace** through the official WireGuard for Windows kernel driver (`wireguard.sys` / WireGuardNT) as the tunnel service `WireGuardTunnel$llg-wg` (config `client\windows\llg-wg.conf`). Throne itself has no userspace WireGuard endpoint: profile 64 is a Direct outbound bound to the `llg-wg` adapter, so sing-box only hands rule-matched packets to the kernel driver, which does the WireGuard crypto. The tunnel config uses `Table = off`; `run-throne-admin.cmd` adds a low-priority default route on `llg-wg` (metric 5000) so only sockets bound to that adapter use the tunnel while everything else stays Direct. On Linux, Throne's saved WireGuard profile keeps `system: true` (`wg0`). The Extra Core helper only runs `speederv2` and a placeholder local SOCKS server.

Routing setup:

- There is **one routing profile** besides `Default`: **`LLG`**.
- It is used by every group: **`Server T0` .. `Server T7`**.
- Rules: `CS2` and `Firefox` (`cs2.exe` and `firefox.exe` on Windows; `setup-windows.ps1` rewrites the template names) -> saved profile `llg-wg (kernel backend)` (id 64); everything else -> Direct.
- **Client FEC tiers C0..C7** and **server tiers T0..T7** are independent, giving 8 x 8 = **64 selectable profiles** `C0-S0` .. `C7-S7`.
- **C0** uses client FEC `1:0`; **T0** is UDPspeeder tier 0 on VPS port **33820** with server FEC `1:0`.
- **C0-S0** is the equivalent of T0 on both sides (`1:0` / `1:0`).
- The backend WireGuard profile is used automatically by the rules and is not shown in the profile list.
- Tun mode is enabled.

## Tiers

`speederv2 -f x:y` sends `y` recovery packets for every `x` original packets. LLG uses `x = 1`, so `1:N` sends **N recovery packets per original packet** and total traffic is **(N+1)×** (for example `1:1` = 1 extra packet, 2× total; `1:5` = 5 extra packets, 6× total; `1:200` = 200 extra packets, 201× total).

- **Upload tiers (`C0..C7`)** — client → VPS (your PC to the internet).
- **Download tiers (`S0..S7`)** — VPS → client (the internet back to your PC). In Throne, download tier `Sy` is selected with the `Server Ty` tab and shown in the profile name `Cx-Sy` (e.g. `C1-S5` = upload `C1`, download `S5`, in the `Server T5` tab).
- The directions are independent. Start with default `C0-S1` (upload off, download light) or `C0-S0` (both off); raise only the direction that has packet loss, one step at a time. High tiers multiply bandwidth (e.g. `C3`/`S3` = 11×) and can make latency worse. Full per-tier tables and guidance are in [`dist/README.md`](dist/README.md).

Upload FEC tiers (C0..C7):

| Tier | Client `-f` | Recovery packets per original | Total traffic |
|---|---|---:|---:|
| C0 | `1:0` | 0 | 1× |
| C1 | `1:1` | 1 | 2× |
| C2 | `1:5` | 5 | 6× |
| C3 | `1:10` | 10 | 11× |
| C4 | `1:20` | 20 | 21× |
| C5 | `1:50` | 50 | 51× |
| C6 | `1:100` | 100 | 101× |
| C7 | `1:200` | 200 | 201× |

Download FEC tiers (S0..S7; Throne tabs `Server T0` .. `Server T7`):

| Download tier | Throne tab | VPS UDP port | Server `-f` | Recovery packets per original | Total traffic |
|---|---|---|---:|---:|---:|
| S0 | T0 | `33820` | `1:0` | 0 | 1× |
| S1 | T1 | `33821` | `1:1` | 1 | 2× |
| S2 | T2 | `33822` | `1:5` | 5 | 6× |
| S3 | T3 | `33823` | `1:10` | 10 | 11× |
| S4 | T4 | `33824` | `1:20` | 20 | 21× |
| S5 | T5 | `33825` | `1:50` | 50 | 51× |
| S6 | T6 | `33826` | `1:100` | 100 | 101× |
| S7 | T7 | `33827` | `1:200` | 200 | 201× |

Every Server Ty tab contains rows `C0-Sy` through `C7-Sy`. Examples:

- Client **C1** (`1:1`) + server **T5** (`1:50`) -> `Server T5` tab -> **`C1-S5`**
- Client **C2** (`1:5`) + server **T7** (`1:200`) -> `Server T7` tab -> **`C2-S7`**
- Client **C0** (`1:0`) + server **T5** (`1:50`) -> `Server T5` tab -> **`C0-S5`**
- Client **C2** (`1:5`) + server **T0** (`1:0`, port 33820) -> `Server T0` tab -> **`C2-S0`**
- Client **C0** (`1:0`) + server **T0** (`1:0`, port 33820) -> `Server T0` tab -> **`C0-S0`**

## Folder contents

```text
LossLessGaming/
  README.md
  client/
    config/
      dummy-socks.json       Placeholder SOCKS config (listens on 127.0.0.1:1081)
      endpoint.json          VPS address resolved from the WireGuard config (generated by setup; not committed)
      wireguard.conf         User-provided WireGuard client config (not committed; place here or next to the binary)
      throne-template.db     Throne 1.4.6 database template (scrubbed; contains no real keys)
    windows/
      Throne/                Throne 1.4.6 Windows portable build
      bin/                   speederv2.exe, sing-box.exe, libcronet.dll, sqlite3.exe
      throne-udpspeeder.ps1  Extra Core launcher (PowerShell 5.1)
      kernel-wg.ps1          Kernel WireGuard helper (config generation, tunnel service, route)
      llg-wg.conf            Kernel WireGuard tunnel config for WireGuard for Windows (written by setup/launcher; secret)
      setup-windows.cmd      Run this once on the Windows PC
      setup-windows.ps1
      run-throne-admin.cmd   Launcher: starts kernel WireGuard tunnel (llg-wg) and opens Throne as Administrator
      run-throne-admin.ps1
    linux/
      bin/                   Linux x86_64 speederv2 (20261202.0) and sing-box (1.14.9)
      throne-udpspeeder      Extra Core launcher (Python 3, relative paths)
      setup-linux.sh         Run this once on another Linux PC
  rust/
    Cargo.toml               Rust single-binary project (llg)
    Cargo.lock
    build.sh                 Build Linux + cross-compiled Windows binaries into dist/
    src/                     Launcher, setup, Extra Core, embedded payload
  server/
    README.md
    LossLessGaming/          Merged LLG VPS Compose project backup
      docker-compose.yml     Single compose file with wg-easy + udpspeeder
      udpspeeder/            Dockerfile, container entrypoint, tmux config, source tarball
      wg-easy/entrypoint.sh  Egress-route helper for wg-easy
      wg-easy/etc_wireguard/ Local persistent WireGuard config/database (generated on VPS; never committed)
    vps-start.sh                VPS startup helper
```

---

# Single binary (Rust)

For easier distribution there is a single-file Rust launcher under `rust/`. The executable is self-contained and needs only a **`wireguard.conf`** file placed in the same directory as the binary (unless `--wg-config PATH` is passed to `setup`). It replaces the setup/run/Extra-Core scripts. See [`dist/README.md`](dist/README.md) for the illustrated end-user quick-start guide.

- **Windows:** `llg.exe` embeds the portable Throne build, `speederv2.exe`, `sing-box.exe`, `libcronet.dll`, `sqlite3.exe`, and the Throne template DB. WireGuard for Windows (the kernel driver) is still required as a prerequisite, and the binary requests Administrator rights for the kernel tunnel and Throne.
- **Linux:** `llg` embeds `speederv2`, `sing-box`, and the template DB; Throne 1.4.6 remains a system-installed prerequisite (`/usr/bin/throne` or `/opt/Throne/Throne`).
- **WireGuard config:** place `wireguard.conf` next to `llg` / `llg.exe`. It is not embedded in the binary, so the same binary can be distributed with any user's client config. `--wg-config PATH` can be used once to select a config; `setup` stores it next to the binary (when writable) and in the runtime directory.

At runtime the payload is extracted to a per-user directory and the embedded launcher runs Throne's Extra Core profiles directly (`Cx Ty`), so no Python or PowerShell launcher scripts are needed:

- Windows: `%LOCALAPPDATA%\LLG` (override with `LLG_HOME`).
- Linux: `${XDG_DATA_HOME:-~/.local/share}/llg` (override with `LLG_HOME`).

## Usage

```text
llg                         First run configures itself with wireguard.conf next to the binary, then starts
llg setup [--wg-config PATH]   Configure Throne and kernel WireGuard (Windows)
llg run                     Start the kernel tunnel (Windows) and launch Throne
llg status                  Show extracted paths and active configuration
llg extra-core Cx Ty        Internal Extra Core launcher (also: llg Cx Ty)
llg --help | --version
```

- **Windows quick start:** copy `llg.exe` and `wireguard.conf` into the same folder, double-click `llg.exe` (or run it in a terminal), accept UAC, ensure **Tun mode** is ticked, choose a Server tab and `Cx-Sy` row, then click **Start**. To use a different WireGuard config: `llg.exe setup --wg-config C:\path\to\new.conf` then `llg.exe run` (or replace `wireguard.conf` next to `llg.exe` and run `llg.exe run`).
- **Linux quick start:** install Throne 1.4.6, place `wireguard.conf` next to `llg`, then run `./llg` (or `./llg setup` once and `./llg run`). The binary sets up Throne's `LLG` profile and points all 64 Extra Core profiles at the extracted launcher.
- **Firewalls (Windows):** the single binary runs the extracted copies under `%LOCALAPPDATA%\LLG\client\windows\`, not the files in this folder. If simplewall (whitelist mode) or Windows Firewall is active, allow the extracted executables — for example `%LOCALAPPDATA%\LLG\client\windows\bin\speederv2.exe`, `%LOCALAPPDATA%\LLG\client\windows\bin\sing-box.exe`, `%LOCALAPPDATA%\LLG\client\windows\Throne\ThroneCore.exe` and `%LOCALAPPDATA%\LLG\llg.exe` — in addition to any rules for the bundle folder paths. Otherwise `speederv2` gets `WSAEACCES`, the WireGuard handshake gets no reply, and the placeholder DNS proxy fails.

## Building

Build outputs are written to `dist/` (gitignored):

- **Linux:** `cd rust && cargo build --release` -> `rust/target/release/llg`; the helper `./rust/build.sh` also builds the Windows executable.
- **Windows (cross-compile from Linux):**
  ```bash
  rustup target add x86_64-pc-windows-msvc
  cargo install cargo-xwin --locked
  cd rust && cargo xwin build --release --target x86_64-pc-windows-msvc
  ```
  Output: `rust/target/x86_64-pc-windows-msvc/release/llg.exe` (requires `clang`, `lld-link`, `llvm-lib`, `llvm-rc` from LLVM).
- **Windows (native):** install Rust and run `cargo build --release` inside `rust/`.

The existing `.cmd`/`.ps1`/`.sh`/Python files remain in the tree for manual bundle use; the Rust binary uses its own embedded logic and self-extracted payload.

---

# Windows PC

The Windows client is self-contained except for Windows itself, **WireGuard for Windows** (the kernel driver; installed at `C:\Program Files\WireGuard\wireguard.exe`), and Administrator rights for TUN mode and the kernel tunnel.

1. Copy the whole `LossLessGaming` folder to a writable location, for example:
   ```text
   C:\LossLessGaming
   ```
   Avoid `C:\Program Files` because Throne's portable build keeps `config\` next to `Throne.exe`.

2. Close Throne if it is running. Run:
   ```text
   client\windows\setup-windows.cmd
   ```
   This:
   - copies `client\config\throne-template.db` to `client\windows\Throne\config\throne.db`
   - reads `client\config\wireguard.conf` (supply your own config; it is not committed) and writes the kernel WireGuard tunnel config `client\windows\llg-wg.conf` for WireGuard for Windows (`Table = off`, IPv4 address, MTU capped at 1400, peer endpoint = this PC's LAN IPv4 address port 3333)
   - turns saved profile 64 `llg-wg (kernel backend)` into a Direct outbound bound to the kernel WireGuard adapter (`{"type":"direct","tag":"llg-wg","bind_interface":"llg-wg"}`)
   - rewrites all 64 Extra Core profiles (8 x 8 C/S matrix) to the current folder's Windows paths
   - adapts the template routing-rule process names to Windows executable names (`cs2` -> `cs2.exe`, `firefox` -> `firefox.exe`)
   - resolves the WireGuard Endpoint host and writes `client\config\endpoint.json` for the speederv2 launcher
   - updates DNS, TUN mode, groups, and routing settings
   - backs up any previous database first

   To use a different WireGuard client config without replacing the bundled file:
   ```text
   client\windows\setup-windows.cmd "C:\path\to\new-wg-config.conf"
   ```
   The config is copied to `client\config\wireguard.conf` for future runs. If you move the folder later, rerun `setup-windows.cmd`.

3. Start the kernel WireGuard tunnel and Throne as Administrator:
   ```text
   client\windows\run-throne-admin.cmd
   ```
   Accept the UAC prompt. The launcher refreshes `llg-wg.conf` from `wireguard.conf` using the current LAN IPv4 address, installs/starts the WireGuard for Windows tunnel service `WireGuardTunnel$llg-wg` (kernel driver `wireguard.sys` / WireGuardNT), adds a low-priority default route on the `llg-wg` adapter (metric 5000), and then opens Throne as Administrator. Allow Windows Firewall access if prompted. Always start through this launcher: starting `Throne.exe` directly skips the tunnel service/route setup.

4. In Throne:
   - Make sure **Tun mode** is ticked.
   - Pick a **Server T0..T7** tab and a **C0-Sx..C7-Sx** row.
   - Click **Start**.
   - Start a rule-matched app (CS2, Firefox, ...); matching traffic goes Throne TUN -> `llg-wg` profile -> kernel WireGuard -> speederv2, everything else is Direct.

5. To stop, click **Stop**, or close Throne. The Windows Extra Core launcher uses a Job Object so `speederv2.exe` and the placeholder `sing-box.exe` are terminated when Throne stops the Extra Core. The kernel WireGuard tunnel service `llg-wg` stays installed (automatic start); its low-priority route is re-added every time you launch `run-throne-admin.cmd`.

Notes:

- **Kernel WireGuard on Windows:** the tunnel `llg-wg` runs in kernelspace via WireGuard for Windows (`wireguard.sys` / WireGuardNT). Throne does not use sing-box's WireGuard endpoint (`system: true` or `system: false`), because sing-box's "system" device on Windows still performs WireGuard crypto in userspace (wireguard-go on a Wintun adapter). Profile 64 `llg-wg (kernel backend)` is a **Direct** outbound with `bind_interface = llg-wg`, so sing-box only hands rule-matched packets to the kernel driver. In Throne's **WireGuard backend** tab this profile therefore shows as a Direct profile with "Bind NIC: llg-wg"; that is expected.
- `llg-wg.conf` uses `Table = off` so the WireGuard driver never installs its own default route. The `0.0.0.0/0` route on `llg-wg` has metric 5000 and is only used by sockets bound to that adapter (sing-box's `llg-wg` direct outbound via `IP_UNICAST_IF`); unbound traffic keeps using Ethernet/throne-tun. When Throne is stopped the tunnel service does nothing harmful (it just retries handshakes to the closed local speederv2 port).
- The tunnel peer is `this PC's LAN IPv4:3333` (for example `192.168.1.50:3333`), not `127.0.0.1`, and `speederv2` listens on `0.0.0.0:3333`. `run-throne-admin.cmd` regenerates `llg-wg.conf` on every start, so a changed LAN IP (new DHCP lease, different network) is picked up automatically and the tunnel service is restarted when the config changes. If the VPS endpoint changes, re-run `setup-windows.cmd` (or pass a new config) so `wireguard.conf`, `endpoint.json` and the tiers update together.
- If a third-party firewall such as simplewall is installed, allow `speederv2.exe` (and `ThroneCore.exe`, `sing-box.exe`, `powershell.exe`) outbound access; otherwise `speederv2` cannot reach the VPS and the WireGuard handshake gets no reply. The kernel tunnel itself runs as the system service `WireGuardTunnel$llg-wg`.
- On Windows, sing-box matches route-rule `process_name` against the executable base name including `.exe` (for example `cs2.exe`, `firefox.exe`, `brave.exe`, `EscapeFromTarkov.exe`). Rules without `.exe` never match on Windows; add the `.exe` suffix in Throne's Routing editor.
- If the connection does not come up, verify **Tun mode** is ticked, check that `Get-Service 'WireGuardTunnel$llg-wg'` is running and the `llg-wg` adapter has the Address from your `wireguard.conf`, and make sure Throne was started through `run-throne-admin.cmd`. First connection may take a few seconds for the WireGuard handshake.
- The bundled Windows Throne keeps its data in `client\windows\Throne\config\`. Do not launch a different Throne installation expecting this database to be used.
- Throne logs are in the **Logs** tab and `client\windows\Throne\config\logs\throne.log`. Kernel WireGuard tunnel logs can be viewed with `"C:\Program Files\WireGuard\wireguard.exe" /dumplog`.

---

# Another Linux PC

The bundle includes Linux x86_64 binaries for `speederv2` (20261202.0) and `sing-box` (1.14.9), plus a relative-path Python launcher. On Linux the WireGuard profile uses Throne's system-interface mode (`system: true`, `wg0`), as configured by `setup-linux.sh`.

1. Install Throne 1.4.6 on the PC if needed, launch it once, and close it completely.
2. Copy `LossLessGaming` to the Linux PC.
3. Close any running Throne, then run:
   ```bash
   ./client/linux/setup-linux.sh
   # or use a specific WireGuard client config:
   ./client/linux/setup-linux.sh --wg-config /path/to/new-wg-config.conf
   ```
   By default it reads `client/config/wireguard.conf` and writes to `~/.config/Throne/config/throne.db`.
   Set `THRONE_DATA_DIR=/path/to/Throne` to use another Throne data directory.
   It backs up an existing `throne.db` before replacing it and patches every Extra Core profile to point at this bundle's launcher.
4. Start Throne, tick **Tun mode**, choose a `Server T0..T7` tab and a `C0-Sx..C7-Sx` row, then click **Start**.
5. The Python launcher uses `client/linux/bin/speederv2` and `client/linux/bin/sing-box`; if they are unavailable it falls back to `speederv2` / `sing-box` in `/usr/bin`, `/usr/local/bin`, or `/opt/homebrew/bin`.

## Using a new WireGuard config

The setup scripts read a standard WireGuard client config and apply:

- `[Interface] PrivateKey` -> kernel WireGuard tunnel config `llg-wg.conf` (Windows) / WireGuard profile (Linux)
- `[Interface] Address` -> IPv4 addresses in `llg-wg.conf` (Windows); all addresses, including IPv4 and IPv6 CIDRs, in the Throne WireGuard profile (Linux)
- `[Interface] MTU` -> WireGuard MTU; capped at **1400** for UDPspeeder encapsulation overhead / 1492-byte PPPoE path-MTU safety (e.g. config `1420` becomes `1400`)
- `[Interface] DNS` -> chosen DoH resolver (prefers `1.1.1.1` if present)
- `[Peer] PublicKey`, `PresharedKey` -> `llg-wg.conf` (Windows) / WireGuard profile (Linux)
- `[Peer] Endpoint host:port` -> resolved VPS address (used by the Extra Core launcher); the local WireGuard peer endpoint is `127.0.0.1:3333` on Linux and this PC's LAN IPv4 address port `3333` on Windows (`llg-wg.conf`; refreshed by `run-throne-admin.cmd`; see the Windows notes above)
- `[Peer] PersistentKeepalive` -> keepalive (default `30`, also used when the config says `0` on Windows)

The WireGuard MTU is capped at `1400` (and wg-easy wg0 is also configured at MTU `1400`) to keep outer UDPspeeder packets below a 1492-byte path MTU and avoid fragmented/dropped large packets.

The scripts write `client/config/endpoint.json` with the resolved VPS address; the Linux and Windows Extra Core launchers use it for `speederv2` remote ports `33820` (T0) and `33821–33827` (T1–T7). Client argument is C0..C7, server argument is T0..T7. No launcher edits are needed when the client config changes.

Supply your own WireGuard client config as `client/config/wireguard.conf` (legacy scripts) or `wireguard.conf` next to the binary (Rust launcher), or pass it with `--wg-config`. If the VPS hostname/IP changes, rerun setup so the backend profile, `endpoint.json`, and every tier update together.

---

# VPS/server side

The server code is included in `server/` as an example deployment. On the VPS, the project is merged into the single **LossLessGaming (LLG)** project at `/opt/LossLessGaming/docker-compose.yml` with two services: `wg-easy` and `udpspeeder`. `wg-easy` publishes UDP `33819/udp` on the host (set `ListenPort = 33819` in `wg0.conf`); `udpspeeder` publishes `33820–33827/udp` and forwards internally to `wg-easy` at `10.42.42.42:33819` on the `losslessgaming_wg` network. See `server/README.md` for details.

---

# License

Original LLG source code is dual-licensed under the **GNU AGPL-3.0-or-later**
or a separate **commercial license**. See [`LICENSE`](LICENSE) and
[`LICENSE-COMMERCIAL.md`](LICENSE-COMMERCIAL.md).

Bundled third-party binaries (Throne, sing-box, UDPspeeder/speederv2, SQLite,
Chromium Cronet) are **not** covered by the LLG dual license and remain under
their own terms. See [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md) and
the `licenses/` directory.
