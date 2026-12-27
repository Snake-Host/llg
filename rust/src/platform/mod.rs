//! Platform-specific paths, processes, and tunnel lifecycle.

use serde::{Deserialize, Serialize};

#[allow(dead_code)]
mod windows_parse;
#[allow(unused_imports)]
pub(crate) use windows_parse::{
    decode_powershell_stdout, strip_windows_verbatim_prefix, validate_lan_ipv4,
    wrap_powershell_script,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningProcess {
    pub name: String,
    pub path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TunnelStatus {
    pub installed: bool,
    pub running: bool,
    pub manual_startup: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub name: String,
    pub start_time: u64,
}

fn with_db_suffix(path: &std::path::Path, suffix: &str) -> std::path::PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    std::path::PathBuf::from(value)
}

pub(crate) fn migrate_sqlite_files(
    legacy: &std::path::Path,
    portable: &std::path::Path,
) -> Result<(), String> {
    let parent = portable
        .parent()
        .ok_or_else(|| format!("invalid Throne database path: {}", portable.display()))?;
    std::fs::create_dir_all(parent)
        .map_err(|err| format!("failed to create {}: {}", parent.display(), err))?;
    let pid = std::process::id();
    let tmp_main = parent.join(format!(".throne.db.migrate-{pid}"));
    let mut tmp_files = vec![tmp_main.clone()];
    let mut moved_sidecars = Vec::new();

    let cleanup = |tmp_files: &[std::path::PathBuf], moved_sidecars: &[std::path::PathBuf]| {
        for path in tmp_files.iter().chain(moved_sidecars.iter()) {
            let _ = std::fs::remove_file(path);
        }
    };
    let copy_secret = |src: &std::path::Path, dst: &std::path::Path| -> Result<(), String> {
        let _ = std::fs::remove_file(dst);
        std::fs::copy(src, dst)
            .map_err(|err| format!("failed to copy {} to {}: {}", src.display(), dst.display(), err))?;
        crate::assets::set_file_mode(dst, false, true)
            .map_err(|err| format!("failed to set permissions on {}: {}", dst.display(), err))
    };

    if let Err(err) = copy_secret(legacy, &tmp_main) {
        cleanup(&tmp_files, &moved_sidecars);
        return Err(format!("failed to migrate Throne database: {err}"));
    }
    for suffix in ["-wal", "-shm", "-journal"] {
        let src = with_db_suffix(legacy, suffix);
        if !src.is_file() {
            continue;
        }
        let tmp_side = with_db_suffix(portable, &format!("{suffix}.tmp-{pid}"));
        tmp_files.push(tmp_side.clone());
        if let Err(err) = copy_secret(&src, &tmp_side) {
            cleanup(&tmp_files, &moved_sidecars);
            return Err(format!("failed to migrate Throne database sidecar: {err}"));
        }
        let dst = with_db_suffix(portable, suffix);
        if dst.exists() {
            if let Err(err) = std::fs::remove_file(&dst) {
                cleanup(&tmp_files, &moved_sidecars);
                return Err(format!(
                    "failed to replace stale sidecar {}: {}",
                    dst.display(),
                    err
                ));
            }
        }
        if let Err(err) = std::fs::rename(&tmp_side, &dst) {
            cleanup(&tmp_files, &moved_sidecars);
            return Err(format!(
                "failed to install migrated sidecar {}: {}",
                dst.display(),
                err
            ));
        }
        moved_sidecars.push(dst);
    }
    if let Err(err) = std::fs::rename(&tmp_main, portable) {
        cleanup(&tmp_files, &moved_sidecars);
        return Err(format!(
            "failed to install migrated Throne database {}: {}",
            portable.display(),
            err
        ));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
mod windows_firewall;
#[cfg(target_os = "windows")]
mod windows_network;
#[cfg(target_os = "windows")]
mod windows_process;
#[cfg(target_os = "windows")]
mod windows_service;
#[cfg(target_os = "windows")]
pub use windows::*;
