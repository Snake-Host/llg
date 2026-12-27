# Security and Key Rotation

## Keep these private

Never share, paste, or commit:
- `wireguard.conf` (contains your WireGuard **private key**)
- `endpoint.json`
- `llg-wg.conf` (Windows kernel tunnel config)
- Throne runtime databases (`throne.db` and its backups)
- VPS server WireGuard state (`server/LossLessGaming/wg-easy/etc_wireguard/`)
- LLG's database/code backups if they contain any of the above

The template database in this repository (`client/config/throne-template.db`) is scrubbed and contains no real keys.

## File permissions and local storage

On Linux, LLG stores secrets under `$LLG_HOME` (default `~/.local/share/llg`) with restrictive mode `0600`:
- `client/config/wireguard.conf`
- `client/config/endpoint.json`
- `throne/config/throne.db` and its `throne.db.backup-*` backups (under `$THRONE_DATA_DIR` instead, if you set that override)
- any migrated copy of an old Throne database

On Linux, importing a config also keeps a copy of `wireguard.conf` next to the LLG executable (best-effort, mode `0600`) when the chosen source file is elsewhere. Delete that copy too if you remove LLG or share the folder — it contains your private key.

LLG does not log private keys. The GUI displays only the config address, endpoint, and VPS address — never the private key or preshared key.

## How dependency downloads are verified

On Linux, LLG downloads pinned portable dependencies (Throne, `speederv2`, `sing-box`) only over HTTPS. Every artifact's **SHA-256** is checked against the pinned manifest before extraction or use; a mismatch is rejected and the previous working version stays installed. HTTPS-only is also enforced for redirects when fetching the remote manifest and artifacts.

The manifest itself is embedded in the binary (baseline) and can be refreshed from LLG's GitHub `runtime` release over HTTPS. The remote manifest is validated (schema, HTTPS URLs, safe component names/versions/paths, 64-hex hashes) before any download.

## Rotating your WireGuard keys/config

1. Generate a new client config on your server (for example in wg-easy) with a new key pair, or replace the peer/key in your existing config.
2. Close Throne completely.
3. Close Throne completely.
   - **Linux:** in the LLG window click **Import wireguard.conf...** and select the new file.
   - **Windows:** replace `wireguard.conf` next to the executable, then run `llg-windows-x86_64.exe setup` and `llg-windows-x86_64.exe run`.
4. **Linux:** LLG backs up the database and updates only the WireGuard fields in place; your routing rules and other settings remain. **Windows:** setup backs up and replaces the Throne database from the template as before.
5. Revoke/delete the old peer on the server once the new one works.

On the server, treat `wg-easy/etc_wireguard/` as secrets; keep backups outside the repository and restrict access to the VPS.

## If you share logs or screenshots

Before sharing a screenshot of the Linux LLG window or logs, check that it does not include your WireGuard config file contents or the database backups. The LLG window omits private keys, but your terminal output, server admin UI, or file manager may show paths or keys. Also remember the `wireguard.conf` copy next to the Linux executable described above.
