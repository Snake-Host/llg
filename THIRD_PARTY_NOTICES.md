# Third-Party Notices

LLG redistributes third-party binaries and libraries. They are **not** covered
by LLG's AGPL/commercial dual license. Each component remains under its own
license.

Bundled Windows payload hashes are listed in [`VERSIONS.txt`](VERSIONS.txt).
Pinned Linux runtime dependencies and their SHA-256 hashes are listed in
[`client/runtime-manifest.json`](client/runtime-manifest.json); on Linux these
components are downloaded and verified at runtime into LLG's own data
directory rather than being embedded in the LLG binary.

| Component | Windows bundled / Linux runtime source | Version | License | Source |
|---|---|---|---|---|
| Throne | Windows: `client/windows/Throne/Throne.exe`, `ThroneCore.exe`, `updater.exe`, `libcronet.dll`. Linux: downloaded at runtime from upstream release (pinned in runtime manifest). | 1.4.6 | GPL-3.0 | https://github.com/throneproj/Throne |
| sing-box | Windows: `client/windows/bin/sing-box.exe`. Linux: downloaded at runtime from upstream release (pinned in runtime manifest). | Windows 1.14.9; Linux 1.14.11 | GPL-3.0-or-later with an additional naming term | https://github.com/SagerNet/sing-box |
| UDPspeeder (`speederv2`) | Windows: `client/windows/bin/speederv2.exe`. Linux: downloaded at runtime from the LLG `runtime` release asset built from the in-repo `server/LossLessGaming/udpspeeder/udpspeeder-20261202.0.tar.gz` source. | 20261202.0 | MIT | https://github.com/wangyu-/UDPspeeder |
| SQLite | Windows: `client/windows/bin/sqlite3.exe`. Linux: compiled into the LLG binary via `rusqlite` (bundled feature). | 3.x | Public domain | https://sqlite.org |
| Chromium Cronet / `libcronet.dll` | Windows only: `client/windows/bin/libcronet.dll`, `client/windows/Throne/libcronet.dll` | as bundled by Throne 1.4.6 | BSD-style | https://chromium.googlesource.com/chromium/src/+/main/LICENSE |

License texts are included in `licenses/`:

- `licenses/GPL-3.0.txt`
- `licenses/sing-box-LICENSE.txt`
- `licenses/UDPspeeder-MIT.md`
- `licenses/Chromium-BSD.txt`

The Linux GUI and dependency manager also link Rust crates under their own
permissive licenses (for example `egui`/`eframe` and `ureq`/`sha2`/`tar` under
MIT OR Apache-2.0, `rfd`, `zip`, `serde`, `chrono`, `libc`, `rusqlite` under
MIT/MIT OR Apache-2.0). Their license texts and attribution are available in
each crate's distribution and in Cargo metadata (`cargo metadata`).

The GPL-licensed Throne and sing-box binaries are distributed as unmodified
prebuilt executables from upstream releases. Corresponding source for the
exact pinned versions is available from the upstream repositories above. If
you redistribute LLG binaries or the LLG `runtime` release assets, keep this
notice, the license texts, and the source availability information with the
distribution.

WireGuard for Windows is **not** bundled. Users install it separately from
https://www.wireguard.com/install/ under its own license.
