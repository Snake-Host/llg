# Third-Party Notices

LLG downloads third-party binaries and libraries at runtime from their official
upstream releases. They are **not** covered by LLG's AGPL/commercial dual
license. Each component remains under its own license.

Runtime dependencies for both platforms are pinned with SHA-256 hashes in
[`rust/manifests/runtime-manifest.json`](rust/manifests/runtime-manifest.json) (Linux) and
[`rust/manifests/runtime-manifest-windows.json`](rust/manifests/runtime-manifest-windows.json)
(Windows); no third-party binaries are embedded in the LLG executable.

| Component | Runtime source | Version | License | Source |
|---|---|---|---|---|
| sing-box | Downloaded at runtime from upstream release (pinned in runtime manifest) | 1.14.11 | GPL-3.0-or-later with an additional naming term | https://github.com/SagerNet/sing-box |
| UDPspeeder (`speederv2`) | Downloaded at runtime from the upstream release (pinned in runtime manifest) | 20261202.0 | MIT | https://github.com/wangyu-/UDPspeeder |
| Chromium Cronet / `libcronet.dll` | Shipped inside the sing-box archive downloaded at runtime on Windows | as distributed by that release | BSD-style | https://chromium.googlesource.com/chromium/src/+/main/LICENSE |
| WireGuard for Windows | LLG downloads and silently installs the official MSI at runtime when missing (not redistributed by LLG) | 1.1.1 | GPL-2.0 | https://www.wireguard.com/install/ |
| iperf3 | Downloaded at runtime for the Benchmarks tab (pinned in the embedded benchmark manifest) | 3.22.2 | BSD-3-Clause | https://github.com/esnet/iperf |

License texts included in `licenses/`:

- `licenses/sing-box-LICENSE.txt`
- `licenses/UDPspeeder-MIT.md`
- `licenses/iperf3-BSD-3-Clause.txt`
- `licenses/Chromium-BSD.txt`
- `licenses/egui-LICENSE-MIT.txt`
- `licenses/egui-LICENSE-APACHE.txt`

LLG also links Rust crates under their own permissive licenses (for example
`egui`/`eframe` and `ureq`/`sha2`/`tar` under MIT OR Apache-2.0, `rfd`, `zip`,
`serde`, `chrono`, `libc`, `tracing`, `windows`). Their license texts and
attribution are available in each crate's distribution and in Cargo metadata
(`cargo metadata`).

LLG's application icon is adapted from the eframe/egui default icon
(`crates/eframe/data/icon.png`), Copyright (c) 2018-2021 Emil Ernerfeldt
<emil.ernerfeldt@gmail.com>, licensed under MIT OR Apache-2.0. LLG modified the
center mark into a crosshair. See `licenses/egui-LICENSE-MIT.txt` and
`licenses/egui-LICENSE-APACHE.txt`.

## Trademarks

WireGuard, sing-box, UDPspeeder, Windows, Linux, Firefox, Counter-Strike 2
(CS2), and other product names or marks mentioned in LLG documentation are the
property of their respective owners. LLG is not affiliated with, sponsored by,
or endorsed by any of these projects or companies. Third-party names are used
only for identification and compatibility information.

The GPL-licensed sing-box binary is distributed as an unmodified prebuilt
executable from the upstream release. Corresponding source for the exact pinned
version is available from the upstream repository above. If you redistribute
LLG binaries or the LLG `runtime` release manifests, keep this notice, the
license texts, and the source availability information with the distribution.
WireGuard for Windows remains under its own license and is installed from the
official upstream installer rather than redistributed.
