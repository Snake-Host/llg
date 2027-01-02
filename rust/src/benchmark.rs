//! VPS benchmark planning, target derivation, command construction, and
//! `iperf3` JSON parsing. GUI/worker execution builds on these pure helpers.

use crate::assets::{self, Layout};
use crate::deps;
use crate::manifest::Manifest;
use crate::settings::Tier;
use crate::wgconfig::WgConfig;
use std::fs;
use std::path::{Path as FsPath, PathBuf};

pub(crate) const BENCHMARK_PORT: u16 = 5201;
pub(crate) const CLIENT_CAP_MBPS: f64 = 100.0;
pub(crate) const TEST_HEADROOM: f64 = 0.95;
pub(crate) const DEFAULT_DURATION_SECS: u32 = 5;
pub(crate) const DEFAULT_UDP_RATE_MBPS: f64 = 10.0;
pub(crate) const UDP_PAYLOAD_BYTES: u32 = 1200;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BenchmarkOptions {
    pub duration_secs: u32,
    pub udp_rate_mbps: f64,
}

impl BenchmarkOptions {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if !matches!(self.duration_secs, 3 | 5 | 10) {
            return Err("Test duration must be 3, 5, or 10 seconds.".to_string());
        }
        if !self.udp_rate_mbps.is_finite()
            || !(1.0..=100.0).contains(&self.udp_rate_mbps)
        {
            return Err("UDP rate must be between 1 and 100 Mbps.".to_string());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Path {
    Direct,
    Llg,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Direction {
    Upload,
    Download,
}

impl Direction {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Direction::Upload => "upload",
            Direction::Download => "download",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TestKind {
    TcpThroughput,
    UdpLossJitter,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub host: String,
    pub port: u16,
}

pub(crate) fn fec_multiplier(tier_index: u8) -> u32 {
    const RECOVERY: [u32; 8] = [0, 1, 5, 10, 20, 50, 100, 200];
    RECOVERY.get(tier_index as usize).copied().unwrap_or(0) + 1
}

pub(crate) fn payload_cap_mbps(tier: &Tier, path: Path, direction: Direction) -> f64 {
    let base = CLIENT_CAP_MBPS * TEST_HEADROOM;
    match path {
        Path::Direct => base,
        Path::Llg => {
            let tier_index = match direction {
                Direction::Upload => tier.client,
                Direction::Download => tier.server,
            };
            base / fec_multiplier(tier_index) as f64
        }
    }
}

pub(crate) fn udp_rate_mbps(selected: f64, tier: &Tier, direction: Direction) -> f64 {
    selected.min(payload_cap_mbps(tier, Path::Llg, direction))
}

pub(crate) fn server_wireguard_addr(wg: &WgConfig) -> Result<String, String> {
    let mut first_ipv4 = None;
    for raw in &wg.address {
        let addr = raw.split('/').next().unwrap_or("").trim();
        if let Ok(ip) = addr.parse::<std::net::Ipv4Addr>() {
            first_ipv4 = Some(ip);
            break;
        }
    }
    let ip = first_ipv4.ok_or_else(|| {
        "WireGuard config has no IPv4 tunnel Address; cannot derive benchmark tunnel target."
            .to_string()
    })?;
    let octets = ip.octets();
    Ok(std::net::Ipv4Addr::new(octets[0], octets[1], octets[2], 1).to_string())
}

pub(crate) fn build_iperf_args(
    target: &Target,
    kind: TestKind,
    direction: Direction,
    duration_secs: u32,
    rate_mbps: f64,
) -> Vec<String> {
    let mut args = vec![
        "-c".to_string(),
        target.host.clone(),
        "-p".to_string(),
        target.port.to_string(),
        "-t".to_string(),
        duration_secs.to_string(),
        "-P".to_string(),
        "1".to_string(),
        "-b".to_string(),
        format!("{rate_mbps:.3}M"),
        "-J".to_string(),
    ];
    if kind == TestKind::UdpLossJitter {
        args.push("-u".to_string());
        args.push("-l".to_string());
        args.push(UDP_PAYLOAD_BYTES.to_string());
    }
    if direction == Direction::Download {
        args.push("-R".to_string());
    }
    args
}

fn positive_number(value: Option<&serde_json::Value>, label: &str) -> Result<f64, String> {
    let number = value
        .and_then(|v| v.as_f64())
        .ok_or_else(|| format!("iperf3 output is missing {label}"))?;
    if !number.is_finite() || number <= 0.0 {
        return Err(format!("iperf3 output has invalid {label}: {number}"));
    }
    Ok(number)
}

pub(crate) fn parse_tcp_result(json: &str, direction: Direction) -> Result<f64, String> {
    let value: serde_json::Value = serde_json::from_str(json)
        .map_err(|err| format!("invalid iperf3 JSON ({}): {err}", direction.label()))?;
    let end = value
        .get("end")
        .ok_or_else(|| "iperf3 output is missing end results".to_string())?;
    let bits = end
        .get("sum_received")
        .and_then(|sum| sum.get("bits_per_second"))
        .or_else(|| {
            end.get("sum_sent")
                .and_then(|sum| sum.get("bits_per_second"))
        });
    let bps = positive_number(bits, "TCP throughput")?;
    Ok(bps / 1_000_000.0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct UdpResult {
    pub loss_percent: f64,
    pub jitter_ms: f64,
}

fn non_negative_number(value: Option<&serde_json::Value>, label: &str) -> Result<f64, String> {
    let number = value
        .and_then(|v| v.as_f64())
        .ok_or_else(|| format!("iperf3 output is missing {label}"))?;
    if !number.is_finite() || number < 0.0 {
        return Err(format!("iperf3 output has invalid {label}: {number}"));
    }
    Ok(number)
}

pub(crate) fn parse_udp_result(json: &str) -> Result<UdpResult, String> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|err| format!("invalid iperf3 JSON: {err}"))?;
    let sum = value
        .get("end")
        .and_then(|end| end.get("sum"))
        .ok_or_else(|| "iperf3 output is missing UDP end.sum results".to_string())?;
    let packets = sum.get("packets").and_then(|v| v.as_f64()).unwrap_or(0.0);
    if !packets.is_finite() || packets <= 0.0 {
        return Err("iperf3 UDP test reported zero packets".to_string());
    }
    let loss_percent = non_negative_number(sum.get("lost_percent"), "UDP loss_percent")?;
    let jitter_ms = non_negative_number(sum.get("jitter_ms"), "UDP jitter_ms")?;
    Ok(UdpResult {
        loss_percent,
        jitter_ms,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StagedIperf3 {
    pub direct: PathBuf,
    pub tunnel: PathBuf,
}

fn benchmark_exe_name(tunnel: bool) -> &'static str {
    match (tunnel, cfg!(windows)) {
        (true, false) => "iperf3-tunnel",
        (true, true) => "iperf3-tunnel.exe",
        (false, false) => "iperf3-direct",
        (false, true) => "iperf3-direct.exe",
    }
}

pub(crate) fn tunnel_exe_path(layout: &Layout) -> PathBuf {
    layout
        .platform_dir
        .join("benchmark")
        .join(benchmark_exe_name(true))
}

pub(crate) fn direct_exe_path(layout: &Layout) -> PathBuf {
    layout
        .platform_dir
        .join("benchmark")
        .join(benchmark_exe_name(false))
}

fn copy_executable(source: &FsPath, dest: &FsPath) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create {}: {}", parent.display(), err))?;
    }
    let file_name = dest
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("iperf3");
    let tmp = dest.with_file_name(format!(".{file_name}.tmp-{}", std::process::id()));
    let _ = fs::remove_file(&tmp);
    let result = (|| -> Result<(), String> {
        fs::copy(source, &tmp)
            .map_err(|err| format!("failed to copy iperf3 to {}: {err}", tmp.display()))?;
        assets::set_file_mode(&tmp, true, false)
            .map_err(|err| format!("failed to set executable mode on {}: {err}", tmp.display()))?;
        if dest.exists() {
            fs::remove_file(dest)
                .map_err(|err| format!("failed to replace {}: {err}", dest.display()))?;
        }
        fs::rename(&tmp, dest)
            .map_err(|err| format!("failed to install {}: {err}", dest.display()))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

pub(crate) fn stage_iperf3(layout: &Layout, manifest: &Manifest) -> Result<StagedIperf3, String> {
    let source = deps::component_primary_exe(layout, manifest, "iperf3").ok_or_else(|| {
        "iperf3 is not installed. Set up benchmark support before running a benchmark.".to_string()
    })?;
    let direct = direct_exe_path(layout);
    let tunnel = tunnel_exe_path(layout);
    copy_executable(&source, &direct)?;
    copy_executable(&source, &tunnel)?;
    Ok(StagedIperf3 { direct, tunnel })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Tier;
    use crate::wgconfig::WgConfig;

    fn fixture_wg(addresses: &[&str]) -> WgConfig {
        WgConfig {
            private_key: "priv".to_string(),
            address: addresses.iter().map(|a| a.to_string()).collect(),
            mtu: 1400,
            configured_mtu: 1420,
            dns: vec![],
            public_key: "pub".to_string(),
            preshared_key: String::new(),
            endpoint_host: "203.0.113.10".to_string(),
            endpoint_port: 33820,
            keepalive: 30,
        }
    }

    #[test]
    fn caps_use_direction_tier_multiplier_and_headroom() {
        let default = Tier { client: 0, server: 1 };
        assert_eq!(payload_cap_mbps(&default, Path::Direct, Direction::Upload), 95.0);
        assert_eq!(payload_cap_mbps(&default, Path::Direct, Direction::Download), 95.0);
        assert_eq!(payload_cap_mbps(&default, Path::Llg, Direction::Upload), 95.0);
        assert_eq!(payload_cap_mbps(&default, Path::Llg, Direction::Download), 47.5);

        let heavy = Tier { client: 3, server: 3 };
        let expected = 95.0 / 11.0;
        assert!((payload_cap_mbps(&heavy, Path::Llg, Direction::Upload) - expected).abs() < 1e-9);
        assert!((payload_cap_mbps(&heavy, Path::Llg, Direction::Download) - expected).abs() < 1e-9);

        let max = Tier { client: 7, server: 7 };
        let expected_max = 95.0 / 201.0;
        assert!((payload_cap_mbps(&max, Path::Llg, Direction::Upload) - expected_max).abs() < 1e-9);
        assert!((payload_cap_mbps(&max, Path::Llg, Direction::Download) - expected_max).abs() < 1e-9);
        assert_eq!(payload_cap_mbps(&max, Path::Direct, Direction::Upload), 95.0);
    }

    #[test]
    fn udp_rate_is_clamped_to_tunnel_direction_cap() {
        let default = Tier { client: 0, server: 1 };
        assert_eq!(udp_rate_mbps(100.0, &default, Direction::Upload), 95.0);
        assert_eq!(udp_rate_mbps(100.0, &default, Direction::Download), 47.5);
        assert_eq!(udp_rate_mbps(10.0, &default, Direction::Download), 10.0);
        let heavy = Tier { client: 3, server: 3 };
        assert!((udp_rate_mbps(100.0, &heavy, Direction::Upload) - 95.0 / 11.0).abs() < 1e-9);
        assert!((udp_rate_mbps(5.0, &heavy, Direction::Upload) - 5.0).abs() < 1e-9);
    }

    #[test]
    fn options_validate_duration_and_udp_rate() {
        assert!(BenchmarkOptions { duration_secs: 5, udp_rate_mbps: 10.0 }.validate().is_ok());
        for duration in [3, 5, 10] {
            assert!(BenchmarkOptions { duration_secs: duration, udp_rate_mbps: 1.0 }.validate().is_ok());
        }
        for duration in [0, 1, 4, 15] {
            assert!(BenchmarkOptions { duration_secs: duration, udp_rate_mbps: 10.0 }.validate().is_err());
        }
        for rate in [0.0, -1.0, 0.99, 100.1, f64::NAN, f64::INFINITY] {
            assert!(BenchmarkOptions { duration_secs: 5, udp_rate_mbps: rate }.validate().is_err(), "rate {rate}");
        }
    }

    #[test]
    fn server_wireguard_addr_uses_first_host_of_first_ipv4_address() {
        assert_eq!(server_wireguard_addr(&fixture_wg(&["10.6.0.2/32"])).unwrap(), "10.6.0.1");
        assert_eq!(
            server_wireguard_addr(&fixture_wg(&["fdcc::2/128", "10.6.0.2/24"])).unwrap(),
            "10.6.0.1"
        );
        assert_eq!(
            server_wireguard_addr(&fixture_wg(&["10.6.0.2"])).unwrap(),
            "10.6.0.1"
        );
        let err = server_wireguard_addr(&fixture_wg(&["fdcc::2/128"])).unwrap_err();
        assert!(err.to_lowercase().contains("ipv4"), "error was: {err}");
    }

    #[test]
    fn build_args_matches_iperf3_test_matrix() {
        let target = Target { host: "203.0.113.10".to_string(), port: 5201 };
        assert_eq!(
            build_iperf_args(&target, TestKind::TcpThroughput, Direction::Upload, 5, 95.0),
            vec![
                "-c", "203.0.113.10", "-p", "5201", "-t", "5", "-P", "1",
                "-b", "95.000M", "-J"
            ]
        );
        assert_eq!(
            build_iperf_args(&target, TestKind::TcpThroughput, Direction::Download, 10, 47.5),
            vec![
                "-c", "203.0.113.10", "-p", "5201", "-t", "10", "-P", "1",
                "-b", "47.500M", "-J", "-R"
            ]
        );
        assert_eq!(
            build_iperf_args(&target, TestKind::UdpLossJitter, Direction::Upload, 3, 10.0),
            vec![
                "-c", "203.0.113.10", "-p", "5201", "-t", "3", "-P", "1",
                "-b", "10.000M", "-J", "-u", "-l", "1200"
            ]
        );
        assert_eq!(
            build_iperf_args(&target, TestKind::UdpLossJitter, Direction::Download, 5, 8.636),
            vec![
                "-c", "203.0.113.10", "-p", "5201", "-t", "5", "-P", "1",
                "-b", "8.636M", "-J", "-u", "-l", "1200", "-R"
            ]
        );
    }

    #[test]
    fn parse_tcp_result_uses_receiver_summary_and_rejects_bad_output() {
        let json = r#"{"end":{"sum_sent":{"bits_per_second":50000000.0},"sum_received":{"bits_per_second":47000000.0}}}"#;
        assert_eq!(parse_tcp_result(json, Direction::Upload).unwrap(), 47.0);
        assert_eq!(parse_tcp_result(json, Direction::Download).unwrap(), 47.0);

        let sent_only = r#"{"end":{"sum_sent":{"bits_per_second":123000000.0}}}"#;
        assert_eq!(parse_tcp_result(sent_only, Direction::Download).unwrap(), 123.0);

        assert!(parse_tcp_result("not json", Direction::Upload).is_err());
        assert!(parse_tcp_result(r#"{"end":{}}"#, Direction::Upload).is_err());
        assert!(parse_tcp_result(
            r#"{"end":{"sum_received":{"bits_per_second":-1.0}}}"#,
            Direction::Upload
        )
        .is_err());
        assert!(parse_tcp_result(
            r#"{"end":{"sum_received":{"bits_per_second":0.0}}}"#,
            Direction::Upload
        )
        .is_err());
    }

    fn fake_iperf3_manifest(layout: &crate::assets::Layout, bytes: &[u8]) -> crate::manifest::Manifest {
        use crate::manifest::{ArchiveKind, Component, Manifest};
        use std::collections::BTreeMap;
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        let sha: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
        let comp = Component {
            version: "3.22.2".to_string(),
            urls: vec![],
            sha256: sha,
            archive: ArchiveKind::Raw,
            paths: vec!["iperf3".to_string()],
            required: false,
        };
        let archive = layout.home.join("fake-iperf3-download");
        std::fs::create_dir_all(&archive.parent().unwrap()).unwrap();
        std::fs::write(&archive, bytes).unwrap();
        crate::deps::install_from_archive(layout, "iperf3", &comp, &archive, &mut |_| {}).unwrap();
        std::fs::remove_file(&archive).unwrap();
        let mut components = BTreeMap::new();
        components.insert("iperf3".to_string(), comp);
        Manifest { schema: 1, components }
    }

    #[test]
    fn stage_iperf3_creates_distinct_executable_paths() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = crate::assets::Layout::new(tmp.path().join("home"));
        let manifest = fake_iperf3_manifest(&layout, b"fake iperf binary");
        let staged = stage_iperf3(&layout, &manifest).unwrap();
        assert_ne!(staged.direct, staged.tunnel);
        assert_eq!(staged.direct, direct_exe_path(&layout));
        assert_eq!(staged.tunnel, tunnel_exe_path(&layout));
        assert_eq!(std::fs::read(&staged.direct).unwrap(), b"fake iperf binary");
        assert_eq!(std::fs::read(&staged.tunnel).unwrap(), b"fake iperf binary");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for path in [&staged.direct, &staged.tunnel] {
                let mode = std::fs::metadata(path).unwrap().permissions().mode();
                assert_eq!(mode & 0o777, 0o755);
            }
        }
    }

    #[test]
    fn stage_iperf3_reports_missing_dependency() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = crate::assets::Layout::new(tmp.path().join("home"));
        let manifest = crate::manifest::Manifest {
            schema: 1,
            components: std::collections::BTreeMap::from([(
                "iperf3".to_string(),
                crate::manifest::Component {
                    version: "3.22.2".to_string(),
                    urls: vec![],
                    sha256: "a".repeat(64),
                    archive: crate::manifest::ArchiveKind::Raw,
                    paths: vec!["iperf3".to_string()],
                    required: false,
                },
            )]),
        };
        let err = stage_iperf3(&layout, &manifest).err().unwrap();
        assert!(err.to_lowercase().contains("iperf3"), "error was: {err}");
    }

    #[test]
    fn parse_udp_result_reads_loss_and_jitter_and_rejects_zero_packets() {
        let json = r#"{"end":{"sum":{"jitter_ms":1.5,"lost_percent":2.25,"packets":1000}}}"#;
        let result = parse_udp_result(json).unwrap();
        assert_eq!(result.loss_percent, 2.25);
        assert_eq!(result.jitter_ms, 1.5);

        let zero_loss = r#"{"end":{"sum":{"jitter_ms":0.0,"lost_percent":0.0,"packets":1}}}"#;
        let result = parse_udp_result(zero_loss).unwrap();
        assert_eq!(result.loss_percent, 0.0);
        assert_eq!(result.jitter_ms, 0.0);

        assert!(parse_udp_result("not json").is_err());
        assert!(parse_udp_result(r#"{"end":{"sum":{"jitter_ms":1.0,"lost_percent":0.0,"packets":0}}}"#).is_err());
        assert!(parse_udp_result(r#"{"end":{"sum":{"jitter_ms":1.0,"packets":10}}}"#).is_err());
        assert!(parse_udp_result(r#"{"end":{"sum":{"lost_percent":0.0,"packets":10}}}"#).is_err());
        assert!(parse_udp_result(r#"{"end":{"sum":{"jitter_ms":-1.0,"lost_percent":0.0,"packets":10}}}"#).is_err());
    }
}
