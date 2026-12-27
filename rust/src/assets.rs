//! Per-user layout and atomic file helpers.

use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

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
}

impl Layout {
    pub fn new(home: PathBuf) -> Self {
        let client_dir = home.join("client");
        let config_dir = client_dir.join("config");
        #[cfg(target_os = "windows")]
        let platform_name = "windows";
        #[cfg(target_os = "linux")]
        let platform_name = "linux";
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        let platform_name = "unknown";
        let platform_dir = client_dir.join(platform_name);
        Self {
            home,
            config_dir,
            platform_dir,
        }
    }

    pub fn wireguard_conf(&self) -> PathBuf {
        self.config_dir.join("wireguard.conf")
    }

    pub fn deps_dir(&self) -> PathBuf {
        self.home.join("deps")
    }

    #[cfg(target_os = "windows")]
    pub fn kernel_wg_conf(&self) -> PathBuf {
        self.platform_dir.join("llg-wg.conf")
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

pub struct StagedWrite {
    tmp: PathBuf,
    dest: PathBuf,
}

impl StagedWrite {
    pub fn commit(self) -> Result<(), String> {
        fs::rename(&self.tmp, &self.dest)
            .map_err(|err| format!("failed to install {}: {}", self.dest.display(), err))
    }
}

impl Drop for StagedWrite {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.tmp);
    }
}

pub fn stage_write_if_changed(
    path: &Path,
    data: &[u8],
    secret: bool,
) -> Result<Option<StagedWrite>, String> {
    let changed = match fs::read(path) {
        Ok(current) => current != data,
        Err(_) => true,
    };
    if !changed {
        return Ok(None);
    }
    let parent = path
        .parent()
        .ok_or_else(|| format!("invalid path: {}", path.display()))?;
    fs::create_dir_all(parent)
        .map_err(|err| format!("failed to create {}: {}", parent.display(), err))?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    let tmp = parent.join(format!(".{}.tmp-{}", file_name, std::process::id()));
    let _ = fs::remove_file(&tmp);
    let result = (|| -> Result<(), String> {
        let mut file = fs::File::create(&tmp)
            .map_err(|err| format!("failed to create {}: {}", tmp.display(), err))?;
        file.write_all(data)
            .map_err(|err| format!("failed to write {}: {}", tmp.display(), err))?;
        file.sync_all()
            .map_err(|err| format!("failed to sync {}: {}", tmp.display(), err))?;
        drop(file);
        set_mode(&tmp, false, secret)
            .map_err(|err| format!("failed to set permissions on {}: {}", tmp.display(), err))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
        return Err(result.unwrap_err());
    }
    Ok(Some(StagedWrite {
        tmp,
        dest: path.to_path_buf(),
    }))
}

pub fn write_if_changed(path: &Path, data: &[u8], secret: bool) -> Result<bool, String> {
    match stage_write_if_changed(path, data, secret)? {
        Some(staged) => {
            staged.commit()?;
            Ok(true)
        }
        None => Ok(false),
    }
}

pub fn ensure_dirs(layout: &Layout) -> Result<(), String> {
    fs::create_dir_all(&layout.config_dir)
        .map_err(|err| format!("failed to create {}: {}", layout.config_dir.display(), err))?;
    fs::create_dir_all(&layout.platform_dir)
        .map_err(|err| format!("failed to create {}: {}", layout.platform_dir.display(), err))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn write_if_changed_is_atomic_and_secret() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("nested/llg-wg.conf");
        assert!(write_if_changed(&path, b"first\n", true).unwrap());
        assert_eq!(fs::read(&path).unwrap(), b"first\n");
        assert!(!write_if_changed(&path, b"first\n", true).unwrap());
        assert!(write_if_changed(&path, b"second\n", true).unwrap());
        assert_eq!(fs::read(&path).unwrap(), b"second\n");
        let leftovers: Vec<String> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .filter(|name| name.contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty(), "leftovers: {leftovers:?}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn layout_dirs_are_runtime_only_and_do_not_extract_templates() {
        let tmp = TempDir::new().unwrap();
        let layout = Layout::new(tmp.path().join("home"));
        ensure_dirs(&layout).unwrap();
        assert!(layout.config_dir.is_dir());
        assert!(layout.platform_dir.is_dir());
        assert_eq!(layout.wireguard_conf(), layout.config_dir.join("wireguard.conf"));
        assert_eq!(layout.deps_dir(), layout.home.join("deps"));
        let config_entries: Vec<_> = fs::read_dir(&layout.config_dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name())
            .collect();
        assert!(config_entries.is_empty(), "unexpected config entries: {config_entries:?}");
    }

    #[test]
    fn staged_write_does_not_replace_until_commit() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("config/llg-wg.conf");
        let staged = stage_write_if_changed(&path, b"new-secret\n", true)
            .unwrap()
            .unwrap();
        assert!(!path.exists());
        staged.commit().unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new-secret\n");
        assert!(stage_write_if_changed(&path, b"new-secret\n", true)
            .unwrap()
            .is_none());
    }
}
