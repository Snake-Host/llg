# VPS Benchmarking + Per-Client Bandwidth Cap Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add a Benchmarks tab to LLG that compares direct vs Via LLG throughput/loss/jitter against the user's VPS, add the matching `iperf3` service to `llg-server`, and cap every LLG client at 100 Mbps per direction including FEC overhead.

**Architecture:** `llg-server` adds an `iperf3` server sharing `wg-easy`'s network namespace on port `5201`, plus two tiny nftables limiter sidecars in the `udpspeeder` and `wg-easy` namespaces that meter outer per-flow bytes at 100 Mbps each direction. LLG adds a bundled `iperf3` dependency, a `benchmark` module for capped test planning/execution/JSON parsing, a hidden `sing-box` route for a staged tunnel-copy executable, and a GUI worker-driven Benchmarks tab.

**Tech Stack:** Rust/egui (`llg`), `iperf3` 3.22.2, Podman/Docker Compose, nftables, Debian slim containers.

**Spec:** `docs/superpowers/specs/2027-01-02-vps-benchmarking-design.md`

## Global Constraints

- Repositories: `/home/snake/Projects/llg` (client) and `/home/snake/Projects/llg-server` (server). Commit in each repo separately.
- Benchmark port is `5201` for both public direct and tunneled access; no user-entered host/port.
- Server cap is **100 Mbps per outer client flow separately for upload and download**, counting WireGuard, UDPspeeder FEC, IP/UDP headers and port-5201 traffic. It covers LLG client paths and benchmark port `5201`, not Grafana/npm/SSH.
- Client benchmark target is **95% of cap** for headroom: Direct TCP cap `95 Mbps`; Via LLG per-direction cap `95 / (N + 1)` Mbps from the active `C`/`S` FEC tier; UDP uses `min(UDP max-rate ceiling, 95% of slowest measured Direct/Via LLG TCP path in that direction, 95 / (N + 1))` for both Direct and Via LLG. Defaults: duration `5 s` (selectable `3`/`5`/`10`), UDP max-rate ceiling `100 Mbps` (`1..=100`), UDP payload `1200` bytes, one stream.
- Tunnel target is the first host `.1` of the first IPv4 address in the imported WireGuard config's /24 (deployed config `10.6.0.2/32` -> `10.6.0.1:5201`); direct target is `WgConfig::resolve_vps_addr():5201`.
- `iperf3` version is `3.22.2`. Linux static asset `iperf3-amd64` SHA-256 `49aea7c73f051ad9945c8e46d24a545ea0e63358ab125ef158cd2097c9c87342`; Windows `iperf3-amd64-win.zip` SHA-256 `2055f4f6db0868570ea5e5465c25209e3b481d382bcbd4bc99512ea831f5e2ef`; server official tarball SHA-256 `b9c1cc6c7e16152e0fff7921bd3a88d9d242c4670edf4df6ef815e89d9b260a4`.
- **Do not add `raw` archive entries to the shared remote runtime manifests** (`runtime-manifest.json`, `runtime-manifest-windows.json`); older LLG clients must still parse them. Keep `iperf3` in separate embedded benchmark manifest files merged only by the new client.
- Results are in-memory only; no history/export; no CLI benchmark command; no settings schema change.
- Cloud firewall answer: open **TCP 5201 and UDP 5201 inbound** (IPv4 at minimum; dual-stack if VPS has IPv6) for direct tests. No new port for tunnel tests or limiter sidecars. Existing WireGuard UDP `51820` and UDPspeeder UDP `33820–33827` stay as-is.
- Test access: Linux client on this host; Windows 10 VM via `ssh 192.168.254.232` (LLG home under `%LOCALAPPDATA%\LLG`, RDP via Remmina); server as `root@llg01.es-mad.prod.zerith.cloud` with stack in `/opt/llg-server`. Back up the server stack before modifying it and preserve `/opt/llg-server/.env` plus persistent data/repo-only differences.

## Review Focus

- Missing/partial `iperf3` dependency on an existing install must not block Start LLG; only the Benchmarks tab asks for setup.
- Server limiter must count FEC/outer bytes, not just inner `wg0` payload, and must not accidentally limit multiple NAT clients together or bypass per-direction separation.
- High FEC tiers must never make a benchmark attempt >100 Mbps outer traffic; rate cap calculation must use `C` for upload and `S` for download.
- Benchmark subprocess failures/timeouts/cancel must not leave orphan `iperf3` children or settings/app mutations.
- Older clients fetching the shared remote runtime manifest must not fail JSON parsing.
- Tunnel target derivation must work with the deployed `10.6.0.x` WireGuard subnet, not assume the Docker `10.42.42.x` subnet.
- Direct benchmark and normal clients must not bypass the 100 Mbps server cap via port `5201` or outer UDP flows.

---

### Task 1: Server `iperf3` 3.22.2 service

**Files:**
- Create: `/home/snake/Projects/llg-server/iperf3/iperf-3.22.2.tar.gz`
- Create: `/home/snake/Projects/llg-server/iperf3/Dockerfile`
- Create: `/home/snake/Projects/llg-server/licenses/iperf3-BSD-3-Clause.txt`
- Modify: `/home/snake/Projects/llg-server/docker-compose.yml`
- Modify: `/home/snake/Projects/llg-server/README.md`

**Interfaces:**
- Produces Compose service `iperf3` (container `llg-iperf3`) sharing `network_mode: "service:wg-easy"`, reachable on TCP/UDP `5201`; `wg-easy` publishes `5201:5201/tcp` and `5201:5201/udp`.

- [ ] **Step 1: Vendor the pinned source and license**

Download `https://github.com/esnet/iperf/releases/download/3.22.2/iperf-3.22.2.tar.gz` into `iperf3/`, verify `sha256sum` equals `b9c1cc6c7e16152e0fff7921bd3a88d9d242c4670edf4df6ef815e89d9b260a4`, and copy the upstream BSD-3-Clause LICENSE text to `licenses/iperf3-BSD-3-Clause.txt`.

- [ ] **Step 2: Add the multi-stage Dockerfile**

Build on `docker.io/library/debian:trixie-slim` with `build-essential ca-certificates`, extract the pinned tarball, `./configure --prefix=/usr/local && make -j"$(nproc)" && make install`; runtime image installs only runtime libs needed by `iperf3`, creates non-root user `iperf3` (uid/gid `10002`), copies `/usr/local/bin/iperf3`, sets `USER iperf3`, `ENTRYPOINT ["iperf3"]`. Do not include build tools or source in the runtime stage.

- [ ] **Step 3: Add Compose service and publish ports**

Add to `docker-compose.yml`:
- `wg-easy.ports`: `"5201:5201/tcp"` and `"5201:5201/udp"`.
- `iperf3`: build `./iperf3`, image `localhost/llg-iperf3:3.22.2`, container `llg-iperf3`, `restart: unless-stopped`, `depends_on: [wg-easy]`, `network_mode: "service:wg-easy"`, `read_only: true`, `cap_drop: [ALL]`, `security_opt: [no-new-privileges:true]`, command `["-s", "-p", "5201", "--server-bitrate-limit", "1G"]`, logging driver `k8s-file` max-size `10mb`.

- [ ] **Step 4: Verify image and Compose config**

Run:
```bash
podman build -t localhost/llg-iperf3:3.22.2 ./iperf3
podman run --rm localhost/llg-iperf3:3.22.2 -v
podman compose -f docker-compose.yml config
```
Expected: `iperf3 -v` reports `iperf 3.22.2`; Compose config contains the `iperf3` service, shared network namespace, and both `5201` port mappings; container config is non-root/read-only/no capabilities.

- [ ] **Step 5: Document server endpoint/ports/firewall in README**

Document `llg-iperf3`, public `5201/tcp+udp` (cloud firewall inbound), tunnel target at the WireGuard server address (`<wg-server-addr>:5201`; deployed example `10.6.0.1:5201`), and that both client and server stacks must be updated.

- [ ] **Step 6: Commit**

```bash
git -C /home/snake/Projects/llg-server add iperf3 licenses/iperf3-BSD-3-Clause.txt docker-compose.yml README.md
git -C /home/snake/Projects/llg-server commit -m "add iperf3 benchmark server endpoint"
```

### Task 2: Server 100 Mbps outer per-client limiter sidecars

**Files:**
- Create: `/home/snake/Projects/llg-server/limiter/Dockerfile`
- Create: `/home/snake/Projects/llg-server/limiter/entrypoint.sh`
- Create: `/home/snake/Projects/llg-server/limiter/udpspeeder.nft`
- Create: `/home/snake/Projects/llg-server/limiter/wireguard.nft`
- Modify: `/home/snake/Projects/llg-server/docker-compose.yml`
- Modify: `/home/snake/Projects/llg-server/README.md`

**Interfaces:**
- Produces Compose sidecars `limiter-udpspeeder` (container `llg-limiter-udpspeeder`, shares `udpspeeder` netns) and `limiter-wireguard` (container `llg-limiter-wireguard`, shares `wg-easy` netns). Both apply table `inet llg_limit` and stay alive.

- [ ] **Step 1: Write nftables rulesets**

In both files define a dedicated table `inet llg_limit` with input/output filter chains (policy accept) that drop packets over a per-key byte meter at **`12500000 bytes/second`** (100 Mbps, netfilter IP packet bytes incl. UDP/IP and FEC/WireGuard payloads) for both IPv4 and IPv6:
- `udpspeeder.nft`: upload outer `udp dport 33820-33827`, key `(source IP, source port, destination port)`; download outer `udp sport 33820-33827`, key `(destination IP, destination port, source port)`.
- `wireguard.nft`: direct outer WireGuard `udp dport 51820` / `udp sport 51820` keyed by client endpoint; benchmark port `5201` for both TCP and UDP in both directions keyed by remote endpoint.
Use dynamic meter sets with a finite timeout (for example `5m`) so idle clients expire; note nft byte-limit token bucket minimum is one second of the rate, so short bursts can exceed the nominal cap while sustained traffic is capped; do not count inner `wg0` traffic as the FEC-inclusive cap.

- [ ] **Step 2: Add limiter image and entrypoint**

`limiter/Dockerfile` uses `debian:trixie-slim`, installs `nftables`, copies `/etc/llg/{udpspeeder,wireguard}.nft`, entrypoint script applies the ruleset selected by `RULES` after deleting any existing `inet llg_limit`, then `exec sleep infinity`. `entrypoint.sh` must fail non-zero if `nft -f` fails. Sidecars in Compose use `cap_drop: [ALL]`, `cap_add: [NET_ADMIN]`, `read_only: true`, `no-new-privileges:true`, `tmpfs: [/run]` if needed, `depends_on` primary service, and no published ports.

- [ ] **Step 3: Add Compose services**

Add `limiter-udpspeeder` with `network_mode: "service:udpspeeder"`, environment `RULES=udpspeeder`; add `limiter-wireguard` with `network_mode: "service:wg-easy"`, environment `RULES=wireguard`. Both use `build: ./limiter`, image `localhost/llg-limiter:20270102.0`, logging k8s-file capped.

- [ ] **Step 4: Verify syntax and Compose config**

Run:
```bash
podman build -t localhost/llg-limiter:test ./limiter
podman run --rm --network=none --cap-add NET_ADMIN localhost/llg-limiter:test nft -c -f /etc/llg/udpspeeder.nft
podman run --rm --network=none --cap-add NET_ADMIN localhost/llg-limiter:test nft -c -f /etc/llg/wireguard.nft
podman compose -f docker-compose.yml config
```
Expected: both `nft -c` checks exit 0; Compose config shows both sidecars sharing the correct service namespaces, only `NET_ADMIN`, no ports.

- [ ] **Step 5: Document cap behavior in README**

Document: 100 Mbps per outer client flow separately for upload/download, includes WireGuard/FEC/UDP/IP overhead, covers `33820–33827`, `51820`, and benchmark `5201`; per-connection endpoint semantics (NAT clients distinct; multiple simultaneous connections not aggregated); limiter is in-kernel via nftables sidecars; verification commands (`podman exec llg-limiter-... nft list table inet llg_limit`, counters/meter listing).

- [ ] **Step 6: Commit**

```bash
git -C /home/snake/Projects/llg-server add limiter docker-compose.yml README.md
git -C /home/snake/Projects/llg-server commit -m "cap outer client traffic at 100 Mbps per direction"
```

### Task 3: Client dependency manifest, raw install support, optional engine dependency

**Files:**
- Create: `/home/snake/Projects/llg/rust/manifests/benchmark-manifest.json`
- Create: `/home/snake/Projects/llg/rust/manifests/benchmark-manifest-windows.json`
- Create: `/home/snake/Projects/llg/licenses/iperf3-BSD-3-Clause.txt`
- Modify: `/home/snake/Projects/llg/THIRD_PARTY_NOTICES.md`
- Modify: `/home/snake/Projects/llg/rust/src/manifest.rs`
- Modify: `/home/snake/Projects/llg/rust/src/deps.rs`
- Modify: `/home/snake/Projects/llg/rust/src/engine.rs`
- Modify: `/home/snake/Projects/llg/rust/src/gui.rs`

**Interfaces:**
- Produces `ArchiveKind::Raw`, `Component.required: bool` (serde default `true`), merged `Manifest::embedded()` including `iperf3` `3.22.2`, `deps::extract_archive` / `install_from_archive` raw handling.

- [ ] **Step 1: Write failing tests**

In `manifest.rs` tests: `embedded_manifest_includes_optional_iperf3_but_shared_runtime_manifests_stay_legacy` (parse embedded includes `iperf3` required=false; raw text of `runtime-manifest.json` and `runtime-manifest-windows.json` contains no `"raw"`; missing required component still fails validation assumptions). In `deps.rs` tests: `raw_component_installs_verified_executable` using a fake fetcher writing bytes to temp destination with expected SHA-256 and `paths:["iperf3"]`; assert installed file exists, contents match, mode executable on Unix; `raw_component_rejects_bad_hash`. In `engine.rs`/`gui.rs` tests: missing optional `iperf3` does not block engine dependency readiness.

- [ ] **Step 2: Run tests to verify failure**

Run:
```bash
PATH="$HOME/.cargo/bin:$PATH" cargo test --manifest-path rust/Cargo.toml --locked manifest::tests::embedded_manifest
PATH="$HOME/.cargo/bin:$PATH" cargo test --manifest-path rust/Cargo.toml --locked deps::tests::raw_component
```
Expected: compile/test FAIL because `Raw`/`required`/benchmark manifest do not exist.

- [ ] **Step 3: Implement raw kind, optional flag, and embedded merge**

- Add `Raw` to `ArchiveKind` with serde lowercase `"raw"`; validate raw components have exactly one safe relative path and a URL.
- Add `#[serde(default = "default_true")] pub required: bool` to `Component`; normalize in validation; use `required` in `EngineBackend::components` and `LlgApp::deps_ready` only (optional components still appear in dependency rows and diagnostics).
- Generate two benchmark manifests:
  - Linux: `iperf3`, version `3.22.2`, URL `https://github.com/userdocs/iperf3-static/releases/download/3.22.2/iperf3-amd64`, SHA above, `archive: "raw"`, `paths: ["iperf3"]`, `required: false`.
  - Windows: URL `https://github.com/userdocs/iperf3-static/releases/download/3.22.2/iperf3-amd64-win.zip`, SHA above, `archive: "zip"`, `paths: ["iperf3.exe"]`, `required: false`.
- Make `Manifest::embedded()` parse the platform runtime manifest then parse/include the matching benchmark manifest and merge `components`; shared runtime manifest files remain untouched.
- In `install_from_archive`, handle `ArchiveKind::Raw` by copying the downloaded file to `tmp_dir/<paths[0]>` after SHA verification, then run the existing path/mode/rename/state logic.

- [ ] **Step 4: Run tests to verify pass**

Run: `PATH="$HOME/.cargo/bin:$PATH" cargo test --manifest-path rust/Cargo.toml --locked`
Expected: all tests pass.

- [ ] **Step 5: Add license notice and commit**

Add `licenses/iperf3-BSD-3-Clause.txt` and a `THIRD_PARTY_NOTICES.md` entry for iperf3 3.22.2.

```bash
git -C /home/snake/Projects/llg add rust/manifests/benchmark-manifest.json rust/manifests/benchmark-manifest-windows.json rust/src/manifest.rs rust/src/deps.rs rust/src/engine.rs rust/src/gui.rs licenses/iperf3-BSD-3-Clause.txt THIRD_PARTY_NOTICES.md
git -C /home/snake/Projects/llg commit -m "add bundled iperf3 benchmark dependency"
```

### Task 4: Client benchmark core (caps, targets, args, JSON parsing)

**Files:**
- Create: `/home/snake/Projects/llg/rust/src/benchmark.rs`
- Modify: `/home/snake/Projects/llg/rust/src/main.rs` (add `mod benchmark;`)

**Interfaces:**
- Produces:
  - constants `BENCHMARK_PORT: u16 = 5201`, `CLIENT_CAP_MBPS: f64 = 100.0`, `TEST_HEADROOM: f64 = 0.95`, `DEFAULT_DURATION_SECS: u32 = 5`, `DEFAULT_UDP_RATE_MBPS: f64 = 10.0`, `UDP_PAYLOAD_BYTES: u32 = 1200`.
  - `pub(crate) struct BenchmarkOptions { pub duration_secs: u32, pub udp_rate_mbps: f64 }` with `validate(&self) -> Result<(), String>` (duration `3|5|10`, rate finite `1.0..=100.0`).
  - `pub(crate) enum Path { Direct, Llg }`, `pub(crate) enum Direction { Upload, Download }`, `pub(crate) enum TestKind { TcpThroughput, UdpLossJitter }`.
  - `pub(crate) fn fec_multiplier(tier_index: u8) -> u32` (`[0,1,5,10,20,50,100,200][tier]+1`).
  - `pub(crate) fn payload_cap_mbps(tier: &Tier, path: Path, direction: Direction) -> f64` (`95.0` for Direct; `95.0 / multiplier` for Llg using `tier.client` upload / `tier.server` download).
  - `pub(crate) fn udp_rate_mbps(selected: f64, tier: &Tier, direction: Direction) -> f64` (`selected.min(payload_cap_mbps(tier, Path::Llg, direction))`).
  - `pub(crate) fn server_wireguard_addr(wg: &WgConfig) -> Result<String, String>` (parse first IPv4 with optional `/prefix`, replace last octet with `1`; error if none).
  - `pub(crate) struct Target { pub host: String, pub port: u16 }`.
  - `pub(crate) fn build_iperf_args(target: &Target, kind: TestKind, direction: Direction, duration_secs: u32, rate_mbps: f64) -> Vec<String>`.
  - `pub(crate) struct UdpResult { pub loss_percent: f64, pub jitter_ms: f64 }`, `pub(crate) fn parse_tcp_result(json: &str, direction: Direction) -> Result<f64, String>`, `pub(crate) fn parse_udp_result(json: &str) -> Result<UdpResult, String>`.

- [ ] **Step 1: Write failing tests**

Add tests covering: caps for `C0-S1` (upload 95, download 47.5), `C3-S3` (9.5), `C7-S7` (0.475) and Direct always 95; UDP clamp `selected=100, C3-S3` -> `95/10`; `server_wireguard_addr` for `10.6.0.2/32` -> `10.6.0.1`, `10.6.0.2/24` -> `10.6.0.1`, IPv6-only -> error; args include `-c <host> -p 5201 -t <dur> -P 1 -J`, `-b <cap>M`, `-u -l 1200` only for UDP, `-R` only for download; parse TCP fixtures for upload/download, UDP fixture with `end.sum.lost_percent`/`jitter_ms`, reject malformed JSON, missing fields, zero packets.

- [ ] **Step 2: Run tests to verify failure**

Run: `PATH="$HOME/.cargo/bin:$PATH" cargo test --manifest-path rust/Cargo.toml --locked benchmark::tests`
Expected: FAIL (`benchmark` module not found).

- [ ] **Step 3: Implement `benchmark.rs` core**

Implement the above signatures; numeric JSON parsing uses `serde_json::Value` and finite non-negative checks; TCP result selects the receiver-side `end.sum_received.bits_per_second` when present, falling back to `end.sum_sent.bits_per_second` for the direction (verify against real fixtures later in Task 9). Convert bits/s to Mbps for return value.

- [ ] **Step 4: Run tests to verify pass**

Run: `PATH="$HOME/.cargo/bin:$PATH" cargo test --manifest-path rust/Cargo.toml --locked benchmark::tests`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git -C /home/snake/Projects/llg add rust/src/benchmark.rs rust/src/main.rs
git -C /home/snake/Projects/llg commit -m "add benchmark cap planning and iperf JSON parsing"
```

### Task 5: Client hidden tunnel route and executable staging

**Files:**
- Modify: `/home/snake/Projects/llg/rust/src/benchmark.rs`
- Modify: `/home/snake/Projects/llg/rust/src/singbox_config.rs`
- Modify: `/home/snake/Projects/llg/rust/src/engine.rs`

**Interfaces:**
- Produces `benchmark::tunnel_exe_path(layout: &Layout) -> PathBuf`, `benchmark::direct_exe_path(layout: &Layout) -> PathBuf`, `benchmark::stage_iperf3(layout: &Layout, manifest: &Manifest) -> Result<StagedIperf3, String>` (`StagedIperf3 { direct: PathBuf, tunnel: PathBuf }`); `singbox_config::generate_singbox_config` / `write_singbox_config` take the tunnel path and append it to the hidden `process_path` rule without mutating settings.

- [ ] **Step 1: Write failing tests**

In `singbox_config.rs`: generated config for Windows and Linux includes `benchmark::tunnel_exe_path(&layout)` in `route.rules` process_path alongside user exact paths (or its own rule), and never contains the direct benchmark path; user `apps` behavior unchanged. In `benchmark.rs`: staging on Unix creates two executable copies from a fake installed component; missing iperf3 returns an error; direct and tunnel paths differ. Use `Layout` temp dir helper.

- [ ] **Step 2: Run tests to verify failure**

Run:
```bash
PATH="$HOME/.cargo/bin:$PATH" cargo test --manifest-path rust/Cargo.toml --locked singbox_config::tests
PATH="$HOME/.cargo/bin:$PATH" cargo test --manifest-path rust/Cargo.toml --locked benchmark::tests::stage
```
Expected: FAIL because hidden path/staging not implemented.

- [ ] **Step 3: Implement staging and hidden rule**

- Paths: `layout.platform_dir.join("benchmark").join(if cfg!(windows) { "iperf3-tunnel.exe" } else { "iperf3-tunnel" })` and matching `iperf3-direct`.
- `stage_iperf3` resolves `deps::component_primary_exe(layout, manifest, "iperf3")`, verifies it exists, atomically installs the same bytes to both stable paths (write temp in same dir, set executable mode on Unix, rename; copy is fine), and returns both paths. Do not route the direct copy.
- Extend `generate_singbox_config(..., benchmark_tunnel_exe: Option<&Path>)`; append the path to the generated config's process-path list (or an additional path rule) using the canonical/absolute string. Update `write_singbox_config` and the engine call with `Some(&benchmark::tunnel_exe_path(&layout))`. Tests: if path is `None`, no benchmark path appears.

- [ ] **Step 4: Run tests to verify pass**

Run: `PATH="$HOME/.cargo/bin:$PATH" cargo test --manifest-path rust/Cargo.toml --locked singbox_config::tests benchmark::tests`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git -C /home/snake/Projects/llg add rust/src/benchmark.rs rust/src/singbox_config.rs rust/src/engine.rs
git -C /home/snake/Projects/llg commit -m "route benchmark tunnel copy and stage iperf3"
```

### Task 6: Client benchmark runner with timeout, cancel, and failure isolation

**Files:**
- Modify: `/home/snake/Projects/llg/rust/src/benchmark.rs`

**Interfaces:**
- Produces:
  - `pub(crate) enum Metric { UploadTcp, DownloadTcp, UploadLoss, UploadJitter, DownloadLoss, DownloadJitter }` (derive `Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord`).
  - `pub(crate) struct BenchmarkReport { pub tier: Tier, pub effective_udp_mbps: f64, pub direct: BTreeMap<Metric, Result<f64, String>>, pub llg: BTreeMap<Metric, Result<f64, String>> }` (derive `Clone, Debug, PartialEq`).
  - `pub(crate) fn run_comparison(layout: &Layout, manifest: &Manifest, tier: Tier, options: &BenchmarkOptions, cancel: &AtomicBool, progress: &mut dyn FnMut(String)) -> Result<BenchmarkReport, String>`.
- Internal test hook `fn execute_suite(tier, options, query: &mut dyn FnMut(Path, TestKind, Direction, f64) -> Result<String, String>, progress: &mut dyn FnMut(String)) -> BenchmarkReport` (query receives effective cap/rate) so orchestration can be unit-tested without spawning.

- [ ] **Step 1: Write failing tests**

- `execute_suite` with a fake query returning fixture JSON: report has all six metrics populated for both paths, effective UDP rate clamped, Direct/Llg values mapped correctly (UDP JSON populates both loss and jitter from one run).
- Fake query returns error for one cell: that cell is `Err`, all other cells still run and are populated.
- Timeout/cancel test (cfg(unix)): run a fake executable (`/bin/sh -c 'sleep 5'`) with a 100 ms timeout and assert it returns a timeout error quickly and the child is gone; cancel flag causes quick abort; no orphan.
- `run_comparison` missing running check is in caller; it stages iperf3 and errors clearly if config/dependency missing.

- [ ] **Step 2: Run tests to verify failure**

Run:
```bash
PATH="$HOME/.cargo/bin:$PATH" cargo test --manifest-path rust/Cargo.toml --locked benchmark::tests::execute_suite
PATH="$HOME/.cargo/bin:$PATH" cargo test --manifest-path rust/Cargo.toml --locked benchmark::tests::timeout
```
Expected: FAIL because runner does not exist.

- [ ] **Step 3: Implement runner**

- `run_comparison` loads config via `ops::config_summary(&layout).ok_or(...)`, derives direct target (`wg.resolve_vps_addr()`, port 5201) and tunnel target (`benchmark::server_wireguard_addr(&wg)`, port 5201), stages executables, calls `execute_suite` with a query that spawns the appropriate staged executable (`direct` for `Path::Direct`, `tunnel` for `Path::Llg`) with `build_iperf_args`, using timeout `duration + 10s`. `progress` emits `Running N of 8: Direct — TCP upload` etc. Order: for path in `[Direct, Llg]`: TCP upload, TCP download, UDP upload, UDP download; from each UDP run parse both loss and jitter.
- Child runner: spawn with stdout/stderr piped, drain both on reader threads, poll `try_wait` every ~50–100 ms, check `cancel.load(Ordering::Relaxed)`, on cancel/timeout `child.kill()` + `wait()`, join readers, return `Err("Benchmark canceled.")`, `Err("iperf3 timed out...")`, or parse error including truncated stderr/JSON error. Ensure child killed on all early returns (RAII guard if needed). Redact/log errors with `logging::log_component_line(..., "llg", ...)` without writing results.
- On cancel, `run_comparison` returns `Err("Benchmark canceled.")` and discards partial report.

- [ ] **Step 4: Run tests to verify pass**

Run: `PATH="$HOME/.cargo/bin:$PATH" cargo test --manifest-path rust/Cargo.toml --locked benchmark::tests`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git -C /home/snake/Projects/llg add rust/src/benchmark.rs
git -C /home/snake/Projects/llg commit -m "run benchmark suite with caps, timeouts, and cancellation"
```

### Task 7: Client Benchmarks tab and worker integration

**Files:**
- Modify: `/home/snake/Projects/llg/rust/src/gui.rs`

**Interfaces:**
- Consumes `benchmark::{BenchmarkOptions, BenchmarkReport, Path, payload_cap_mbps, udp_rate_mbps}` and runner.
- Produces `Tab::Benchmarks`, `Action::RunBenchmark { duration_secs: u32, udp_rate_mbps: f64 }`, `UiEvent::BenchmarkProgress(String)`, `ActionOutcome::BenchmarkDone(Box<BenchmarkReport>)`.

- [ ] **Step 1: Write failing GUI/action tests**

Add tests for helper functions (extract display/format helpers as pure functions):
- tab list includes Benchmarks and tab ordering/style helper;
- benchmark run enabled only when `!busy && engine running && config present && iperf3 ready`;
- effective rate/cap summary string for `C0-S1` and `C3-S3` matches header values;
- `Action::RunBenchmark` refused when engine not running or config missing or iperf3 not ready (using existing test fixture patterns);
- `ActionOutcome` message formatting for `BenchmarkDone` with mixed Ok/Err cells shows rows and `—` placeholders.

- [ ] **Step 2: Run tests to verify failure**

Run: `PATH="$HOME/.cargo/bin:$PATH" cargo test --manifest-path rust/Cargo.toml --locked gui::tests::benchmark_`
Expected: FAIL because tab/actions do not exist.

- [ ] **Step 3: Implement tab, state, worker, cancel, and rendering**

- Add state fields to `LlgApp`: `benchmark_duration_secs: u32` (default 5), `benchmark_udp_rate: String` (default `"10"`), `benchmark_report: Option<BenchmarkReport>`, `worker_cancel: Option<Arc<AtomicBool>>`. On `start_worker`, create `cancel` Arc and move clone into worker; `run_action_inner` gets a `cancel: &AtomicBool` parameter (update all existing test call sites to pass `&AtomicBool::new(false)`); `Action::RunBenchmark` checks `engine.is_running()`, config present, `iperf3` ready, parses/validates rate, then calls `benchmark::run_comparison` with `emit(UiEvent::BenchmarkProgress(...))`; extend `start_worker` closure to map `UiEvent::BenchmarkProgress` to `WorkerMessage::Progress`.
- Change `ActionOutcome`/`UiEvent` derives from `Eq` to `PartialEq` (f64 report); `finish_outcome` sets `benchmark_report = Some(*report)` and message `Benchmark complete.`; clear `worker_cancel` when done/error.
- `Tab::Benchmarks` between Traffic and About. UI states:
  - missing iperf3 -> text + button `Set up benchmark support` -> `start_worker(Action::InstallMissing, ctx)` (works even if only optional missing);
  - no config -> import prompt;
  - not running -> `Start LLG to benchmark through the tunnel.` and disabled run button;
  - ready -> VPS address, active tier, duration combo (3/5/10), UDP rate text field, effective cap summary, `Run benchmark`; while busy with benchmark running show existing progress text and `Cancel` button that stores true in `worker_cancel`.
  - Results: table with rows Upload (TCP), Download (TCP), Upload loss (UDP), Upload jitter, Download loss, Download jitter; columns Direct / Via LLG (Cx-Sy); format Mbps/percent/ms; error cells show `—`; list per-cell errors below; notes for cap, FEC, headroom, in-memory only. `*` mark capped values as in design.
- Ensure `busy` disables footer Start/Stop/Restart/Revert and settings edits while running.

- [ ] **Step 4: Run tests and full Rust checks**

Run:
```bash
PATH="$HOME/.cargo/bin:$PATH" cargo test --manifest-path rust/Cargo.toml --locked
PATH="$HOME/.cargo/bin:$PATH" cargo check --manifest-path rust/Cargo.toml --locked
```
Expected: all tests/checks pass (also run Windows target check in final validation task).

- [ ] **Step 5: Commit**

```bash
git -C /home/snake/Projects/llg add rust/src/gui.rs
git -C /home/snake/Projects/llg commit -m "add Benchmarks tab with direct vs LLG results"
```

### Task 8: Client documentation and notices

**Files:**
- Modify: `/home/snake/Projects/llg/README.md`
- Modify: `/home/snake/Projects/llg/docs/how-it-works.md`
- Modify: `/home/snake/Projects/llg/docs/quick-start.md`
- Modify: `/home/snake/Projects/llg/docs/linux-client.md`
- Modify: `/home/snake/Projects/llg/docs/windows-client.md`
- Modify: `/home/snake/Projects/llg/docs/troubleshooting.md`
- Modify: `/home/snake/Projects/llg/docs/security.md`

**Interfaces:**
- None (user documentation).

- [ ] **Step 1: Update client docs**

Document the **Benchmarks** tab, tests run, Direct vs Via LLG, active tier, 100 Mbps per-direction server cap (including FEC overhead), 95% headroom caps, effective-rate warning at high tiers, in-memory results, `iperf3` dependency/setup, server stack prerequisite and cloud firewall ports `5201/tcp` + `5201/udp` inbound (public direct; tunnel uses already-open WG path), no extra public port for tunnel/limiter, failure messages for missing/outdated server, and no CLI benchmark.

- [ ] **Step 2: Check docs references**

Run: `grep -R "Benchmarks\|5201\|100 Mbps\|iperf3" README.md docs/*.md`
Expected: the new documentation is present and no doc claims config/settings are required for benchmark target.

- [ ] **Step 3: Commit**

```bash
git -C /home/snake/Projects/llg add README.md docs/how-it-works.md docs/quick-start.md docs/linux-client.md docs/windows-client.md docs/troubleshooting.md docs/security.md
git -C /home/snake/Projects/llg commit -m "document VPS benchmarking and client bandwidth cap"
```

### Task 9: Deploy server stack and verify cap/endpoint

**Files:**
- Modify/deploy: `/opt/llg-server` on `root@llg01.es-mad.prod.zerith.cloud`
- Back up: `/opt/llg-server` (e.g., `/opt/llg-server-backup-benchmark-<timestamp>.tar.gz` or copy preserving permissions)

**Interfaces:**
- Consumes server changes from Tasks 1–2.

- [ ] **Step 1: Back up the remote stack**

Create a timestamped backup of `/opt/llg-server` on the server preserving permissions, excluding/including runtime data as appropriate; preserve `.env` and existing `wg-easy/etc_wireguard`, `npm-data`, `npm-letsencrypt`, `monitoring/data`. Record current container list and compose diff.

- [ ] **Step 2: Reconcile repository state safely**

The deployed stack has uncommitted local modifications and is behind the local repo. Compare `/opt/llg-server` working files with local `/home/snake/Projects/llg-server`; apply the new `iperf3/`, `limiter/`, compose, README, and license changes without overwriting deployed `.env`, timezone/host-specific differences, or persistent data. If pulling/committing on server is used, keep local changes merged in a commit or working patch so history is clear.

- [ ] **Step 3: Build and start new services**

On the server:
```bash
cd /opt/llg-server
podman compose -f docker-compose.yml up -d --build
```
Expected: `llg-iperf3`, `llg-limiter-udpspeeder`, `llg-limiter-wireguard` running; existing containers remain healthy.

- [ ] **Step 4: Verify server services, ports, and limiter rules**

On the server:
```bash
podman ps --format '{{.Names}} {{.Status}}'
podman exec llg-iperf3 iperf3 -v
podman exec llg-limiter-udpspeeder nft list table inet llg_limit
podman exec llg-limiter-wireguard nft list table inet llg_limit
podman port wg-easy | grep 5201
```
Expected: version `3.22.2`; both tables show input/output meter rules for ports `33820-33827`, `51820`, and `5201`; published `5201/tcp` and `5201/udp`; limiter containers show no unexpected caps/volumes.

- [ ] **Step 5: Verify public direct endpoint and cap**

From the Linux client host (with a temporary downloaded/installed `iperf3` 3.22.2), run public direct tests against `llg01.es-mad.prod.zerith.cloud:5201` (TCP and UDP) and confirm responses. Run an intentionally over-cap direct TCP test (e.g., uncapped or `-b 200M` for ~10 s) and verify the served rate stays around the 100 Mbps cap (accounting for meter burst/kernel accounting; check meter counters/drops on server). Do not leave test traffic running.

- [ ] **Step 6: Commit any server deployment-side repo changes**

If the synced `/opt/llg-server` git state is intentionally updated, commit locally in `/home/snake/Projects/llg-server` as needed; never commit deployed secrets or data. Keep backup available until validation passes.

### Task 10: Build and test Linux + Windows clients end-to-end

**Files:**
- Build artifacts: `/home/snake/Projects/llg/dist/llg-<version>-linux-x86_64`, `/home/snake/Projects/llg/dist/llg-<version>-windows-x86_64.exe` (existing build script naming)
- Test state on local Linux host and Windows VM.

**Interfaces:**
- Consumes Tasks 3–9.

- [ ] **Step 1: Run static/unit checks on client**

Run:
```bash
cd /home/snake/Projects/llg
PATH="$HOME/.cargo/bin:$PATH" cargo test --locked
PATH="$HOME/.cargo/bin:$PATH" cargo check --locked
PATH="$HOME/.cargo/bin:$PATH" cargo xwin check --tests --locked --target x86_64-pc-windows-msvc
```
Expected: all pass; adjust any platform-specific compile errors.

- [ ] **Step 2: Build release binaries**

Run `bash rust/build.sh` (or documented build command from `docs/building.md`), producing Linux and Windows binaries in `dist/`. Verify `--version` / file existence. Keep a copy of previous local binary if needed for rollback.

- [ ] **Step 3: Linux client real test**

Use the existing Linux LLG home (`~/.local/share/llg`) with imported config (`10.6.0.2/32` endpoint `llg01...:33820`) and current tier `C1-S1`.
- Launch the new Linux binary on the primary monitor. On the Benchmarks tab click **Set up benchmark support** if `iperf3` is missing; verify `iperf3` downloads, SHA-verifies, and installs.
- Start LLG; open Benchmarks; confirm VPS target, active tier `C1-S1`, and effective caps (upload `95/2=47.5`, download `95/2=47.5`; verify displayed values match formula).
- Run benchmark (default 5 s, UDP auto = 95% of slowest measured TCP path per direction); confirm all eight tests complete and table shows Direct `≈95 Mbps` TCP caps and Via LLG `≈47.5 Mbps` TCP caps (or server-limited values), plus UDP loss/jitter at the automatic rates, no errors.
- Verify server limiter counters increase and no unexpected settings/app changes (`llg-settings.json` unchanged); cancel a second run mid-way and confirm clear canceled message/no orphan `iperf3` process.
- Optionally exercise `C0-S1` or `C0-S0` via restart if time permits, checking caps update. Restore original `C1-S1` settings/config if changed.

- [ ] **Step 4: Windows client real test**

- Inspect Windows VM LLG home/config (`C:\Users\snake\AppData\Local\LLG`, Desktop `test.conf`/existing wireguard config) and ensure it targets `llg01...` server; do not overwrite existing config unless needed for test (back it up first).
- Copy the new Windows executable to a test path on the VM via `scp`; launch it on the VM desktop (through RDP/Remmina or an interactive scheduled task). Verify it opens and shows **Benchmarks**.
- Click **Set up benchmark support** if iperf3 missing; verify download/checksum and dependency ready. Start LLG (Windows may require elevation/UAC; use existing elevated context/approval mechanism, do not bypass security prompts).
- Run the benchmark against the VPS; confirm Direct and Via LLG results populate, no timeouts, and caps/notes are shown. Confirm no extra settings/apps changes and no leftover `iperf3.exe` process.
- If Windows firewall prompt appears, verify expected behavior and document/handle per app (LLG firewall rules should allow iperf3).

- [ ] **Step 5: Verify server cap under client load**

While a client benchmark runs or with a controlled direct test, check `nft list table inet llg_limit` meter counters/drops on server and confirm the 100 Mbps limit includes FEC overhead (e.g., at a tier > S0/C0 outer wire rate tracked by server stats stays at/below ~100 Mbps). Record observed evidence for final report; stop all test traffic.

- [ ] **Step 6: Final cleanup and report**

Restore any test config/tier changes, remove only test artifacts you created, confirm both git repos clean except intended commits, and report commands/tests/results including any limitations (e.g., VM/RDP interaction, live VPS restart effects).
