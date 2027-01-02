# Security and Key Rotation

## Keep these private

Never share, paste, or commit:
- `wireguard.conf` (contains your WireGuard **private key**)
- `llg-wg.conf` (Windows kernel tunnel config; contains the private key)
- generated `sing-box.json` under `client/linux` or `client/windows` (the Linux version contains your WireGuard private key)
- `client/config/llg-runtime.json` and `llg-settings.json` (contain process paths and local configuration)
- diagnostics zips until you have reviewed them
- VPS server WireGuard state (in the separate `llg-server` repository deployment: `wg-easy/etc_wireguard/`)

The repository contains no routing-profile database, dummy config, or real keys.

## File permissions and local storage

On Linux, LLG stores files under `$LLG_HOME` (default `~/.local/share/llg`) with restrictive mode `0600` for secrets:
- `client/config/wireguard.conf` (mode `0600`)
- `client/linux/sing-box.json` (mode `0600`; contains the WireGuard private key)
- `client/config/llg-settings.json` (mode `0644`), runtime state, and logs under `logs/`

Importing a config copies it into `client/config/wireguard.conf` inside LLG's data directory and leaves the source file untouched; LLG does not create a sidecar copy next to the executable. A pre-existing sidecar `wireguard.conf` next to the executable is still discovered if present. Delete any such manually placed sidecar too if you remove LLG or share the folder — it contains your private key.

On Windows, LLG stores data under `%LOCALAPPDATA%\LLG` with inherited user-profile ACLs (trusted single-user PC; restrict access yourself if others share the PC):
- `client\config\wireguard.conf`, `client\windows\llg-wg.conf`, `client\windows\sing-box.json`
- `deps\` dependency downloads and `logs\`

Importing a config copies it into `client\config\wireguard.conf` and leaves the source file untouched; no sidecar `wireguard.conf` is created next to the executable. A pre-existing sidecar is still discovered if present.

LLG displays only the config address, endpoint, and VPS address in the GUI/status output — never the private key or preshared key. Generated configs are written atomically with restrictive permissions where supported; the Linux `sing-box.json` is mode `0600`.

## Logs and diagnostics

Logging is local-only and privacy-safe:
- Rolling JSON-line logs under `<LLG_HOME>/logs` split per component: `llg.log`, `sing-box.log`, `speederv2.log`, and `wireguard.log` on Windows. Each file rotates independently (active `.log` plus `.1.log` … `.4.log`, up to 5 files × 5 MB per component).
- Before file write, LLG redacts registered WireGuard keys (private, preshared, public), config contents/tokens if captured in child output, full paths under the user's home directory (masked as `<HOME>`/`<LLG_HOME>`), and endpoint/VPS/LAN IP addresses.
- The diagnostics export (`llg diagnostics export [PATH]` or **Export diagnostics...**) writes a zip with `system-report.json` (LLG version, OS/distro/version/build, kernel version, dependency status, tier, and app summary), redacted per-component logs (`logs/*`), and optional redacted `runtime.json`.
- LLG never uploads logs or diagnostics automatically. Exports are created only when you choose the action and stay on your machine.
- LLG does not log raw `wireguard.conf` contents. WireGuard child output is captured as redacted log lines.

On Windows, LLG adds scoped inbound allow rules in Windows Firewall for the exact installed paths of its own components: `speederv2.exe`, `sing-box.exe`, and WireGuard's `wireguard.exe`. The rules are named `LLG <component> (<exe>)` (for example `LLG speederv2 (speederv2.exe)`) and are rewritten if dependency paths change. LLG does not disable Windows Firewall or open unrelated programs. You can remove these rules in Windows Security → Firewall & network protection → Advanced settings if you prefer.

## How dependency downloads are verified

On both Linux and Windows, LLG downloads pinned dependencies (`speederv2`, `sing-box`) only over HTTPS. Every artifact's **SHA-256** is checked against the pinned manifest before extraction or use; on Windows this includes the official **WireGuard for Windows MSI**, which is executed with `msiexec /i ... /qn /norestart` only after its hash matches. A mismatch is rejected and the previous working version stays installed. HTTPS-only is enforced for redirects when fetching the remote manifest and artifacts.

The platform manifest is embedded in the binary (baseline) and can be refreshed from LLG's GitHub `runtime` release over HTTPS (`runtime-manifest.json` Linux, `runtime-manifest-windows.json` Windows). The remote manifest is validated (schema, HTTPS URLs, safe component names/versions/paths, 64-hex hashes) before any download, and the compatibility guard only accepts versions in the embedded tested line (for example `1.14.11 -> 1.14.12`; `1.15.0` and older versions are ignored until a newer LLG release embeds the new line). Only those components are downloaded.

LLG self-update downloads only the platform binary and `SHA256SUMS` from LLG's GitHub release over HTTPS, verifies the exact SHA-256, and replaces the executable only after verification and staging succeed. A failed download, checksum, or replacement leaves the current LLG binary and dependencies working. The **Check for LLG updates** action uses the same verification; LLG does not update runtime dependencies during a self-update.

LLG passes `--disable-obscure --disable-checksum` to client `speederv2`. `--disable-checksum` disables UDPspeeder's CRC32 to save CPU and bandwidth; the VPS `speederv2` must also pass `--disable-checksum` or packets are dropped. WireGuard still authenticates and integrity-checks the tunneled traffic, but UDPspeeder itself will not drop packets on its own CRC mismatch.

## Benchmarks

The benchmark server on `llg-server` is bound only to the WireGuard server address (`10.6.0.1:5201`) and is not published on the host, so only authenticated WireGuard clients can reach it. Keep TCP/UDP `5201` closed on the public cloud firewall; remove any rule opened for the old public endpoint. It is bounded by a server-side limit of 100 Mbps per outer client flow per direction (including FEC/WireGuard overhead) and a `1G` iperf3 safety limit. Benchmark results are kept in memory only and are not written to settings, logs, or diagnostics; failed-test log lines are redacted like other LLG logs.

## Rotating your WireGuard keys/config

1. Generate a new client config on your server (for example in wg-easy) with a new key pair, or replace the peer/key in your existing config.
2. Stop LLG completely (**Stop LLG** in the LLG window, or `llg stop`/Ctrl+C in `llg run`).
3. In the LLG window click **Import wireguard.conf...** and select the new file (on Windows the GUI runs as Administrator; you can also use `llg-windows-x86_64.exe setup --wg-config PATH`).
4. On both Linux and Windows, the new config replaces the saved config in LLG's data directory; the source file is untouched, your app list and tier in `llg-settings.json` are preserved, and no sidecar copy is created. The generated `sing-box.json`/`llg-wg.conf` are rewritten on the next start.
5. Revoke/delete the old peer on the server once the new one works.

On the server (see [llg-server](https://github.com/Snake-Host/llg-server)), treat `wg-easy/etc_wireguard/` as secrets; keep backups outside the repository and restrict access to the VPS.

## If you share logs or screenshots

Prefer **Export diagnostics...** / `llg diagnostics export` over raw files because keys, config contents, home paths, and IPs are redacted before export. Before sharing a screenshot of the LLG window or a terminal, check that it does not include your WireGuard config file contents, private keys, or endpoint details. The LLG window omits private keys, but your terminal output, server admin UI, or file manager may show paths or keys. If you keep a manually placed sidecar `wireguard.conf` next to the executable, remember it contains your private key. Review any diagnostics zip before sharing it.
