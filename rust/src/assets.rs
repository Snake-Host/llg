//! Embedded LLG client payload and extraction helpers.
//!
//! Each platform binary embeds only the files needed on that platform. The
//! payload is extracted under a per-user data directory so Throne and the
//! Extra Core processes can run from stable paths.

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const DUMMY_SOCKS: &[u8] = include_bytes!("../../client/config/dummy-socks.json");
pub const TEMPLATE_DB: &[u8] = include_bytes!("../../client/config/throne-template.db");

#[cfg(target_os = "windows")]
pub const WIN_THRONE_EXE: &[u8] = include_bytes!("../../client/windows/Throne/Throne.exe");
#[cfg(target_os = "windows")]
pub const WIN_THRONE_CORE_EXE: &[u8] =
    include_bytes!("../../client/windows/Throne/ThroneCore.exe");
#[cfg(target_os = "windows")]
pub const WIN_LIBCRONET_DLL: &[u8] =
    include_bytes!("../../client/windows/Throne/libcronet.dll");
#[cfg(target_os = "windows")]
pub const WIN_UPDATER_EXE: &[u8] = include_bytes!("../../client/windows/Throne/updater.exe");
#[cfg(target_os = "windows")]
pub const WIN_SPEEDERV2_EXE: &[u8] = include_bytes!("../../client/windows/bin/speederv2.exe");
#[cfg(target_os = "windows")]
pub const WIN_SING_BOX_EXE: &[u8] = include_bytes!("../../client/windows/bin/sing-box.exe");
#[cfg(target_os = "windows")]
pub const WIN_SQLITE3_EXE: &[u8] = include_bytes!("../../client/windows/bin/sqlite3.exe");

#[cfg(target_os = "linux")]
pub const LINUX_SPEEDERV2: &[u8] = include_bytes!("../../client/linux/bin/speederv2");
#[cfg(target_os = "linux")]
pub const LINUX_SING_BOX: &[u8] = include_bytes!("../../client/linux/bin/sing-box");

pub const EXE_NAME: &str = if cfg!(windows) { "llg.exe" } else { "llg" };

pub fn default_home() -> PathBuf {
    if let Ok(value) = env::var("LLG_HOME") {
        if !value.trim().is_empty() {
            return PathBuf::from(value);
        }
    }

    #[cfg(target_os = "windows")]
    {
        if let Ok(value) = env::var("LOCALAPPDATA") {
            if !value.trim().is_empty() {
                return PathBuf::from(value).join("LLG");
            }
        }
        if let Ok(value) = env::var("USERPROFILE") {
            if !value.trim().is_empty() {
                return PathBuf::from(value).join("AppData").join("Local").join("LLG");
            }
        }
        PathBuf::from(".llg")
    }

    #[cfg(target_os = "linux")]
    {
        if let Ok(value) = env::var("XDG_DATA_HOME") {
            if !value.trim().is_empty() {
                return PathBuf::from(value).join("llg");
            }
        }
        if let Ok(value) = env::var("HOME") {
            if !value.trim().is_empty() {
                return PathBuf::from(value).join(".local").join("share").join("llg");
            }
        }
        PathBuf::from(".llg")
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        PathBuf::from(".llg")
    }
}

#[derive(Clone, Debug)]
pub struct Layout {
    pub home: PathBuf,
    pub config_dir: PathBuf,
    pub platform_dir: PathBuf,
    pub bin_dir: PathBuf,
    #[allow(dead_code)]
    pub throne_dir: PathBuf,
    pub self_exe: PathBuf,
}

impl Layout {
    pub fn new(home: PathBuf) -> Self {
        let client_dir = home.join("client");
        let config_dir = client_dir.join("config");
        #[cfg(target_os = "windows")]
        let (platform_name, throne_name) = ("windows", "Throne");
        #[cfg(target_os = "linux")]
        let (platform_name, throne_name) = ("linux", "Throne");
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        let (platform_name, throne_name) = ("unknown", "Throne");

        let platform_dir = client_dir.join(platform_name);
        let bin_dir = platform_dir.join("bin");
        let throne_dir = platform_dir.join(throne_name);
        let self_exe = home.join(EXE_NAME);

        Self {
            home,
            config_dir,
            platform_dir,
            bin_dir,
            throne_dir,
            self_exe,
        }
    }

    pub fn wireguard_conf(&self) -> PathBuf {
        self.config_dir.join("wireguard.conf")
    }

    pub fn endpoint_json(&self) -> PathBuf {
        self.config_dir.join("endpoint.json")
    }

    pub fn dummy_socks_json(&self) -> PathBuf {
        self.config_dir.join("dummy-socks.json")
    }

    pub fn template_db(&self) -> PathBuf {
        self.config_dir.join("throne-template.db")
    }

    pub fn deps_dir(&self) -> PathBuf {
        self.home.join("deps")
    }

    #[cfg(target_os = "windows")]
    pub fn kernel_wg_conf(&self) -> PathBuf {
        self.platform_dir.join("llg-wg.conf")
    }

    pub fn extra_core_binaries(&self) -> (PathBuf, PathBuf) {
        #[cfg(target_os = "windows")]
        {
            (
                self.bin_dir.join("speederv2.exe"),
                self.bin_dir.join("sing-box.exe"),
            )
        }
        #[cfg(not(target_os = "windows"))]
        {
            (
                self.bin_dir.join("speederv2"),
                self.bin_dir.join("sing-box"),
            )
        }
    }
}

#[cfg(unix)]
fn set_mode(path: &Path, executable: bool, secret: bool) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = if executable {
        0o755
    } else if secret {
        0o600
    } else {
        0o644
    };
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _executable: bool, _secret: bool) -> io::Result<()> {
    Ok(())
}

pub fn set_file_mode(path: &Path, executable: bool, secret: bool) -> io::Result<()> {
    set_mode(path, executable, secret)
}

fn install_asset(
    path: &Path,
    data: &[u8],
    executable: bool,
    secret: bool,
    if_missing_only: bool,
) -> Result<(), String> {
    let exists = path.is_file();
    let mut write = !exists;
    if exists && !if_missing_only {
        if data.len() <= 2 * 1024 * 1024 {
            write = fs::read(path).map(|current| current != data).unwrap_or(true);
        } else {
            write = fs::metadata(path)
                .map(|meta| meta.len() != data.len() as u64)
                .unwrap_or(true);
        }
    }

    if write {
        let parent = path
            .parent()
            .ok_or_else(|| format!("invalid asset path: {}", path.display()))?;
        fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create {}: {}", parent.display(), err))?;
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("asset");
        let tmp = parent.join(format!(".{}.tmp-{}", file_name, std::process::id()));
        fs::write(&tmp, data)
            .map_err(|err| format!("failed to write {}: {}", tmp.display(), err))?;
        set_mode(&tmp, executable, secret)
            .map_err(|err| format!("failed to set permissions on {}: {}", tmp.display(), err))?;
        if path.exists() {
            // Windows rename cannot replace an existing file atomically.
            #[cfg(target_os = "windows")]
            {
                let _ = fs::remove_file(path);
            }
        }
        fs::rename(&tmp, path)
            .map_err(|err| format!("failed to install {}: {}", path.display(), err))?;
    } else {
        set_mode(path, executable, secret)
            .map_err(|err| format!("failed to set permissions on {}: {}", path.display(), err))?;
    }

    Ok(())
}

#[cfg(target_os = "windows")]
pub fn write_if_changed(path: &Path, data: &[u8], secret: bool) -> Result<bool, String> {
    let changed = match fs::read(path) {
        Ok(current) => current != data,
        Err(_) => true,
    };
    if !changed {
        return Ok(false);
    }
    let parent = path
        .parent()
        .ok_or_else(|| format!("invalid path: {}", path.display()))?;
    fs::create_dir_all(parent)
        .map_err(|err| format!("failed to create {}: {}", parent.display(), err))?;
    fs::write(path, data)
        .map_err(|err| format!("failed to write {}: {}", path.display(), err))?;
    set_mode(path, false, secret)
        .map_err(|err| format!("failed to set permissions on {}: {}", path.display(), err))?;
    Ok(true)
}

fn install_self(layout: &Layout) -> Result<(), String> {
    let current = env::current_exe().map_err(|err| format!("cannot locate current executable: {err}"))?;
    let current = fs::canonicalize(&current).unwrap_or(current);
    let dest = &layout.self_exe;
    if dest.is_file() {
        let dest_canonical = fs::canonicalize(dest).unwrap_or_else(|_| dest.clone());
        if dest_canonical == current {
            let _ = set_file_mode(dest, true, false);
            return Ok(());
        }
    }

    let dest_len = fs::metadata(dest).map(|m| m.len()).ok();
    let src_len = fs::metadata(&current).map(|m| m.len()).ok();
    if dest_len.is_some() && dest_len == src_len {
        let _ = set_file_mode(dest, true, false);
        return Ok(());
    }

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create {}: {}", parent.display(), err))?;
    }
    let tmp = dest.with_file_name(format!(".{}.tmp-{}", EXE_NAME, std::process::id()));
    fs::copy(&current, &tmp)
        .map_err(|err| format!("failed to copy launcher into {}: {}", layout.home.display(), err))?;
    set_file_mode(&tmp, true, false)
        .map_err(|err| format!("failed to set permissions on {}: {}", tmp.display(), err))?;
    let _ = fs::remove_file(dest);
    fs::rename(&tmp, dest)
        .map_err(|err| format!("failed to install {}: {}", dest.display(), err))?;
    Ok(())
}

pub fn ensure_extracted(layout: &Layout) -> Result<(), String> {
    fs::create_dir_all(&layout.config_dir)
        .map_err(|err| format!("failed to create {}: {}", layout.config_dir.display(), err))?;
    fs::create_dir_all(&layout.platform_dir)
        .map_err(|err| format!("failed to create {}: {}", layout.platform_dir.display(), err))?;
    fs::create_dir_all(&layout.bin_dir)
        .map_err(|err| format!("failed to create {}: {}", layout.bin_dir.display(), err))?;

    install_asset(&layout.dummy_socks_json(), DUMMY_SOCKS, false, false, false)?;
    install_asset(&layout.template_db(), TEMPLATE_DB, false, true, false)?;

    #[cfg(target_os = "windows")]
    {
        fs::create_dir_all(&layout.throne_dir)
            .map_err(|err| format!("failed to create {}: {}", layout.throne_dir.display(), err))?;
        install_asset(&layout.throne_dir.join("Throne.exe"), WIN_THRONE_EXE, true, false, false)?;
        install_asset(
            &layout.throne_dir.join("ThroneCore.exe"),
            WIN_THRONE_CORE_EXE,
            true,
            false,
            false,
        )?;
        install_asset(
            &layout.throne_dir.join("libcronet.dll"),
            WIN_LIBCRONET_DLL,
            false,
            false,
            false,
        )?;
        install_asset(
            &layout.throne_dir.join("updater.exe"),
            WIN_UPDATER_EXE,
            true,
            false,
            false,
        )?;
        install_asset(
            &layout.bin_dir.join("speederv2.exe"),
            WIN_SPEEDERV2_EXE,
            true,
            false,
            false,
        )?;
        install_asset(
            &layout.bin_dir.join("sing-box.exe"),
            WIN_SING_BOX_EXE,
            true,
            false,
            false,
        )?;
        install_asset(
            &layout.bin_dir.join("libcronet.dll"),
            WIN_LIBCRONET_DLL,
            false,
            false,
            false,
        )?;
        install_asset(
            &layout.bin_dir.join("sqlite3.exe"),
            WIN_SQLITE3_EXE,
            true,
            false,
            false,
        )?;
    }

    #[cfg(target_os = "linux")]
    {
        install_asset(
            &layout.bin_dir.join("speederv2"),
            LINUX_SPEEDERV2,
            true,
            false,
            false,
        )?;
        install_asset(
            &layout.bin_dir.join("sing-box"),
            LINUX_SING_BOX,
            true,
            false,
            false,
        )?;
    }

    install_self(layout)?;
    Ok(())
}
