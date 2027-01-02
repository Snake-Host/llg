//! VPS benchmark planning, target derivation, command construction, and
//! `iperf3` JSON parsing. GUI/worker execution builds on these pure helpers.

use crate::assets::{self, Layout};
use crate::deps;
use crate::logging;
use crate::manifest::Manifest;
use crate::ops;
use crate::settings::Tier;
use crate::wgconfig::WgConfig;
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path as FsPath, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

pub(crate) const BENCHMARK_PORT: u16 = 5201;
pub(crate) const CLIENT_CAP_MBPS: f64 = 100.0;
pub(crate) const TEST_HEADROOM: f64 = 0.95;
pub(crate) const DEFAULT_DURATION_SECS: u32 = 5;
pub(crate) const DEFAULT_UDP_RATE_MBPS: f64 = 100.0;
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
    const RECOVERY: [u32; 8] = [0, 1, 4, 9, 19, 49, 99, 199];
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

pub(crate) fn udp_rate_mbps(
    slowest_tcp_mbps: Option<f64>,
    ceiling_mbps: f64,
    tier: &Tier,
    direction: Direction,
) -> f64 {
    let cap = payload_cap_mbps(tier, Path::Llg, direction);
    let target = slowest_tcp_mbps
        .filter(|value| value.is_finite() && *value > 0.0)
        .map(|value| value * TEST_HEADROOM)
        .unwrap_or(ceiling_mbps);
    target.min(ceiling_mbps).min(cap).max(0.1)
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

fn copy_file(source: &FsPath, dest: &FsPath, executable: bool) -> Result<(), String> {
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
            .map_err(|err| format!("failed to copy {} to {}: {err}", source.display(), tmp.display()))?;
        assets::set_file_mode(&tmp, executable, false).map_err(|err| {
            format!("failed to set mode on {}: {err}", tmp.display())
        })?;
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
    copy_file(&source, &direct, true)?;
    copy_file(&source, &tunnel, true)?;
    let benchmark_dir = tunnel
        .parent()
        .ok_or_else(|| "benchmark directory has no parent".to_string())?;
    if let Some(source_dir) = source.parent() {
        let entries = fs::read_dir(source_dir)
            .map_err(|err| format!("failed to read {}: {err}", source_dir.display()))?;
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() || path == source {
                continue;
            }
            let file_name = entry.file_name();
            copy_file(&path, &benchmark_dir.join(file_name), false)?;
        }
    }
    Ok(StagedIperf3 { direct, tunnel })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Metric {
    UploadTcp,
    DownloadTcp,
    UploadLoss,
    UploadJitter,
    DownloadLoss,
    DownloadJitter,
}

impl Metric {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Metric::UploadTcp => "Upload (TCP)",
            Metric::DownloadTcp => "Download (TCP)",
            Metric::UploadLoss => "Upload loss (UDP)",
            Metric::UploadJitter => "Upload jitter",
            Metric::DownloadLoss => "Download loss",
            Metric::DownloadJitter => "Download jitter",
        }
    }

    pub(crate) fn unit(self) -> &'static str {
        match self {
            Metric::UploadTcp | Metric::DownloadTcp => "Mbps",
            Metric::UploadLoss | Metric::DownloadLoss => "%",
            Metric::UploadJitter | Metric::DownloadJitter => "ms",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BenchmarkReport {
    pub tier: Tier,
    pub effective_udp_upload_mbps: f64,
    pub effective_udp_download_mbps: f64,
    pub direct: BTreeMap<Metric, Result<f64, String>>,
    pub llg: BTreeMap<Metric, Result<f64, String>>,
}

impl BenchmarkReport {
    pub(crate) fn path_results(&self, path: Path) -> &BTreeMap<Metric, Result<f64, String>> {
        match path {
            Path::Direct => &self.direct,
            Path::Llg => &self.llg,
        }
    }
}

fn slowest_measured(
    direct: &BTreeMap<Metric, Result<f64, String>>,
    llg: &BTreeMap<Metric, Result<f64, String>>,
    metric: Metric,
) -> Option<f64> {
    [direct.get(&metric), llg.get(&metric)]
        .into_iter()
        .flatten()
        .filter_map(|result| result.as_ref().ok().copied())
        .filter(|value| value.is_finite() && *value > 0.0)
        .min_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
}

fn execute_suite(
    tier: Tier,
    options: &BenchmarkOptions,
    query: &mut dyn FnMut(Path, TestKind, Direction, f64) -> Result<String, String>,
    progress: &mut dyn FnMut(String),
) -> BenchmarkReport {
    let mut direct = BTreeMap::new();
    let mut llg = BTreeMap::new();
    let tcp_tests = [
        (Path::Direct, Direction::Upload),
        (Path::Direct, Direction::Download),
        (Path::Llg, Direction::Upload),
        (Path::Llg, Direction::Download),
    ];
    for (offset, (path, direction)) in tcp_tests.iter().copied().enumerate() {
        let path_label = match path {
            Path::Direct => "Direct",
            Path::Llg => "Via LLG",
        };
        progress(format!(
            "Running {} of 8: {} — TCP {}",
            offset + 1,
            path_label,
            direction.label()
        ));
        let rate = payload_cap_mbps(&tier, path, direction);
        let raw = query(path, TestKind::TcpThroughput, direction, rate);
        let metric = match direction {
            Direction::Upload => Metric::UploadTcp,
            Direction::Download => Metric::DownloadTcp,
        };
        let outcome = match raw {
            Ok(json) => parse_tcp_result(&json, direction),
            Err(err) => Err(err),
        };
        match path {
            Path::Direct => direct.insert(metric, outcome),
            Path::Llg => llg.insert(metric, outcome),
        };
    }

    let slowest_upload = slowest_measured(&direct, &llg, Metric::UploadTcp);
    let slowest_download = slowest_measured(&direct, &llg, Metric::DownloadTcp);
    let effective_udp_upload_mbps =
        udp_rate_mbps(slowest_upload, options.udp_rate_mbps, &tier, Direction::Upload);
    let effective_udp_download_mbps = udp_rate_mbps(
        slowest_download,
        options.udp_rate_mbps,
        &tier,
        Direction::Download,
    );

    let udp_tests = [
        (Path::Direct, Direction::Upload),
        (Path::Direct, Direction::Download),
        (Path::Llg, Direction::Upload),
        (Path::Llg, Direction::Download),
    ];
    for (offset, (path, direction)) in udp_tests.iter().copied().enumerate() {
        let path_label = match path {
            Path::Direct => "Direct",
            Path::Llg => "Via LLG",
        };
        progress(format!(
            "Running {} of 8: {} — UDP {}",
            offset + 5,
            path_label,
            direction.label()
        ));
        let rate = match direction {
            Direction::Upload => effective_udp_upload_mbps,
            Direction::Download => effective_udp_download_mbps,
        };
        let raw = query(path, TestKind::UdpLossJitter, direction, rate);
        let outcome = match raw {
            Ok(json) => parse_udp_result(&json),
            Err(err) => Err(err),
        };
        let (loss_metric, jitter_metric) = match direction {
            Direction::Upload => (Metric::UploadLoss, Metric::UploadJitter),
            Direction::Download => (Metric::DownloadLoss, Metric::DownloadJitter),
        };
        let target = match path {
            Path::Direct => &mut direct,
            Path::Llg => &mut llg,
        };
        match outcome {
            Ok(udp) => {
                target.insert(loss_metric, Ok(udp.loss_percent));
                target.insert(jitter_metric, Ok(udp.jitter_ms));
            }
            Err(err) => {
                target.insert(loss_metric, Err(err.clone()));
                target.insert(jitter_metric, Err(err));
            }
        }
    }
    BenchmarkReport {
        tier,
        effective_udp_upload_mbps,
        effective_udp_download_mbps,
        direct,
        llg,
    }
}

fn truncated(text: &str, limit: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= limit {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(limit).collect();
        out.push('…');
        out
    }
}

fn run_iperf3(
    program: &FsPath,
    args: &[String],
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<String, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("Benchmark canceled.".to_string());
    }
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command
        .spawn()
        .map_err(|err| format!("failed to start {}: {err}", program.display()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "failed to capture iperf3 stdout".to_string())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "failed to capture iperf3 stderr".to_string())?;
    let stdout_reader = thread::spawn(move || {
        let mut buf = Vec::new();
        let mut reader = stdout;
        let _ = reader.read_to_end(&mut buf);
        buf
    });
    let stderr_reader = thread::spawn(move || {
        let mut buf = Vec::new();
        let mut reader = stderr;
        let _ = reader.read_to_end(&mut buf);
        buf
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if cancel.load(Ordering::Relaxed) {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_reader.join();
                    let _ = stderr_reader.join();
                    return Err("Benchmark canceled.".to_string());
                }
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_reader.join();
                    let _ = stderr_reader.join();
                    return Err(format!(
                        "iperf3 timed out after {} seconds",
                        timeout.as_secs()
                    ));
                }
                thread::sleep(Duration::from_millis(50));
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_reader.join();
                let _ = stderr_reader.join();
                return Err(format!("failed waiting for iperf3: {err}"));
            }
        }
    };
    let stdout = stdout_reader.join().unwrap_or_default();
    let stderr = stderr_reader.join().unwrap_or_default();
    let stdout_text = String::from_utf8_lossy(&stdout).to_string();
    let stderr_text = String::from_utf8_lossy(&stderr).to_string();
    if !status.success() {
        let detail = if !stderr_text.trim().is_empty() {
            stderr_text
        } else if !stdout_text.trim().is_empty() {
            stdout_text
        } else {
            format!("exit status {status}")
        };
        return Err(format!("iperf3 failed: {}", truncated(&detail, 300)));
    }
    if stdout_text.trim().is_empty() {
        return Err(format!(
            "iperf3 produced no JSON output: {}",
            truncated(&stderr_text, 300)
        ));
    }
    Ok(stdout_text)
}

pub(crate) fn run_comparison(
    layout: &Layout,
    manifest: &Manifest,
    tier: Tier,
    options: &BenchmarkOptions,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(String),
) -> Result<BenchmarkReport, String> {
    options.validate()?;
    let wg = ops::config_summary(layout)
        .ok_or_else(|| "Import a WireGuard config before running a benchmark.".to_string())?;
    let direct_target = Target {
        host: wg.resolve_vps_addr(),
        port: BENCHMARK_PORT,
    };
    let tunnel_target = Target {
        host: server_wireguard_addr(&wg)?,
        port: BENCHMARK_PORT,
    };
    let staged = stage_iperf3(layout, manifest)?;
    let timeout = Duration::from_secs(options.duration_secs as u64 + 10);
    let report = execute_suite(
        tier,
        options,
        &mut |path, kind, direction, rate| {
            if cancel.load(Ordering::Relaxed) {
                return Err("Benchmark canceled.".to_string());
            }
            let (exe, target) = match path {
                Path::Direct => (&staged.direct, &direct_target),
                Path::Llg => (&staged.tunnel, &tunnel_target),
            };
            let args = build_iperf_args(
                target,
                kind,
                direction,
                options.duration_secs,
                rate,
            );
            let result = run_iperf3(exe, &args, timeout, cancel);
            if let Err(err) = &result {
                if err != "Benchmark canceled." {
                    logging::log_component_line(
                        layout,
                        "llg",
                        &format!(
                            "benchmark test {} {} {} failed: {}",
                            match path {
                                Path::Direct => "direct",
                                Path::Llg => "llg",
                            },
                            match kind {
                                TestKind::TcpThroughput => "tcp",
                                TestKind::UdpLossJitter => "udp",
                            },
                            direction.label(),
                            err
                        ),
                    );
                }
            }
            result
        },
        progress,
    );
    if cancel.load(Ordering::Relaxed) {
        return Err("Benchmark canceled.".to_string());
    }
    Ok(report)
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
        let expected = 95.0 / 10.0;
        assert!((payload_cap_mbps(&heavy, Path::Llg, Direction::Upload) - expected).abs() < 1e-9);
        assert!((payload_cap_mbps(&heavy, Path::Llg, Direction::Download) - expected).abs() < 1e-9);

        let max = Tier { client: 7, server: 7 };
        let expected_max = 95.0 / 200.0;
        assert!((payload_cap_mbps(&max, Path::Llg, Direction::Upload) - expected_max).abs() < 1e-9);
        assert!((payload_cap_mbps(&max, Path::Llg, Direction::Download) - expected_max).abs() < 1e-9);
        assert_eq!(payload_cap_mbps(&max, Path::Direct, Direction::Upload), 95.0);
    }

    #[test]
    fn udp_rate_uses_95_percent_of_slowest_link_and_ceiling_and_cap() {
        let default = Tier { client: 0, server: 1 };
        assert_eq!(
            udp_rate_mbps(None, 100.0, &default, Direction::Upload),
            95.0
        );
        assert_eq!(
            udp_rate_mbps(None, 100.0, &default, Direction::Download),
            47.5
        );
        assert_eq!(
            udp_rate_mbps(None, 10.0, &default, Direction::Download),
            10.0
        );
        assert_eq!(
            udp_rate_mbps(Some(30.0), 100.0, &default, Direction::Upload),
            28.5
        );
        assert_eq!(
            udp_rate_mbps(Some(30.0), 20.0, &default, Direction::Upload),
            20.0
        );
        let heavy = Tier { client: 3, server: 3 };
        assert!(
            (udp_rate_mbps(Some(100.0), 100.0, &heavy, Direction::Upload) - 95.0 / 10.0).abs()
                < 1e-9
        );
        assert_eq!(
            udp_rate_mbps(Some(5.0), 100.0, &heavy, Direction::Upload),
            4.75
        );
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
        let source_dir = crate::deps::component_dir(&layout, "iperf3", "3.22.2");
        std::fs::write(source_dir.join("cygwin1.dll"), b"fake dll").unwrap();
        let staged = stage_iperf3(&layout, &manifest).unwrap();
        assert_ne!(staged.direct, staged.tunnel);
        assert_eq!(staged.direct, direct_exe_path(&layout));
        assert_eq!(staged.tunnel, tunnel_exe_path(&layout));
        assert_eq!(std::fs::read(&staged.direct).unwrap(), b"fake iperf binary");
        assert_eq!(std::fs::read(&staged.tunnel).unwrap(), b"fake iperf binary");
        let staged_dir = staged.direct.parent().unwrap();
        assert_eq!(
            std::fs::read(staged_dir.join("cygwin1.dll")).unwrap(),
            b"fake dll"
        );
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
    fn execute_suite_populates_all_metrics_and_clamps_rates() {
        let tier = Tier { client: 0, server: 1 };
        let options = BenchmarkOptions { duration_secs: 5, udp_rate_mbps: 100.0 };
        let mut calls: Vec<(Path, TestKind, Direction, f64)> = Vec::new();
        let report = execute_suite(
            tier,
            &options,
            &mut |path, kind, direction, rate| {
                calls.push((path, kind, direction, rate));
                match kind {
                    TestKind::TcpThroughput => Ok(format!(
                        r#"{{"end":{{"sum_received":{{"bits_per_second":{}}}}}}}"#,
                        rate * 1_000_000.0
                    )),
                    TestKind::UdpLossJitter => {
                        Ok(r#"{"end":{"sum":{"jitter_ms":1.5,"lost_percent":2.0,"packets":100}}}"#.to_string())
                    }
                }
            },
            &mut |_| {},
        );
        assert_eq!(report.tier, tier);
        assert_eq!(report.effective_udp_upload_mbps, 90.25);
        assert_eq!(report.effective_udp_download_mbps, 45.125);
        assert_eq!(report.direct[&Metric::UploadTcp].as_ref().unwrap(), &95.0);
        assert_eq!(report.direct[&Metric::DownloadTcp].as_ref().unwrap(), &95.0);
        assert_eq!(report.llg[&Metric::UploadTcp].as_ref().unwrap(), &95.0);
        assert_eq!(report.llg[&Metric::DownloadTcp].as_ref().unwrap(), &47.5);
        for path in [&report.direct, &report.llg] {
            assert_eq!(path[&Metric::UploadLoss].as_ref().unwrap(), &2.0);
            assert_eq!(path[&Metric::UploadJitter].as_ref().unwrap(), &1.5);
            assert_eq!(path[&Metric::DownloadLoss].as_ref().unwrap(), &2.0);
            assert_eq!(path[&Metric::DownloadJitter].as_ref().unwrap(), &1.5);
        }
        assert_eq!(calls.len(), 8);
        assert_eq!(calls[0], (Path::Direct, TestKind::TcpThroughput, Direction::Upload, 95.0));
        assert_eq!(calls[1], (Path::Direct, TestKind::TcpThroughput, Direction::Download, 95.0));
        assert_eq!(calls[2], (Path::Llg, TestKind::TcpThroughput, Direction::Upload, 95.0));
        assert_eq!(calls[3], (Path::Llg, TestKind::TcpThroughput, Direction::Download, 47.5));
        assert_eq!(calls[4], (Path::Direct, TestKind::UdpLossJitter, Direction::Upload, 90.25));
        assert_eq!(calls[5], (Path::Direct, TestKind::UdpLossJitter, Direction::Download, 45.125));
        assert_eq!(calls[6], (Path::Llg, TestKind::UdpLossJitter, Direction::Upload, 90.25));
        assert_eq!(calls[7], (Path::Llg, TestKind::UdpLossJitter, Direction::Download, 45.125));
    }

    #[test]
    fn execute_suite_uses_slowest_measured_path_for_udp_rate() {
        let tier = Tier { client: 0, server: 0 };
        let options = BenchmarkOptions { duration_secs: 5, udp_rate_mbps: 100.0 };
        let mut calls: Vec<(Path, TestKind, Direction, f64)> = Vec::new();
        let report = execute_suite(
            tier,
            &options,
            &mut |path, kind, direction, rate| {
                calls.push((path, kind, direction, rate));
                match kind {
                    TestKind::TcpThroughput => {
                        let measured = match (path, direction) {
                            (Path::Direct, Direction::Upload) => 30.0,
                            (Path::Llg, Direction::Upload) => 20.0,
                            (Path::Direct, Direction::Download) => 50.0,
                            (Path::Llg, Direction::Download) => 45.0,
                        };
                        Ok(format!(
                            r#"{{"end":{{"sum_received":{{"bits_per_second":{}}}}}}}"#,
                            measured * 1_000_000.0
                        ))
                    }
                    TestKind::UdpLossJitter => {
                        Ok(r#"{"end":{"sum":{"jitter_ms":0.5,"lost_percent":0.0,"packets":100}}}"#.to_string())
                    }
                }
            },
            &mut |_| {},
        );
        assert_eq!(report.effective_udp_upload_mbps, 19.0);
        assert_eq!(report.effective_udp_download_mbps, 42.75);
        let udp_calls: Vec<(Path, Direction, f64)> = calls
            .into_iter()
            .filter(|(_, kind, _, _)| *kind == TestKind::UdpLossJitter)
            .map(|(path, _, direction, rate)| (path, direction, rate))
            .collect();
        assert_eq!(udp_calls.len(), 4);
        assert!(udp_calls.iter().all(|(_, direction, rate)| match direction {
            Direction::Upload => (*rate - 19.0).abs() < 1e-9,
            Direction::Download => (*rate - 42.75).abs() < 1e-9,
        }));
    }

    #[test]
    fn execute_suite_isolates_one_failed_udp_run_and_continues() {
        let tier = Tier { client: 3, server: 3 };
        let options = BenchmarkOptions { duration_secs: 3, udp_rate_mbps: 100.0 };
        let mut calls = 0;
        let report = execute_suite(
            tier,
            &options,
            &mut |path, kind, direction, rate| {
                calls += 1;
                if path == Path::Direct
                    && kind == TestKind::UdpLossJitter
                    && direction == Direction::Upload
                {
                    return Err("server busy".to_string());
                }
                match kind {
                    TestKind::TcpThroughput => Ok(format!(
                        r#"{{"end":{{"sum_received":{{"bits_per_second":{}}}}}}}"#,
                        rate * 1_000_000.0
                    )),
                    TestKind::UdpLossJitter => {
                        Ok(r#"{"end":{"sum":{"jitter_ms":1.0,"lost_percent":0.0,"packets":100}}}"#.to_string())
                    }
                }
            },
            &mut |_| {},
        );
        assert_eq!(calls, 8);
        assert_eq!(report.direct[&Metric::UploadLoss], Err("server busy".to_string()));
        assert_eq!(report.direct[&Metric::UploadJitter], Err("server busy".to_string()));
        assert!(report.direct[&Metric::DownloadLoss].is_ok());
        assert!(report.llg[&Metric::UploadLoss].is_ok());
        assert!(report.llg[&Metric::UploadTcp].is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn timeout_kills_child_and_reports_timeout() {
        let start = std::time::Instant::now();
        let err = run_iperf3(
            std::path::Path::new("/bin/sleep"),
            &["5".to_string()],
            std::time::Duration::from_millis(100),
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap_err();
        assert!(err.contains("timed out"), "error was: {err}");
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
    }

    #[cfg(unix)]
    #[test]
    fn cancel_kills_child_quickly() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_thread = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            cancel_thread.store(true, Ordering::Relaxed);
        });
        let start = std::time::Instant::now();
        let err = run_iperf3(
            std::path::Path::new("/bin/sleep"),
            &["5".to_string()],
            std::time::Duration::from_secs(5),
            &cancel,
        )
        .unwrap_err();
        assert_eq!(err, "Benchmark canceled.");
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn run_comparison_reports_missing_config_and_dependency() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = crate::assets::Layout::new(tmp.path().join("home"));
        let manifest = crate::manifest::Manifest {
            schema: 1,
            components: std::collections::BTreeMap::new(),
        };
        let options = BenchmarkOptions { duration_secs: 5, udp_rate_mbps: 10.0 };
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let err = run_comparison(
            &layout,
            &manifest,
            Tier { client: 0, server: 1 },
            &options,
            &cancel,
            &mut |_| {},
        )
        .err()
        .unwrap();
        assert!(err.to_lowercase().contains("config"), "error was: {err}");

        std::fs::create_dir_all(&layout.config_dir).unwrap();
        std::fs::write(
            layout.wireguard_conf(),
            "[Interface]\nPrivateKey = priv\nAddress = 10.6.0.2/32\n[Peer]\nPublicKey = pub\nEndpoint = 203.0.113.10:33820\n",
        )
        .unwrap();
        let err = run_comparison(
            &layout,
            &manifest,
            Tier { client: 0, server: 1 },
            &options,
            &cancel,
            &mut |_| {},
        )
        .err()
        .unwrap();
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
