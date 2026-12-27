# Security and Key Rotation

## Keep these private

Never share, paste, or commit:
- `wireguard.conf` (contains your WireGuard **private key**)
- `endpoint.json`
- `llg-wg.conf` (Windows kernel tunnel config)
- Throne runtime databases (`throne.db` and its backups)
- VPS server WireGuard state (in the separate `llg-server` repository deployment: `wg-easy/etc_wireguard/`)
- LLG's database/code backups if they contain any of the above

The template database in this repository (`client/config/throne-template.db`) is scrubbed and contains no real keys.

## File permissions and local storage

On Linux, LLG stores secrets under `$LLG_HOME` (default `~/.local/share/llg`) with restrictive mode `0600`:
- `client/config/wireguard.conf`
- `client/config/endpoint.json`
- `throne/config/throne.db` and its `throne.db.backup-*` backups (under `$THRONE_DATA_DIR` instead, if you set that override)
- any migrated copy of an old Throne database

On Linux, importing a config also keeps a copy of `wireguard.conf` next to the LLG executable (best-effort, mode `0600`) when the chosen source file is elsewhere. Delete that copy too if you remove LLG or share the folder — it contains your private key.

On Windows, LLG stores data under `%LOCALAPPDATA%\LLG` with inherited user-profile ACLs (trusted single-user PC; restrict access yourself if others share the PC):
- `client\config\wireguard.conf`, `client\config\endpoint.json`, `client\windows\llg-wg.conf`
- `throne\config\throne.db` and `throne.db.backup-*` backups
- dependency downloads under `deps\` and the sidecar `wireguard.conf` next to the executable

LLG does not log private keys. The GUI displays only the config address, endpoint, and VPS address — never the private key or preshared key.

On Windows, LLG adds scoped inbound allow rules in Windows Firewall for the exact installed paths of its own components: `speederv2.exe`, `sing-box.exe`, `Throne.exe`, `ThroneCore.exe`, and WireGuard's `wireguard.exe`. The rules are named `LLG <component> (<exe>)` (for example `LLG speederv2 (speederv2.exe)`) and are rewritten if dependency paths change. LLG does not disable Windows Firewall or open unrelated programs. You can remove these rules in Windows Security → Firewall & network protection → Advanced settings if you prefer.

## How dependency downloads are verified

On both Linux and Windows, LLG downloads pinned dependencies (Throne, `speederv2`, `sing-box`) only over HTTPS. Every artifact's **SHA-256** is checked against the pinned manifest before extraction or use; on Windows this includes the official **WireGuard for Windows MSI**, which is executed with `msiexec /i ... /qn /norestart` only after its hash matches. A mismatch is rejected and the previous working version stays installed. HTTPS-only is enforced for redirects when fetching the remote manifest and artifacts.

The platform manifest is embedded in the binary (baseline) and can be refreshed from LLG's GitHub `runtime` release over HTTPS (`runtime-manifest.json` Linux, `runtime-manifest-windows.json` Windows). The remote manifest is validated (schema, HTTPS URLs, safe component names/versions/paths, 64-hex hashes) before any download.

## Rotating your WireGuard keys/config

1. Generate a new client config on your server (for example in wg-easy) with a new key pair, or replace the peer/key in your existing config.
2. Stop Throne completely (**Stop Throne** in the LLG window, or close Throne).
3. In the LLG window click **Import wireguard.conf...** and select the new file (on Windows the GUI runs as Administrator; you can also use `llg-windows-x86_64.exe setup --wg-config PATH`).
4. On both Linux and Windows, LLG backs up the database and updates in place; your routing rules, custom profiles, and other settings remain (Windows normalizes `.exe` rule names and regenerates `llg-wg.conf`).
5. Revoke/delete the old peer on the server once the new one works.

On the server (see [llg-server](https://github.com/Snake-Host/llg-server)), treat `wg-easy/etc_wireguard/` as secrets; keep backups outside the repository and restrict access to the VPS.

## If you share logs or screenshots

Before sharing a screenshot of the LLG window or logs, check that it does not include your WireGuard config file contents or the database backups. The LLG window omits private keys, but your terminal output, server admin UI, or file manager may show paths or keys. Also remember the sidecar `wireguard.conf` copy next to the executable described above.
