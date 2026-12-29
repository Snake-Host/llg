# Live Per-App Traffic Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add a Traffic tab that shows live per-app upload/download speeds before FEC, estimated after FEC using the measured tunnel-wide ratio, and exact LLG tunnel totals.

**Architecture:** `sing-box` exposes a loopback-only Clash API for exact per-process connection byte deltas; `speederv2 --report 1` exposes cumulative original/FEC byte counters. A background collector in the LLG supervisor combines both into in-memory snapshot rates, and the egui window is split into Config, Applications, and Traffic tabs.

**Tech Stack:** Rust 2021, existing `serde_json`, `ureq`, `tracing`, and `getrandom` (already locked) in the Rust client; existing `sing-box` 1.14.11 and `speederv2` 20261202.0 binaries; egui/eframe.

**Spec:** [docs/superpowers/specs/2026-12-29-per-app-traffic-design.md](../specs/2026-12-29-per-app-traffic-design.md)

## Global Constraints

- Three GUI tabs in this order: **Config** (default), **Applications**, **Traffic**. The Add application dialog and shared status message/error/spinner stay outside per-tab content.
- Per-app before FEC is exact app payload from `sing-box`; per-app after FEC is `app_before * (tunnel_after / tunnel_before)` per direction and is visibly marked estimated; LLG total uses exact `speederv2` original/FEC counters.
- If tunnel before rate is zero, per-app after values are absent (`None`/`—`), never zero-filled or NaN.
- Rates use actual elapsed time between readings, not nominal intervals. Clash polling is 500 ms, `speederv2` report period is 1 s, GUI refresh is about 1 s, stale threshold is 3 s.
- Clash API binds `127.0.0.1` on a per-run ephemeral port with a random bearer secret; secret is redacted and never logged. Per-app stats stay in memory only.
- `speederv2` receives `--report 1` and `--disable-color`. Measurement failures are non-fatal and never block engine start/stop/health.
- Rate formatting: `<1024` as integer `B/s`, `<1024²` as one-decimal `KiB/s`, otherwise two-decimal `MiB/s`. Missing estimated value displays `—`.
- Use existing project patterns and crates only; adding direct `getrandom = "0.4"` (already in `rust/Cargo.lock`) is allowed.

## Review Focus

- Malformed/ANSI `speederv2` report lines or counter resets must be ignored/rebaselined, never producing negative or absurd rates (Task 1).
- Process paths with Windows verbatim/case differences, an optional ` (user)` suffix, or an empty/unmatched path must map to the right app or **Other routed** (Task 2).
- Connections closing between polls or per-connection counters moving backwards must not underflow, panic, or emit negative rates (Task 2).
- An unreachable/malformed/stalled Clash API or missing report must transition Measuring → Unavailable → Live without affecting engine health, and collector stop must be bounded (Tasks 3 and 4).
- Zero tunnel-before rate or missing ratios must leave app after-FEC values absent, and rate formatting must hold at 1024 boundaries (Tasks 3 and 5).

---

### Task 1: `speederv2` report parser and rate meter

**Files:**
- Create: `rust/src/traffic/speederv2.rs`
- Create: `rust/src/traffic.rs` (initially just `mod speederv2;`)
- Modify: `rust/src/main.rs` (add `mod traffic;` beside `mod tiers;`)

**Interfaces:**
- Consumes: nothing.
- Produces:
  - `Speederv2Counters { upload_before_bytes: u64, upload_after_bytes: u64, download_before_bytes: u64, download_after_bytes: u64 }`
  - `Speederv2Rates { upload_before: f64, upload_after: f64, download_before: f64, download_after: f64 }`
  - `Speederv2Reading { rates: Speederv2Rates, observed_at: Instant }`
  - `parse_report(line: &str) -> Option<Speederv2Counters>`
  - `Speederv2Meter::{new() -> Self, observe(&mut self, counters: Speederv2Counters, now: Instant), current(&self) -> Option<Speederv2Reading>}`

- [ ] **Step 1: Write the failing tests** in `rust/src/traffic/speederv2.rs`.

```rust
#[test]
fn parses_plain_and_colored_report_lines() {
    let line = "2026-12-29 [report]client-->server:(original:10 pkt;1000 byte) (fec:20 pkt,5000 byte)  server-->client:(original:30 pkt;3000 byte) (fec:40 pkt,15000 byte)";
    let expected = Speederv2Counters {
        upload_before_bytes: 1000,
        upload_after_bytes: 5000,
        download_before_bytes: 3000,
        download_after_bytes: 15000,
    };
    assert_eq!(parse_report(line), Some(expected));
    assert_eq!(parse_report(&format!("\x1b[32m{line}\x1b[0m")), Some(expected));
    assert_eq!(parse_report("not a report"), None);
    assert_eq!(parse_report("[report]client-->server:(original:x pkt;1 byte) (fec:1 pkt,1 byte)"), None);
}

#[test]
fn meter_uses_elapsed_time_and_resets_on_counter_decrease() {
    let t0 = Instant::now();
    let mut meter = Speederv2Meter::new();
    let c = |ub: u64, ua: u64, db: u64, da: u64| Speederv2Counters {
        upload_before_bytes: ub, upload_after_bytes: ua,
        download_before_bytes: db, download_after_bytes: da,
    };
    meter.observe(c(0, 0, 0, 0), t0);
    assert!(meter.current().is_none());
    meter.observe(c(1000, 5000, 3000, 15000), t0 + Duration::from_secs(2));
    let reading = meter.current().unwrap();
    assert_eq!(reading.observed_at, t0 + Duration::from_secs(2));
    assert_eq!(reading.rates.upload_before, 500.0);
    assert_eq!(reading.rates.upload_after, 2500.0);
    assert_eq!(reading.rates.download_before, 1500.0);
    assert_eq!(reading.rates.download_after, 7500.0);
    meter.observe(c(10, 10, 10, 10), t0 + Duration::from_secs(3));
    assert!(meter.current().is_none());
    meter.observe(c(1010, 5010, 3010, 15010), t0 + Duration::from_secs(4));
    assert_eq!(meter.current().unwrap().rates.upload_before, 1000.0);
}
```

- [ ] **Step 2: Run the tests to verify they fail.**

Run from `rust/`: `cargo test traffic::speederv2 --locked`
Expected: FAIL because the module/types/functions do not exist.

- [ ] **Step 3: Implement the parser and meter.** Strip ANSI escape sequences before finding `[report]`; parse the four byte counts in report order (client→server original, client→server fec, server→client original, server→client fec). Map them to the four `Speederv2Counters` fields. `Speederv2Meter::observe` baselines the first reading, computes `delta / (now - previous_time).as_secs_f64()` on later readings, and if any counter decreases replaces the baseline and sets `current = None`.

- [ ] **Step 4: Run the tests to verify they pass.**

Run from `rust/`: `cargo test traffic::speederv2 --locked`
Expected: PASS.

- [ ] **Step 5: Commit.**

```bash
git add rust/src/main.rs rust/src/traffic.rs rust/src/traffic/speederv2.rs
git commit -m "Add speederv2 report parser and rate meter"
```

---

### Task 2: Clash snapshot parsing, app matching, and connection deltas

**Files:**
- Create: `rust/src/traffic/clash.rs`
- Modify: `rust/src/traffic.rs` (add `mod clash;`)

**Interfaces:**
- Consumes: `crate::settings::{AppMatch, RoutedApp}`.
- Produces:
  - `ClashSnapshot { connections: Vec<ClashConnection> }`, `ClashConnection { id, metadata, upload, download, chains }`, `ClashMetadata { process_path }` (serde maps `processPath`)
  - `DirectionRates { upload: f64, download: f64 }`
  - `ClashReading { rates: Vec<DirectionRates>, observed_at: Instant }` (length `apps.len() + 1`; last entry is Other routed)
  - `parse_snapshot(json: &str) -> Result<ClashSnapshot, String>`
  - `is_llg_connection(&ClashConnection) -> bool`
  - `normalize_process_path(raw: &str, windows: bool) -> String`
  - `match_app_for_platform(process_path: &str, apps: &[RoutedApp], windows: bool) -> Option<usize>`
  - `match_app(process_path: &str, apps: &[RoutedApp]) -> Option<usize>` (uses `cfg!(windows)`)
  - `ClashMeter::{new(app_count: usize) -> Self, observe(&mut self, snapshot: &ClashSnapshot, apps: &[RoutedApp], now: Instant) -> ClashReading}`

- [ ] **Step 1: Write the failing tests** in `rust/src/traffic/clash.rs`.

```rust
#[test]
fn matches_app_paths_with_platform_rules_and_other_fallback() {
    let apps = vec![
        RoutedApp { name: "Firefox".into(), match_kind: AppMatch::ProgramName, value: "firefox".into() },
        RoutedApp { name: "RustDesk".into(), match_kind: AppMatch::ExactPath, value: "/opt/RustDesk/rustdesk".into() },
    ];
    assert_eq!(match_app_for_platform("/usr/lib/firefox/firefox", &apps, false), Some(0));
    assert_eq!(match_app_for_platform("/usr/lib/firefox/firefox (alice)", &apps, false), Some(0));
    assert_eq!(match_app_for_platform("/usr/lib/Firefox/firefox", &apps, false), None);
    assert_eq!(match_app_for_platform("/opt/RustDesk/rustdesk", &apps, false), Some(1));
    assert_eq!(match_app_for_platform("", &apps, false), None);

    let win_apps = vec![
        RoutedApp { name: "Firefox".into(), match_kind: AppMatch::ProgramName, value: "firefox.exe".into() },
        RoutedApp { name: "RustDesk".into(), match_kind: AppMatch::ExactPath, value: r"C:\Program Files\RustDesk\RustDesk.exe".into() },
    ];
    assert_eq!(match_app_for_platform(r"\\?\C:\Program Files\Firefox\FIREFOX.EXE (alice)", &win_apps, true), Some(0));
    assert_eq!(match_app_for_platform(r"c:\program files\rustdesk\rustdesk.exe", &win_apps, true), Some(1));
}

#[test]
fn connection_deltas_ignore_direct_chains_and_track_other_bucket() {
    let apps = vec![
        RoutedApp { name: "Firefox".into(), match_kind: AppMatch::ProgramName, value: "firefox".into() },
        RoutedApp { name: "CS2".into(), match_kind: AppMatch::ProgramName, value: "cs2".into() },
    ];
    let t0 = Instant::now();
    let snap1 = parse_snapshot(r#"{"connections":[
        {"id":"a","metadata":{"processPath":"/usr/bin/firefox"},"upload":100,"download":200,"chains":["llg-wg"]},
        {"id":"d","metadata":{"processPath":"/usr/bin/direct"},"upload":999,"download":999,"chains":["direct"]}
    ]}"#).unwrap();
    let mut meter = ClashMeter::new(apps.len());
    let baseline = meter.observe(&snap1, &apps, t0);
    assert_eq!(baseline.rates, vec![DirectionRates::default(); 3]);

    let snap2 = parse_snapshot(r#"{"connections":[
        {"id":"a","metadata":{"processPath":"/usr/bin/firefox"},"upload":300,"download":700,"chains":["llg-wg"]},
        {"id":"b","metadata":{"processPath":"/opt/unknown"},"upload":50,"download":60,"chains":["llg-wg"]}
    ]}"#).unwrap();
    let reading = meter.observe(&snap2, &apps, t0 + Duration::from_secs(2));
    assert_eq!(reading.rates[0], DirectionRates { upload: 100.0, download: 250.0 });
    assert_eq!(reading.rates[1], DirectionRates::default());
    assert_eq!(reading.rates[2], DirectionRates { upload: 25.0, download: 30.0 });

    let snap3 = parse_snapshot(r#"{"connections":[
        {"id":"a","metadata":{"processPath":"/usr/bin/firefox"},"upload":10,"download":20,"chains":["llg-wg"]}
    ]}"#).unwrap();
    let reset = meter.observe(&snap3, &apps, t0 + Duration::from_secs(3));
    assert_eq!(reset.rates[0], DirectionRates::default());
}
```

Also assert `parse_snapshot(r#"{"connections":[]}"#).is_ok()` and malformed JSON is `Err`; assert `is_llg_connection` requires exact chain `"llg-wg"`.

- [ ] **Step 2: Run the tests to verify they fail.**

Run from `rust/`: `cargo test traffic::clash --locked`
Expected: FAIL because the clash module/types do not exist.

- [ ] **Step 3: Implement parsing, normalization/matching, and `ClashMeter`.** Normalize paths by trimming, stripping an optional trailing ` (<user>)` suffix, stripping `\\?\` on Windows, normalizing separators to `\` and lowercasing on Windows; keep case/separators on Linux. `ProgramName` compares the basename; `ExactPath` compares the whole normalized path; first configured match wins. The meter keeps last cumulative upload/download per active routed connection ID, adds `saturating_sub` deltas to the matched bucket (last bucket for Other routed), removes vanished IDs, and divides cumulative-bucket deltas by actual elapsed time (first observe returns zero rates).

- [ ] **Step 4: Run the tests to verify they pass.**

Run from `rust/`: `cargo test traffic::clash --locked`
Expected: PASS.

- [ ] **Step 5: Commit.**

```bash
git add rust/src/traffic.rs rust/src/traffic/clash.rs
git commit -m "Add Clash connection parsing and app traffic matching"
```

---

### Task 3: Traffic snapshot estimation, collector, and HTTP polling

**Files:**
- Modify: `rust/Cargo.toml` (add `getrandom = "0.4"`)
- Modify: `rust/Cargo.lock` (updated by Cargo)
- Modify: `rust/src/traffic.rs` (replace stub with public model, estimator, poller, monitor; keep `mod clash; mod speederv2;`)

**Interfaces:**
- Consumes: Task 1 `Speederv2Meter`/`Speederv2Reading`, Task 2 `ClashMeter`/`ClashReading`/`ClashSnapshot`/`DirectionRates`, `crate::settings::RoutedApp`.
- Produces:
  - `TRAFFIC_STALE_AFTER: Duration = 3s`, `CLASH_POLL_INTERVAL: Duration = 500ms`, `MAX_CLASH_RESPONSE_BYTES: u64 = 4 MiB`
  - `TrafficConfig { address: String, secret: String }`
  - `allocate_traffic_config() -> Result<TrafficConfig, String>`
  - `TrafficStatus { Measuring, Live, Unavailable }`
  - `TrafficRates { upload_before: f64, upload_after: Option<f64>, download_before: f64, download_after: Option<f64> }`
  - `TrafficAppRow { name: String, rates: TrafficRates }`
  - `TunnelRates { upload_before, upload_after, download_before, download_after: f64 }`
  - `TrafficSnapshot { status: TrafficStatus, apps: Vec<TrafficAppRow>, other: TrafficRates, total: TunnelRates }`
  - `traffic_status(started: Instant, now: Instant, clash_seen: Option<Instant>, speed_seen: Option<Instant>, stale_after: Duration) -> TrafficStatus`
  - `estimate_snapshot(apps: &[RoutedApp], clash: &ClashReading, speed: &Speederv2Reading) -> TrafficSnapshot`
  - `status_snapshot(apps: &[RoutedApp], status: TrafficStatus) -> TrafficSnapshot` (private helper)
  - `fetch_clash_snapshot(config: &TrafficConfig) -> Result<ClashSnapshot, String>`
  - `TrafficMonitor::{new(config: TrafficConfig, apps: Vec<RoutedApp>) -> Self, start(&self), observe_speederv2_line(&self, line: &str), snapshot(&self) -> Option<TrafficSnapshot>, stop(&self)}` (also `Drop` calls stop)

- [ ] **Step 1: Write the failing tests** in `rust/src/traffic.rs`.

```rust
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
```

Also write tests:
- `allocate_traffic_config_is_loopback_with_hex_secret`: address starts `127.0.0.1:`, port parses >0, secret length 32 and all lowercase hex.
- `fetch_clash_snapshot_sends_bearer_and_parses`: bind `TcpListener` on `127.0.0.1:0`, respond once with `{"connections":[]}` and `Content-Length`, assert request contains `Authorization: Bearer test-secret` (case-insensitive), assert parsed snapshot is empty; then a separate test checks a closed port or malformed body returns `Err`.
- `monitor_starts_measuring_and_stops_quickly`: `TrafficMonitor::new` snapshot is `Measuring`; `start()` then `stop()` completes in under 2 seconds.

- [ ] **Step 2: Run the tests to verify they fail.**

Run from `rust/`: `cargo test traffic:: --locked`
Expected: FAIL because the traffic model/collector is not implemented.

- [ ] **Step 3: Add `getrandom = "0.4"` to `rust/Cargo.toml`.** Run `cargo check` once to update `rust/Cargo.lock`, then implement `traffic.rs`.

Implementation constraints:
- `allocate_traffic_config`: bind `TcpListener` on `127.0.0.1:0`, take the port, drop listener, fill 16 bytes with `getrandom::fill`, hex-encode to 32 lowercase chars. Do not include the secret in error strings.
- `fetch_clash_snapshot`: build a `ureq` agent with `.timeout_global(Some(Duration::from_millis(500)))` and `.proxy(None)`, GET `http://{address}/connections` with `Authorization: Bearer {secret}`, read body with the existing `.body_mut().with_config().limit(...)` pattern up to `MAX_CLASH_RESPONSE_BYTES`, parse with `clash::parse_snapshot`.
- `TrafficMonitor::new`: initialize latest snapshot to `status_snapshot(&apps, TrafficStatus::Measuring)` so the GUI has a state immediately. `start` spawns the collector at most once; the thread loops while stop is false: fetch/parse/observe Clash, read `Speederv2Meter::current()`, compute `traffic_status(started, now, clash_seen, speed_seen, TRAFFIC_STALE_AFTER)`, publish `estimate_snapshot` when Live or a status-only snapshot (app rows with zero rates, default total) otherwise; sleep interruptibly in short slices up to `CLASH_POLL_INTERVAL`. Log poll errors at most every 10 seconds via `tracing::debug!` without secrets. `stop` sets stop, joins any handle, and is safe to call repeatedly; Drop calls stop.
- `observe_speederv2_line` parses lines with `speederv2::parse_report` and calls `Speederv2Meter::observe` with `Instant::now()`.

- [ ] **Step 4: Run the tests to verify they pass.**

Run from `rust/`: `cargo test traffic:: --locked`
Expected: PASS (and `Cargo.lock` records `getrandom` in the root package dependencies).

- [ ] **Step 5: Commit.**

```bash
git add rust/Cargo.toml rust/Cargo.lock rust/src/traffic.rs
git commit -m "Add traffic collector and rate snapshots"
```

---

### Task 4: `sing-box` Clash API config and engine lifecycle

**Files:**
- Modify: `rust/src/singbox_config.rs`
- Modify: `rust/src/engine.rs`

**Interfaces:**
- Consumes: Task 3 `TrafficConfig`, `allocate_traffic_config`, `TrafficMonitor`, `TrafficSnapshot`, `TrafficStatus`.
- Produces:
  - `generate_singbox_config(platform, wg, apps, traffic: Option<&TrafficConfig>) -> Result<Value, String>`
  - `write_singbox_config(layout, platform, wg, apps, traffic: Option<&TrafficConfig>) -> Result<PathBuf, String>`
  - `Engine::traffic_snapshot(&self) -> Option<TrafficSnapshot>`
  - `capture_child(child: &mut Child, component: &'static str, layout: Layout, traffic: Option<Arc<TrafficMonitor>>)`

- [ ] **Step 1: Write the failing tests.**

In `rust/src/singbox_config.rs`, update tests to pass a fixture `TrafficConfig { address: "127.0.0.1:19090".into(), secret: "test-secret".into() }` and add:

```rust
#[test]
fn config_enables_loopback_clash_api_and_omits_it_when_disabled() {
    let traffic = TrafficConfig { address: "127.0.0.1:19090".into(), secret: "test-secret".into() };
    let config = generate_singbox_config(RoutingPlatform::LinuxEndpoint, &fixture_wg(), &apps(), Some(&traffic)).unwrap();
    assert_eq!(config["experimental"]["clash_api"]["external_controller"], "127.0.0.1:19090");
    assert_eq!(config["experimental"]["clash_api"]["secret"], "test-secret");
    let disabled = generate_singbox_config(RoutingPlatform::LinuxEndpoint, &fixture_wg(), &apps(), None).unwrap();
    assert!(disabled.get("experimental").is_none());
}
```

In `rust/src/engine.rs`, extend `start_orders_components_and_records_timings` with:

```rust
assert!(speed_call.contains("--report 1"), "{speed_call}");
assert!(speed_call.contains("--disable-color"), "{speed_call}");
let generated: serde_json::Value = serde_json::from_str(
    &fs::read_to_string(layout.platform_dir.join("sing-box.json")).unwrap(),
).unwrap();
let controller = generated["experimental"]["clash_api"]["external_controller"].as_str().unwrap();
assert!(controller.starts_with("127.0.0.1:"), "{controller}");
assert_eq!(engine.traffic_snapshot().unwrap().status, crate::traffic::TrafficStatus::Measuring);
```

After `engine.stop().unwrap()` in that test and in `start_failure_rolls_back_started_components`, assert `engine.traffic_snapshot().is_none()`.

- [ ] **Step 2: Run the tests to verify they fail.**

Run from `rust/`: `cargo test singbox_config engine::tests::start_orders_components_and_records_timings --locked`
Expected: FAIL because signatures and args do not support traffic yet.

- [ ] **Step 3: Implement config and engine integration.**

- In `singbox_config`: when `traffic` is `Some`, add `config["experimental"] = json!({"clash_api": {"external_controller": traffic.address, "secret": traffic.secret}})`; when `None`, leave it absent. Keep file mode `0600`.
- In `speed_startup_args`: append `--report`, `1`, `--disable-color`.
- In `EngineInner`: add `traffic: Option<Arc<TrafficMonitor>>`. During `start`: allocate traffic config (on `Err`, log a redacted warning and continue with `None` so LLG still starts); register a present secret with `logging::register_redaction_secrets`; pass `traffic_config.as_ref()` to `write_singbox_config`; if present create `Arc<TrafficMonitor::new(config, settings.apps.clone())` before spawning `speederv2`; pass `monitor.clone()` only to the `speederv2` `capture_child`; in `capture_child` call `monitor.observe_speederv2_line(&line)` for every read line before logging. Once both children are confirmed alive and runtime state is written, call `monitor.start()` (if any) and store the `Arc` in `inner.traffic`. On start failure/rollback, stale-child cleanup, `stop`, and `Drop` via stop, take and call `stop()` on the monitor; clear `inner.traffic`. `Engine::traffic_snapshot()` locks `inner` and returns `inner.traffic.as_ref()?.snapshot()`.
- Do not make traffic monitor failures affect `health()` or `start()` success.

- [ ] **Step 4: Run the tests to verify they pass.**

Run from `rust/`: `cargo test singbox_config engine --locked`
Expected: PASS.

- [ ] **Step 5: Commit.**

```bash
git add rust/src/singbox_config.rs rust/src/engine.rs
git commit -m "Wire traffic measurement into sing-box config and engine"
```

---

### Task 5: Three-tab GUI and Traffic tab

**Files:**
- Modify: `rust/src/gui.rs`

**Interfaces:**
- Consumes: Task 3 `TrafficSnapshot`, `TrafficStatus`, `TunnelRates`; Task 4 `Engine::traffic_snapshot()`.
- Produces (private to `gui.rs`): `enum Tab { Config, Applications, Traffic }`, `format_rate(f64) -> String`, `format_optional_rate(Option<f64>) -> String`, `should_poll_traffic(Option<Instant>, Instant) -> bool`, tab rendering helpers.

- [ ] **Step 1: Write the failing tests** in `rust/src/gui.rs`.

```rust
#[test]
fn formats_traffic_rates_and_missing_values() {
    assert_eq!(format_rate(0.0), "0 B/s");
    assert_eq!(format_rate(-5.0), "0 B/s");
    assert_eq!(format_rate(1023.0), "1023 B/s");
    assert_eq!(format_rate(1024.0), "1.0 KiB/s");
    assert_eq!(format_rate(1536.0), "1.5 KiB/s");
    assert_eq!(format_rate(1024.0 * 1024.0), "1.00 MiB/s");
    assert_eq!(format_rate(1.5 * 1024.0 * 1024.0), "1.50 MiB/s");
    assert_eq!(format_optional_rate(None), "—");
    assert_eq!(format_optional_rate(Some(0.0)), "0 B/s");
}

#[test]
fn traffic_poll_is_throttled_to_one_second() {
    let now = Instant::now();
    assert!(should_poll_traffic(None, now));
    assert!(!should_poll_traffic(Some(now), now + Duration::from_millis(500)));
    assert!(should_poll_traffic(Some(now), now + Duration::from_millis(1000)));
}
```

In the existing `app_refresh_loads_settings_and_config`, assert `app.active_tab == Tab::Config` and `app.traffic.is_none()`.

- [ ] **Step 2: Run the tests to verify they fail.**

Run from `rust/`: `cargo test gui::tests --locked`
Expected: FAIL because the tab state/helpers do not exist.

- [ ] **Step 3: Implement the GUI changes.**

- Add `Tab` enum and `LlgApp` fields `active_tab: Tab` (default Config), `traffic: Option<TrafficSnapshot>`, `last_traffic_check: Option<Instant>`. Add `TRAFFIC_POLL_INTERVAL = 1s`.
- `poll_traffic` runs before drawing: when not running clear `traffic` and `last_traffic_check`; otherwise throttle by `should_poll_traffic` and read `self.engine.traffic_snapshot()`. Clear/reset traffic in `refresh()`/`apply_engine_status()` on running-state transitions; reset last check when starting.
- Replace the single central scroll body with a top `ui.horizontal` tab bar (`Config`, `Applications`, `Traffic` via `selectable_value`) and a `match` that renders only the selected tab:
  - Config: existing Dependencies, WireGuard, Routing tier, LLG start/stop groups, and bottom actions (Reset, diagnostics, Open logs).
  - Applications: existing routed app list, Remove, Add application..., hints.
  - Traffic: Traffic group table/notes.
- Render shared message, error, and busy spinner after the matched tab content (still inside the scroll area, outside tab-specific groups). Keep `show_add_dialog` and reset confirmation windows outside tab content as they are.
- Traffic tab: if stopped show `Start LLG to see live traffic.`; if running and snapshot is None show `Traffic measurement unavailable.`; if `Measuring` show `Measuring traffic...`; if `Unavailable` show `Traffic measurement unavailable. LLG is still running.`; if `Live`, render an `egui::Grid` with columns Application / Up before / Up after* / Down before / Down after*, rows from `snapshot.apps`, then `Other routed` from `snapshot.other`, then `LLG total` from `snapshot.total`. Always show the notes: `* After FEC per app is estimated from the measured LLG tunnel ratio.` and `App rows count app payload; LLG total includes tunnel overhead.` Use `format_optional_rate` for app/other after values and `format_rate` for before values and total.
- `format_rate`: clamp non-finite/negative to 0; thresholds at exact 1024 and 1024².

- [ ] **Step 4: Run the tests to verify they pass.**

Run from `rust/`: `cargo test gui::tests --locked`
Expected: PASS.

- [ ] **Step 5: Commit.**

```bash
git add rust/src/gui.rs
git commit -m "Split GUI into Config, Applications, and Traffic tabs"
```

---

### Task 6: Documentation and final verification

**Files:**
- Modify: `README.md`
- Modify: `docs/how-it-works.md`
- Modify: `docs/linux-client.md`
- Modify: `docs/windows-client.md`
- Modify: `docs/building.md` (test-suite coverage sentence only)

- [ ] **Step 1: Update documentation.**

- README **What it does**: add a bullet describing the three GUI tabs and the Traffic tab (live per-app before FEC, estimated after FEC, exact LLG total).
- `docs/how-it-works.md`: add a **Live traffic view** section explaining the loopback `sing-box` Clash API, `speederv2 --report`, exact per-app before-FEC vs estimated after-FEC via measured tunnel ratio, exact total overhead difference, short-connection caveat, and in-memory-only stats.
- `docs/linux-client.md` and `docs/windows-client.md`: update setup/GUI wording for the **Config**, **Applications**, and **Traffic** tabs; change Applications "section" wording to tab; add a Traffic tab paragraph covering the table, estimate note, stopped/measuring/unavailable states, and that stats stay local/in-memory.
- `docs/building.md`: mention traffic report/collector tests in the test-suite sentence.

- [ ] **Step 2: Run the full verification.**

From `rust/`:

```bash
cargo test --locked
cargo build --release --locked
```

Expected: all tests pass and the release build succeeds. If `cargo-xwin` and the Windows target are available, also run `cargo xwin check --tests --locked --target x86_64-pc-windows-msvc`; otherwise note that Windows compilation was not run locally.

- [ ] **Step 3: Commit documentation.**

```bash
git add README.md docs/how-it-works.md docs/linux-client.md docs/windows-client.md docs/building.md
git commit -m "Document live traffic tabs and FEC measurements"
```
