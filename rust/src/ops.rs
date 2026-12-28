//! Shared high-level operations for the CLI and GUI.

use crate::assets::{self, Layout};
use crate::deps;
use crate::manifest::Manifest;
use crate::platform;
use crate::settings;
use crate::wgconfig::{self, WgConfig};
use std::fs::{self, OpenOptions};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct ApplyOutcome {
    pub wg: WgConfig,
    pub vps_addr: String,
}

fn paths_equal(a: &Path, b: &Path) -> bool {
    let ca = fs::canonicalize(a).unwrap_or_else(|_| a.to_path_buf());
    let cb = fs::canonicalize(b).unwrap_or_else(|_| b.to_path_buf());
    ca == cb
}

fn write_secret_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("invalid config path: {}", path.display()))?;
    fs::create_dir_all(parent)
        .map_err(|err| format!("failed to create {}: {}", parent.display(), err))?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("config");
    let tmp = parent.join(format!(".{}.tmp-{}", file_name, std::process::id()));
    let _ = fs::remove_file(&tmp);
    let result = (|| -> Result<(), String> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options
            .open(&tmp)
            .map_err(|err| format!("failed to create {}: {}", tmp.display(), err))?;
        file.write_all(bytes)
            .map_err(|err| format!("failed to write {}: {}", tmp.display(), err))?;
        let _ = file.sync_all();
        drop(file);
        assets::set_file_mode(&tmp, false, true)
            .map_err(|err| format!("failed to set permissions on {}: {}", tmp.display(), err))?;
        fs::rename(&tmp, path)
            .map_err(|err| format!("failed to save {}: {}", path.display(), err))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

pub fn import_wireguard_config(layout: &Layout, source: &Path) -> Result<ApplyOutcome, String> {
    let wg = wgconfig::parse_wg_config(source)?;
    let source_bytes = fs::read(source)
        .map_err(|err| format!("cannot read WireGuard config {}: {}", source.display(), err))?;
    let vps_addr = wg.resolve_vps_addr();
    assets::ensure_dirs(layout)?;
    let saved = layout.wireguard_conf();
    if !paths_equal(source, &saved) {
        write_secret_atomic(&saved, &source_bytes)?;
    }
    Ok(ApplyOutcome { wg, vps_addr })
}

pub fn reset_settings(layout: &Layout) -> Result<Option<PathBuf>, String> {
    let path = settings::settings_path(layout);
    let backup = if path.is_file() {
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let mut backup = path.with_file_name(format!("llg-settings.json.backup-{stamp}"));
        let mut counter = 1;
        while backup.exists() && counter < 1000 {
            backup = path.with_file_name(format!("llg-settings.json.backup-{stamp}-{counter}"));
            counter += 1;
        }
        fs::copy(&path, &backup)
            .map_err(|err| format!("failed to back up {}: {}", path.display(), err))?;
        Some(backup)
    } else {
        None
    };
    settings::save_settings(layout, &settings::default_settings())?;
    Ok(backup)
}

pub(crate) fn firewall_rules_for_manifest(
    layout: &Layout,
    manifest: &Manifest,
) -> Result<Vec<(String, PathBuf)>, String> {
    let mut targets: Vec<(String, PathBuf)> = Vec::new();
    for (component_name, component) in &manifest.components {
        if !deps::is_ready(layout, component_name, component) {
            continue;
        }
        for rel in &component.paths {
            if !rel.to_ascii_lowercase().ends_with(".exe") {
                continue;
            }
            let exe = deps::component_exe(layout, component_name, rel).ok_or_else(|| {
                format!("missing {component_name} executable {rel}; run setup first")
            })?;
            let file_name = Path::new(rel)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(rel);
            targets.push((format!("LLG {component_name} ({file_name})"), exe));
        }
    }
    if let Some(wireguard) = platform::wireguard_firewall_executable() {
        targets.push(("LLG wireguard (wireguard.exe)".to_string(), wireguard));
    }
    Ok(targets)
}

fn ensure_component_firewall_rules(layout: &Layout, manifest: &Manifest) -> Result<(), String> {
    let targets = firewall_rules_for_manifest(layout, manifest)?;
    platform::ensure_firewall_allows(&targets)
}

#[cfg(target_os = "windows")]
fn configure_wireguard_manager_ui(layout: &Layout) -> Result<(), String> {
    platform::configure_wireguard_manager_ui(layout)
}

#[cfg(not(target_os = "windows"))]
fn configure_wireguard_manager_ui(_layout: &Layout) -> Result<(), String> {
    Ok(())
}

fn try_apply_runtime_permissions(layout: &Layout) {
    if let Err(err) = platform::ensure_runtime_permissions(layout) {
        let safe = crate::logging::redact_text(&err, &[], layout);
        crate::logging::log_component_line(
            layout,
            "llg",
            &format!("runtime permission escalation not applied: {safe}"),
        );
    }
}

pub fn ensure_deps_installed(
    layout: &Layout,
    manifest: &Manifest,
    on_event: &mut dyn FnMut(deps::InstallEvent),
) -> Result<(), String> {
    let names: Vec<&str> = manifest.components.keys().map(String::as_str).collect();
    deps::ensure_installed(layout, manifest, &names, on_event)?;
    try_apply_runtime_permissions(layout);
    configure_wireguard_manager_ui(layout)?;
    ensure_component_firewall_rules(layout, manifest)
}

pub fn update_dependencies(
    layout: &Layout,
    manifest: &Manifest,
    on_event: &mut dyn FnMut(deps::InstallEvent),
) -> Result<Vec<String>, String> {
    let changed = deps::update_installed(layout, manifest, on_event)?;
    try_apply_runtime_permissions(layout);
    configure_wireguard_manager_ui(layout)?;
    ensure_component_firewall_rules(layout, manifest)?;
    Ok(changed)
}

pub fn config_summary(layout: &Layout) -> Option<WgConfig> {
    let path = layout.wireguard_conf();
    if !path.is_file() {
        return None;
    }
    wgconfig::parse_wg_config(&path).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn config_text() -> &'static str {
        "[Interface]\nPrivateKey = priv\nAddress = 10.0.0.2/32\n[Peer]\nPublicKey = pub\nEndpoint = 203.0.113.1:51820\n"
    }

    #[test]
    fn import_valid_config_copies_secret_and_preserves_source() {
        let tmp = TempDir::new().unwrap();
        let layout = Layout::new(tmp.path().join("home"));
        let source = tmp.path().join("test.conf");
        fs::write(&source, config_text()).unwrap();
        let outcome = import_wireguard_config(&layout, &source).unwrap();
        assert_eq!(outcome.wg.endpoint_host, "203.0.113.1");
        assert_eq!(outcome.vps_addr, "203.0.113.1");
        assert_eq!(fs::read(&source).unwrap(), config_text().as_bytes());
        assert_eq!(fs::read(layout.wireguard_conf()).unwrap(), config_text().as_bytes());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(layout.wireguard_conf()).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn import_does_not_create_sidecar_config() {
        let tmp = TempDir::new().unwrap();
        let layout = Layout::new(tmp.path().join("home"));
        let source = tmp.path().join("test.conf");
        fs::write(&source, config_text()).unwrap();
        let sidecar = crate::sidecar_wg_config().unwrap();
        let _ = fs::remove_file(&sidecar);
        import_wireguard_config(&layout, &source).unwrap();
        assert!(
            !sidecar.exists(),
            "import unexpectedly created sidecar config {}",
            sidecar.display()
        );
        assert!(!tmp.path().join("wireguard.conf").exists());
        assert!(source.is_file());
        assert_eq!(fs::read(&source).unwrap(), config_text().as_bytes());
        assert_eq!(fs::read(layout.wireguard_conf()).unwrap(), config_text().as_bytes());
    }

    #[test]
    fn import_invalid_config_changes_nothing() {
        let tmp = TempDir::new().unwrap();
        let layout = Layout::new(tmp.path().join("home"));
        let bad = tmp.path().join("bad.conf");
        fs::write(&bad, "[Interface]\nAddress = 10.0.0.2/32\n").unwrap();
        assert!(import_wireguard_config(&layout, &bad).is_err());
        assert!(!layout.wireguard_conf().exists());
    }

    #[test]
    fn reset_settings_backs_up_and_keeps_wireguard_config() {
        let tmp = TempDir::new().unwrap();
        let layout = Layout::new(tmp.path().join("home"));
        let source = tmp.path().join("test.conf");
        fs::write(&source, config_text()).unwrap();
        import_wireguard_config(&layout, &source).unwrap();
        let mut current = settings::default_settings();
        current.tier = settings::Tier { client: 3, server: 5 };
        settings::save_settings(&layout, &current).unwrap();
        let backup = reset_settings(&layout).unwrap().unwrap();
        assert!(backup.is_file());
        assert_eq!(settings::load_settings(&layout).unwrap(), settings::default_settings());
        assert!(layout.wireguard_conf().is_file());
    }
}
