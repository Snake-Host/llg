# Packet-loss benchmark: proving LLG helps

> **Status:** Proposal for discussion. No code yet. Thresholds, names, and phases below are suggestions to agree on before implementation.

## Intent and why

LLG says it "reduces packet loss" for Algerian players at peak hours. Today nothing in the client or the docs measures that:

- The **Traffic** tab (`rust/src/traffic.rs`, `traffic/clash.rs`, `traffic/speederv2.rs`) measures **throughput and FEC bandwidth cost** (bytes/s before and after FEC). It does not measure loss, latency, jitter, or recovered packets.
- The `speederv2 --report` parser reads packet counts but discards them. Even those counts are *sent* totals, not losses.
- The only evidence is the story in `docs/story.md`: one setup, one city, no numbers.

Before asking the Algerian gaming community to install LLG, give a VPS, and pick a tier, we should be able to **show, with numbers from their own connection**:

1. Whether LLG reduces packet loss compared with playing direct.
2. Whether the gain comes from **the route (VPS tunnel)** or from **FEC**, since FEC is what costs 2×–201× bandwidth.
3. Which tier gives the best result for that user, instead of trial and error.

A benchmark also helps the project: it gives reproducible bug reports, catches regressions between releases, and gives the README a credible "here is the measured improvement" section.

## Goals

- Measure, per direction (upload and download), **packet loss, burst loss, latency percentiles, jitter, and bandwidth overhead** on the PC ↔ VPS path where FEC operates.
- Compare a fixed set of **conditions** under the same network conditions (same evening, interleaved), including a **no-FEC control**.
- Produce a **local report file** (JSON + human-readable Markdown) that a user can review and voluntarily share.
- Recommend the **lowest tier** that achieves near-best loss without hurting latency.
- Work on Linux and Windows with the existing pinned binaries. The only new server-side piece is a tiny UDP echo responder.

## Non-goals

- No automatic uploading of results, telemetry, or central database. Sharing stays manual, the same as diagnostics export.
- No measurement of the game server itself. Game servers do not echo our probes; end-to-end quality is cross-checked in-game (see "Real-game cross-check").
- No automatic tier switching during gameplay.
- No replacement for the Traffic tab; the benchmark reuses it for the bandwidth-overhead number.

## Anti-goals

- Do not compare only "LLG on vs. off". That cannot separate route effect from FEC effect and could justify an unnecessary 6× or 11× bandwidth tier.
- Do not use ICMP ping as the main signal. ISPs often treat ICMP differently from UDP game traffic, and ICMP does not pass through the per-process routing the way game traffic does.
- Do not compare runs from different times (for example, "direct at 21:00" vs. "LLG at 22:30"). Peak congestion changes minute to minute.
- Do not report averages only. Gamers feel the p95/p99 spikes and loss bursts, not the mean.
- Do not log or export the VPS IP, keys, or endpoint. Follow the existing redaction rules.

## Conditions compared

| ID | Condition | Path the probe takes | What it isolates |
|---|---|---|---|
| **A** | Direct | PC → VPS public IP, no tunnel | Baseline: the ISP path as games see it |
| **B** | Tunnel, FEC off (`C0-S0`) | PC → WireGuard → speederv2 `1:0` → VPS | Effect of the **route** alone |
| **C1** | `C0-S1` (default) | as B, download FEC `1:1` | Default tier |
| **C2** | `C1-S1` | upload + download `1:1` | Light FEC both ways |
| **C3** | `C2-S2` | upload + download `1:5` | Strong FEC both ways |

Higher tiers (`C3`+) are opt-in only, because their bandwidth cost can itself cause loss on weak links.

Reading the results:

- **B ≈ A** → the route does not help; any gain must come from FEC.
- **B ≪ A** → the VPS route already helps; FEC must beat B to justify its bandwidth.
- **C ≪ B with similar p99** → FEC is doing real work; recommend that tier.
- **C ≈ B or C has worse p99** → FEC is not worth its cost for this user; recommend `C0-S0`.

## Metrics and definitions

Each probe packet carries a sequence number and the client send timestamp. The echo server replies with the same sequence number plus its own running **received count** and **sent count**, so loss can be split per direction **without clock synchronization**.

| Metric | Definition | Why it matters |
|---|---|---|
| **Upload loss %** | `1 − server_received / client_sent` | Shots/actions not registering |
| **Download loss %** | `1 − client_received / server_sent` | Rubber-banding, teleporting enemies |
| **Effective loss %** | Lost **or** arrived later than `p50 RTT + 100 ms` | A packet recovered too late is as bad as lost for a game |
| **Burst loss** | Mean and max run length of consecutive lost sequence numbers; count of bursts ≥ 3 | FEC handles scattered loss well and long bursts poorly |
| **RTT p50 / p95 / p99 / max** | Client receive time − client send time | Spikes are what players feel |
| **Jitter** | RFC 3550 interarrival jitter on RTT, plus p95 of consecutive RTT differences | Stutter and interpolation problems |
| **Reorder / duplicate count** | Out-of-order and repeated sequence numbers | Sanity check that FEC is not causing problems |
| **Bandwidth overhead** | `after_FEC / before_FEC` per direction, from the existing `speederv2 --report` meter | The cost side of the trade-off |
| **FEC latency cost** | `RTT p50(C) − RTT p50(B)` | Any delay speederv2 adds by buffering for FEC |

Probe traffic shape defaults to something game-like: **64 packets/s, 120-byte payload**, both directions. An optional `--profile heavy` uses 128 packets/s with 300-byte payloads. A short warm-up (10 s) after each condition change is discarded.

## Test protocol

1. **Window:** run during peak hours (20:00–23:00 local), when the problem happens. Optionally run one daytime session as a "good network" reference.
2. **Interleaving:** rotate conditions in blocks: `A, B, C1, C2, C3, A, B, C1, …`, **3 minutes per block**, at least **3 rounds** (about 45 minutes). Interleaving makes sure all conditions see the same evening, not different parts of it.
3. **Repeat** on at least 3 different evenings per tester.
4. **Diversity:** recruit testers across cities (Oran, Algiers, Constantine, the south…) and connection types (Algérie Télécom fiber / ADSL / 4G LTE box, Mobilis, Djezzy, Ooredoo). The user enters these in the report as **self-declared labels**. No IPs.
5. **Hygiene:** no big downloads or streaming during the run; the report records the LAN type (Ethernet vs. Wi-Fi), because Wi-Fi loss is a confounder LLG cannot fix.

## Real-game cross-check

The probe measures the PC ↔ VPS leg. To confirm that it translates into games:

- In CS2, enable the in-game network telemetry/quality graph and note the loss and choke values per condition during a deathmatch or community server session, using the same A/B/C rotation.
- Record a short subjective score (1–5) per block. This is not proof, but it shows whether the numbers match what players feel.

## Proposed user experience

### Phase 0: no code, usable today

Testers can start before any code lands, using `iperf3` in UDP mode as the probe:

```bash
# On the VPS
iperf3 -s -p 5201

# On the PC; add iperf3 to LLG "Applications" for conditions B/C
iperf3 -c <VPS> -p 5201 -u -b 64K -l 120 -t 180        # upload
iperf3 -c <VPS> -p 5201 -u -b 64K -l 120 -t 180 -R     # download
```

`iperf3` reports loss % and jitter per direction, but not RTT percentiles or bursts. It is enough to check whether the idea holds before investing in Phase 1+.

### Phase 1+: built into LLG

On the VPS (same Linux binary, or an optional container in `llg-server`):

```bash
llg bench-echo --listen 0.0.0.0:33900 --token <per-user-token>
```

On the PC:

```bash
llg bench                       # default plan: A, B, C1, C2, C3 × 3 rounds × 3 min
llg bench --quick               # 1 round × 1 min, for a quick check
llg bench --conditions A,B,C1   # custom set
llg bench --label "Oran / AT fiber / ethernet"
```

During the run, LLG stops/starts its own engine for each tier, and for conditions B/C it adds its **own executable** to the sing-box process route rules, so the probe goes through the tunnel exactly like a routed game.

Example Markdown summary (written next to the JSON under `<LLG_HOME>/bench/`):

```text
LLG benchmark — 2026-12-29 20:31–21:17 — "Oran / AT fiber / ethernet"
Profile: game (64 pps, 120 B) · 3 rounds × 3 min · warm-up 10 s discarded

Condition      Up loss  Down loss  Eff. loss  Max burst  RTT p50  RTT p99  Jitter  Overhead
A  Direct       4.8 %    7.9 %      9.1 %       14       38 ms   211 ms   19 ms    1.0×
B  C0-S0        1.2 %    2.6 %      3.0 %        6       44 ms    97 ms    7 ms    1.0×
C1 C0-S1        1.1 %    0.4 %      0.7 %        2       45 ms    90 ms    6 ms    1.0× / 2.0×
C2 C1-S1        0.2 %    0.3 %      0.5 %        2       46 ms    92 ms    6 ms    2.0× / 2.0×
C3 C2-S2        0.2 %    0.3 %      0.6 %        2       51 ms   118 ms    9 ms    6.0× / 6.0×

Route effect (A→B):  effective loss −67 %
FEC effect   (B→C1): effective loss −77 %, p50 +1 ms
Recommendation: C0-S1 (lowest tier within 0.3 pts of best effective loss, p99 not worse than B + 10 ms)
```

*(Numbers above are illustrative only.)*

An optional later **Benchmark** GUI tab shows the same table, a progress bar ("Round 2/3 — C1 — 1:42 left"), and an **Export report** button.

## Recommendation rule (proposed)

Pick the **lowest-bandwidth** condition whose:

- effective loss is within **0.3 percentage points** of the best condition, and
- RTT p99 is no worse than condition B's p99 + **10 ms**.

If B already meets both conditions, recommend `C0-S0`. The thresholds are configurable and should be tuned after Phase 0 data.

## Success criteria for the project claim

Agree on these **before** collecting data, so the result cannot be cherry-picked afterwards:

- Across at least **10 testers × 3 peak evenings**, the recommended condition shows **≥ 50 % lower effective loss than A** for the majority of testers.
- The report states separately how much of the gain comes from the route (A→B) and from FEC (B→C).
- If FEC does not beat B for most testers, the docs should say so honestly and change the default tier to `C0-S0`.

## Architecture sketch

### Echo responder (`llg bench-echo`)

- Single UDP socket; replies only to packets with a valid per-run token (HMAC of the payload header with a token shared out-of-band).
- **Reply size ≤ request size** (no amplification) and a per-source rate limit (for example 300 packets/s), so the responder cannot be abused as a reflector.
- Stateless except per-source received/sent counters, expired after 60 s idle.
- Must be reachable both on the VPS **public IP** (condition A) and **inside the tunnel** (B/C); listening on `0.0.0.0` plus the existing firewall rules covers both. Port `33900` is proposed to stay outside the `33819–33827` range LLG already uses.

### Probe core (`rust/src/bench/`)

- `probe.rs`: pure packet encode/decode, sequence tracking, loss/burst/reorder accounting, RTT percentiles, RFC 3550 jitter. Fully unit tested with synthetic loss patterns.
- `runner.rs`: sender/receiver threads with a monotonic clock; fixed-rate pacing; warm-up discard.
- `plan.rs`: condition list, rotation order, block durations.
- `report.rs`: JSON schema (versioned) + Markdown rendering + recommendation rule.

### Orchestration

- Reuses `engine.rs` start/stop with a given tier. For B/C, `singbox_config.rs` gets an extra exact-path route rule for the running LLG executable during the bench only.
- Reuses the existing speederv2 meter to record overhead per block.
- Bench failure never leaves the engine in a half-started state; stop is guaranteed on Ctrl+C and on errors.

### Privacy

- Reports contain only numbers, timestamps, tiers, OS/build, and the user's self-declared label. The VPS IP and WireGuard details are redacted by the existing logging redaction.
- Reports stay local under `<LLG_HOME>/bench/`; optionally included in `llg diagnostics export` when the user chooses to.

## Implementation plan (phased)

- [ ] **Phase 0 — Validate the idea (no code).** Publish the iperf3 protocol above in `docs/benchmark.md`; collect data from 3–5 friends for a week; agree on thresholds.
- [ ] **Phase 1 — Probe core.** `rust/src/bench/probe.rs` with packet format and metrics; unit tests for loss, bursts, reorder, percentiles, jitter.
- [ ] **Phase 2 — Echo responder.** `llg bench-echo` CLI command with token check, size cap, rate limit; tests for abuse limits. Open a matching PR in `llg-server` for an optional container + firewall port.
- [ ] **Phase 3 — `llg bench` orchestration.** Condition rotation, engine tier switching, self-routing rule, warm-up, Ctrl+C safety; engine tests with the existing fake-process harness.
- [ ] **Phase 4 — Report + recommendation.** JSON schema v1, Markdown summary, recommendation rule; snapshot tests.
- [ ] **Phase 5 — GUI Benchmark tab (optional).** Progress, results table, export button.
- [ ] **Phase 6 — Community campaign.** Short guide in French/Arabic/English, a template for sharing reports, and a public results page in the README with aggregated, anonymized numbers.

## Open questions

1. Should the echo responder live in this repo (`llg bench-echo`) or only in `llg-server` as a container?
2. Are 3-minute blocks × 3 rounds acceptable for testers, or is a 15-minute `--quick` plan more realistic for adoption?
3. Should A (direct) probe the VPS public IP, or should we also support a second, independent echo host inside Algeria / at the game-server region for a more realistic "direct" baseline?
4. Which CS2 (and other games') in-game indicators should be the official cross-check?

## Verification (when implemented)

- Unit tests: sequence accounting under synthetic random loss, burst loss, reordering, duplicates, and wrap-around; percentile and jitter math; recommendation rule edge cases (ties, B already best, missing conditions).
- Integration: local loopback run with an artificial loss injector (Linux `tc netem`) shows measured loss within ±0.5 pts of the injected loss.
- Engine tests: bench start/stop per condition, self-route rule present only during bench, clean teardown on error and Ctrl+C.
- `cargo test --locked` and release builds pass on Linux and Windows; existing GUI/CLI behavior unchanged.
