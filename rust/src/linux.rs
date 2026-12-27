//! Linux-specific portable Throne paths, migration, and launch helpers.

use crate::assets::{self, Layout};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub fn resolve_data_dir(layout: &Layout, throne_data_env: Option<&str>) -> PathBuf {
    if let Some(value) = throne_data_env {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    default_portable_data_dir(layout)
}

pub fn default_portable_data_dir(layout: &Layout) -> PathBuf {
    layout.home.join("throne")
}

pub fn portable_data_dir(layout: &Layout) -> PathBuf {
    let env_value = env::var("THRONE_DATA_DIR").ok();
    resolve_data_dir(layout, env_value.as_deref())
}

pub fn legacy_data_dir_from(
    throne_data_env: Option<&str>,
    xdg_config_home: Option<&str>,
    home: Option<&str>,
) -> Option<PathBuf> {
    if let Some(value) = throne_data_env {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    if let Some(value) = xdg_config_home {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed).join("Throne"));
        }
    }
    if let Some(value) = home {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed).join(".config").join("Throne"));
        }
    }
    None
}

#[allow(dead_code)]
pub fn legacy_throne_db_path() -> Option<PathBuf> {
    let throne_data_env = env::var("THRONE_DATA_DIR").ok();
    let xdg_config_home = env::var("XDG_CONFIG_HOME").ok();
    let home = env::var("HOME").ok();
    let dir = legacy_data_dir_from(
        throne_data_env.as_deref(),
        xdg_config_home.as_deref(),
        home.as_deref(),
    )?;
    let db = dir.join("config").join("throne.db");
    if db.is_file() {
        Some(db)
    } else {
        None
    }
}

pub fn portable_throne_db_path(layout: &Layout) -> PathBuf {
    portable_data_dir(layout).join("config").join("throne.db")
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    PathBuf::from(value)
}

pub fn migrate_legacy_db(layout: &Layout, legacy_db: Option<&Path>) -> Result<bool, String> {
    let portable = portable_throne_db_path(layout);
    if portable.is_file() {
        return Ok(false);
    }
    let Some(legacy) = legacy_db else {
        return Ok(false);
    };
    if !legacy.is_file() {
        return Ok(false);
    }
    let same = fs::canonicalize(legacy)
        .ok()
        .zip(fs::canonicalize(&portable).ok())
        .map(|(a, b)| a == b)
        .unwrap_or(false);
    if same {
        return Ok(false);
    }
    if let Some(parent) = portable.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create {}: {}", parent.display(), err))?;
    }
    fs::copy(legacy, &portable).map_err(|err| {
        format!(
            "failed to migrate Throne database {} to {}: {}",
            legacy.display(),
            portable.display(),
            err
        )
    })?;
    assets::set_file_mode(&portable, false, true)
        .map_err(|err| format!("failed to set permissions on {}: {}", portable.display(), err))?;
    for suffix in ["-wal", "-shm"] {
        let src = with_suffix(legacy, suffix);
        if src.is_file() {
            let dst = with_suffix(&portable, suffix);
            let _ = fs::copy(&src, &dst);
            let _ = assets::set_file_mode(&dst, false, true);
        }
    }
    Ok(true)
}

#[allow(dead_code)]
pub fn throne_running() -> bool {
    let Ok(entries) = fs::read_dir("/proc") else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_text = name.to_string_lossy();
        if !name_text.chars().all(|ch| ch.is_ascii_digit()) {
            continue;
        }
        let comm = fs::read_to_string(entry.path().join("comm")).unwrap_or_default();
        let comm = comm.trim();
        if comm == "Throne" || comm == "ThroneCore" {
            return true;
        }
    }
    false
}

/// Build the Throne invocation. Throne 1.4.6 supports `--data-dir <dir>` on
/// Linux (and reads THRONE_DATA_DIR), which keeps its config/DB under LLG's
/// stable portable data directory instead of `~/.config/Throne`.
pub fn throne_command(layout: &Layout, throne_exe: &Path) -> Command {
    let mut cmd = Command::new(throne_exe);
    if let Some(dir) = throne_exe.parent() {
        cmd.current_dir(dir);
    }
    cmd.arg("--data-dir").arg(portable_data_dir(layout));
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
}

#[allow(dead_code)]
pub fn launch_throne(layout: &Layout, throne_exe: &Path) -> Result<(), String> {
    throne_command(layout, throne_exe)
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("failed to start Throne ({}): {}", throne_exe.display(), err))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::Layout;
    use std::fs;
    use std::path::PathBuf;
    use tempfile::TempDir;

    fn layout_for(tmp: &TempDir) -> Layout {
        Layout::new(tmp.path().join("home"))
    }

    #[test]
    fn resolve_data_dir_prefers_env_override() {
        let tmp = TempDir::new().unwrap();
        let layout = layout_for(&tmp);
        assert_eq!(
            resolve_data_dir(&layout, Some("/tmp/x")),
            PathBuf::from("/tmp/x")
        );
        assert_eq!(
            resolve_data_dir(&layout, Some("   ")),
            layout.home.join("throne")
        );
        assert_eq!(resolve_data_dir(&layout, None), layout.home.join("throne"));
    }

    #[test]
    fn legacy_data_dir_precedence() {
        assert_eq!(
            legacy_data_dir_from(Some("/custom"), Some("/xdg"), Some("/home/u")),
            Some(PathBuf::from("/custom"))
        );
        assert_eq!(
            legacy_data_dir_from(None, Some("/xdg"), Some("/home/u")),
            Some(PathBuf::from("/xdg/Throne"))
        );
        assert_eq!(
            legacy_data_dir_from(None, None, Some("/home/u")),
            Some(PathBuf::from("/home/u/.config/Throne"))
        );
        assert_eq!(legacy_data_dir_from(None, None, None), None);
    }

    #[test]
    fn migrate_copies_once_and_preserves_existing() {
        let tmp = TempDir::new().unwrap();
        let layout = layout_for(&tmp);
        let legacy = tmp.path().join("legacy/config/throne.db");
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        fs::write(&legacy, b"legacy").unwrap();

        assert!(migrate_legacy_db(&layout, Some(&legacy)).unwrap());
        let portable = portable_throne_db_path(&layout);
        assert_eq!(fs::read(&portable).unwrap(), b"legacy");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&portable).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        fs::write(&legacy, b"changed").unwrap();
        assert!(!migrate_legacy_db(&layout, Some(&legacy)).unwrap());
        assert_eq!(fs::read(&portable).unwrap(), b"legacy");
    }

    #[test]
    fn migrate_ignores_missing_legacy() {
        let tmp = TempDir::new().unwrap();
        let layout = layout_for(&tmp);
        assert!(!migrate_legacy_db(&layout, None).unwrap());
        let missing = tmp.path().join("does-not-exist.db");
        assert!(!migrate_legacy_db(&layout, Some(&missing)).unwrap());
        assert!(!portable_throne_db_path(&layout).exists());
    }

    #[test]
    fn throne_command_uses_portable_data() {
        let tmp = TempDir::new().unwrap();
        let layout = layout_for(&tmp);
        let exe = tmp.path().join("deps/throne/1.4.6/Throne");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, b"bin").unwrap();
        let cmd = throne_command(&layout, &exe);
        assert_eq!(cmd.get_program(), exe.as_os_str());
        assert_eq!(
            cmd.get_current_dir(),
            Some(exe.parent().unwrap())
        );
        let args: Vec<String> = cmd
            .get_args()
            .map(|arg| arg.to_string_lossy().to_string())
            .collect();
        assert_eq!(
            args,
            vec![
                "--data-dir".to_string(),
                portable_data_dir(&layout).to_string_lossy().to_string()
            ]
        );
    }
}
