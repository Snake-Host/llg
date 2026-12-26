#!/bin/bash
# Configure Throne on a Linux/macOS PC to use this portable bundle.
# Close Throne completely before running this script.
#
# Usage:
#   ./setup-linux.sh [--wg-config /path/to/wg.conf]
# If no config path is given, client/config/wireguard.conf is used.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
CLIENT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
TEMPLATE="$CLIENT_DIR/config/throne-template.db"
WRAPPER="$SCRIPT_DIR/throne-udpspeeder"
DATA_DIR="${THRONE_DATA_DIR:-${XDG_CONFIG_HOME:-$HOME/.config}/Throne}"
CONFIG_DIR="$DATA_DIR/config"
DB="$CONFIG_DIR/throne.db"

WG_CONFIG="$CLIENT_DIR/config/wireguard.conf"
if [ "${1:-}" = "--wg-config" ]; then
    if [ -z "${2:-}" ]; then
        echo "Missing path after --wg-config" >&2
        exit 2
    fi
    WG_CONFIG="$2"
elif [ -n "${1:-}" ]; then
    WG_CONFIG="$1"
fi

if [ ! -f "$WG_CONFIG" ]; then
    echo "WireGuard config not found: $WG_CONFIG" >&2
    exit 1
fi
WG_CONFIG="$(cd "$(dirname "$WG_CONFIG")" && pwd)/$(basename "$WG_CONFIG")"
BUNDLE_WG="$CLIENT_DIR/config/wireguard.conf"

if pgrep -f '/opt/Throne/Throne|/usr/bin/throne|ThroneCore' >/dev/null 2>&1; then
    echo "Throne is running. Close it completely before running this setup script." >&2
    exit 1
fi

if [ ! -f "$TEMPLATE" ]; then
    echo "Missing template database: $TEMPLATE" >&2
    exit 1
fi

chmod 755 "$WRAPPER" "$SCRIPT_DIR/bin/speederv2" "$SCRIPT_DIR/bin/sing-box" 2>/dev/null || true
mkdir -p "$CONFIG_DIR"

if [ -f "$DB" ]; then
    STAMP="$(date +%Y%m%d-%H%M%S)"
    cp -a "$DB" "$DB.backup-$STAMP"
    [ -f "$DB-wal" ] && cp -a "$DB-wal" "$DB-wal.backup-$STAMP" || true
    [ -f "$DB-shm" ] && cp -a "$DB-shm" "$DB-shm.backup-$STAMP" || true
    echo "Backed up existing Throne database."
fi

rm -f "$DB-wal" "$DB-shm"
cp "$TEMPLATE" "$DB"
chmod 600 "$DB"

python3 - "$DB" "$WRAPPER" "$WG_CONFIG" "$BUNDLE_WG" "$CLIENT_DIR/config/endpoint.json" <<'PY'
import copy
import json
import os
import re
import socket
import sqlite3
import sys

db, wrapper, wg_config, bundle_wg, endpoint_json_path = sys.argv[1:6]


def parse_wg_config(path):
    section = ""
    values = {}
    with open(path, "r", encoding="utf-8") as f:
        for raw in f:
            line = raw.strip()
            if not line or line.startswith("#") or line.startswith(";"):
                continue
            if line.startswith("[") and line.endswith("]"):
                section = line[1:-1].strip().lower()
                continue
            if "=" not in line:
                continue
            key, value = line.split("=", 1)
            values[f"{section}.{key.strip().lower()}"] = value.strip()

    result = {
        "private_key": values.get("interface.privatekey", ""),
        "address": [a.strip() for a in values.get("interface.address", "").split(",") if a.strip()],
        "mtu": int(values.get("interface.mtu", "1420") or "1420"),
        "dns": [a.strip() for a in values.get("interface.dns", "").split(",") if a.strip()],
        "public_key": values.get("peer.publickey", ""),
        "preshared_key": values.get("peer.presharedkey", ""),
        "endpoint": values.get("peer.endpoint", ""),
        "keepalive": int(values.get("peer.persistentkeepalive", "30") or "30"),
    }

    missing = [name for name in ("private_key", "address", "public_key", "endpoint") if not result[name]]
    if missing:
        raise SystemExit("WireGuard config is missing required field(s): " + ", ".join(missing))

    endpoint = result["endpoint"].strip()
    match = re.match(r"^\[([^\]]+)\]:(\d+)$", endpoint)
    if match:
        host, port = match.group(1), int(match.group(2))
    else:
        if ":" not in endpoint:
            raise SystemExit("WireGuard Endpoint must be host:port")
        host, port_text = endpoint.rsplit(":", 1)
        try:
            port = int(port_text)
        except ValueError:
            raise SystemExit("WireGuard Endpoint port is not a number")
    result["endpoint_host"] = host
    result["endpoint_port"] = port
    return result


wg = parse_wg_config(wg_config)
configured_mtu = wg["mtu"]
# UDPspeeder adds encapsulation overhead; cap WireGuard MTU for path-MTU safety
# (1400 avoids fragmented outer UDP packets on PPPoE/1492-byte paths).
if wg["mtu"] > 1400:
    wg["mtu"] = 1400

# Resolve the VPS hostname once for kernel WireGuard / speederv2.
vps_addr = wg["endpoint_host"]
try:
    infos = socket.getaddrinfo(wg["endpoint_host"], wg["endpoint_port"], type=socket.SOCK_DGRAM)
    v4 = [i[4][0] for i in infos if i[0] == socket.AF_INET]
    if v4:
        vps_addr = v4[0]
except OSError:
    pass

# Choose a DoH resolver that works through the tunnel; prefer 1.1.1.1 if listed.
dns_ip = "1.1.1.1"
ipv4_re = re.compile(r"^(?:\d{1,3}\.){3}\d{1,3}$")
dns_ips = [d for d in wg["dns"] if ipv4_re.match(d)]
if dns_ips:
    dns_ip = "1.1.1.1" if "1.1.1.1" in dns_ips else dns_ips[0]
remote_dns = f"https://{dns_ip}/dns-query"

con = sqlite3.connect(db)
con.execute("BEGIN IMMEDIATE")

for pid, tag, peer_addr, peer_port in (
    (64, "llg-wg", "127.0.0.1", 3333),
):
    row = con.execute("SELECT outbound_json FROM profiles WHERE id=?", (pid,)).fetchone()
    if row is None:
        raise SystemExit(f"Template database is missing WireGuard profile id {pid}")
    out = json.loads(row[0])
    out["type"] = "wireguard"
    out["tag"] = tag
    out["system"] = True
    out["address"] = wg["address"]
    out["mtu"] = wg["mtu"]
    out["private_key"] = wg["private_key"]
    out["peers"] = [{
        "address": peer_addr,
        "port": peer_port,
        "public_key": wg["public_key"],
        "pre_shared_key": wg["preshared_key"],
        "persistent_keepalive_interval": wg["keepalive"],
    }]
    con.execute(
        "UPDATE profiles SET outbound_json=?, updated_at=strftime('%s','now') WHERE id=?",
        (json.dumps(out, separators=(",", ":")), pid),
    )

for pid, raw in con.execute("SELECT id, outbound_json FROM profiles WHERE type='extracore'").fetchall():
    out = json.loads(raw)
    out["extra_core_path"] = wrapper
    # extra_core_args already contains e.g. "T1 T5" from the template
    con.execute(
        "UPDATE profiles SET outbound_json=? WHERE id=?",
        (json.dumps(out, separators=(",", ":")), pid),
    )

updates = {
    "current_group": "2",
    "remember_id": "15",
    "tun_mode_enabled": "true",
    "remote_dns": remote_dns,
    "extra_core_paths": json.dumps([wrapper]),
}
for key, value in updates.items():
    con.execute("UPDATE settings SET value=? WHERE key=?", (value, key))

con.commit()
count = con.execute(
    "SELECT count(*) FROM profiles WHERE type='extracore' AND json_extract(outbound_json, '$.extra_core_path')=?",
    (wrapper,),
).fetchone()[0]
con.close()

# Save the active config and resolved VPS address in the bundle for the launcher.
if os.path.abspath(wg_config) != os.path.abspath(bundle_wg):
    with open(wg_config, "r", encoding="utf-8") as src:
        content = src.read()
    with open(bundle_wg, "w", encoding="utf-8") as dst:
        dst.write(content)
try:
    os.chmod(bundle_wg, 0o600)
except OSError:
    pass

endpoint_obj = {
    "vps_addr": vps_addr,
    "wg_endpoint_host": wg["endpoint_host"],
    "wg_endpoint_port": wg["endpoint_port"],
}
with open(endpoint_json_path, "w", encoding="utf-8") as f:
    json.dump(endpoint_obj, f, indent=2)
    f.write("\n")
try:
    os.chmod(endpoint_json_path, 0o600)
except OSError:
    pass

print("WireGuard config:", wg_config)
print("Address(es):", ", ".join(wg["address"]))
print(f"Endpoint: {wg['endpoint_host']}:{wg['endpoint_port']} -> VPS address {vps_addr}")
print(f"MTU: {wg['mtu']}  Keepalive: {wg['keepalive']}s")
if configured_mtu != wg["mtu"]:
    print(f"  (clamped from {configured_mtu} to {wg['mtu']} for UDPspeeder overhead)")
print("Keys:", "private=present", "peer-public=present",
      "preshared=" + ("present" if wg["preshared_key"] else "absent"))
print("Remote DNS:", remote_dns)
print(f"Configured Extra Core profiles: {count} / 64")
PY

echo
echo "Throne portable setup complete."
echo "Database: $DB"
echo "Wrapper:  $WRAPPER"
echo "WG config: $WG_CONFIG"
echo
echo "Next steps:"
echo "  1. Install/start Throne 1.4.6 (if not already installed)."
echo "  2. Make sure 'Tun mode' is ticked."
echo "  3. Pick a Server T0..T7 tab and a C0-Sx..C7-Sx row, then click Start."
