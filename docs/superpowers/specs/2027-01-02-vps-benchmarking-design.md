# VPS benchmarking (direct vs LLG) and per-client bandwidth cap — design

Date: 2027-01-02
Status: implemented and tested; amended below for WireGuard-only manual-ladder benchmarking

## Amendment — WireGuard-only authenticated endpoint and manual tier ladder

The `iperf3` endpoint is no longer publicly accessible: `llg-server` publishes
no host port for `5201`, binds `iperf3` only to the WireGuard server address
(`10.6.0.1:5201`), and clients reach it only through their authenticated
WireGuard tunnel. TCP/UDP `5201` stays closed on the public cloud firewall.

The Direct-vs-Via-LLG comparison is therefore replaced by a tunnel-only
**manual tier ladder**:

- Benchmark only the active/applied tunnel tier; pending tier edits require
  **Restart LLG** before running.
- Start at `C0-S0` as the no-FEC baseline, then raise tiers, restart LLG, and
  rerun. Results accumulate in memory for the session keyed by `Cx-Sy`, with a
  **Clear results** action.
- Each run performs 4 tests (TCP upload/download then UDP upload/download).
  UDP targets 90% of that tier's measured TCP throughput per direction,
  bounded by the tier/server cap (no separate UDP max-rate field).
- Server per-client 100 Mbps outer caps remain in place (including FEC), and
  the limiter/iperf3 topology simplification remains as implemented.

## Intent and why

Let an LLG user measure the path between their PC and their LLG VPS and see the
effect of LLG's tunnel/FEC clearly:

- TCP upload and download throughput (single stream).
- UDP packet loss and jitter, in both directions.
- The same measurements **Direct** (PC → ISP → VPS) and **Via LLG**
  (PC → ISP → VPS through the active WireGuard + UDPspeeder tunnel and tier).

The comparison answers whether LLG helps on this connection and gives a
before/after view when tuning the `C`/`S` tiers. Both ends are implemented: the
LLG client gains a **Benchmarks** tab and a bundled `iperf3` dependency, and
`llg-server` gains an `iperf3` service plus a server-side **100 Mbps per-client
cap in each direction that includes WireGuard, UDPspeeder FEC, and UDP/IP
overhead**. Results are local and never uploaded automatically.

## Goals

- Add a **Benchmarks** tab to the LLG GUI that runs one guided comparison and
  shows Direct and Via LLG results side by side.
- Measure TCP upload/download throughput, UDP upload/download packet loss, and
  UDP upload/download jitter using `iperf3` JSON output.
- Use the imported WireGuard config to target the VPS automatically; no manual
  server address entry.
- Run the Via LLG tests through the real active LLG tunnel and selected FEC tier,
  without adding `iperf3` to the user's routed Applications list.
- Add a pinned, verified `iperf3` dependency to LLG for Linux and Windows, using
  the existing download/verification flow where compatible.
- Add an `iperf3` server service to `llg-server`'s Compose stack, reachable both
  directly on the VPS public `5201` port and through WireGuard at the server's
  WireGuard address.
- Enforce on `llg-server` a **per-client 100 Mbps cap separately for upload and
  download**, measured on the outer packets so FEC recovery packets count.
- Keep the public benchmark endpoint bounded and non-privileged, and document
  that both sides must be updated together.

## Non-goals

- Benchmark history, charts, or persistent result files.
- A public/custom `iperf3` server picker or public internet server presets.
- A CLI benchmark command; this version is GUI-only.
- Changing or bypassing the active tier automatically during a benchmark.
- Testing multiple tiers or multiple VPSes in one run.
- Measuring latency/ping, DNS, or traffic beyond the VPS.
- Adding authentication or per-user accounts to the `iperf3` endpoint.
- Automatically deploying or modifying the server stack from the LLG client.
- A host-wide bandwidth cap for non-LLG services (nginx-proxy-manager,
  Grafana, SSH, etc.). The cap covers LLG's client paths and benchmark endpoint.
- Aggregating several simultaneous outer connections from one device into one
  100 Mbps cap (see the per-client definition below).

## Anti-goals / failure conditions

- Reporting a result as comparable when one path failed or a server was busy.
- Silently routing the user's applications differently, or adding an internal
  benchmark entry to `llg-settings.json` / the Applications tab.
- Parsing human-readable `iperf3` text output instead of JSON.
- Leaving an `iperf3` child process running after a test times out, is canceled,
  or fails.
- Enforcing the server cap only inside `wg0` (payload) where FEC recovery packets
  would escape the 100 Mbps limit.
- Letting a benchmark attempt more outer traffic than the 100 Mbps per-direction
  cap at a high FEC tier.
- Exposing the server `iperf3` process as root, with extra capabilities, or
  without a bound safety limit.
- Writing benchmark results or server credentials to logs or diagnostics.
- Breaking existing LLG installs that do not yet have `iperf3` installed, or
  breaking dependency-update parsing on older LLG clients.

## Constraints and findings

- LLG is a native Rust/egui client for Linux and Windows with an existing worker
  pattern in `gui.rs`, runtime dependency installation in `deps.rs` /
  `manifest.rs`, and tabs Config, Applications, Traffic, About.
- Existing routing uses `sing-box` TUN process rules (`process_name` or
  `process_path`) to send selected apps to the `llg-wg` outbound; everything
  else is `final: direct`. On Windows the outbound binds `llg-wg`; on Linux
  `sing-box` uses its WireGuard endpoint to local `speederv2`.
- An `iperf3` tunnel run must therefore be matched by a process-path rule, while
  a direct run must not be matched. The benchmark needs distinct executable
  paths for the two runs.
- The LLG engine currently starts from the settings snapshot and does not reload
  its routing rules while running. The benchmark should work with the engine
  already running, without forcing a restart.
- `llg-server` uses Compose with `wg-easy` on the Docker network at
  `10.42.42.42`; its WireGuard interface is configured separately (the deployed
  stack uses `10.6.0.1/24`, with a client config such as `10.6.0.2/32`). A
  container sharing `wg-easy`'s network namespace can listen on port `5201` on
  all interfaces, making it reachable as `VPS_PUBLIC_IP:5201` through a
  published port and at the WireGuard server address (`10.6.0.1:5201` in the
  deployed stack) through the tunnel. The client derives the server WireGuard
  address as the first host (`.1`) of the first IPv4 tunnel address's /24
  (for example `10.6.0.2/32` -> `10.6.0.1`), rather than hardcoding a Docker
  network address.
- LLG FEC tiers multiply traffic: `1:N` sends `N` recovery packets per original
  packet, so outer traffic is `(N+1)×` payload traffic (`C1`/`S1` = 2×,
  `C3`/`S3` = 10×, `C7`/`S7` = 200×). With the server cap including FEC, the
  usable payload through LLG at tier `Cx-Sy` is roughly `100 Mbps / multiplier`
  per direction, less any protocol/header overhead.
- nftables supports per-key `meter` rules with `limit rate over ...` byte-rate
  policing. A named dynamic set keyed by the outer client endpoint can enforce a
  rate per flow without a userspace polling loop, no per-client setup, and sees
  packets before/after the tunnel where FEC and WireGuard overhead are still
  present. Rules can be installed in a container network namespace with
  `CAP_NET_ADMIN`.
- `iperf3` 3.22.2 is the pinned version. The official release provides source
  only; `userdocs/iperf3-static` publishes 3.22.2 static `iperf3-amd64` and
  `iperf3-amd64-win.zip` assets. The client manifest supports archive
  installation; single-file Linux assets need raw-file handling. Older LLG
  clients deserialize the whole remote manifest with `ArchiveKind` limited to
  `zip`/`targz`/`msi`; adding a new `raw` value to the shared remote manifest
  would make old clients reject the entire manifest. The new dependency
  definition must stay out of the shared remote manifest body until a
  compatibility plan exists.
- The server stack targets a 1-vCPU / 1-GB VPS, so new containers must be tiny
  and idle-cheap; nftables rules live in the kernel and an idle keeper process
  adds minimal memory.
- Packet loss and jitter require UDP; TCP is used for throughput. `iperf3` UDP
  reports both values in its JSON `end.sum` summary.
- UDP payload is kept at `1200` bytes to fit inside LLG's 1400-byte tunnel MTU
  without fragmentation on both paths.
- Traffic statistics are in-memory only; benchmark results follow the same
  privacy rule and are not persisted. Endpoint/IP redaction remains in logs.

### Per-client definition for the server cap

The server cap is per **outer client endpoint/flow**:

- UDPspeeder path: one client's outer UDP connection (public source endpoint
  and tier port), keyed by source endpoint on upload and destination endpoint
  on download. LLG uses one active `speederv2` connection per client.
- Direct WireGuard path: one client's outer WireGuard UDP endpoint on port
  `51820`, keyed the same way.
- Benchmark endpoint: one client endpoint on port `5201` (TCP or UDP).

This keeps multiple clients behind one NAT separate (they use different source
ports/WireGuard peers). It is not an aggregate cap across multiple simultaneous
outer connections from the same device; a malicious device opening multiple
connections is outside this feature's threat model.

## Approaches considered

1. **Paired Direct-vs-LLG benchmark against the VPS endpoint (chosen).** The
   client and `llg-server` coordinate on port `5201` and the VPS public/WireGuard
   addresses. The client runs the same `iperf3` test suite against both paths.
   Gives an attributable comparison of the first hop and active FEC tier.
2. **Client-only with public or custom `iperf3` servers (rejected).** No server
   change, but tests include the path beyond the VPS, public servers are
   unreliable/rate-limited and often disable UDP, and results cannot isolate
   LLG's first-hop effect.
3. **Tunnel-only test against the VPS (rejected).** Requires the server change
   but provides no baseline showing whether LLG improved the connection.

For the server-side bandwidth cap, the alternatives were:

- **Shape `wg0` payload only (rejected).** It would miss FEC recovery packets,
  so outer traffic could far exceed 100 Mbps at higher tiers.
- **Poll per-client stats and create tc classes dynamically (rejected as first
  choice).** Extra userspace daemon and per-client state, and it races with new
  connections.
- **Chosen: nftables per-flow byte meters on the outer packets** installed by
  tiny sidecars sharing the `udpspeeder` and `wg-easy` network namespaces. One
  static ruleset per namespace, kernel-enforced, includes FEC/WireGuard/header
  bytes, and no per-client control loop.

## Design

### User experience (Benchmarks tab)

Add a **Benchmarks** tab between **Traffic** and **About**.

- If `iperf3` is not installed, show a short explanation and a button that runs
  the existing dependency setup action (`InstallMissing`), which installs any
  missing runtime components including `iperf3`.
- If no WireGuard config is imported, show that a config is required.
- If LLG is not running, show **Start LLG to benchmark through the tunnel.** The
  comparison button is disabled; the direct-only mode is not offered.
- Otherwise show:
  - The VPS endpoint derived from the imported WireGuard config.
  - The active tier (`C0-S1`, etc.) that the Via LLG run will use.
  - **Test duration** selector: 3 s / 5 s / 10 s / 30 s (default 5 s).
  - **UDP max rate** ceiling in Mbps for the loss/jitter tests: 1–100, default
    100. UDP tests automatically use **95% of the slowest measured TCP path for
    each direction**, bounded by this ceiling and the 100 Mbps/FEC tier cap.
  - The effective rates after applying the automatic UDP rate, ceiling, 100 Mbps
    cap, and tier multiplier, with a note when a test is capped.
  - **Run benchmark** button.
- While running, show progress (`Running 4 of 8: Via LLG — UDP upload`), a
  **Cancel** button, and disable engine-changing actions through the existing
  `busy` state. Starting, stopping, or restarting LLG, or editing settings,
  while a benchmark runs must not be possible.
- On completion show a table with the current tier and these rows:

  ```text
                     Direct      Via LLG (C0-S1)
  Upload (TCP)       95.0 Mbps*  47.5 Mbps*
  Download (TCP)     95.0 Mbps*  47.5 Mbps*
  Upload loss (UDP)  0.8%        0.0%
  Upload jitter      12.1 ms     6.4 ms
  Download loss      2.1%        0.0%
  Download jitter    28.4 ms     14.2 ms
  ```

  `*` marks a rate-capped cell, with a note that the server caps each client at
  100 Mbps per direction including FEC and the client targets 95% for headroom.
  Failed cells show `—` with a short error line beneath the table; remaining
  tests still run when one test fails. A server that is missing, busy, or not
  updated produces a clear error mentioning the VPS endpoint/port. Results stay
  in memory for the session and are cleared when a new run starts; there is no
  history or export in this version.
- Add a short note: **Via LLG uses the active tunnel and FEC tier; loss and
  jitter are measured after FEC as the game sees them, and the server's
  100 Mbps cap counts FEC overhead.**

### Test suite and cap calculation

Each benchmark runs eight short tests per path, sequentially, in a deterministic
order so failures are easy to explain:

1. TCP upload: client → server (`iperf3 -c HOST -p 5201 -t DUR -P 1 -J`).
2. TCP download: server → client (add `-R`).
3. UDP upload: client → server at the calculated rate
   (`-u -b RATEM -l 1200 -t DUR -P 1 -J`).
4. UDP download: server → client (add `-R`).

Direct tests run against the VPS public address resolved from
`WgConfig::resolve_vps_addr()` on port `5201`. Via LLG tests run against the
derived server WireGuard address (first host `.1` of the first IPv4 tunnel
address's /24, for example `10.6.0.2/32` -> `10.6.0.1:5201`); the tunnel routes
that destination through `llg-wg` and the active FEC tier. If no IPv4 tunnel
address is available, the benchmark tab reports that it cannot derive the
tunnel target. Paths are run Direct then Via LLG.

**Cap calculation:** the server's enforced limit is `100 Mbps` per direction on
outer IP packet bytes. The client uses a 5% headroom target of `95 Mbps` so UDP
headers, WireGuard framing, FEC framing, and bursts do not immediately trip the
server policer.

- `multiplier(direction)` is `(N + 1)` from the active peer's FEC tier `1:N`
  (`C` for upload, `S` for download; `S0` = multiplier 1).
- Via LLG inner payload cap per direction = `min(100, 95 / multiplier)` Mbps
  (the `100` cap is not binding once the 95 Mbps headroom is applied; use
  `95 / multiplier`).
- Direct TCP tests are capped at `95 Mbps` so the comparison respects the same
  client cap and cannot saturate the VPS.
- TCP tests always include `-b <cap>` on both paths; these are capped speed
  tests, not uncapped line-rate tests.
- Tests run TCP first, then UDP, so UDP can use the measured link rate:
  Direct TCP upload, Direct TCP download, Via LLG TCP upload, Via LLG TCP
  download, Direct UDP upload/download, Via LLG UDP upload/download.
- For each direction, `slowest_tcp` is the minimum measured TCP throughput among
  the successful Direct and Via LLG runs in that direction (if only one path
  succeeded, use that one; if neither succeeded, fall back to the ceiling).
- The effective UDP offered rate per direction is
  `min(UDP max rate ceiling, 0.95 * slowest_tcp, 95 / multiplier)` using the
  active tier's multiplier for that direction (with a small positive floor so a
  test rate is always valid). The **same effective rate** is used for Direct
  and Via LLG UDP tests so loss/jitter compare equal offered load. This targets
  95% of the slowest link rather than saturating it; if the tier/server cap or
  ceiling reduces the rate, the tab shows the actual effective rate and warns
  when it is very low so the user knows a high FEC tier leaves little test rate.
- Examples: with measured upload 30 Mbps (slowest path) and download 50 Mbps at
  `C0-S1`, UDP upload uses `28.5 Mbps` and download uses
  `min(47.5, 0.95 * 50) = 47.5 Mbps` after the tier cap. `C3-S3`, ceiling
  100 Mbps with both TCP directions ≥ 100 Mbps: UDP/TCP payload cap
  `95/10 = 9.50 Mbps`; `C7-S7`: UDP/TCP payload cap ≈ 0.475 Mbps.

- Use the bundled `iperf3` binary through two distinct execution paths:
  - `platform_dir/benchmark/iperf3-tunnel[.exe]` — matched by a hidden
    process-path rule always present in generated `sing-box` configs.
  - `platform_dir/benchmark/iperf3-direct[.exe]` — not matched, so it uses the
    existing `final: direct` behavior.
  - At benchmark start, sync the installed, verified `iperf3` binary into those
    two paths (hardlink/copy, preserving executable mode) so installing or
    updating `iperf3` while LLG is running cannot change the configured path.
- The hidden tunnel rule is path-specific and does not modify settings or the
  Applications tab. Benchmark traffic appears as **Other routed** in Traffic.
- Run each child with a timeout of `duration + 10 s`; on timeout, cancel, or
  GUI/worker shutdown, terminate/kill the child and never leave an orphan.
  Canceling discards the partial comparison and reports that it was canceled.
- Use `iperf3 -J`; parse only JSON. For throughput, read the `end` summary
  matching the direction (client sent for upload, client received for download).
  For UDP, read `end.sum.lost_percent` and `end.sum.jitter_ms` and reject a
  summary with zero packets or missing fields. No locale-dependent parsing.

### Client architecture

- New module `benchmark.rs` (or similarly named) owns command construction,
  cap calculation, JSON parsing, measurement types, target derivation,
  executable staging, child timeout/kill, and error mapping; it does not depend
  on egui.
- `gui.rs` adds the `Benchmarks` tab, benchmark form/result state, and a worker
  action (for example `RunBenchmark { duration, udp_rate }`) using the existing
  worker/message pattern with progress messages. Cancellation is signaled
  through a shared flag/channel owned by the worker and checked between tests
  and while waiting for the child.
- `singbox_config.rs` includes the hidden path rule for the stable tunnel copy
  whenever generating config; it is not derived from `settings.apps`.
- `gui.rs` / actions stage the two `iperf3` copies and derive targets only after
  confirming LLG is running, config is present, and the dependency is ready.
- Dependency/manifest changes:
  - Add `iperf3` `3.22.2` for both platforms using pinned SHA-256:
    - Linux raw binary from `userdocs/iperf3-static` 3.22.2 `iperf3-amd64`,
      installed as `iperf3`.
    - Windows zip from the same release's `iperf3-amd64-win.zip`, installed as
      `iperf3.exe`.
  - Add raw single-file support to the dependency installer, with the same
    HTTPS, size, SHA-256, and executable-mode handling as archived components.
  - **Older-client compatibility:** do not add a `raw` entry to the shared
    remote runtime manifest that older clients fetch/deserialize. Keep the
    existing shared runtime manifest parseable with only `zip`/`targz`/`msi`.
    New LLG carries the `iperf3` dependency in a separate embedded benchmark
    dependency definition (merged for `Manifest::embedded()` / setup and
    diagnostics) and installs/updates `iperf3` with LLG releases; the existing
    remote dependency-update flow continues to update the existing shared
    components. Add a comment/test documenting that publishing raw entries on
    the shared remote manifest would break pre-benchmark clients.
  - `iperf3` is included in dependency status/setup, diagnostics, and Windows
    firewall allow rules in the new client.
- Add an `iperf3` license notice (`BSD-3-Clause`) to LLG's third-party notices
  and `licenses/`.

### Server architecture (`llg-server`)

#### iperf3 endpoint

- Add `iperf3/` with a pinned official `iperf-3.22.2.tar.gz` (verified against
  the embedded SHA-256), a multi-stage Dockerfile building `iperf3` from source
  on `debian:trixie-slim`, and a non-root runtime user. The image contains
  only the `iperf3` binary and minimal runtime files.
- Add a Compose service `iperf3` (container `llg-iperf3`) built from that
  directory that:
  - uses `network_mode: "service:wg-easy"` and depends on `wg-easy`;
  - listens on TCP+UDP port `5201` inside the shared namespace, so it is
    reachable both publicly via the host port and through WireGuard at the
    server's WireGuard address (`10.6.0.1:5201` in the deployed stack);
  - runs as non-root with `read_only: true`, `cap_drop: [ALL]`,
    `no-new-privileges`, and no volumes;
  - runs `iperf3 -s -p 5201 --server-bitrate-limit 1G` as a coarse safety
    ceiling. The authoritative 100 Mbps per-client cap is enforced by the
    outer packet limiter below; the iperf3 limit is not the per-client cap.
- Publish `5201/tcp` and `5201/udp` on the `wg-easy` service (host
  `0.0.0.0:5201`), because published ports belong to the shared network
  namespace. No extra network or route is needed.
- The server's `iperf3` answers the same single test on both paths; direct and
  tunnel tests run sequentially, so one server process is sufficient. A
  concurrent test from elsewhere makes the endpoint busy, which the client
  reports as a failed cell/error.

#### 100 Mbps per-client outer traffic cap

Enforce the cap with nftables per-flow byte meters in the network namespaces
where outer packets are visible, so FEC recovery packets and WireGuard/UDP/IP
overhead are counted. Add a small shared image/service under e.g. `limiter/`
(Debian slim + `nftables` package) that applies a static ruleset and stays alive
as a network-namespace keeper:

- `limiter-udpspeeder` shares `network_mode: "service:udpspeeder"`; it applies
  rules to the shared namespace's `inet` family:
  - upload outer (client → VPS): match outer UDP destination ports
    `33820–33827`; per-key meter on the client endpoint
    `(source IP, source port, destination port)`; drop packets over 100 Mbps;
  - download outer (VPS → client): match outer UDP source ports `33820–33827`;
    per-key meter on `(destination IP, destination port, source port)`; drop
    packets over 100 Mbps;
  - both IPv4 and IPv6 selectors.
  - This counts the UDPspeeder outer datagrams including FEC recovery packets,
    WireGuard ciphertext, and IP/UDP headers.
- `limiter-wireguard` shares `network_mode: "service:wg-easy"`; it applies:
  - outer direct-WireGuard UDP on destination/source port `51820`, keyed by the
    client endpoint, same 100 Mbps per-direction meters (IPv4 and IPv6);
  - the benchmark endpoint on port `5201` for both TCP and UDP, per remote
    endpoint and direction, at 100 Mbps, so the direct benchmark path is also
    capped at 100 Mbps and cannot exceed the per-client limit;
  - both IPv4 and IPv6 selectors.
  - Internal UDP `51820` traffic forwarded by `udpspeeder` is already bounded by
    the outer UDPspeeder limiter; the extra inner match is harmless but not
    relied upon for the FEC-inclusive cap.
- Both namespaces use a dedicated nftables table (e.g. `inet llg_limit`) so
  existing iptables/nftables rules are untouched. Meter entries age out via set
  timeouts so idle clients leave no lasting state. Rate limit is 100 Mbps
  (`12.5 MB/s` at the netfilter byte counter) per direction. nftables' byte
  `limit` has a minimum token bucket equal to one second of the configured
  rate (12.5 MB at 100 Mbps), so a short burst can exceed the nominal rate by
  up to that bucket; sustained throughput is capped at 100 Mbps. Benchmark
  tests target 95% and therefore remain below the sustained cap; if tighter
  short-window policing is required later, a tc per-flow policer/shaping
  design is the alternative. FEC/cap overhead is counted by the kernel in IP
  packet bytes; Ethernet framing is not counted.
- Both limiter sidecars run with only `CAP_NET_ADMIN` (all other capabilities
  dropped), `no-new-privileges`, `read_only: true`, no volumes except their
  read-only ruleset, and `depends_on` their primary service. They are tiny
  idle processes; the actual limiting is in-kernel. Container names e.g.
  `llg-limiter-udpspeeder`, `llg-limiter-wireguard`.
- The limiter is enabled automatically with the stack; no per-client
  configuration. The 100 Mbps value is fixed in this version and centralized in
  the rule file/script. The cap applies separately to upload and download, so a
  client can use up to 100 Mbps in each direction simultaneously.
- Update `.env.example` only if needed (no new required secrets), and
  `llg-server` README:
  - document `iperf3` and the limiter services/network namespaces, ports
    (`5201/tcp+udp` public, server WireGuard address `:5201` via tunnel; the
    deployed stack uses `10.6.0.1`), non-root/limit
    notes, and the both-sides-update requirement;
  - state clearly that the 100 Mbps cap per direction includes WireGuard/FEC/
    UDP/IP overhead, is per outer client endpoint, and covers LLG paths plus
    the benchmark endpoint;
  - verification commands for container state, nftables rules/meters, and port
    publication, plus the warning that the public benchmark endpoint is
    unauthenticated.
- Add the `iperf3` BSD-3-Clause license text to `llg-server/licenses/` and its
  README notices.

### Documentation and compatibility

- Update LLG README, `how-it-works.md`, quick-start, Linux/Windows client guides,
  troubleshooting, and security docs where relevant: new tab, `iperf3`
  dependency, server-stack prerequisite, what Direct vs Via LLG means, what
  loss/jitter after FEC means, active-tier usage, the 100 Mbps server cap and
  resulting test caps, no persistent results, and the public benchmark
  endpoint's limits.
- Update `llg-server` README with deployment/upgrade, cap behavior, and
  verification steps.
- Existing users without `iperf3` remain able to start/stop LLG; only the
  benchmark tab says setup is needed. Settings schema stays unchanged. Older
  clients can still parse the shared remote runtime manifest because no new
  archive kind is published there.

## Testing and verification

- Client unit tests:
  - cap calculation for every tier/direction, including automatic UDP rate
    from 95% of the slowest measured TCP path per direction, ceiling, tier/site
    clamping, 95% headroom, and direct path caps;
  - command construction for all eight test variants (TCP/UDP, upload/download,
    duration/rate/cap, port, single stream, payload size, JSON flag);
  - JSON parsing for TCP and UDP summaries, missing/zero-packet/malformed
    output, and direction selection;
  - target derivation and validation of duration/rate;
  - generated `sing-box` config contains the hidden tunnel-copy path rule and
    does not add anything to `settings.apps`;
  - embedded benchmark dependency includes `iperf3` 3.22.2 for Linux/Windows,
    raw-file install/extract behavior, SHA-256 verification, compatibility
    guard, and the shared remote manifest remains free of `raw` entries;
  - benchmark worker/action refuses when not running, config missing, or
    dependency missing; failure of one cell continues the rest and maps to UI
    state; cancel/timeout kills the child (with a fake/echo child in tests).
- Server verification:
  - build the `iperf3` Docker image from the pinned source and verify version
    `3.22.2`;
  - build the limiter image and validate its nftables ruleset syntax
    (`nft -c -f`), including IPv4/IPv6 and TCP/UDP 5201 rules;
  - validate Compose config and, where the environment permits, start the stack
    and smoke-test TCP/UDP against the container (both direct published port and
    from the wg-easy namespace/tunnel address if available);
  - confirm the limiter containers are non-root/only `NET_ADMIN`/read-only, the
    `iperf3` container is non-root and bounded, and both limiter rulesets are
    loaded in their target namespaces;
  - if feasible in the test environment, drive an outer flow above 100 Mbps in
    a network namespace and confirm nftables counters/meter drops traffic while
    a sub-100 Mbps flow passes; document the manual test if kernel/container
    permissions prevent it locally.
- Full checks: `cargo test --locked`, `cargo check --locked` in LLG; server
  Compose config/build checks; update docs and license/notice checks. Manual
  end-to-end check on a VPS/Windows+Linux client when available: benchmark
  succeeds Direct and Via LLG at `C0-S1`, then at another tier, values respect
  the 100 Mbps/FEC cap, and missing server/port produces clear errors.

## Builder calls settled in review

- Fixed VPS benchmark port is `5201`; no user-entered host/port in this version.
- Default duration 5 s (3/5/10/30 selectable); UDP rate = 90% of measured TCP
  throughput per direction, bounded by the tier/server cap (no separate UDP
  max-rate field); UDP payload 1200 bytes, one stream.
- Tunnel target is the derived server WireGuard address (`<first-three-octets
  of first IPv4 tunnel address>.1:5201`; deployed stack gives `10.6.0.1:5201`);
  direct target is the VPS endpoint from the imported WireGuard config.
- Benchmark is only offered while LLG is running; results are in-memory only.
- Server cap is 100 Mbps per outer client flow in each direction (upload and
  download separately), measured on IP packet bytes including FEC/WireGuard
  overhead. It covers LLG tunnel paths and benchmark port 5201.
- Benchmark test payload targets 95% of the cap for safety: Direct TCP cap
  95 Mbps; Via LLG per-direction cap `95 / (N + 1)` Mbps; UDP uses the same
  capped inner rate on both paths. Effective rates are shown in the UI.
- Fixed port `5201`; iperf3 `--server-bitrate-limit 1G` is only a coarse
  safety ceiling.
- Client uses pinned 3.22.2 static binaries from `userdocs/iperf3-static`; server
  builds 3.22.2 from the official source tarball.
- Older clients' manifest compatibility: new `raw` dependency handling stays
  out of the shared remote manifest body; `iperf3` is embedded with new LLG
  releases and installed via setup.

## Left to the builder

Exact UI wording/layout, module and action names, how cancellation is signaled
and children are terminated portably on Linux/Windows, exact embedded benchmark
dependency representation/merge code, exact nftables rule syntax/meter timeout/
burst values, limiter container names and rule-file layout, Dockerfile build
flags, iperf3 entrypoint script details, exact log messages, and documentation
phrasing. The builder may settle these without changing the behavior above.
