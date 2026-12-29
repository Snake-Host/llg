# Live per-app traffic before and after FEC

## Intent and why

LLG users choose an FEC tier without seeing what it costs in bandwidth. The goal is a live view of upload and download speeds for each routed app, showing traffic entering LLG before FEC and the bandwidth carried after FEC, so the real cost of the selected tier is visible while apps are in use.

## Goals

- While LLG is running, show live upload and download speeds for every configured routed app.
- Show each app's exact before-FEC speed, measured by `sing-box` as app payload entering the `llg-wg` path.
- Show an estimated after-FEC speed per app by applying the measured tunnel-wide FEC ratio in the same direction.
- Show exact LLG tunnel totals before and after FEC, separate from the per-app estimates.
- Work on Linux and Windows with the existing pinned `sing-box` and `speederv2` binaries; no server changes or additional runtime components.
- Keep measurement best-effort: a measurement failure must never stop or prevent LLG from starting.
- Split the GUI into three tabs: **Config** for setup and connection controls, **Applications** for routed apps, and **Traffic** for live per-app speeds.

## Non-goals

- No traffic history, database, charts over time, or persistence across runs.
- No per-connection, per-domain, or per-destination breakdown.
- No exact per-app attribution of FEC packets.
- No live traffic display in `llg run`, `llg status`, or diagnostics export.
- No changes to settings schema, tier behavior, or server configuration.

## Anti-goals

- Do not report a proportional estimate as if it were exact; per-app after-FEC values must be visibly marked as estimates.
- Do not expose the local statistics API beyond loopback or log its secret.
- Do not log or export per-app traffic details; statistics stay in memory for the current run.
- Do not make LLG startup or engine health depend on the statistics collector.

## Constraints and findings

- `sing-box` 1.14.11 is built with `with_clash_api` but not `with_v2ray_api`. Its Clash API `/connections` endpoint returns active connections with `metadata.processPath`, `chains`, and cumulative `upload`/`download` byte counters. Connections routed to `llg-wg` have `llg-wg` in `chains`.
- `speederv2` supports `--report <seconds>`. On the client it logs cumulative counters once per period:
  `[report]client-->server:(original:A pkt;A byte) (fec:B pkt,B byte) server-->client:(original:C pkt;C byte) (fec:D pkt,D byte)`
  Here `original` is before FEC and `fec` is after FEC. `speederv2 --disable-color` removes ANSI escapes from the line.
- LLG already routes selected processes in `sing-box` to the `llg-wg` endpoint/outbound, and captures child stdout/stderr line-by-line for logging. Both platforms share the same routing tag.
- After WireGuard merges the routed apps into one encrypted UDP stream and `speederv2` adds FEC recovery packets across that stream, recovery packets cannot be assigned to one app. Exact after-FEC attribution per app is therefore not available without changing the tunnel architecture.

## Approaches considered

1. **Tap the existing components (chosen).** Enable `sing-box`'s loopback Clash API and `speederv2 --report 1`, collect samples in the LLG supervisor, and show a live Traffic section in the GUI. Per-app before-FEC values and tunnel totals are measured; per-app after-FEC values are estimated using the measured tunnel-wide ratio. Uses existing binaries, works on both platforms, and measures at the actual FEC boundary.
2. **OS-level per-process and interface accounting.** Platform-specific `/proc` or ETW/WFP plus interface counters. More privileged/platform-specific code, and still cannot attribute the shared FEC stream per app.
3. **Instrument `speederv2` or run a separate tunnel per app.** Could make FEC accounting exact per app, but requires a maintained fork or server-side changes and much more complexity. Not justified for a live display.

## Definitions and calculation

All live rates are byte deltas divided by actual elapsed seconds between source readings, not nominal poll intervals. Rates cover the most recent reading window rather than the whole session.

- **App before FEC:** exact upload/download rate for a process from Clash API connection deltas, considering only connections whose `chains` includes `llg-wg`. Counts app payload observed by `sing-box` before WireGuard encapsulation.
- **Tunnel before/after FEC:** exact rates derived from `speederv2` report deltas:
  - upload before = client-to-server `original`
  - upload after = client-to-server `fec`
  - download before = server-to-client `original`
  - download after = server-to-client `fec`
  - These are `speederv2`'s own byte counters (including its FEC framing, excluding OS IP/UDP headers).
- **After-FEC ratio:** for each direction, `ratio = tunnel_after_rate / tunnel_before_rate`. If tunnel before rate is zero, no ratio is available and per-app after-FEC estimates show no value rather than zero.
- **App after FEC (estimated):** `app_before_rate * ratio` for the same direction.
- **LLG total:** the exact tunnel before/after rates. It can be higher than the sum of app rows because of WireGuard/UDP and `sing-box` framing differences.

## User experience

The main window gets a tab bar with three tabs:

- **Config** (default): Dependencies, WireGuard, Routing tier, the LLG start/stop group, and the bottom actions (Reset to defaults, diagnostics, Open logs).
- **Applications**: the routed application list with Remove buttons, Add application..., and the existing stop-LLG-to-edit hint.
- **Traffic**: the live per-app Traffic table and its explanatory notes.

The Add application dialog remains a modal window over the active tab. Shared status messages, errors, and the busy spinner are rendered outside the tab contents so feedback from any tab is visible regardless of which tab is selected.

The **Traffic** tab contains the Traffic group:

```text
Traffic
Application   Up before    Up after*    Down before   Down after*
CS2           12.4 KiB/s   136 KiB/s    84.0 KiB/s    924 KiB/s
Firefox       0 B/s        0 B/s        0 B/s         0 B/s
Other routed  0 B/s        0 B/s        0 B/s         0 B/s
LLG total     12.8 KiB/s   141 KiB/s    85.0 KiB/s    938 KiB/s

* After FEC per app is estimated from the measured LLG tunnel ratio.
  App rows count app payload; LLG total includes tunnel overhead.
```

- When stopped, the group says to start LLG to see live traffic.
- Rows appear in configured application order, always including zero values. If a routed `llg-wg` connection cannot be matched to a configured app or has no process path, its bytes appear under **Other routed** so they are not silently dropped.
- Rate formatting uses B/s below 1024, KiB/s below 1024², and MiB/s above, with one decimal for KiB/s and two for MiB/s.
- The table updates about once per second. Until both sources have a reading, values show a measuring/placeholder state; if a source becomes unavailable for more than 3 seconds or repeatedly fails, the group shows that traffic measurement is unavailable without affecting LLG.
- The explanatory notes are always visible so estimated per-app after-FEC values and the overhead difference between app rows and LLG total are not mistaken for exact attribution.

## Architecture

### Local statistics API

- Generate the `sing-box` config with `experimental.clash_api` enabled:
  - `external_controller` bound to `127.0.0.1` on a per-run ephemeral port selected by binding a loopback socket to port 0.
  - A random per-run bearer `secret` generated with the OS RNG (`getrandom`, already present in `Cargo.lock`; add it as a direct dependency).
- Keep `sing-box.json` mode `0600`. Register the secret with the existing logging redaction list and never include it in errors or status output.
- `sing-box` configuration generation takes the monitoring address/secret as input so tests can pass fixed values and remain deterministic.
- The collector polls `GET /connections` with the bearer secret using the existing HTTP client, a short timeout, and a bounded response size. It filters connections by `llg-wg` in `chains`.
- Map `metadata.processPath` to configured apps using the same rule style as routing:
  - Exact path: compare normalized paths, case-insensitive on Windows and case-sensitive on Linux, handling the Windows verbatim prefix and an optional ` (user)` suffix added by the Clash API formatter.
  - Program name: compare the executable basename to `RoutedApp.value`, respecting the platform case rule.
  - First matching configured row wins. Unmatched or missing paths go to **Other routed**.

### `speederv2` reporting

- Add `--report 1` and `--disable-color` to the client `speederv2` arguments.
- Route captured `speederv2` lines to a pure parser before/alongside normal logging; keep logging child output and redaction unchanged.
- Track cumulative counters and their reading time. Compute deltas against the previous reading; if counters decrease (for example after a reconnect/restart), reset the baseline without emitting a negative rate.
- Log parse/collector problems at a throttled debug/warn level; do not spam per poll.

### Collector lifecycle and data model

- Add a `traffic` module owning pure parsing/matching/rate calculation plus a background collector.
- The engine creates one traffic session per successful start, stores it in the running engine state, and exposes a cheap `traffic_snapshot()` read to the GUI.
- The collector thread starts once both components are alive, polls Clash API every 500 ms, consumes `speederv2` report deltas (about once per second), and publishes an immutable in-memory snapshot. It uses actual elapsed time for every rate and samples the most recent complete reading of each source.
- Per-app connection tracking keeps the previous cumulative upload/download totals for each active connection ID, adds deltas grouped by matched app, and drops IDs that disappear. Very short connections that open and close between polls can therefore slightly undercount per-app before-FEC speed; the tunnel total from `speederv2` is unaffected and remains exact.
- A snapshot contains per-app before rates, estimated after rates, the **Other routed** row, exact tunnel totals, and source freshness/availability so the GUI can distinguish zero traffic from missing data.
- On stop, start failure/rollback, stale-child cleanup, or engine drop, signal the collector to stop and join it; clear the snapshot. Use bounded HTTP timeouts so stop cannot hang behind a poll.

### GUI integration

- Add a selected-tab state field to `LlgApp` with **Config** selected initially, and render the tab bar at the top of the central panel. Render only the selected tab's groups in the scroll area; keep the Applications add dialog and shared message/error/spinner handling outside the per-tab content. Existing application actions and `can_edit_routing` gating stay unchanged.
- Add traffic snapshot state and a throttled read (about once per second) to `LlgApp`; clear it when the engine stops.
- Render the Traffic group with an `egui::Grid` in the **Traffic** tab's scroll area. Keep formatting and estimate calculations in testable helper functions.
- Keep the existing repaint cadence or request repaint at the traffic refresh interval while running; do not spawn per-frame threads.

### Privacy and failure handling

- Per-app statistics are runtime-only memory, not written to settings, logs, diagnostics, or disk.
- Only aggregate numeric `speederv2` report lines continue to appear in the existing `speederv2.log`.
- All statistics failures (port/API unavailable, malformed JSON, missing report line) are non-fatal. The engine's start/stop/health behavior is unchanged.
- Clash API binds loopback only and requires the per-run bearer secret.

## Builder discretion

- Exact module/function names and the collector's internal channel or mutex layout.
- Exact egui widget sizing and spacing, provided the columns, notes, and stopped/measuring/unavailable states match the behavior above.
- Whether to test the HTTP poller with a small local mock server or through injected poll/clock functions; pure parsing, matching, rate, estimate, and formatting behavior must be unit tested.

## Verification

- Unit tests cover: `speederv2` report parsing (including malformed lines and counter resets), rate calculation over actual elapsed time, Clash API JSON filtering by `llg-wg`, process-path-to-app matching on both platforms, unmatched bucket handling, after-FEC ratio/estimate behavior including zero totals, and speed formatting.
- Config tests assert the generated `sing-box` config has loopback-only Clash API settings and the chosen secret.
- Engine tests assert `speederv2` receives `--report 1` and `--disable-color`, the collector starts only on successful start, and stop/rollback clears it and joins its thread without changing existing stage/failure behavior.
- GUI behavior confirms Config is the default tab, Applications actions work from the Applications tab, Traffic is its own tab with the table/notes and stopped/measuring/unavailable states, the Add application dialog stays above the window if the selected tab changes, and shared messages/errors remain visible across tab switches.
- `cargo test` and the Linux release build pass; existing GUI/CLI/status/diagnostics behavior remains unchanged.
- Document the Traffic group and the difference between app payload, estimated per-app after-FEC speed, and exact LLG tunnel total in README and the Linux/Windows client guides (and `docs/how-it-works.md` if it helps explain the FEC boundary).
