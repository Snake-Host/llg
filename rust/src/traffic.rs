//! Live per-app traffic model, estimation, HTTP polling, and collector.
//!
//! `sing-box` exposes a loopback-only Clash API with per-connection byte
//! counters, and `speederv2 --report 1` emits cumulative original/FEC byte
//! counters. This module combines both into in-memory rate snapshots that the
//! GUI can read without touching either source directly.

// TODO(Task 4): the engine consumes this module; until then the whole module is
// staged dead code from the binary's perspective. Remove once wired in.
#![allow(dead_code)]

mod clash;
mod speederv2;

use crate::settings::RoutedApp;
use clash::{ClashMeter, ClashReading, ClashSnapshot};
use speederv2::{Speederv2Meter, Speederv2Reading};
use std::io::Read;
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// A source is considered stale and traffic measurement unavailable once this
/// long has elapsed since its last reading.
pub(crate) const TRAFFIC_STALE_AFTER: Duration = Duration::from_secs(3);
/// How often the collector polls the Clash API.
pub(crate) const CLASH_POLL_INTERVAL: Duration = Duration::from_millis(500);
/// Upper bound on the Clash API response body we will read.
pub(crate) const MAX_CLASH_RESPONSE_BYTES: u64 = 4 * 1024 * 1024;

/// Loopback address and bearer secret for the ephemeral Clash API.
#[derive(Debug, Clone)]
pub(crate) struct TrafficConfig {
    pub(crate) address: String,
    pub(crate) secret: String,
}

/// Availability of live traffic measurement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrafficStatus {
    /// Sources are still warming up (less than `TRAFFIC_STALE_AFTER` since start).
    Measuring,
    /// Both sources have produced a reading recently.
    Live,
    /// At least one source is missing or stale.
    Unavailable,
}

/// Upload/download rates for a single app, before FEC (exact) and after FEC
/// (estimated from the measured tunnel-wide ratio; absent when no ratio exists).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct TrafficRates {
    pub(crate) upload_before: f64,
    pub(crate) upload_after: Option<f64>,
    pub(crate) download_before: f64,
    pub(crate) download_after: Option<f64>,
}

/// A named app row in a traffic snapshot.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TrafficAppRow {
    pub(crate) name: String,
    pub(crate) rates: TrafficRates,
}

/// Exact tunnel-wide upload/download before and after FEC from `speederv2`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct TunnelRates {
    pub(crate) upload_before: f64,
    pub(crate) upload_after: f64,
    pub(crate) download_before: f64,
    pub(crate) download_after: f64,
}

/// An immutable in-memory view of live traffic for the GUI.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TrafficSnapshot {
    pub(crate) status: TrafficStatus,
    pub(crate) apps: Vec<TrafficAppRow>,
    pub(crate) other: TrafficRates,
    pub(crate) total: TunnelRates,
}

/// Binds an ephemeral loopback port and generates a random hex bearer secret.
///
/// The port is released immediately: `sing-box` rebinds it with the secret,
/// and the collector polls it once the engine is running.
pub(crate) fn allocate_traffic_config() -> Result<TrafficConfig, String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|err| format!("failed to bind traffic listener: {err}"))?;
    let port = listener
        .local_addr()
        .map_err(|err| format!("failed to read traffic listener port: {err}"))?
        .port();
    drop(listener);

    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|err| format!("failed to generate traffic secret: {err}"))?;
    let secret: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();

    Ok(TrafficConfig {
        address: format!("127.0.0.1:{port}"),
        secret,
    })
}

/// Computes availability from the elapsed time since start and each source's
/// most recent reading.
pub(crate) fn traffic_status(
    started: Instant,
    now: Instant,
    clash_seen: Option<Instant>,
    speed_seen: Option<Instant>,
    stale_after: Duration,
) -> TrafficStatus {
    if now.saturating_duration_since(started) < stale_after {
        return TrafficStatus::Measuring;
    }
    match (clash_seen, speed_seen) {
        (Some(clash), Some(speed))
            if now.saturating_duration_since(clash) <= stale_after
                && now.saturating_duration_since(speed) <= stale_after =>
        {
            TrafficStatus::Live
        }
        _ => TrafficStatus::Unavailable,
    }
}

fn ratio(before: f64, after: f64) -> Option<f64> {
    if before > 0.0 {
        Some(after / before)
    } else {
        None
    }
}

/// Builds a Live snapshot: per-app before rates from the Clash reading, after
/// rates estimated by scaling each app's before rate by the measured
/// tunnel-wide ratio, and exact tunnel totals from `speederv2`.
pub(crate) fn estimate_snapshot(
    apps: &[RoutedApp],
    clash: &ClashReading,
    speed: &Speederv2Reading,
) -> TrafficSnapshot {
    let upload_ratio = ratio(speed.rates.upload_before, speed.rates.upload_after);
    let download_ratio = ratio(speed.rates.download_before, speed.rates.download_after);

    let mut rows = Vec::with_capacity(apps.len());
    for (index, app) in apps.iter().enumerate() {
        let before = clash.rates.get(index).copied().unwrap_or_default();
        rows.push(TrafficAppRow {
            name: app.name.clone(),
            rates: TrafficRates {
                upload_before: before.upload,
                upload_after: upload_ratio.map(|r| before.upload * r),
                download_before: before.download,
                download_after: download_ratio.map(|r| before.download * r),
            },
        });
    }

    let other = clash.rates.get(apps.len()).copied().unwrap_or_default();
    TrafficSnapshot {
        status: TrafficStatus::Live,
        apps: rows,
        other: TrafficRates {
            upload_before: other.upload,
            upload_after: upload_ratio.map(|r| other.upload * r),
            download_before: other.download,
            download_after: download_ratio.map(|r| other.download * r),
        },
        total: TunnelRates {
            upload_before: speed.rates.upload_before,
            upload_after: speed.rates.upload_after,
            download_before: speed.rates.download_before,
            download_after: speed.rates.download_after,
        },
    }
}

/// A status-only snapshot with zeroed rates, used before the sources have
/// produced a live reading or when they are stale.
fn status_snapshot(apps: &[RoutedApp], status: TrafficStatus) -> TrafficSnapshot {
    TrafficSnapshot {
        status,
        apps: apps
            .iter()
            .map(|app| TrafficAppRow {
                name: app.name.clone(),
                rates: TrafficRates::default(),
            })
            .collect(),
        other: TrafficRates::default(),
        total: TunnelRates::default(),
    }
}

/// Fetches and parses the Clash `/connections` snapshot with the bearer secret.
pub(crate) fn fetch_clash_snapshot(config: &TrafficConfig) -> Result<ClashSnapshot, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_millis(500)))
        .proxy(None)
        .build()
        .into();
    let url = format!("http://{}/connections", config.address);
    let mut response = agent
        .get(&url)
        .header("Authorization", &format!("Bearer {}", config.secret))
        .call()
        .map_err(|err| format!("failed to fetch Clash snapshot: {err}"))?;
    let mut reader = response
        .body_mut()
        .with_config()
        .limit(MAX_CLASH_RESPONSE_BYTES)
        .reader();
    let mut text = String::new();
    reader
        .read_to_string(&mut text)
        .map_err(|err| format!("failed to read Clash snapshot: {err}"))?;
    clash::parse_snapshot(&text)
}

/// Background collector that polls the Clash API, folds in `speederv2` report
/// deltas, and publishes immutable snapshots for the GUI.
pub(crate) struct TrafficMonitor {
    config: TrafficConfig,
    apps: Vec<RoutedApp>,
    speed: Arc<Mutex<Speederv2Meter>>,
    latest: Arc<Mutex<Option<TrafficSnapshot>>>,
    started: Instant,
    stop: Arc<AtomicBool>,
    handle: Mutex<Option<JoinHandle<()>>>,
}

impl TrafficMonitor {
    pub(crate) fn new(config: TrafficConfig, apps: Vec<RoutedApp>) -> Self {
        Self {
            latest: Arc::new(Mutex::new(Some(status_snapshot(
                &apps,
                TrafficStatus::Measuring,
            )))),
            config,
            apps,
            speed: Arc::new(Mutex::new(Speederv2Meter::new())),
            started: Instant::now(),
            stop: Arc::new(AtomicBool::new(false)),
            handle: Mutex::new(None),
        }
    }

    /// Spawns the collector thread, at most once.
    pub(crate) fn start(&self) {
        let mut handle = self.handle.lock().unwrap();
        if handle.is_some() {
            return;
        }
        let config = self.config.clone();
        let apps = self.apps.clone();
        let speed = Arc::clone(&self.speed);
        let latest = Arc::clone(&self.latest);
        let started = self.started;
        let stop = Arc::clone(&self.stop);
        *handle = Some(std::thread::spawn(move || {
            collect(config, apps, speed, latest, started, stop);
        }));
    }

    /// Feeds a `speederv2` output line into the rate meter.
    pub(crate) fn observe_speederv2_line(&self, line: &str) {
        if let Some(counters) = speederv2::parse_report(line) {
            self.speed.lock().unwrap().observe(counters, Instant::now());
        }
    }

    /// Returns a clone of the latest published snapshot, if any.
    pub(crate) fn snapshot(&self) -> Option<TrafficSnapshot> {
        self.latest.lock().unwrap().clone()
    }

    /// Signals the collector to stop and joins it. Safe to call repeatedly.
    pub(crate) fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        let handle = self.handle.lock().unwrap().take();
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }
}

impl Drop for TrafficMonitor {
    fn drop(&mut self) {
        self.stop();
    }
}

fn collect(
    config: TrafficConfig,
    apps: Vec<RoutedApp>,
    speed: Arc<Mutex<Speederv2Meter>>,
    latest: Arc<Mutex<Option<TrafficSnapshot>>>,
    started: Instant,
    stop: Arc<AtomicBool>,
) {
    let mut clash_meter = ClashMeter::new(apps.len());
    let mut clash_reading: Option<ClashReading> = None;
    let mut clash_seen: Option<Instant> = None;
    let mut next_error_log = Instant::now();

    while !stop.load(Ordering::SeqCst) {
        let now = Instant::now();
        match fetch_clash_snapshot(&config) {
            Ok(snapshot) => {
                clash_reading = Some(clash_meter.observe(&snapshot, &apps, now));
                clash_seen = Some(now);
            }
            Err(err) => {
                if now >= next_error_log {
                    tracing::debug!("clash snapshot poll failed: {err}");
                    next_error_log = now + Duration::from_secs(10);
                }
            }
        }

        let speed_reading = speed.lock().unwrap().current();
        let speed_seen = speed_reading.map(|reading| reading.observed_at);
        let status = traffic_status(started, now, clash_seen, speed_seen, TRAFFIC_STALE_AFTER);

        let snapshot = match (status, &clash_reading, &speed_reading) {
            (TrafficStatus::Live, Some(clash), Some(speed)) => {
                estimate_snapshot(&apps, clash, speed)
            }
            (status, _, _) => status_snapshot(&apps, status),
        };
        *latest.lock().unwrap() = Some(snapshot);

        let deadline = now + CLASH_POLL_INTERVAL;
        while Instant::now() < deadline && !stop.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::clash::{ClashReading, DirectionRates};
    use super::speederv2::{Speederv2Rates, Speederv2Reading};
    use super::*;
    use crate::settings::{AppMatch, RoutedApp};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::{Duration, Instant};

    fn app(name: &str) -> RoutedApp {
        RoutedApp {
            name: name.into(),
            match_kind: AppMatch::ProgramName,
            value: name.to_lowercase().into(),
        }
    }

    #[test]
    fn status_waits_three_seconds_then_recovers() {
        let t0 = Instant::now();
        let stale = Duration::from_secs(3);
        assert_eq!(traffic_status(t0, t0 + Duration::from_secs(1), None, None, stale), TrafficStatus::Measuring);
        assert_eq!(traffic_status(t0, t0 + Duration::from_secs(3), None, None, stale), TrafficStatus::Unavailable);
        let seen = t0 + Duration::from_secs(2);
        assert_eq!(traffic_status(t0, t0 + Duration::from_secs(4), Some(seen), Some(seen), stale), TrafficStatus::Live);
        assert_eq!(traffic_status(t0, t0 + Duration::from_secs(5), Some(seen + Duration::from_secs(2)), Some(seen), stale), TrafficStatus::Live);
        assert_eq!(traffic_status(t0, t0 + Duration::from_secs(6), Some(seen), Some(seen), stale), TrafficStatus::Unavailable);
    }

    #[test]
    fn estimate_scales_apps_by_measured_ratio_and_keeps_total_exact() {
        let apps = vec![
            RoutedApp { name: "Firefox".into(), match_kind: AppMatch::ProgramName, value: "firefox".into() },
            RoutedApp { name: "CS2".into(), match_kind: AppMatch::ProgramName, value: "cs2".into() },
        ];
        let now = Instant::now();
        let clash = ClashReading {
            rates: vec![
                DirectionRates { upload: 1000.0, download: 2000.0 },
                DirectionRates::default(),
                DirectionRates::default(),
            ],
            observed_at: now,
        };
        let speed = Speederv2Reading {
            rates: Speederv2Rates { upload_before: 2000.0, upload_after: 10000.0, download_before: 4000.0, download_after: 20000.0 },
            observed_at: now,
        };
        let snap = estimate_snapshot(&apps, &clash, &speed);
        assert_eq!(snap.status, TrafficStatus::Live);
        assert_eq!(snap.apps.len(), 2);
        assert_eq!(snap.apps[0].rates.upload_after, Some(5000.0));
        assert_eq!(snap.apps[0].rates.download_after, Some(10000.0));
        assert_eq!(snap.apps[1].rates.upload_after, Some(0.0));
        assert_eq!(snap.total, TunnelRates { upload_before: 2000.0, upload_after: 10000.0, download_before: 4000.0, download_after: 20000.0 });

        let no_speed = Speederv2Reading { rates: Speederv2Rates::default(), observed_at: now };
        let unavailable = estimate_snapshot(&apps, &clash, &no_speed);
        assert_eq!(unavailable.apps[0].rates.upload_after, None);
        assert_eq!(unavailable.apps[0].rates.download_after, None);
    }

    #[test]
    fn allocate_traffic_config_is_loopback_with_hex_secret() {
        let config = allocate_traffic_config().unwrap();
        assert!(config.address.starts_with("127.0.0.1:"), "address was {}", config.address);
        let port: u16 = config.address.trim_start_matches("127.0.0.1:").parse().unwrap();
        assert!(port > 0);
        assert_eq!(config.secret.len(), 32, "secret was {}", config.secret);
        assert!(
            config
                .secret
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "secret was not lowercase hex: {}",
            config.secret
        );
    }

    fn serve_json_once(body: &'static [u8]) -> (String, JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("127.0.0.1:{}", listener.local_addr().unwrap().port());
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 1024];
            loop {
                let n = stream.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..n]);
                if request.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
            stream.write_all(body).unwrap();
            stream.flush().unwrap();
            String::from_utf8_lossy(&request).to_string()
        });
        (address, handle)
    }

    #[test]
    fn fetch_clash_snapshot_sends_bearer_and_parses() {
        let (address, handle) = serve_json_once(br#"{"connections":[]}"#);
        let config = TrafficConfig { address, secret: "test-secret".into() };
        let snapshot = fetch_clash_snapshot(&config).unwrap();
        assert!(snapshot.connections.is_empty());
        let request = handle.join().unwrap();
        assert!(
            request.to_lowercase().contains("authorization: bearer test-secret"),
            "request was: {request}"
        );
    }

    #[test]
    fn fetch_clash_snapshot_rejects_unreachable_and_malformed() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("127.0.0.1:{}", listener.local_addr().unwrap().port());
        drop(listener);
        let config = TrafficConfig { address, secret: "s".into() };
        assert!(fetch_clash_snapshot(&config).is_err());

        let (address, handle) = serve_json_once(b"{not json");
        let config = TrafficConfig { address, secret: "s".into() };
        assert!(fetch_clash_snapshot(&config).is_err());
        handle.join().unwrap();
    }

    #[test]
    fn monitor_starts_measuring_and_stops_quickly() {
        let config = TrafficConfig { address: "127.0.0.1:1".into(), secret: "s".into() };
        let monitor = TrafficMonitor::new(config, vec![app("Firefox")]);
        assert_eq!(monitor.snapshot().unwrap().status, TrafficStatus::Measuring);
        let start = Instant::now();
        monitor.start();
        monitor.stop();
        assert!(start.elapsed() < Duration::from_secs(2), "stop took too long");
    }
}
