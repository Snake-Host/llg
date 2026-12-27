# Third-Party Notices

LLG downloads third-party binaries and libraries at runtime from their official
upstream releases. They are **not** covered by LLG's AGPL/commercial dual
license. Each component remains under its own license.

Runtime dependencies for both platforms are pinned with SHA-256 hashes in
[`client/runtime-manifest.json`](client/runtime-manifest.json) (Linux) and
[`client/runtime-manifest-windows.json`](client/runtime-manifest-windows.json)
(Windows); no third-party binaries are embedded in the LLG executable.
Bundled repository payload hashes are listed in [`VERSIONS.txt`](VERSIONS.txt).

| Component | Runtime source | Version | License | Source |
|---|---|---|---|---|
| Throne | Downloaded at runtime from upstream release (pinned in runtime manifest) | 1.4.7 | GPL-3.0 | https://github.com/throneproj/Throne |
| sing-box | Downloaded at runtime from upstream release (pinned in runtime manifest) | 1.14.11 | GPL-3.0-or-later with an additional naming term | https://github.com/SagerNet/sing-box |
| UDPspeeder (`speederv2`) | Downloaded at runtime from the upstream release (pinned in runtime manifest) | 20261202.0 | MIT | https://github.com/wangyu-/UDPspeeder |
| SQLite | Compiled into the LLG binary via `rusqlite` (bundled feature) on Linux and Windows | 3.x | Public domain | https://sqlite.org |
| Chromium Cronet / `libcronet.dll` | Shipped inside the Throne/sing-box archives downloaded at runtime on Windows | as distributed by those releases | BSD-style | https://chromium.googlesource.com/chromium/src/+/main/LICENSE |
| WireGuard for Windows | LLG downloads and silently installs the official MSI at runtime when missing (not redistributed by LLG) | 1.1.1 | GPL-2.0 | https://www.wireguard.com/install/ |

License texts included in `licenses/`:

- `licenses/GPL-3.0.txt`
- `licenses/sing-box-LICENSE.txt`
- `licenses/UDPspeeder-MIT.md`
- `licenses/Chromium-BSD.txt`

LLG also links Rust crates under their own permissive licenses (for example
`egui`/`eframe` and `ureq`/`sha2`/`tar` under MIT OR Apache-2.0, `rfd`, `zip`,
`serde`, `chrono`, `libc`, `rusqlite` under MIT/MIT OR Apache-2.0). Their
license texts and attribution are available in each crate's distribution and
in Cargo metadata (`cargo metadata`).

The GPL-licensed Throne and sing-box binaries are distributed as unmodified
prebuilt executables from upstream releases. Corresponding source for the
exact pinned versions is available from the upstream repositories above. If
you redistribute LLG binaries or the LLG `runtime` release manifests, keep
this notice, the license texts, and the source availability information with
the distribution. WireGuard for Windows remains under its own license and is
installed from the official upstream installer rather than redistributed.
