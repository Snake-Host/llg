use crate::settings::{AppMatch, RoutedApp};
use serde::Deserialize;
use std::collections::HashMap;
use std::time::Instant;

const LLG_CHAIN: &str = "llg-wg";

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ClashSnapshot {
    pub(crate) connections: Vec<ClashConnection>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ClashConnection {
    pub(crate) id: String,
    pub(crate) metadata: ClashMetadata,
    pub(crate) upload: u64,
    pub(crate) download: u64,
    pub(crate) chains: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct ClashMetadata {
    #[serde(rename = "processPath", default)]
    pub(crate) process_path: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct DirectionRates {
    pub(crate) upload: f64,
    pub(crate) download: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ClashReading {
    pub(crate) rates: Vec<DirectionRates>,
    pub(crate) observed_at: Instant,
}

pub(crate) fn parse_snapshot(json: &str) -> Result<ClashSnapshot, String> {
    serde_json::from_str(json).map_err(|err| format!("invalid Clash snapshot: {err}"))
}

pub(crate) fn is_llg_connection(connection: &ClashConnection) -> bool {
    connection.chains.iter().any(|chain| chain == LLG_CHAIN)
}

pub(crate) fn normalize_process_path(raw: &str, windows: bool) -> String {
    let mut path = raw.trim();
    if path.ends_with(')') {
        if let Some(index) = path.rfind(" (") {
            path = path[..index].trim_end();
        }
    }
    if windows {
        if let Some(rest) = path.strip_prefix(r"\\?\") {
            path = rest;
        }
        let normalized: String = path
            .chars()
            .map(|ch| if ch == '/' { '\\' } else { ch })
            .collect();
        normalized.to_lowercase()
    } else {
        path.to_string()
    }
}

fn basename(path: &str, windows: bool) -> &str {
    let separator = if windows { '\\' } else { '/' };
    path.rsplit(separator).next().unwrap_or(path)
}

pub(crate) fn match_app_for_platform(
    process_path: &str,
    apps: &[RoutedApp],
    windows: bool,
) -> Option<usize> {
    let path = normalize_process_path(process_path, windows);
    if path.is_empty() {
        return None;
    }
    let process_name = basename(&path, windows);
    for (index, app) in apps.iter().enumerate() {
        let configured = normalize_process_path(&app.value, windows);
        if configured.is_empty() {
            continue;
        }
        let matched = match app.match_kind {
            AppMatch::ProgramName => {
                !process_name.is_empty() && basename(&configured, windows) == process_name
            }
            AppMatch::ExactPath => configured == path,
        };
        if matched {
            return Some(index);
        }
    }
    None
}

// Platform-agnostic entry point; the collector matches per-platform directly
// via `match_app_for_platform`. Kept for future callers.
#[allow(dead_code)]
pub(crate) fn match_app(process_path: &str, apps: &[RoutedApp]) -> Option<usize> {
    match_app_for_platform(process_path, apps, cfg!(windows))
}

#[derive(Debug, Clone, Copy)]
struct ConnectionCounters {
    upload: u64,
    download: u64,
}

pub(crate) struct ClashMeter {
    app_count: usize,
    previous: HashMap<String, ConnectionCounters>,
    last_observed: Option<Instant>,
}

impl ClashMeter {
    pub(crate) fn new(app_count: usize) -> Self {
        Self {
            app_count,
            previous: HashMap::new(),
            last_observed: None,
        }
    }

    pub(crate) fn observe(
        &mut self,
        snapshot: &ClashSnapshot,
        apps: &[RoutedApp],
        now: Instant,
    ) -> ClashReading {
        let elapsed = self
            .last_observed
            .map(|previous_at| now.saturating_duration_since(previous_at).as_secs_f64());
        let mut totals = vec![(0u64, 0u64); self.app_count + 1];
        let mut next_previous = HashMap::with_capacity(snapshot.connections.len());

        for connection in snapshot
            .connections
            .iter()
            .filter(|connection| is_llg_connection(connection))
        {
            let (previous_upload, previous_download) = self
                .previous
                .get(&connection.id)
                .map(|counters| (counters.upload, counters.download))
                .unwrap_or((0, 0));
            let upload_delta = connection.upload.saturating_sub(previous_upload);
            let download_delta = connection.download.saturating_sub(previous_download);
            let bucket = match_app_for_platform(
                &connection.metadata.process_path,
                apps,
                cfg!(windows),
            )
            .filter(|index| *index < self.app_count)
            .unwrap_or(self.app_count);
            totals[bucket].0 = totals[bucket].0.saturating_add(upload_delta);
            totals[bucket].1 = totals[bucket].1.saturating_add(download_delta);
            next_previous.insert(
                connection.id.clone(),
                ConnectionCounters {
                    upload: connection.upload,
                    download: connection.download,
                },
            );
        }

        self.previous = next_previous;
        self.last_observed = Some(now);

        let rates = match elapsed {
            Some(elapsed) if elapsed > 0.0 => totals
                .into_iter()
                .map(|(upload, download)| DirectionRates {
                    upload: upload as f64 / elapsed,
                    download: download as f64 / elapsed,
                })
                .collect(),
            _ => vec![DirectionRates::default(); self.app_count + 1],
        };

        ClashReading {
            rates,
            observed_at: now,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{AppMatch, RoutedApp};
    use std::time::{Duration, Instant};

    fn app(name: &str, match_kind: AppMatch, value: &str) -> RoutedApp {
        RoutedApp {
            name: name.into(),
            match_kind,
            value: value.into(),
        }
    }

    #[test]
    fn matches_app_paths_with_platform_rules_and_other_fallback() {
        let apps = vec![
            app("Firefox", AppMatch::ProgramName, "firefox"),
            app("RustDesk", AppMatch::ExactPath, "/opt/RustDesk/rustdesk"),
        ];
        assert_eq!(match_app_for_platform("/usr/lib/firefox/firefox", &apps, false), Some(0));
        assert_eq!(
            match_app_for_platform("/usr/lib/firefox/firefox (alice)", &apps, false),
            Some(0)
        );
        // ProgramName compares the basename case-sensitively on Linux.
        assert_eq!(match_app_for_platform("/usr/lib/firefox/Firefox", &apps, false), None);
        assert_eq!(match_app_for_platform("/opt/RustDesk/rustdesk", &apps, false), Some(1));
        assert_eq!(match_app_for_platform("/opt/rustdesk/rustdesk", &apps, false), None);
        assert_eq!(match_app_for_platform("", &apps, false), None);

        let win_apps = vec![
            app("Firefox", AppMatch::ProgramName, "firefox.exe"),
            app(
                "RustDesk",
                AppMatch::ExactPath,
                r"C:\Program Files\RustDesk\RustDesk.exe",
            ),
        ];
        assert_eq!(
            match_app_for_platform(
                r"\\?\C:\Program Files\Firefox\FIREFOX.EXE (alice)",
                &win_apps,
                true
            ),
            Some(0)
        );
        assert_eq!(
            match_app_for_platform(r"c:\program files\rustdesk\rustdesk.exe", &win_apps, true),
            Some(1)
        );
    }

    #[test]
    fn connection_deltas_ignore_direct_chains_and_track_other_bucket() {
        let apps = vec![
            app("Firefox", AppMatch::ProgramName, "firefox"),
            app("CS2", AppMatch::ProgramName, "cs2"),
        ];
        let t0 = Instant::now();
        let snap1 = parse_snapshot(
            r#"{"connections":[
            {"id":"a","metadata":{"processPath":"/usr/bin/firefox"},"upload":100,"download":200,"chains":["llg-wg"]},
            {"id":"d","metadata":{"processPath":"/usr/bin/direct"},"upload":999,"download":999,"chains":["direct"]}
        ]}"#,
        )
        .unwrap();
        let mut meter = ClashMeter::new(apps.len());
        let baseline = meter.observe(&snap1, &apps, t0);
        assert_eq!(baseline.rates, vec![DirectionRates::default(); 3]);
        assert_eq!(baseline.observed_at, t0);

        let snap2 = parse_snapshot(
            r#"{"connections":[
            {"id":"a","metadata":{"processPath":"/usr/bin/firefox"},"upload":300,"download":700,"chains":["llg-wg"]},
            {"id":"b","metadata":{"processPath":"/opt/unknown"},"upload":50,"download":60,"chains":["llg-wg"]}
        ]}"#,
        )
        .unwrap();
        let reading = meter.observe(&snap2, &apps, t0 + Duration::from_secs(2));
        assert_eq!(
            reading.rates[0],
            DirectionRates {
                upload: 100.0,
                download: 250.0
            }
        );
        assert_eq!(reading.rates[1], DirectionRates::default());
        assert_eq!(
            reading.rates[2],
            DirectionRates {
                upload: 25.0,
                download: 30.0
            }
        );

        let snap3 = parse_snapshot(
            r#"{"connections":[
            {"id":"a","metadata":{"processPath":"/usr/bin/firefox"},"upload":10,"download":20,"chains":["llg-wg"]}
        ]}"#,
        )
        .unwrap();
        let reset = meter.observe(&snap3, &apps, t0 + Duration::from_secs(3));
        assert_eq!(reset.rates[0], DirectionRates::default());

        // b vanished in snap3, so if it reappears its cumulative counters start
        // fresh instead of carrying the old baseline.
        let snap4 = parse_snapshot(
            r#"{"connections":[
            {"id":"a","metadata":{"processPath":"/usr/bin/firefox"},"upload":10,"download":20,"chains":["llg-wg"]},
            {"id":"b","metadata":{"processPath":"/opt/unknown"},"upload":80,"download":100,"chains":["llg-wg"]}
        ]}"#,
        )
        .unwrap();
        let reappeared = meter.observe(&snap4, &apps, t0 + Duration::from_secs(4));
        assert_eq!(reappeared.rates[0], DirectionRates::default());
        assert_eq!(
            reappeared.rates[2],
            DirectionRates {
                upload: 80.0,
                download: 100.0
            }
        );
    }

    #[test]
    fn parses_empty_and_rejects_malformed_snapshots() {
        let empty = parse_snapshot(r#"{"connections":[]}"#).unwrap();
        assert!(empty.connections.is_empty());
        assert!(parse_snapshot("{not json").is_err());
        assert!(parse_snapshot(r#"{"connections":[]"#).is_err());
    }

    #[test]
    fn llg_connection_requires_exact_chain_name() {
        let conn = |chains: &[&str]| ClashConnection {
            id: "x".into(),
            metadata: ClashMetadata {
                process_path: "/usr/bin/firefox".into(),
            },
            upload: 0,
            download: 0,
            chains: chains.iter().map(|chain| chain.to_string()).collect(),
        };
        assert!(is_llg_connection(&conn(&["llg-wg"])));
        assert!(is_llg_connection(&conn(&["direct", "llg-wg"])));
        assert!(!is_llg_connection(&conn(&["direct"])));
        assert!(!is_llg_connection(&conn(&["llg-wg-extra"])));
        assert!(!is_llg_connection(&conn(&[])));
    }

    #[test]
    fn normalizes_process_paths_per_platform() {
        assert_eq!(
            normalize_process_path("/usr/lib/firefox/firefox (alice)", false),
            "/usr/lib/firefox/firefox"
        );
        assert_eq!(
            normalize_process_path("/usr/lib/Firefox/firefox", false),
            "/usr/lib/Firefox/firefox"
        );
        assert_eq!(
            normalize_process_path(r"  \\?\C:\Program Files\Firefox\FIREFOX.EXE (alice) ", true),
            r"c:\program files\firefox\firefox.exe"
        );
        assert_eq!(
            normalize_process_path(r"C:/Program Files/Firefox/Firefox.exe", true),
            r"c:\program files\firefox\firefox.exe"
        );
    }
}
