//! WireGuard client configuration parsing and LLG-derived config helpers.

use std::collections::HashMap;
use std::fs;
use std::net::{SocketAddr, ToSocketAddrs};
use std::path::Path;

#[derive(Clone, Debug)]
pub struct WgConfig {
    pub private_key: String,
    pub address: Vec<String>,
    pub mtu: u32,
    #[allow(dead_code)]
    pub configured_mtu: u32,
    pub dns: Vec<String>,
    pub public_key: String,
    pub preshared_key: String,
    pub endpoint_host: String,
    pub endpoint_port: u16,
    /// Raw keepalive from the config; absent defaults to 30.
    pub keepalive: u32,
}

fn read_ini(path: &Path) -> Result<HashMap<String, String>, String> {
    let text = fs::read_to_string(path)
        .map_err(|err| format!("cannot read WireGuard config {}: {}", path.display(), err))?;
    let mut values = HashMap::new();
    let mut section = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_ascii_lowercase();
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            let full_key = format!(
                "{}.{}",
                section,
                key.trim().to_ascii_lowercase()
            );
            values.insert(full_key, value.trim().to_string());
        }
    }
    Ok(values)
}

pub fn parse_wg_config(path: &Path) -> Result<WgConfig, String> {
    let raw = read_ini(path)?;
    let get = |key: &str| raw.get(key).cloned().unwrap_or_default();

    let private_key = get("interface.privatekey");
    let public_key = get("peer.publickey");
    let endpoint = get("peer.endpoint");
    let address: Vec<String> = get("interface.address")
        .split(',')
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect();
    let dns: Vec<String> = get("interface.dns")
        .split(',')
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect();

    let mut missing = Vec::new();
    if private_key.trim().is_empty() {
        missing.push("PrivateKey");
    }
    if address.is_empty() {
        missing.push("Address");
    }
    if public_key.trim().is_empty() {
        missing.push("PublicKey");
    }
    if endpoint.trim().is_empty() {
        missing.push("Endpoint");
    }
    if !missing.is_empty() {
        return Err(format!(
            "WireGuard config is missing required field(s): {}",
            missing.join(", ")
        ));
    }

    let configured_mtu = match raw.get("interface.mtu") {
        Some(value) if !value.trim().is_empty() => value
            .trim()
            .parse::<u32>()
            .map_err(|_| format!("WireGuard Interface MTU is not a valid number: {value}"))?,
        _ => 1420,
    };
    let mtu = if configured_mtu > 1400 {
        1400
    } else {
        configured_mtu
    };

    let keepalive = match raw.get("peer.persistentkeepalive") {
        Some(value) if !value.trim().is_empty() => value
            .trim()
            .parse::<u32>()
            .map_err(|_| format!("WireGuard PersistentKeepalive is not a valid number: {value}"))?,
        _ => 30,
    };

    let endpoint_trimmed = endpoint.trim();
    let (endpoint_host, endpoint_port_text) = if let Some(rest) = endpoint_trimmed.strip_prefix('[') {
        let close = rest
            .find(']')
            .ok_or_else(|| format!("WireGuard Endpoint must be in host:port format: {endpoint}"))?;
        let host = &rest[..close];
        let after = &rest[close + 1..];
        let port = after
            .strip_prefix(':')
            .ok_or_else(|| format!("WireGuard Endpoint must be in host:port format: {endpoint}"))?;
        (host.to_string(), port.to_string())
    } else {
        let (host, port) = endpoint_trimmed
            .rsplit_once(':')
            .ok_or_else(|| format!("WireGuard Endpoint must be in host:port format: {endpoint}"))?;
        (host.to_string(), port.to_string())
    };
    let endpoint_port = endpoint_port_text
        .parse::<u16>()
        .map_err(|_| format!("WireGuard Endpoint port is not a number: {endpoint_port_text}"))?;
    if endpoint_host.trim().is_empty() {
        return Err("WireGuard Endpoint host is empty.".to_string());
    }

    Ok(WgConfig {
        private_key,
        address,
        mtu,
        configured_mtu,
        dns,
        public_key,
        preshared_key: get("peer.presharedkey"),
        endpoint_host,
        endpoint_port,
        keepalive,
    })
}

impl WgConfig {
    pub fn resolve_vps_addr(&self) -> String {
        if let Ok(ip) = self.endpoint_host.parse::<std::net::Ipv4Addr>() {
            return ip.to_string();
        }
        if let Ok(addrs) = (self.endpoint_host.as_str(), self.endpoint_port).to_socket_addrs() {
            for addr in addrs {
                if let SocketAddr::V4(v4) = addr {
                    return v4.ip().to_string();
                }
            }
        }
        self.endpoint_host.clone()
    }

    pub fn choose_doh_resolver(&self) -> String {
        let mut dns_ip = "1.1.1.1".to_string();
        if let Some(first) = self.dns.iter().find(|entry| is_ipv4(entry)) {
            if self.dns.iter().any(|entry| entry == "1.1.1.1") {
                dns_ip = "1.1.1.1".to_string();
            } else {
                dns_ip = first.clone();
            }
        }
        format!("https://{}/dns-query", dns_ip)
    }

    pub fn effective_keepalive_windows(&self) -> u32 {
        if self.keepalive == 0 {
            30
        } else {
            self.keepalive
        }
    }

    /// Build the WireGuard for Windows kernel tunnel config (`llg-wg.conf`).
    pub fn render_kernel_config(&self, peer_address: &str) -> Result<String, String> {
        let peer_address = peer_address.trim();
        let peer: std::net::Ipv4Addr = peer_address.parse().map_err(|_| {
            format!("local WireGuard peer address is not a valid IPv4 address: '{peer_address}'")
        })?;
        if peer.is_loopback() || peer.is_unspecified() {
            return Err(format!(
                "local WireGuard peer address must be a LAN IPv4 address, not {peer_address}"
            ));
        }
        let ipv4_addrs: Vec<&str> = self
            .address
            .iter()
            .map(String::as_str)
            .filter(|addr| is_ipv4_cidr(addr))
            .collect();
        if ipv4_addrs.is_empty() {
            return Err(
                "WireGuard config has no IPv4 Address entry for the Windows kernel tunnel."
                    .to_string(),
            );
        }
        let keepalive = self.effective_keepalive_windows();
        let mut lines: Vec<String> = Vec::new();
        lines.push("[Interface]".to_string());
        lines.push(format!("PrivateKey = {}", self.private_key));
        lines.push(format!("Address = {}", ipv4_addrs.join(", ")));
        lines.push(format!("MTU = {}", self.mtu));
        lines.push("Table = off".to_string());
        lines.push(String::new());
        lines.push("[Peer]".to_string());
        lines.push(format!("PublicKey = {}", self.public_key));
        if !self.preshared_key.trim().is_empty() {
            lines.push(format!("PresharedKey = {}", self.preshared_key));
        }
        lines.push("AllowedIPs = 0.0.0.0/0".to_string());
        lines.push(format!("Endpoint = {}:3333", peer_address));
        lines.push(format!("PersistentKeepalive = {}", keepalive));
        Ok(format!("{}\n", lines.join("\n")))
    }
}

fn is_ipv4(value: &str) -> bool {
    let parts: Vec<&str> = value.trim().split('.').collect();
    parts.len() == 4 && parts.iter().all(|part| part.parse::<u8>().is_ok())
}

fn is_ipv4_cidr(value: &str) -> bool {
    let Some((addr, prefix)) = value.trim().split_once('/') else {
        return false;
    };
    if !is_ipv4(addr) || prefix.is_empty() || prefix.len() > 2 {
        return false;
    }
    prefix
        .parse::<u8>()
        .map(|value| value <= 32)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn parse_text(text: &str) -> Result<WgConfig, String> {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("wireguard.conf");
        fs::write(&path, text).unwrap();
        parse_wg_config(&path)
    }

    #[test]
    fn parses_bracketed_ipv6_endpoint() {
        let wg = parse_text(
            "[Interface]\nPrivateKey = priv\nAddress = 10.0.0.2/32\n[Peer]\nPublicKey = pub\nEndpoint = [2001:db8::1]:51820\n",
        )
        .unwrap();
        assert_eq!(wg.endpoint_host, "2001:db8::1");
        assert_eq!(wg.endpoint_port, 51820);
    }

    #[test]
    fn parses_crlf_and_missing_preshared_key() {
        let wg = parse_text(
            "[Interface]\r\nPrivateKey = priv\r\nAddress = 10.0.0.2/32\r\n[Peer]\r\nPublicKey = pub\r\nEndpoint = vpn.example.com:51820\r\n",
        )
        .unwrap();
        assert_eq!(wg.private_key, "priv");
        assert_eq!(wg.public_key, "pub");
        assert_eq!(wg.endpoint_host, "vpn.example.com");
        assert!(wg.preshared_key.is_empty());
    }

    #[test]
    fn render_kernel_config_uses_peer_and_ipv4_address() {
        let wg = parse_text(
            "[Interface]\nPrivateKey = priv\nAddress = 10.0.0.2/32\nMTU = 1420\n[Peer]\nPublicKey = pub\nPresharedKey = psk\nEndpoint = vpn.example.com:51820\nPersistentKeepalive = 25\n",
        )
        .unwrap();
        let text = wg.render_kernel_config("192.168.1.50").unwrap();
        assert!(text.contains("PrivateKey = priv"));
        assert!(text.contains("Address = 10.0.0.2/32"));
        assert!(text.contains("MTU = 1400"));
        assert!(text.contains("Table = off"));
        assert!(text.contains("PresharedKey = psk"));
        assert!(text.contains("AllowedIPs = 0.0.0.0/0"));
        assert!(text.contains("Endpoint = 192.168.1.50:3333"));
        assert!(text.contains("PersistentKeepalive = 25"));
    }

    #[test]
    fn missing_required_field_names_the_field() {
        let err = parse_text(
            "[Interface]\nPrivateKey = priv\n[Peer]\nPublicKey = pub\nEndpoint = vpn.example.com:51820\n",
        )
        .unwrap_err();
        assert!(err.contains("Address"), "error was: {err}");
    }

    #[test]
    fn render_kernel_config_rejects_invalid_peer_addresses() {
        let wg = parse_text(
            "[Interface]\nPrivateKey = priv\nAddress = 10.0.0.2/32\n[Peer]\nPublicKey = pub\nEndpoint = vpn.example.com:51820\n",
        )
        .unwrap();
        assert!(wg.render_kernel_config("not-an-ip").is_err());
        assert!(wg.render_kernel_config("127.0.0.1").is_err());
        assert!(wg.render_kernel_config("0.0.0.0").is_err());
    }

}
