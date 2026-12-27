# Rust-Native Client Overhaul Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the Throne/PowerShell/SQLite client runtime with one Rust application that owns settings, routing, WireGuard, UDPspeeder, `sing-box`, lifecycle supervision, and local diagnostic logging/export.

**Architecture:** LLG reads a small JSON settings file and generates a `sing-box` TUN config with process rules plus a Linux WireGuard endpoint or Windows kernel-WireGuard direct outbound. A Rust `Engine` supervises `speederv2`, `sing-box`, and the Windows `llg-wg` service; all Windows OS operations use native Win32 APIs, while logging/diagnostics stay local and redacted.

**Tech Stack:** Rust 2021, `eframe`/`egui`, `rfd`, `ureq`, `serde`/`serde_json`, `sha2`, `zip`, `tracing`/`tracing-subscriber`, `ctrlc`, and Windows-only `windows` crate APIs. External runtime binaries remain `sing-box`, `speederv2`, and WireGuard for Windows.

**Spec:** `docs/superpowers/specs/2026-12-27-rust-native-client-overhaul-design.md`

## Global Constraints

- Client runtime/source is Rust only: remove Throne, ThroneCore, Cronet, SQLite/`rusqlite`, PowerShell/CIM, old Throne DB/template/dummy assets, `extra-core`, and dead legacy paths. Do not leave legacy non-Rust files dormant.
- External runtime components are only `sing-box`, `speederv2`, and WireGuard for Windows; all downloads stay HTTPS + SHA-256 verified.
- Windows GUI/run/stop self-elevate via UAC; manifest stays `asInvoker`; `status` is read-only; Linux never escalates and reports TUN/CAP_NET_ADMIN remediation.
- Logs/diagnostics are local-only and redacted: never private/pre-shared keys, config contents, auth tokens, full user-home paths, or endpoint/LAN IPs; no automatic upload.
- Start/stop has bounded waits and logs per-stage timings; target Start-ready in a few seconds with no PowerShell calls.
- The GUI or `llg run` process is the supervisor; closing it stops components. `llg run` stays foreground. `Stop` stops and uninstalls `llg-wg`.
- Existing compatibility kept: `client/config/wireguard.conf` + sidecar discovery, CS2/Firefox defaults, program-name/exact-path app matching, C0..C7 -> `speederv2 -f 1:N`, T0..T7 -> VPS ports 33820..33827, server protocol unchanged.
- VPS server stack lives in `Snake-Host/llg-server`; `rust/build.sh` remains out of scope.
- No GitHub Actions workflow is added.

## Review Focus

1. **Partial start/failure cleanup:** if firewall, speederv2, tunnel, or sing-box fails, previously started components are stopped and errors are actionable (not orphaned).
2. **External stop/process safety:** `llg stop` and orphan cleanup must verify process/service identity and never kill an unrelated process or another LLG_HOME's tunnel.
3. **Secret/log redaction:** keys, config contents, user-home paths, and endpoint/LAN IPs must never appear in logs or diagnostic exports; generated sing-box config stays private (`0600` on Unix).
4. **No PowerShell/shell remnants:** native Windows replacement covers processes, services, firewall, LAN/route, and console; absence of PowerShell/CIM in `rust/src` is verified.
5. **Fast readiness/errors:** Start must not hang for minutes; missing Linux TUN capability, missing config/deps, or child exit produces a clear prompt error and log path.

---

### Task 1: Settings and tier domain model

**Files:**
- Create: `rust/src/settings.rs`
- Create: `rust/src/tiers.rs`
- Modify: `rust/src/main.rs` (add `mod settings; mod tiers;`)

**Interfaces:**
- Consumes: `crate::assets::Layout`
- Produces:
  ```rust
  #[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
  pub struct Tier { pub client: u8, pub server: u8 }
  impl Tier { pub const DEFAULT: Tier = Tier { client: 0, server: 1 }; pub fn validate(&self) -> Result<(), String>; }

  #[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
  #[serde(rename_all = "snake_case")]
  pub enum AppMatch { ProgramName, ExactPath }

  #[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
  pub struct RoutedApp { pub name: String, pub match_kind: AppMatch, pub value: String }

  #[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
  pub struct Settings { pub schema: u32, pub tier: Tier, pub apps: Vec<RoutedApp> }

  pub fn default_settings() -> Settings;
  pub fn settings_path(layout: &Layout) -> PathBuf;
  pub fn load_settings(layout: &Layout) -> Result<Settings, String>;
  pub fn save_settings(layout: &Layout, settings: &Settings) -> Result<(), String>;
  pub fn validate_settings(settings: &Settings) -> Result<(), String>;

  pub fn client_fec(client: u8) -> Option<&'static str>;
  pub fn server_port(server: u8) -> Option<u16>;
  pub fn remote_addr(vps: &str, port: u16) -> String;
  pub fn validate_tier(tier: Tier) -> Result<(), String>;
  ```

- [ ] **Step 1: Write failing tests in `settings.rs` and `tiers.rs`**
  - `default_settings_uses_platform_app_names`: tier `C0/T1`, CS2 + Firefox; names end `.exe` on Windows and are bare names on Unix.
  - `settings_round_trip_and_atomic_save`: save/load equality, no leftover `.tmp-*`; malformed file returns error naming path; missing file returns defaults.
  - `settings_validation_rejects_bad_schema_tier_empty_duplicate`: schema != 1, out-of-range tier, empty name/value, duplicate `(match_kind, value)`.
  - `tiers_map_exact_fec_and_ports`: C0..C7 `1:0,1:1,1:5,1:10,1:20,1:50,1:100,1:200`; T0..T7 ports `33820..33827`; invalid 8 -> None.
  - `remote_addr_brackets_ipv6_and_keeps_ipv4`: `203.0.113.10` -> `203.0.113.10:33825`, `2001:db8::1` -> `[2001:db8::1]:33825`, already bracketed unchanged.
- [ ] **Step 2: Run tests to verify fail**
  Run: `cd rust && cargo test --locked settings tiers` — expected FAIL (missing module/functions).
- [ ] **Step 3: Implement `settings.rs` and `tiers.rs`**
  Path: `layout.config_dir().join("llg-settings.json")`. JSON pretty + newline; write same-directory temp, fsync, `assets::set_file_mode(tmp, false, false)`, `fs::rename` (replaces atomically). Trim/validate app fields, reject duplicate exact values.
- [ ] **Step 4: Run tests to verify pass**
  Run: `cd rust && cargo test --locked settings tiers` — expected PASS.
- [ ] **Step 5: Commit**
  ```bash
  git add rust/src/settings.rs rust/src/tiers.rs rust/src/main.rs
  git commit -m "add Rust settings and tier model"
  ```

---

### Task 2: Generate and validate sing-box TUN configuration

**Files:**
- Create: `rust/src/singbox_config.rs`
- Modify: `rust/src/wgconfig.rs` (add `pub fn render_kernel_config` test coverage if not present)
- Modify: `rust/src/main.rs` (add `mod singbox_config;`)

**Interfaces:**
- Consumes: `WgConfig`, `RoutedApp`, `AppMatch`, `Layout`, `assets::write_if_changed`
- Produces:
  ```rust
  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  pub enum RoutingPlatform { WindowsKernel, LinuxEndpoint }

  pub fn generate_singbox_config(
      platform: RoutingPlatform,
      wg: &WgConfig,
      apps: &[RoutedApp],
  ) -> Result<serde_json::Value, String>;

  pub fn write_singbox_config(
      layout: &Layout,
      platform: RoutingPlatform,
      wg: &WgConfig,
      apps: &[RoutedApp],
  ) -> Result<PathBuf, String>;
  ```
  Output path: `layout.platform_dir.join("sing-box.json")`, written with `assets::write_if_changed(..., true)` (secret mode).

- [ ] **Step 1: Write failing tests in `singbox_config.rs`**
  - `windows_config_uses_llg_wg_bind_and_process_rules`: TUN inbound `tag=tun-in`, `interface_name=llg-tun`, `auto_route=true`, `strict_route=false`; `route.auto_detect_interface=true`, `route.final=direct`; outbounds include `direct` (tag `direct`) and `direct` tag `llg-wg` with `bind_interface=llg-wg`; no `endpoints`; program-name apps produce `process_name` rule to `llg-wg`, exact-path apps produce separate `process_path` rule.
  - `linux_config_uses_wireguard_endpoint_to_speederv2`: `endpoints[0]` type `wireguard`, tag `llg-wg`, address/private_key/mtu from `WgConfig`, peer `address=127.0.0.1`, `port=3333`, `public_key`, optional `pre_shared_key`, `persistent_keepalive_interval`, `allowed_ips=["0.0.0.0/0","::/0"]`; no Windows bind-interface outbound; rules route selected apps to `llg-wg`.
  - `empty_apps_has_no_process_rules`: route rules array empty, final direct.
  - `write_singbox_config_is_private_and_deterministic`: file at platform dir, mode 0600 on Unix, second write identical.
- [ ] **Step 2: Run tests to verify fail**
  Run: `cd rust && cargo test --locked singbox_config` — expected FAIL.
- [ ] **Step 3: Implement `singbox_config.rs`**
  Build JSON with `serde_json::json!`; group app rules by `AppMatch`; include `dns.servers=[{"type":"local","tag":"local"}]` and `route.default_domain_resolver="local"` so TUN DNS works. Validate non-empty wg address/key before returning. Do not include tier (tier affects `speederv2` only).
- [ ] **Step 4: Run tests to verify pass**
  Run: `cd rust && cargo test --locked singbox_config` — expected PASS.
- [ ] **Step 5: Commit**
  ```bash
  git add rust/src/singbox_config.rs rust/src/wgconfig.rs rust/src/main.rs
  git commit -m "generate sing-box TUN and routing configs"
  ```

---

### Task 3: Structured local logging and redaction

**Files:**
- Create: `rust/src/logging.rs`
- Modify: `rust/Cargo.toml` / `rust/Cargo.lock`: add `tracing = "0.1"`, `tracing-subscriber = { version = "0.3", features = ["fmt", "env-filter", "json"] }`
- Modify: `rust/src/main.rs` (add `mod logging;`)

**Interfaces:**
- Consumes: `Layout`
- Produces:
  ```rust
  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  pub enum LogLevel { Error, Warn, Info, Debug, Trace }
  impl LogLevel { pub fn parse(value: &str) -> Option<Self>; }

  pub fn log_dir(layout: &Layout) -> PathBuf; // layout.home.join("logs")
  pub fn init_logging(layout: &Layout, level: LogLevel) -> Result<LoggingGuard, String>;
  pub fn redact_text(text: &str, secrets: &[String], layout: &Layout) -> String;
  pub fn register_redaction_secrets(secrets: &[String]);
  pub fn log_child_line(component: &str, is_stderr: bool, line: &str);

  pub struct LoggingGuard { /* Drop flushes */ }
  pub struct RollingFile { /* testable file writer */ }
  impl RollingFile {
      pub fn new(dir: PathBuf, max_bytes: u64, max_files: usize) -> Result<Self, String>;
      pub fn write_log_line(&mut self, line: &str) -> Result<(), String>;
  }
  ```
  Constants: `LOG_MAX_BYTES = 5 * 1024 * 1024`, `LOG_MAX_FILES = 5`, files `llg.log`, then `llg.1.log`..`llg.4.log`.

- [ ] **Step 1: Write failing tests in `logging.rs`**
  - `log_level_parse_and_env_default`: parses `error|warn|info|debug|trace` case-insensitively; unknown -> None (default Info in init).
  - `redact_masks_keys_paths_and_ipv4`: given `privkey`, `psk`, layout home, `/home/user/Game/foo.exe`, `203.0.113.10`, `10.77.0.2` output has `[REDACTED]`, `<LLG_HOME>`, `<HOME>`, `<IP>` and no originals; `1.14.11` version remains unchanged.
  - `rolling_file_rotates_and_retains_oldest_bound`: with tiny max bytes create llg.log + 1 + 2, verify newest content active and number files <= max_files, oldest removed.
  - `redacting_writer_sanitizes_complete_lines`: partial writes buffer until newline and never emit secret.
  - `registered_secrets_are_redacted_by_writer`: register a fake key, write it through the writer; output contains `[REDACTED]`.
- [ ] **Step 2: Run tests to verify fail**
  Run: `cd rust && cargo test --locked logging` — expected FAIL.
- [ ] **Step 3: Implement `logging.rs`**
  Use `tracing_subscriber::fmt().json()` layer writing to a custom `MakeWriter` backed by `Mutex<RedactingWriter<RollingFile>>`; `EnvFilter` from `LLG_LOG`. Store registered key secrets in a global `OnceLock<Mutex<Vec<String>>>`; `RedactingWriter` buffers bytes to newline, calls `redact_text` with explicit secrets plus registered secrets and path/IP rules. Install panic hook once: log panic payload/location + `Backtrace::force_capture()`; install hook inside `init_logging`. `log_child_line` logs `component`, `stderr`, redacted text (redaction also happens at writer).
- [ ] **Step 4: Run tests to verify pass**
  Run: `cd rust && cargo test --locked logging` — expected PASS.
- [ ] **Step 5: Commit**
  ```bash
  git add rust/Cargo.toml rust/Cargo.lock rust/src/logging.rs rust/src/main.rs
  git commit -m "add structured redacted local logging"
  ```

---

### Task 4: Redacted diagnostics bundle export

**Files:**
- Create: `rust/src/diagnostics.rs`
- Modify: `rust/src/main.rs` (add `mod diagnostics;`)

**Interfaces:**
- Consumes: `Layout`, `Manifest`, `Settings`, `deps::installed_version`, `logging::log_dir`, `logging::redact_text`
- Produces:
  ```rust
  #[derive(Clone, Debug, Serialize)]
  pub struct DiagnosticsSummary {
      pub version: String,
      pub os: String,
      pub arch: String,
      pub deps: std::collections::BTreeMap<String, String>,
      pub tier: Tier,
      pub apps: Vec<AppSummary>,
      pub config_present: bool,
  }
  #[derive(Clone, Debug, Serialize)]
  pub struct AppSummary { pub name: String, pub match_kind: AppMatch, pub value: String }

  pub fn default_export_path(layout: &Layout) -> PathBuf;
  pub fn export_diagnostics(
      layout: &Layout,
      manifest: &Manifest,
      settings: &Settings,
      destination: Option<&Path>,
  ) -> Result<PathBuf, String>;
  ```
  `default_export_path` = `layout.home/llg-diagnostics-YYYYMMDD-HHMMSS.zip` (unique suffix if exists).

- [ ] **Step 1: Write failing tests in `diagnostics.rs`**
  - `export_contains_metadata_and_redacted_logs`: prepare temp layout/logs `llg.log` containing `PrivateKey = secretkey`, `/home/...` path, IP; export with secret list; read zip via `zip::ZipArchive`; assert entries `diagnostics.json`, `logs/llg.log`; JSON contains version/os/arch/deps/tier/apps; no `secretkey`, home path, or IP; app exact path redacted; `runtime.json` included if present.
  - `default_export_path_is_unique_and_under_home`: two calls in same second differ when file exists.
  - `export_to_explicit_destination`: creates parent dirs? return error if parent missing? Create parent dirs and write at given path.
- [ ] **Step 2: Run tests to verify fail**
  Run: `cd rust && cargo test --locked diagnostics` — expected FAIL.
- [ ] **Step 3: Implement `diagnostics.rs`**
  Use `zip::ZipWriter` with deflated entries; write pretty JSON; redact app exact paths and log contents via `logging::redact_text`; never serialize `WgConfig` fields; include `runtime.json` raw only if file exists (contains no secrets) or redact text anyway.
- [ ] **Step 4: Run tests to verify pass**
  Run: `cd rust && cargo test --locked diagnostics` — expected PASS.
- [ ] **Step 5: Commit**
  ```bash
  git add rust/src/diagnostics.rs rust/src/main.rs
  git commit -m "add redacted diagnostics export"
  ```

---

### Task 5: Native Windows process and network APIs

**Files:**
- Modify: `rust/Cargo.toml` / `rust/Cargo.lock`: target Windows dependency `windows = { version = "0.62", features = ["Win32_Foundation", "Win32_Security", "Win32_System_Threading", "Win32_System_Diagnostics_ToolHelp", "Win32_System_ProcessStatus", "Win32_System_SystemInformation", "Win32_NetworkManagement_IpHelper", "Win32_NetworkManagement_Ndis", "Win32_Networking_WinSock", "Win32_UI_Shell", "Win32_System_Com", "Win32_System_Variant"] }`
- Create: `rust/src/platform/windows_process.rs`
- Create: `rust/src/platform/windows_network.rs`
- Modify: `rust/src/platform/mod.rs`, `rust/src/platform/linux.rs`, `rust/src/platform/windows.rs` (export/delegate new functions)
- Test: `rust/src/platform/linux.rs` (Linux identity tests), `rust/src/platform/windows_parse.rs` (pure helpers)

**Interfaces:**
- Produces cross-platform API in `platform`:
  ```rust
  #[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
  pub struct ProcessIdentity { pub pid: u32, pub name: String, pub start_time: u64 }

  pub fn process_identity(pid: u32) -> Option<ProcessIdentity>;
  pub fn process_alive(identity: &ProcessIdentity) -> bool;
  pub fn terminate_process(identity: &ProcessIdentity) -> Result<(), String>;
  pub fn running_processes() -> Result<Vec<RunningProcess>, String>; // existing signature, Windows now native
  pub fn open_path(path: &Path) -> Result<(), String>;
  pub fn lan_ipv4() -> Result<String, String>; // Linux stub stays Err
  pub fn ensure_tunnel_route() -> Result<(), String>; // Linux stub Ok
  ```
  Windows implementation: Toolhelp32 snapshot + `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` + `QueryFullProcessImageNameW` for process list; `GetProcessTimes` creation time for identity; LUID? use creation_time u64 from FILETIME; `TerminateProcess` + bounded wait; `GetAdaptersAddresses` for LAN IPv4 selecting physical non-loopback/non-tunnel adapter and validating IPv4; IP Helper route table `GetIpForwardTable2`/`SetIpForwardEntry2` for `0.0.0.0/0` on `llg-wg` ifIndex metric 5000. Windows `open_path` uses `ShellExecuteW("open")`; Linux `open_path` uses `Command::new("xdg-open").arg(path).spawn()` (no shell). Linux identity reads `/proc/<pid>/stat` starttime + `/proc/<pid>/comm`; terminate verifies identity, SIGTERM then bounded wait then SIGKILL. System paths filtered via `collect_running_processes` with `%SystemRoot%`.
- [ ] **Step 1: Write failing tests**
  - Linux `process_identity_and_terminate_rejects_dead_or_mismatched`: spawn `/bin/sleep 30`, identity Some; tampered start_time -> `process_alive=false` and terminate returns Err; real identity terminates and exits.
  - Update `collect_running_processes_filters_dedupes_and_sorts` remains passing.
  - `open_path` tested only via cfg (Linux error for missing path or spawn check not required).
- [ ] **Step 2: Run tests to verify fail**
  Run: `cd rust && cargo test --locked process_identity_and_terminate_rejects_dead_or_mismatched` — expected FAIL (missing functions/module).
- [ ] **Step 3: Implement Windows modules and Linux counterparts**
  Remove no old PowerShell code yet; keep old modules compiling while adding exports; replace `platform::running_processes` Windows implementation with `windows_process::running_processes` (native). Use `CREATE_NO_WINDOW` in all child `Command`s. Keep `windows_parse` pure helpers only as needed.
- [ ] **Step 4: Verify**
  Run:
  ```bash
  cd rust && cargo test --locked && cargo xwin check --tests --locked --target x86_64-pc-windows-msvc
  ```
  Expected PASS/clean.
- [ ] **Step 5: Commit**
  ```bash
  git add rust/Cargo.toml rust/Cargo.lock rust/src/platform
  git commit -m "add native Windows process and network APIs"
  ```

---

### Task 6: Native Windows tunnel service and firewall APIs

**Files:**
- Modify: `rust/Cargo.toml` / `rust/Cargo.lock`: add Windows features `Win32_System_Services`, `Win32_NetworkManagement_WindowsFirewall` to `windows` dependency.
- Create: `rust/src/platform/windows_service.rs`
- Create: `rust/src/platform/windows_firewall.rs`
- Modify: `rust/src/platform/mod.rs`, `rust/src/platform/linux.rs`, `rust/src/platform/windows.rs`

**Interfaces:**
- Produces cross-platform API:
  ```rust
  #[derive(Clone, Debug, Default, PartialEq, Eq)]
  pub struct TunnelStatus {
      pub installed: bool,
      pub running: bool,
      pub manual_startup: bool,
  }
  pub fn prepare_tunnel(layout: &Layout) -> Result<(), String>;
  pub fn stop_tunnel(layout: &Layout) -> Result<(), String>;
  pub fn tunnel_status(layout: &Layout) -> Result<TunnelStatus, String>;
  pub fn ensure_firewall_allows(rules: &[(String, PathBuf)]) -> Result<(), String>; // existing name, native Windows implementation
  ```
  Windows service name `WireGuardTunnel$llg-wg`; config path `layout.kernel_wg_conf()`. `prepare_tunnel` parses `wireguard.conf`, detects LAN IPv4, renders `llg-wg.conf` atomically secret, checks SCM service config path; installs/reinstalls via hidden `C:\Program Files\WireGuard\wireguard.exe /installtunnelservice <conf>` when missing/mismatched, sets `SERVICE_DEMAND_START` via `ChangeServiceConfigW`, starts via `StartServiceW`, waits running bounded 15s, then `ensure_tunnel_route()`. `stop_tunnel` runs hidden `/uninstalltunnelservice llg-wg` and waits service gone bounded 10s; absent service is Ok. `tunnel_status` queries SCM only. `ensure_firewall_allows` uses `INetFwPolicy2`/`INetFwRules`/`INetFwRule` COM: inbound allow, exact program path, all profiles, enabled; rules named `LLG <component> (<exe>)`; remove existing same name then add (or update) idempotently; verify `Test-Path` equivalent before add. Linux stubs: `prepare_tunnel/stop_tunnel` Ok, `tunnel_status` default, `ensure_firewall_allows` Ok.
- [ ] **Step 1: Write failing tests**
  - `linux_tunnel_stubs_are_inert`: prepare/stop Ok, status default, firewall Ok.
  - `wireguard_kernel_config_render` already/cross-target test asserts Endpoint `192.168.1.50:3333`, `AllowedIPs=0.0.0.0/0`, MTU 1400.
  - Windows native compile check; manual smoke in Task 10.
- [ ] **Step 2: Run tests to verify fail**
  Run: `cd rust && cargo test --locked linux_tunnel_stubs_are_inert` — expected FAIL.
- [ ] **Step 3: Implement `windows_service.rs` / `windows_firewall.rs` and Linux stubs**
  Use direct `Command` with `CREATE_NO_WINDOW` only for `wireguard.exe`; no PowerShell/netsh. Replace `ensure_firewall_allows` Windows body with native COM call (remove PowerShell script usage; leave old helper until Task 9 cleanup).
- [ ] **Step 4: Verify**
  Run:
  ```bash
  cd rust && cargo test --locked && cargo xwin check --tests --locked --target x86_64-pc-windows-msvc
  ```
  Expected PASS/clean.
- [ ] **Step 5: Commit**
  ```bash
  git add rust/Cargo.toml rust/Cargo.lock rust/src/platform
  git commit -m "add native Windows tunnel service and firewall APIs"
  ```

---

### Task 7: Engine supervisor, runtime state, and component lifecycle

**Files:**
- Create: `rust/src/engine.rs`
- Modify: `rust/src/main.rs` (add `mod engine;`)
- Modify: `rust/src/ops.rs` (expose `firewall_rules_for_manifest` helper for engine; keep old wrappers temporarily until Task 9)
- Modify: `rust/Cargo.toml` / `rust/Cargo.lock`: add `ctrlc = "3"` (used by CLI in Task 8)

**Interfaces:**
- Consumes: `settings`, `singbox_config`, `tiers`, `wgconfig`, `deps`, `manifest`, `platform`, `logging`.
- Produces:
  ```rust
  #[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
  pub struct StageTiming { pub stage: String, pub duration_ms: u64, pub ok: bool }
  #[derive(Clone, Debug, PartialEq, Eq)]
  pub struct StartReport { pub stages: Vec<StageTiming>, pub tier: Tier, pub apps: usize }
  #[derive(Clone, Debug, PartialEq, Eq)]
  pub struct EngineStatus {
      pub running: bool,
      pub supervisor_alive: bool,
      pub children_alive: usize,
      pub tunnel_present: bool,
  }
  #[derive(Clone, Debug, Serialize, Deserialize)]
  pub struct RuntimeState {
      pub schema: u32,
      pub supervisor: ProcessIdentity,
      pub children: Vec<ProcessIdentity>,
      pub tunnel_service: Option<String>,
  }

  pub struct Engine { /* private Mutex state, lock, runtime paths */ }
  impl Engine {
      pub fn new(layout: Layout) -> Result<Self, String>;
      pub(crate) fn with_backend(layout: Layout, backend: Arc<dyn EngineBackend>) -> Result<Self, String>;
      pub fn start(&self, manifest: &Manifest) -> Result<StartReport, String>;
      pub fn stop(&self) -> Result<(), String>;
      pub fn is_running(&self) -> bool;
      pub fn status(&self) -> EngineStatus;
  }
  pub fn stop_external(layout: &Layout) -> Result<(), String>;
  pub fn status_external(layout: &Layout) -> Result<EngineStatus, String>;
  ```
  Paths: lock `layout.config_dir().join("llg.lock")`, runtime `layout.config_dir().join("llg-runtime.json")` (0600 on Unix), config `layout.platform_dir.join("sing-box.json")`. Internal `EngineBackend` trait (`check_singbox`, `spawn_singbox`, `spawn_speederv2`, `prepare_tunnel`, `stop_tunnel`, `firewall`, `components`) with `SystemBackend` default and fake backend in tests. `Engine::start` order: load settings/wg -> generate+`sing-box check` -> firewall rules -> spawn speederv2 (args `-c -l <listen> -r <vps:port> --mode 1 -f <fec> --disable-obscure --mtu 1480`, cwd platform_dir; listen `0.0.0.0:3333` Windows / `127.0.0.1:3333` Linux) -> `prepare_tunnel` -> spawn sing-box `run -c <config>` -> bounded liveness wait (~300ms) -> capture stdout/stderr lines via `logging::log_child_line` -> write runtime state -> return report. Failure at any stage stops already-started components/backend and returns error. `stop`: terminate sing-box, `stop_tunnel`, terminate speederv2, remove runtime state; Drop cleans up. `Engine::new` acquires lock (stale lock checked via `platform::process_alive` cleaned), cleans stale runtime/orphan tunnel.
- [ ] **Step 1: Write failing tests in `engine.rs`**
  - `start_orders_components_and_records_timings`: fake backend logs call order `check_singbox`, `firewall`, `spawn_speederv2`, `prepare_tunnel`, `spawn_singbox`; config file exists; runtime JSON has supervisor/children; stages include all names with numeric durations; speederv2 args contain `-f 1:10` and `203.0.113.10:33825` for tier T5 C3.
  - `start_failure_rolls_back_started_components`: fake sing-box spawn returns Err after speederv2+tunnel; assert stop_tunnel called and speed child terminated; runtime removed; no lock leak.
  - `stop_reverse_order_and_external_stop_safe`: fake pids; stop calls sing-box termination, stop_tunnel, speederv2 termination; `stop_external` cleans recorded runtime and tunnel, does not touch unrelated PID/other LLG_HOME.
  - `lock_blocks_second_engine_and_cleans_stale_lock`: first Engine holds lock; second new errors; after drop lock removed; fabricated stale lock with dead PID cleaned.
  - `runtime_state_redacted_tunnel_status`: `status_external` running false when no runtime/tunnel; running true with live fake identity.
- [ ] **Step 2: Run tests to verify fail**
  Run: `cd rust && cargo test --locked engine` — expected FAIL.
- [ ] **Step 3: Implement `engine.rs` (including fake backend/test helper using `sleep`/`ping` long-running processes)**
  Fake child processes: Unix `sleep 30`, Windows `ping -n 30 127.0.0.1`; pipes captured; ensure all spawned children killed on test cleanup. Stage timing helper logs each stage and records ms. On Windows, move/keep a Job object owned by Engine (`new_kill_on_close`, assign every child) so supervisor exit kills children; on Linux use process groups (`setpgid` via `pre_exec`) and terminate group. Call `logging::register_redaction_secrets` with parsed `private_key`, `preshared_key`, and `public_key` before any child starts. Ensure `Engine` is `Send + Sync` (use `Mutex` around children/state).
- [ ] **Step 4: Run tests to verify pass**
  Run: `cd rust && cargo test --locked engine` — expected PASS.
- [ ] **Step 5: Commit**
  ```bash
  git add rust/Cargo.toml rust/Cargo.lock rust/src/engine.rs rust/src/ops.rs rust/src/main.rs
  git commit -m "add engine supervisor and lifecycle"
  ```

---

### Task 8: Wire GUI and CLI to settings, engine, and diagnostics

**Files:**
- Modify: `rust/src/gui.rs`
- Modify: `rust/src/ops.rs`
- Modify: `rust/src/main.rs`
- Modify: `rust/src/assets.rs` (add dirs only as needed; full legacy purge in Task 9)

**Interfaces:**
- Consumes: `settings`, `engine`, `ops`, `diagnostics`, `logging`, `tiers`, `platform::open_path`.
- Produces:
  - `ops::import_wireguard_config(layout, source) -> Result<ApplyOutcome, String>` (validates, copies secret config/sidecar, no DB/migration; returns wg/vps).
  - `ops::reset_settings(layout) -> Result<Option<PathBuf>, String>` (backup `llg-settings.json.backup-<timestamp>`, write defaults, keep `wireguard.conf`).
  - `ops::ensure_deps_installed`, `ops::update_dependencies`, `ops::config_summary` with existing signatures.
  - `main::CliCommand` parse enum with `Help`, `Version`, `Setup(Option<PathBuf>)`, `Run`, `Stop`, `Status`, `DiagnosticsExport(Option<PathBuf>)`; `parse_cli_command(args: &[String]) -> Result<CliCommand, String>` rejects `extra-core`.
  - GUI actions replace `StartThrone/StopThrone` with `StartEngine/StopEngine`; labels `Start LLG`/`Stop LLG`; buttons `Export diagnostics...` and `Open logs`; `LlgApp` holds `Arc<Engine>` and `Settings`, no `throne_db`/`routed_apps` DB state; `can_edit_routing = !busy && !engine.is_running()`; hint `Import a WireGuard config first.` when config absent; stop/start via worker calling engine; diagnostics via rfd save dialog/export; logs via `platform::open_path(logging::log_dir)`.
- [ ] **Step 1: Write failing tests**
  - `parse_cli_command_accepts_new_commands_and_rejects_extra_core`: setup/run/stop/status/diagnostics export path; `extra-core` rejected.
  - `settings_actions_add_remove_tier_and_reset`: add/remove app/tier persists settings; duplicate reject; reset backs up settings, keeps wireguard.conf; refuses while engine running (use fake Engine state or inject running bool helper).
  - `start_stop_engine_actions_and_diagnostics`: action run with fake Engine/backend returns outcomes; diagnostics file exported; GUI gating helpers (`start_enabled`, `stop_enabled`) test running/busy/config states.
  - `logging_initialized_before_errors`: test `init_logging` creates log dir/file and failure message includes log path? (unit check log_dir path).
- [ ] **Step 2: Run tests to verify fail**
  Run: `cd rust && cargo test --locked parse_cli_command settings_actions` — expected FAIL.
- [ ] **Step 3: Update `ops.rs`, `gui.rs`, `main.rs`, `assets.rs`**
  - `main.rs`: keep Windows elevation/console helpers; remove Extra Core invocation/dispatch; parse `CliCommand`; initialize logging right after Layout; `setup` installs deps + firewall + imports config + seeds defaults; `run` elevates Windows if needed, ensures deps/config/settings, creates `Arc<Engine>`, starts, prints stage timings, blocks until Ctrl+C (`ctrlc` atomic flag) or `!engine.is_running()`, then stops; `stop` elevates Windows if needed and calls `engine::stop_external`; `status` read-only prints deps/config/settings/engine/tunnel/log path; `diagnostics export` calls diagnostics. Update help.
  - `gui.rs`: use `Arc<Engine>`, `Settings`; remove Throne labels/handling/db reads; keep dependency setup/update, config import, tier/apps editing, Reset to defaults, Start/Stop LLG, diagnostics/logs buttons; background state polling calls `engine.is_running`/`status` (cheap native, still off UI thread/channel); update existing GUI tests to inject fake Engine/backend or test helpers.
- [ ] **Step 4: Run tests to verify pass**
  Run:
  ```bash
  cd rust && cargo test --locked && cargo xwin check --tests --locked --target x86_64-pc-windows-msvc
  ```
  Expected PASS/clean.
- [ ] **Step 5: Commit**
  ```bash
  git add rust/src/gui.rs rust/src/ops.rs rust/src/main.rs rust/src/assets.rs
  git commit -m "wire GUI and CLI to engine, settings, and diagnostics"
  ```

---

### Task 9: Purge legacy Throne/DB/PowerShell code, assets, and manifests

**Files:**
- Delete: `rust/src/throne_db.rs`
- Delete: `client/config/throne-template.db`, `client/config/dummy-socks.json`
- Modify: `rust/src/platform/windows.rs` (rewrite/remove Throne paths/migration/PowerShell; keep only new native exports or delete in favor of native modules)
- Modify: `rust/src/platform/windows_parse.rs` (remove PowerShell wrap/decode, Throne command-line scoping, old firewall script/helpers/tests; keep pure path/IP/process helpers used by native modules)
- Modify: `rust/src/platform/mod.rs`, `rust/src/platform/linux.rs` (remove legacy migration/data-dir/Throne command functions/tests; keep new process/tunnel/firewall APIs and guidance)
- Modify: `rust/src/main.rs` (remove old `win::run_powershell*`, `ensure_tunnel`, `lan_ipv4`, `throne_running`, `Job` kept if needed by Engine; remove obsolete helper functions/tests)
- Modify: `rust/src/ops.rs` (remove Throne DB operations/migration/routing/tier; keep deps/config/firewall/settings helpers)
- Modify: `rust/src/assets.rs` (remove `DUMMY_SOCKS`, `TEMPLATE_DB`, template/dummy methods, `bin_dir`/`throne_dir`/`self_exe`/`install_self` if unused; ensure only dirs needed by settings/config/logs/platform)
- Modify: `client/runtime-manifest.json`, `client/runtime-manifest-windows.json` (remove `throne` component)
- Modify: `rust/Cargo.toml` / `rust/Cargo.lock` (remove `rusqlite`)
- Modify: `rust/src/manifest.rs`, `rust/src/deps.rs`, `rust/src/wgconfig.rs`, `rust/src/gui.rs`, `rust/src/engine.rs` tests referencing removed names
- Modify: `THIRD_PARTY_NOTICES.md`, `VERSIONS.txt`, `rust/windows/llg.manifest` comment
- Verify no `client/windows`, no PowerShell strings/scripts, no `throne.*db`, no `sqlite3`, no `extra-core`.

**Interfaces:**
- Produces: final client modules only (`assets`, `deps`, `diagnostics`, `engine`, `gui`, `logging`, `manifest`, `ops`, `platform`, `settings`, `singbox_config`, `tiers`, `wgconfig`); runtime manifests contain only `sing-box`, `speederv2` (Linux+Windows) and `wireguard` (Windows).
- [ ] **Step 1: Write failing test/check**
  - Add `manifest::tests::embedded_manifest_omits_throne`: embedded manifest lacks `throne`; Windows manifest keys exactly `speederv2`, `sing-box`, `wireguard`.
  - Add `assets`/paths tests for new layout dirs and no template/dummy extraction.
  - Run `cd rust && cargo test --locked` — expected FAIL until modules updated.
- [ ] **Step 2: Remove legacy files/code and update manifests/Cargo**
  Delete files/modules; update all references; remove Throne tests; update `VERSIONS.txt` (remove template DB hash; keep header) and `THIRD_PARTY_NOTICES` rows for Throne/SQLite; audit `licenses/` removing Throne-only `GPL-3.0.txt` if no remaining notice references it; update manifest tests expectations.
- [ ] **Step 3: Run full checks**
  Run:
  ```bash
  cd rust && cargo test --locked
  cargo xwin check --tests --locked --target x86_64-pc-windows-msvc
  cargo xwin build --release --locked --target x86_64-pc-windows-msvc
  test -z "$(grep -RInE 'powershell|run_powershell|ps1|throne_db|rusqlite|extra-core' src || true)"
  ```
  Expected PASS/clean, no legacy references.
- [ ] **Step 4: Commit**
  ```bash
  git add -A rust/src rust/Cargo.toml rust/Cargo.lock client/config client/runtime-manifest*.json THIRD_PARTY_NOTICES.md VERSIONS.txt rust/windows/llg.manifest licenses
  git commit -m "remove Throne SQLite and PowerShell legacy code"
  ```

---

### Task 10: Update documentation and run native verification

**Files:**
- Modify: `README.md`, `dist/README.md`, `docs/windows-client.md`, `docs/linux-client.md`, `docs/quick-start.md`, `docs/fec-tiers.md`, `docs/how-it-works.md`, `docs/troubleshooting.md`, `docs/security.md`, `docs/building.md`
- Possibly modify: `dist/images/*` references only if docs need new screenshots
- Modify: `docs/superpowers/specs/2026-12-27-rust-native-client-overhaul-design.md` status to Approved/Implemented if appropriate

**Interfaces:**
- Produces: docs consistent with new settings/logs/diagnostics/CLI; no Throne or PowerShell instructions; links valid; `Start LLG`/`Stop LLG`, `Export diagnostics...`, `Open logs`, `llg diagnostics export [PATH]` documented; Linux TUN capability remediation documented; log paths/retention/redaction documented.
- [ ] **Step 1: Update all user docs**
  Replace Throne/DB/extra-core instructions with new architecture: settings JSON, app/tier editing, Start/Stop LLG, logs under `%LOCALAPPDATA%\LLG\logs` / `$LLG_HOME/logs`, diagnostics zip export, CLI commands (`setup`, `run`, `stop`, `status`, `diagnostics export`), Linux CAP_NET_ADMIN/setcap guidance, no upload/privacy. Update notices/versions references from Task 9 already consistent. Keep server docs link to `Snake-Host/llg-server`.
- [ ] **Step 2: Run link and content checks**
  Python markdown relative-link check (root README, dist/README, docs/*.md) passes; grep docs for `Throne`, `extra-core`, `PowerShell` only historical design/plans allowed.
- [ ] **Step 3: Full automated verification**
  ```bash
  cd rust && cargo test --locked
  cargo xwin check --tests --locked --target x86_64-pc-windows-msvc
  cargo xwin build --release --locked --target x86_64-pc-windows-msvc
  cd .. && bash -n rust/build.sh
  ```
  Expected PASS/clean.
- [ ] **Step 4: Native Windows/Linux smoke test**
  On Linux temp `LLG_HOME`: set up deps, import dummy config, edit apps/tier, Start/Stop, verify `sing-box`/`speederv2`/tunnel cleanup, timing logs, diagnostics zip redaction, no shell/PowerShell processes. On Windows VM: fresh setup incl WireGuard MSI, firewall rules create without prompts, Start timing target few seconds (log stages), Throne-free process count, Stop removes service/processes, diagnostics export works non-secret. Record results in plan ledger or PR notes.
- [ ] **Step 5: Commit**
  ```bash
  git add README.md dist/README.md docs
  git commit -m "document Rust-native client, logs, and diagnostics"
  ```

---

## Self-review notes

- Spec coverage: settings/config (Task 1), sing-box TUN/process routing (Task 2), logging/redaction (Task 3), diagnostics (Task 4), native Windows process/network (Task 5), tunnel service/firewall (Task 6), supervisor lifecycle/stop/external cleanup/orphans (Task 7), GUI/CLI integration and UAC/foreground run (Task 8), purge legacy non-Rust/Throne/SQLite/assets/manifests (Task 9), docs + native verification (Task 10).
- Review Focus tests: cleanup rollback (Task 7), identity-safe external stop/locks (Task 7), redaction + private config (Tasks 2/3/4), no PowerShell/extra-core grep + xwin checks (Task 9), Linux capability error guidance/start timing logs (Tasks 6/7/8/9/10).
- Type consistency: `Tier`/`RoutedApp`/`AppMatch` from Task 1 feed Task 2/8; `EngineStatus`/`StartReport`/`StageTiming` from Task 7 feed Task 8/10; `ensure_firewall_allows`, `prepare_tunnel`/`stop_tunnel`/`tunnel_status` from Task 6 feed Task 7; `logging::log_child_line` and `diagnostics::export_diagnostics` from Tasks 3/4 feed Tasks 7/8/10.
- Builder calls already settled: supervisor lives in GUI/`llg run` and `llg run` blocks foreground; `Stop` uninstalls `llg-wg`; old Throne DB not migrated; Linux missing capability reports current-path remediation; no GitHub Actions changes.
