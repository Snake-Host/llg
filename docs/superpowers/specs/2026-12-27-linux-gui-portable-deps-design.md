# Linux GUI, Portable Dependencies, In-Place Updates, and Docs

Date: 2026-12-27
Status: draft for review

## Intent and why

LLG currently works, but a non-technical user cannot get it running without a
terminal and a wiki: the Linux binary expects Throne to be installed
system-wide, the default setup wipes any existing Throne database, and the only
interface is `llg setup` / `llg run` with printed instructions. The single
executable is large because Throne, UDPspeeder, and sing-box are embedded in it,
and Linux is inconsistent with Windows (which bundles Throne).

This change makes LLG beginner-friendly on Linux first: a small GUI that
downloads and manages its own portable dependencies, imports/updates WireGuard
configuration in place without destroying Throne customisations, starts Throne,
and is documented by plain markdown files under `docs/` instead of a wiki,
including the story of why LLG exists. Windows keeps its current behaviour
until a later port.

## Goals

- First run on Linux needs no terminal and no manual dependency installs: LLG
  fetches, verifies, and installs pinned portable Throne, `speederv2`, and
  `sing-box` into its own user directory.
- LLG remains a single downloadable binary (small, no embedded third-party
  payloads on Linux) built in Rust.
- Imports of a new `wireguard.conf` update only the WireGuard-related fields
  and `endpoint.json`, preserving Throne routing rules, extra profiles, and
  other user settings. Before any database mutation, a timestamped backup is
  created.
- A separate dependency update flow refreshes only components whose version
  changed, after SHA-256 verification; a separate "Reset to defaults" action
  restores the template database (with backup first).
- GUI is a thin LLG panel: dependency setup/update, WireGuard config import,
  status, and launching Throne. Tiers and Start/Stop remain in Throne.
- Documentation moves to simple markdown pages in `docs/`, linked from the
  top-level README; wiki links are removed. One page tells the project's
  origin story (Algeria/Oran, ISP-wide evening packet loss, games, prior
  attempts, VPS + UDPspeeder fix).
- Existing Linux CLI subcommands keep working for power users and for Throne's
  Extra Core invocation.

## Non-goals

- Any Windows behaviour change (Windows keeps embedded binaries, CLI, and its
  current layout). The crate must still compile for Windows.
- Starting/stopping the tunnel or choosing `C0..C7`/`S0..S7` tiers inside the
  LLG GUI.
- Auto-installing distro/system packages (WireGuard kernel tools, TUN
  privileges). LLG checks and shows plain guidance instead.
- Self-updating the LLG executable itself.
- Migrating the server stack or rewriting `server/` docs beyond moving/
  simplifying documentation.
- Localisation or a desktop launcher entry/autostart integration.
- Deleting or editing the GitHub wiki is a manual repository setting outside
  this change; the repo stops linking to it.

## Constraints

- Linux x86_64 only for the new flow; Rust edition 2021.
- No system GUI runtime dependency beyond X11/Wayland and ordinary OpenGL
  support: GUI toolkit must compile into the single LLG binary.
- Downloads only over HTTPS; every artifact is verified against a SHA-256
  pinned in the manifest before it is used or moved into place.
- Secrets (`wireguard.conf`, private keys, generated DBs) stay in `$LLG_HOME`,
  are never logged or committed, and keep restrictive file modes.
- Existing `LLG_HOME` override and `$XDG_DATA_HOME`/`$HOME` default location
  semantics continue to work.
- Dual license AGPL-3.0-or-later / commercial; new dependencies must be
  license-compatible (egui/eframe MIT/Apache-2.0, rfd MIT/Apache-2.0, reqwest
  or equivalent, sha2, zip/tar crates) and notices updated in
  `THIRD_PARTY_NOTICES.md` where needed.

## Approaches considered

### GUI toolkit

- **egui/eframe (chosen):** pure-Rust immediate-mode GUI compiled into the
  binary. No GTK/WebKit runtime requirement, works on X11 and Wayland, native
  file dialog via xdg-desktop-portal (`rfd`). Non-native look and basic
  accessibility, acceptable for a small panel. Ports to Windows without
  changing toolkit.
- **Tauri 2:** polished web UI inside system WebKitGTK. Rejected because it
  adds a WebKitGTK runtime dependency and a web frontend toolchain.
- **GTK4/libadwaita:** most native Linux integration, rejected because build
  and runtime depend on distro GTK versions and it does not carry over to the
  planned Windows port.

### Dependency source and updates

- **Embedded pinned manifest (chosen):** a small manifest checked into the
  repo names each component, version, download URL(s), and SHA-256. It is
  compiled into the binary for first-run/offline baseline; "Check for updates"
  fetches a newer manifest from LLG's GitHub release over HTTPS, compares
  against installed versions, and downloads only changed components. Throne
  and sing-box come from their upstream GitHub releases; `speederv2` comes
  from LLG's own release assets. An optional LLG-hosted fallback URL per
  component can be added in the manifest.
- **LLG-hosted runtime bundles:** all dependencies republished as LLG release
  assets. Rejected as the primary model because it makes LLG re-publish all
  third-party binaries on every bump; remains available via fallback URLs.
- **System-first detection:** use distro-installed packages where present.
  Rejected: reverses the portable, self-contained decision and varies per
  distro.

### Config updates

- **In-place patch + explicit reset (chosen):** import parses and validates
  `wireguard.conf`, copies it to `$LLG_HOME`, backs up the database, and
  updates only LLG-owned WireGuard fields (profile id 64 address, MTU,
  private key, peer public/preshared key/keepalive, and `endpoint.json`;
  `remote_dns` and `extra_core_paths` are refreshed because LLG owns those
  settings). Routing rules and other profiles/settings are untouched. Reset is
  a separate confirmed action.
- **Pick-what-to-update checkboxes:** more control but more UI and more ways to
  leave a half-applied config. Rejected.
- **Keep full-wipe setup as default:** rejected; it is the rough edge being
  fixed.

### Docs

- **Rewrite fresh under `docs/`** with short beginner-oriented pages linked
  from README, rather than mechanically copying wiki pages. Retire wiki links.

## Design

### Layout and paths (Linux)

- Keep `$LLG_HOME` override; default remains
  `$XDG_DATA_HOME/llg` or `~/.local/share/llg`.
- Portable dependencies live under `$LLG_HOME/deps/<component>/<version>/`.
  Throne runs from its versioned directory with its data/config directory
  inside LLG's home (use Throne's portable data flag, verifying exact flag
  behaviour during implementation) instead of `~/.config/Throne`.
- If a legacy `~/.config/Throne/config/throne.db` exists on first run, copy it
  into the portable Throne data location (backing up and leaving the original
  untouched) so existing customisations survive the transition; otherwise
  start from `throne-template.db`. Existing `wireguard.conf` next to the
  binary or in the old config directory is discovered and offered to import.
- `endpoint.json`, `wireguard.conf`, template DB, and `dummy-socks.json`
  remain in the existing config directory under `$LLG_HOME` so paths and
  secrets remain stable.

### Dependency manager

- Manifest is versioned and embedded in the binary (e.g. JSON file compiled
  via `include_str!`). Fields per component: name, version, URL(s) with
  priority/fallback, SHA-256, archive format, and the executable path(s)
  within the extracted archive. Initial pinned components: Throne (Linux
  release, 1.4.6 baseline), `speederv2` (LLG release asset), `sing-box`
  (upstream release).
- Download into a temporary file/directory, compute SHA-256 while streaming,
  reject on mismatch, extract safely (guard against path traversal), set
  executable modes, then atomically move into the versioned directory. Record
  installed versions (e.g. `$LLG_HOME/deps/installed.json`) and remove the
  replaced version only after the switch succeeds.
- "Check for updates" fetches the manifest from a fixed LLG GitHub release URL
  over HTTPS, validates its schema, and performs the same install only for
  new/changed versions. If offline or the fetch fails, installed components
  keep working and the UI reports the error plainly. The embedded manifest is
  always the fallback.
- No external `sqlite3` on Linux: `rusqlite` (already linked) handles all DB
  reads/writes. Remove embedded Linux payloads/`include_bytes!` for
  Throne/`speederv2`/`sing-box`; remove the large Linux binaries from the
  source tree and update `VERSIONS.txt`, `rust/build.sh`, and release workflow
  to publish/verify `speederv2` and the manifest as needed.
- System prerequisites (e.g. WireGuard kernel tools if required, TUN
  permission) are detected and shown as plain guidance; no package-manager
  code.

### GUI (thin panel)

- eframe/egui single window, launched when `llg` is run with no arguments on
  Linux. Background threads do downloads/installs and send progress via a
  channel; the UI stays responsive and shows per-component progress and
  plain-language errors with Retry.
- Sections/actions:
  - Missing dependencies: one "Set up LLG" action with progress; afterwards a
    "Check for updates" action showing current and available versions.
  - WireGuard config: current config summary (address, endpoint, VPS) and
    "Import wireguard.conf..." via native file dialog. Validation errors are
    explained in user terms.
  - Status: dependencies installed, config present/valid, Throne DB
    configured, Throne running or not.
  - "Start Throne" launches portable Throne (prompting for elevation only if
    required by the environment) after ensuring dependencies and config
    exist.
  - "Reset to defaults" with confirmation: backs up the database, restores
    the template, preserves the saved `wireguard.conf`, and reapplies it so
    LLG remains usable.
- In-place apply: before mutation, copy the DB (and `-wal`/`-shm` if present)
  to a timestamped backup alongside it; refuse with a clear message if Throne
  is running. Apply in one SQLite transaction; verify the expected profile
  rows exist; if the database is from an older/unknown schema, surface an
  error pointing to Reset rather than partially mutating.
- Existing CLI subcommands (`setup`, `run`, `status`, `extra-core`, tier args)
  remain available and are refactored to share the same dependency-resolution,
  portable data, and in-place apply logic. Extra Core invocation stays
  headless and must never open a window. `llg --help` documents the GUI as the
  default and keeps the subcommands.

### Tests and verification

- Unit tests: manifest parsing/validation; SHA-256 verification against
  fixtures; archive extraction path-traversal rejection; in-place DB patch on
  a copy of `throne-template.db` yields expected WG fields while a
  pre-seeded custom routing rule/extra profile survives; reset creates a
  backup and restores template while re-applying config; missing/garbled DB
  leads to a clear error.
- CLI tests for new no-arg vs subcommand dispatch where feasible without a
  display; manual/GUI smoke test steps documented for Linux.
- CI: `cargo check --locked` and `cargo test --locked` continue to pass;
  Windows cross-check still compiles (legacy path untouched).

### Documentation

- Create `docs/` with short, beginner-friendly markdown pages, all linked
  from README: quick start (Linux GUI flow and current Windows flow), how it
  works, FEC tiers, Linux client guide, Windows client guide (legacy until
  ported), server deployment, troubleshooting, security/key rotation,
  building/releasing, and `docs/story.md` with the origin story. Reuse the
  existing images from `dist/images`. Remove wiki links from README and
  `dist/README.md`; `dist/README.md` either becomes the quick-start page or
  redirects to `docs/`. Keep docs concise and free of terminal steps where
  the GUI covers them.

## What's left to the builder

- Exact upstream release URLs/asset formats and archive layouts for pinned
  Throne and sing-box versions, and the correct Throne portable-data flag
  behaviour; pick exact pinned versions if 1.4.6 assets are unavailable.
- Manifest file location/schema details and whether LLG release asset naming
  needs to change for `speederv2`/manifest.
- Exact Rust crates (HTTP client, archive extraction, hash) and egui version;
  keep dependency set small and license-compatible.
- Window layout/copy/visual details, progress wording, and log file location
  for GUI errors.
- Exact `docs/` file names/order and how the Windows/Linux docs are split;
  story page wording based on the user's account.
- Test structure and whether GUI logic is separated into testable modules.
