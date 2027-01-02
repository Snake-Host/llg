use crate::assets::{self, Layout};
use crate::settings::{AppMatch, RoutedApp};
use crate::traffic::TrafficConfig;
use crate::wgconfig::WgConfig;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoutingPlatform {
    WindowsKernel,
    LinuxEndpoint,
}

pub fn generate_singbox_config(
    platform: RoutingPlatform,
    wg: &WgConfig,
    apps: &[RoutedApp],
    traffic: Option<&TrafficConfig>,
    benchmark_tunnel_exe: Option<&Path>,
) -> Result<Value, String> {
    if wg.address.is_empty() || wg.address.iter().all(|addr| addr.trim().is_empty()) {
        return Err("WireGuard config has no Address entry".to_string());
    }
    if wg.private_key.trim().is_empty() {
        return Err("WireGuard config has no PrivateKey".to_string());
    }
    if wg.public_key.trim().is_empty() {
        return Err("WireGuard config has no peer PublicKey".to_string());
    }

    let mut names: Vec<String> = Vec::new();
    let mut paths: Vec<String> = Vec::new();
    for app in apps {
        match app.match_kind {
            AppMatch::ProgramName => names.push(app.value.clone()),
            AppMatch::ExactPath => paths.push(app.value.clone()),
        }
    }
    if let Some(path) = benchmark_tunnel_exe {
        let path = path.to_string_lossy().to_string();
        if !paths.iter().any(|existing| existing == &path) {
            paths.push(path);
        }
    }
    let mut rules: Vec<Value> = Vec::new();
    if !names.is_empty() {
        rules.push(json!({
            "process_name": names,
            "action": "route",
            "outbound": "llg-wg",
        }));
    }
    if !paths.is_empty() {
        rules.push(json!({
            "process_path": paths,
            "action": "route",
            "outbound": "llg-wg",
        }));
    }

    let inbound = json!([{
        "type": "tun",
        "tag": "tun-in",
        "interface_name": "llg-tun",
        "address": ["172.19.0.1/30"],
        "mtu": 1500,
        "auto_route": true,
        "strict_route": false,
    }]);

    let mut config = json!({
        "log": { "level": "warn", "timestamp": true },
        "dns": { "servers": [{ "type": "local", "tag": "local" }] },
        "inbounds": inbound,
        "route": {
            "auto_detect_interface": true,
            "default_domain_resolver": "local",
            "final": "direct",
            "rules": rules,
        }
    });

    match platform {
        RoutingPlatform::WindowsKernel => {
            config["outbounds"] = json!([
                { "type": "direct", "tag": "direct" },
                { "type": "direct", "tag": "llg-wg", "bind_interface": "llg-wg" }
            ]);
        }
        RoutingPlatform::LinuxEndpoint => {
            config["outbounds"] = json!([{ "type": "direct", "tag": "direct" }]);
            let mut peer = json!({
                "address": "127.0.0.1",
                "port": 3333,
                "public_key": wg.public_key,
                "allowed_ips": ["0.0.0.0/0", "::/0"],
                "persistent_keepalive_interval": wg.keepalive,
            });
            if !wg.preshared_key.trim().is_empty() {
                peer["pre_shared_key"] = json!(wg.preshared_key);
            }
            config["endpoints"] = json!([{
                "type": "wireguard",
                "tag": "llg-wg",
                "address": wg.address,
                "private_key": wg.private_key,
                "mtu": wg.mtu,
                "bind_interface": "lo",
                "peers": [peer],
            }]);
        }
    }
    if let Some(traffic) = traffic {
        config["experimental"] = json!({
            "clash_api": {
                "external_controller": traffic.address,
                "secret": traffic.secret,
            }
        });
    }
    Ok(config)
}

pub fn write_singbox_config(
    layout: &Layout,
    platform: RoutingPlatform,
    wg: &WgConfig,
    apps: &[RoutedApp],
    traffic: Option<&TrafficConfig>,
) -> Result<PathBuf, String> {
    let config = generate_singbox_config(
        platform,
        wg,
        apps,
        traffic,
        Some(&crate::benchmark::tunnel_exe_path(layout)),
    )?;
    let mut text = serde_json::to_string_pretty(&config)
        .map_err(|err| format!("failed to serialize sing-box config: {err}"))?;
    text.push('\n');
    let path = layout.platform_dir.join("sing-box.json");
    assets::write_if_changed(&path, text.as_bytes(), true)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{AppMatch, RoutedApp};
    use crate::traffic::TrafficConfig;
    use crate::wgconfig::WgConfig;
    use std::fs;

    fn fixture_wg() -> WgConfig {
        WgConfig {
            private_key: "priv-key".to_string(),
            address: vec!["10.77.0.2/32".to_string()],
            mtu: 1400,
            configured_mtu: 1420,
            dns: vec!["1.1.1.1".to_string()],
            public_key: "pub-key".to_string(),
            preshared_key: "psk".to_string(),
            endpoint_host: "203.0.113.10".to_string(),
            endpoint_port: 51820,
            keepalive: 25,
        }
    }

    fn apps() -> Vec<RoutedApp> {
        vec![
            RoutedApp {
                name: "CS2".to_string(),
                match_kind: AppMatch::ProgramName,
                value: "cs2.exe".to_string(),
            },
            RoutedApp {
                name: "Firefox".to_string(),
                match_kind: AppMatch::ProgramName,
                value: "firefox.exe".to_string(),
            },
            RoutedApp {
                name: "RustDesk".to_string(),
                match_kind: AppMatch::ExactPath,
                value: "C:\\Program Files\\RustDesk\\RustDesk.exe".to_string(),
            },
        ]
    }

    #[test]
    fn windows_config_uses_llg_wg_bind_and_process_rules() {
        let config = generate_singbox_config(RoutingPlatform::WindowsKernel, &fixture_wg(), &apps(), None, None)
            .unwrap();
        assert_eq!(config["inbounds"][0]["type"], "tun");
        assert_eq!(config["inbounds"][0]["tag"], "tun-in");
        assert_eq!(config["inbounds"][0]["interface_name"], "llg-tun");
        assert_eq!(config["inbounds"][0]["auto_route"], true);
        assert_eq!(config["inbounds"][0]["strict_route"], false);
        assert_eq!(config["route"]["auto_detect_interface"], true);
        assert_eq!(config["route"]["final"], "direct");
        assert_eq!(config["dns"]["servers"][0]["type"], "local");
        assert_eq!(config["route"]["default_domain_resolver"], "local");
        assert!(config.get("endpoints").is_none());

        let outbounds = config["outbounds"].as_array().unwrap();
        assert!(outbounds.iter().any(|o| o["tag"] == "direct" && o["type"] == "direct"));
        let llg = outbounds.iter().find(|o| o["tag"] == "llg-wg").unwrap();
        assert_eq!(llg["type"], "direct");
        assert_eq!(llg["bind_interface"], "llg-wg");

        let rules = config["route"]["rules"].as_array().unwrap();
        let process_rule = rules.iter().find(|r| r.get("process_name").is_some()).unwrap();
        assert_eq!(
            process_rule["process_name"],
            serde_json::json!(["cs2.exe", "firefox.exe"])
        );
        assert_eq!(process_rule["outbound"], "llg-wg");
        let path_rule = rules.iter().find(|r| r.get("process_path").is_some()).unwrap();
        assert_eq!(
            path_rule["process_path"],
            serde_json::json!(["C:\\Program Files\\RustDesk\\RustDesk.exe"])
        );
        assert_eq!(path_rule["outbound"], "llg-wg");
    }

    #[test]
    fn linux_config_uses_wireguard_endpoint_to_speederv2() {
        let config = generate_singbox_config(RoutingPlatform::LinuxEndpoint, &fixture_wg(), &apps(), None, None)
            .unwrap();
        assert!(config["outbounds"]
            .as_array()
            .unwrap()
            .iter()
            .all(|o| o.get("bind_interface").is_none()));
        let endpoint = &config["endpoints"][0];
        assert_eq!(endpoint["type"], "wireguard");
        assert_eq!(endpoint["bind_interface"], "lo");
        assert_eq!(endpoint["tag"], "llg-wg");
        assert_eq!(endpoint["address"], serde_json::json!(["10.77.0.2/32"]));
        assert_eq!(endpoint["private_key"], "priv-key");
        assert_eq!(endpoint["mtu"], 1400);
        let peer = &endpoint["peers"][0];
        assert_eq!(peer["address"], "127.0.0.1");
        assert_eq!(peer["port"], 3333);
        assert_eq!(peer["public_key"], "pub-key");
        assert_eq!(peer["pre_shared_key"], "psk");
        assert_eq!(peer["persistent_keepalive_interval"], 25);
        assert_eq!(
            peer["allowed_ips"],
            serde_json::json!(["0.0.0.0/0", "::/0"])
        );
        let rules = config["route"]["rules"].as_array().unwrap();
        assert!(rules.iter().all(|r| r["outbound"] == "llg-wg"));
    }

    #[test]
    fn empty_apps_has_no_process_rules() {
        let config =
            generate_singbox_config(RoutingPlatform::WindowsKernel, &fixture_wg(), &[], None, None).unwrap();
        assert_eq!(config["route"]["rules"], serde_json::json!([]));
        assert_eq!(config["route"]["final"], "direct");
        assert!(generate_singbox_config(
            RoutingPlatform::WindowsKernel,
            &WgConfig {
                private_key: String::new(),
                ..fixture_wg()
            },
            &[],
            None,
            None,
        )
        .is_err());
    }

    #[test]
    fn benchmark_tunnel_path_is_hidden_routed_and_direct_path_is_not() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = crate::assets::Layout::new(tmp.path().join("home"));
        let tunnel = crate::benchmark::tunnel_exe_path(&layout);
        let direct = crate::benchmark::direct_exe_path(&layout);
        for platform in [RoutingPlatform::WindowsKernel, RoutingPlatform::LinuxEndpoint] {
            let config =
                generate_singbox_config(platform, &fixture_wg(), &apps(), None, Some(&tunnel))
                    .unwrap();
            let rules = config["route"]["rules"].as_array().unwrap();
            let path_rule = rules.iter().find(|r| r.get("process_path").is_some()).unwrap();
            let paths = path_rule["process_path"].as_array().unwrap();
            assert!(paths.iter().any(|p| p.as_str() == Some(&tunnel.to_string_lossy())));
            assert!(!paths.iter().any(|p| p.as_str() == Some(&direct.to_string_lossy())));
            assert_eq!(path_rule["outbound"], "llg-wg");
        }
    }

    #[test]
    fn write_singbox_config_is_private_and_deterministic() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = crate::assets::Layout::new(tmp.path().join("home"));
        let path = write_singbox_config(
            &layout,
            RoutingPlatform::LinuxEndpoint,
            &fixture_wg(),
            &apps(),
            None,
        )
        .unwrap();
        assert_eq!(path, layout.platform_dir.join("sing-box.json"));
        let first = fs::read(&path).unwrap();
        assert!(String::from_utf8_lossy(&first).contains("10.77.0.2/32"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let second = write_singbox_config(
            &layout,
            RoutingPlatform::LinuxEndpoint,
            &fixture_wg(),
            &apps(),
            None,
        )
        .unwrap();
        assert_eq!(second, path);
        assert_eq!(fs::read(&path).unwrap(), first);
    }

    #[test]
    fn config_enables_loopback_clash_api_and_omits_it_when_disabled() {
        let traffic = TrafficConfig { address: "127.0.0.1:19090".into(), secret: "test-secret".into() };
        let config = generate_singbox_config(RoutingPlatform::LinuxEndpoint, &fixture_wg(), &apps(), Some(&traffic), None).unwrap();
        assert_eq!(config["experimental"]["clash_api"]["external_controller"], "127.0.0.1:19090");
        assert_eq!(config["experimental"]["clash_api"]["secret"], "test-secret");
        let disabled = generate_singbox_config(RoutingPlatform::LinuxEndpoint, &fixture_wg(), &apps(), None, None).unwrap();
        assert!(disabled.get("experimental").is_none());
    }
}
