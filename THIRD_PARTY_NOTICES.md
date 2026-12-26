# Third-Party Notices

LLG redistributes third-party binaries and libraries. They are **not** covered
by LLG's AGPL/commercial dual license. Each component remains under its own
license. Exact file hashes are listed in [`VERSIONS.txt`](VERSIONS.txt).

| Component | Bundled files | Version | License | Source |
|---|---|---|---|---|
| Throne | `client/windows/Throne/Throne.exe`, `ThroneCore.exe`, `updater.exe`, `libcronet.dll` | 1.4.6 | GPL-3.0 | https://github.com/throneproj/Throne |
| sing-box | `client/linux/bin/sing-box`, `client/windows/bin/sing-box.exe` | 1.14.9 | GPL-3.0-or-later with an additional naming term | https://github.com/SagerNet/sing-box |
| UDPspeeder (`speederv2`) | `client/linux/bin/speederv2`, `client/windows/bin/speederv2.exe`; server source tarball under `server/LossLessGaming/udpspeeder/` | 20261202.0 | MIT | https://github.com/wangyu-/UDPspeeder |
| SQLite `sqlite3` | `client/windows/bin/sqlite3.exe` | 3.x | Public domain | https://sqlite.org |
| Chromium Cronet / `libcronet.dll` | `client/windows/bin/libcronet.dll`, `client/windows/Throne/libcronet.dll` | as bundled by Throne 1.4.6 | BSD-style | https://chromium.googlesource.com/chromium/src/+/main/LICENSE |

License texts are included in `licenses/`:

- `licenses/GPL-3.0.txt`
- `licenses/sing-box-LICENSE.txt`
- `licenses/UDPspeeder-MIT.md`
- `licenses/Chromium-BSD.txt`

WireGuard for Windows is **not** bundled. Users install it separately from
https://www.wireguard.com/install/ under its own license.

The GPL-licensed Throne and sing-box binaries are distributed as unmodified
prebuilt executables. Corresponding source for the exact upstream versions
is available from the upstream repositories above. If you redistribute LLG
binaries, keep this notice, the license texts, and the source availability
information with the distribution.
