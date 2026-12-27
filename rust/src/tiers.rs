use crate::settings::Tier;

pub fn client_fec(client: u8) -> Option<&'static str> {
    match client {
        0 => Some("1:0"),
        1 => Some("1:1"),
        2 => Some("1:5"),
        3 => Some("1:10"),
        4 => Some("1:20"),
        5 => Some("1:50"),
        6 => Some("1:100"),
        7 => Some("1:200"),
        _ => None,
    }
}

pub fn server_port(server: u8) -> Option<u16> {
    if server > 7 {
        None
    } else {
        Some(33820 + server as u16)
    }
}

pub fn remote_addr(vps: &str, port: u16) -> String {
    let host = vps.trim();
    if host.starts_with('[') && host.ends_with(']') {
        format!("{host}:{port}")
    } else if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

pub fn validate_tier(tier: Tier) -> Result<(), String> {
    tier.validate()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiers_map_exact_fec_and_ports() {
        let expected = ["1:0", "1:1", "1:5", "1:10", "1:20", "1:50", "1:100", "1:200"];
        for (tier, fec) in expected.iter().enumerate() {
            assert_eq!(client_fec(tier as u8), Some(*fec));
            assert_eq!(server_port(tier as u8), Some(33820 + tier as u16));
        }
        assert_eq!(client_fec(8), None);
        assert_eq!(server_port(8), None);
        assert!(validate_tier(Tier { client: 7, server: 7 }).is_ok());
        assert!(validate_tier(Tier { client: 8, server: 0 }).is_err());
    }

    #[test]
    fn remote_addr_brackets_ipv6_and_keeps_ipv4() {
        assert_eq!(remote_addr("203.0.113.10", 33825), "203.0.113.10:33825");
        assert_eq!(remote_addr("2001:db8::1", 33825), "[2001:db8::1]:33825");
        assert_eq!(remote_addr("[2001:db8::1]", 33825), "[2001:db8::1]:33825");
    }
}
