# Documentation Rewrite Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the GitHub wiki links with simple, beginner-friendly markdown pages under `docs/` linked from the top-level README, including the origin story of LLG.

**Architecture:** Short standalone markdown pages in `docs/` (one topic per page), relative links between pages and to existing images in `dist/images/`, root README as the entry point, and `dist/README.md` as the release-asset quick start for Windows + the new Linux GUI flow.

**Tech Stack:** Markdown, existing images under `dist/images/`.

**Spec:** `docs/superpowers/specs/2026-12-27-linux-gui-portable-deps-design.md`

## Global Constraints

- All documentation lives in `docs/` except the root `README.md` and the release-bundled `dist/README.md`.
- Rewrite fresh and concise; no GitHub wiki links remain in `README.md` or `dist/README.md`.
- Beginner-friendly wording: use the GUI for Linux steps; avoid terminal steps where the GUI covers them.
- Linux instructions must match the implemented behavior from the Linux client plan: run `llg-linux-x86_64`, click **Set up LLG**, import `wireguard.conf`, **Start Throne**, then in Throne tick **Tun mode**, pick a **Server T0..T7** tab and `Cx-Sy` row, click **Start**. No manual Throne install; first run needs internet; portable data lives under `~/.local/share/llg` (or `$LLG_HOME`).
- Keep Windows instructions matching current embedded-binary behavior until the Windows port.
- Story facts must stay faithful to the user's account: Oran, Algeria; friends around the country; internet degrades around 8:00 PM–11:00 PM; heavy packet loss in competitive games like CS2, Escape from Tarkov, PUBG and similar; tried plain WireGuard routing and NoPing; concluded ISP nationwide loss rather than local/game-server issue; fixed by routing PC traffic to a nearby VPS outside the country with UDPspeeder between PC and VPS to greatly improve loss while keeping latency low because the VPS is as close as possible.

## Review Focus

1. A beginner following `docs/quick-start.md` on Linux never sees `llg setup`, manual Throne installation, or `~/.config/Throne` steps (Task 1).
2. Any relative markdown link or image path across `README.md`, `dist/README.md`, and `docs/*.md` resolves to an existing file; no `github.com/.../wiki` links remain (Task 3).
3. Tier guidance matches the code's actual defaults (`C0-S1` default; `C` upload `C0..C7`, `S` download `S0..S7` selected with Server tab T0..T7) and FEC multipliers (`1:0`, `1:1`, `1:5`, `1:10`, `1:20`, `1:50`, `1:100`, `1:200`) (Task 1).
4. Security page never tells users to share or commit `wireguard.conf`, and matches what the client stores (`wireguard.conf`, `endpoint.json`, Throne DB with 0600 modes) (Task 1).
5. Windows and Linux instructions are clearly separated so a Windows user isn't told to click LLG GUI buttons that don't exist there yet (Task 1).

---

### Task 1: Create docs pages and link them from README

**Files:**
- Create:
  - `docs/quick-start.md`
  - `docs/how-it-works.md`
  - `docs/fec-tiers.md`
  - `docs/linux-client.md`
  - `docs/windows-client.md`
  - `docs/server-deployment.md`
  - `docs/troubleshooting.md`
  - `docs/security.md`
  - `docs/building.md`
- Modify: `README.md`, `dist/README.md`

**Interfaces:** none (content files).

Content requirements per page:
- `docs/quick-start.md`: what LLG does in two sentences; requirements (Windows vs Linux); Linux GUI steps (download `llg-linux-x86_64`, `chmod +x`, run, first-run internet needed, Set up LLG progress, import `wireguard.conf`, Start Throne, Throne 4 steps, test with Firefox + Cloudflare trace); Windows steps (install WireGuard for Windows, put exe + `wireguard.conf` together, double-click, accept UAC, Throne 4 steps); what runs through LLG (CS2/Firefox by default, how to add apps in Throne Routing). Include `how-it-works.png` and `throne-dark.png` from `../dist/images/`.
- `docs/how-it-works.md`: plain-language traffic flow (selected apps → Throne TUN → kernel WireGuard / Extra Core speederv2 FEC → VPS wg-easy + UDPspeeder), why only selected apps, why UDPspeeder helps loss, and note Linux uses portable Throne/deps under LLG home.
- `docs/fec-tiers.md`: table of C0..C7 upload tiers with exact `1:N` FEC values and Server tabs T0..T7, guidance to start at `C0-S1` or `C0-S0`, increase one direction at a time, bandwidth/latency tradeoff, note Linux GUI/CLI Extra Core handles tiers via Throne.
- `docs/linux-client.md`: detailed Linux guide: supported x86_64, where files live (`$LLG_HOME` or `~/.local/share/llg`, deps, config, portable Throne data, backups), GUI flow, in-place config update preserving routing customisations, Reset to defaults (backup first, keeps `wireguard.conf`), manual CLI fallbacks `llg setup`/`llg status`/`llg run`/`extra-core`, dependency updates (per-component, verified), no root needed for setup, TUN/WireGuard privilege guidance, legacy `~/.config/Throne` migration behaviour.
- `docs/windows-client.md`: current Windows behavior (embedded Throne/speederv2/sing-box, `wireguard.conf` next to exe, UAC, Tun mode, tier selection, log location, note Windows improvements are planned later).
- `docs/server-deployment.md`: from `server/README.md` — compose stack wg-easy + UDPspeeder, ports 33819/33820–33827, UDPspeeder tiers, wg-easy MTU 1400, config commands for WireGuard client.
- `docs/troubleshooting.md`: common issues per platform (Windows Throne won't open → WireGuard installed/UAC/log; Linux no window over SSH/no display → `llg setup`/`llg run`; TUN permission/missing kernel WireGuard tools; dependency download failed/hash mismatch → retry/check connection; Throne running blocks config update → close Throne; config import errors naming missing field; Reset to defaults; test with Cloudflare trace; tier/latency advice).
- `docs/security.md`: never share/commit `wireguard.conf` (contains private key), `endpoint.json`, Throne DB; 0600 modes; dependencies verified via SHA-256 from pinned manifest and downloaded over HTTPS; key rotation steps (regenerate config, import in GUI; Windows close Throne and rerun setup); what Reset backups contain (DB backups beside Throne DB; exclude/delete when sharing logs).
- `docs/building.md`: requirements (Rust toolchain, cargo-xwin optional for Windows cross-build), commands (`./rust/build.sh`, `cargo test --locked`), CI/release overview (tag release publishes LLG binaries + `SHA256SUMS`; runtime `runtime` release holds speederv2 + `runtime-manifest.json`; manifest pinning/update flow), note removing `client/linux/bin` payloads.
- `README.md`: keep project intro/features; update "Quick start" to link strongly to `docs/quick-start.md` with brief Linux GUI + Windows pointers; replace "Documentation" wiki list with relative links to every `docs/` page including `docs/story.md` (created in Task 2) and a "Why LLG exists" link; update repo layout snippet to mention `docs/` and `runtime-manifest.json`; remove wiki URLs anywhere else in README.
- `dist/README.md`: rewrite as a concise release quick-start (Linux GUI flow + Windows flow, tier summary pointer to `docs/fec-tiers.md` on GitHub or repo, test with Firefox/Cloudflare trace, basic fix list), no wiki links.

- [ ] **Step 1: Write pages and README updates**

Create the files above with concise, friendly prose and correct internal links (image paths from `docs/*.md` are `../dist/images/<name>.png`; from root README are `dist/images/<name>.png` and `docs/<page>.md`).

- [ ] **Step 2: Verify docs exist and old links are gone**

Run:
```bash
ls docs/*.md
! grep -rniE 'wiki' README.md dist/README.md docs/quick-start.md docs/linux-client.md docs/windows-client.md
```
Expected: all listed pages exist; no wiki references in rewritten pages (historical note optional in story page only if worded without link; better no links).

- [ ] **Step 3: Commit**

```bash
git add README.md dist/README.md docs/quick-start.md docs/how-it-works.md docs/fec-tiers.md docs/linux-client.md docs/windows-client.md docs/server-deployment.md docs/troubleshooting.md docs/security.md docs/building.md
git commit -m "replace wiki with docs folder guides linked from README"
```

---

### Task 2: Origin story page

**Files:**
- Create: `docs/story.md`
- Modify: `README.md` (ensure "Our story / Why LLG exists" links to `docs/story.md`)

**Interfaces:** none.

Content requirements:
- Short first-person/plain account (about 250–450 words) using the facts from Global Constraints: Oran, Algeria; you and gaming friends across the country; evenings ~8:00 PM–11:00 PM degrade; heavy packet loss in CS2, Escape from Tarkov, PUBG and similar competitive games; tried routing through plain WireGuard VPN and apps like NoPing; many trials pointed to ISP-wide loss, not just your PC or game servers; research/experiments showed routing through a VPS outside the country (as close as possible to minimize latency) with UDPspeeder FEC between PC and VPS greatly reduced packet loss; LLG packages that setup so friends don't each need to build it.
- Add a short "What this means for you" note linking to `quick-start.md`.
- Do not invent names, ISP name, or measurements not provided.

- [ ] **Step 1: Write `docs/story.md` and link it from README** (also replace the temporary pointer if Task 1 added one).

- [ ] **Step 2: Check story facts are present**

Run:
```bash
grep -q "Oran" docs/story.md && grep -q "UDPspeeder" docs/story.md && grep -q "CS2" docs/story.md && grep -q "docs/story.md" README.md
```
Expected: exit 0.

- [ ] **Step 3: Commit**

```bash
git add docs/story.md README.md
git commit -m "add LLG origin story page"
```

---

### Task 3: Link check and wiki-link sweep

**Files:**
- Modify: any doc page with broken links found
- Modify: `dist/README.md`, `README.md` if needed

- [ ] **Step 1: Run relative-link checker**

Run:
```bash
python3 - <<'EOF'
import pathlib, re, sys
root = pathlib.Path('.').resolve()
files = [pathlib.Path('README.md'), pathlib.Path('dist/README.md')] + sorted(pathlib.Path('docs').glob('*.md'))
bad = []
for f in files:
    text = f.read_text()
    if 'github.com' in text and '/wiki' in text:
        bad.append((str(f), 'wiki link'))
    for m in re.finditer(r'!?\[[^\]]*\]\(([^)]+)\)', text):
        target = m.group(1).strip().split('#')[0]
        if not target or '://' in target or target.startswith('mailto:'):
            continue
        if not (f.parent / target).resolve().exists():
            bad.append((str(f), target))
if bad:
    print('\n'.join(f'{f}: {t}' for f, t in bad)); sys.exit(1)
print('all links ok')
EOF
```
Expected: `all links ok`.

- [ ] **Step 2: Fix any reported link and rerun** until `all links ok`.

- [ ] **Step 3: Commit if changes were needed**

```bash
git add README.md dist/README.md docs
git commit -m "fix documentation links"
```
(Skip this commit if no files changed.)

---

## Self-review notes (recorded for executors)

- Spec coverage: docs move from wiki to `docs/` + README links (Task 1), origin story (Task 2), link hygiene/retired wiki links (Tasks 1, 3).
- Review Focus tests map to Task 1 verification, Task 1/2 content checks, and Task 3 link checker.
- Docs plan should be executed after (or alongside) the Linux client plan so the GUI flow in `docs/quick-start.md` and `docs/linux-client.md` matches the shipped behavior.
