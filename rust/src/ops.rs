//! Shared high-level operations for the Linux CLI and GUI.

use crate::assets::{self, Layout};
use crate::deps;
use crate::platform;
use crate::manifest::Manifest;
use crate::throne_db;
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

pub fn ensure_throne_closed(running: bool) -> Result<(), String> {
    if running {
        Err("Throne is running. Close it completely, then try again.".to_string())
    } else {
        Ok(())
    }
}

fn legacy_migration_allowed(
    portable_exists: bool,
    legacy_exists: bool,
    throne_running: bool,
    any_throne_running: bool,
) -> bool {
    portable_exists || !legacy_exists || !(throne_running || any_throne_running)
}

pub(crate) fn ensure_legacy_migration_allowed(
    layout: &Layout,
    throne_running: bool,
) -> Result<(), String> {
    let portable_exists = platform::portable_throne_db_path(layout).is_file();
    let legacy_exists = platform::legacy_throne_db_path(layout).is_some();
    let any_running = if !cfg!(test) && !portable_exists && legacy_exists && !throne_running {
        platform::any_throne_running()
    } else {
        false
    };
    if legacy_migration_allowed(portable_exists, legacy_exists, throne_running, any_running) {
        Ok(())
    } else {
        Err("Throne is running. Close it completely, then try again.".to_string())
    }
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
    let write_result = (|| -> Result<(), String> {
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
    if write_result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    write_result
}

pub(crate) fn migrate_legacy_db_and_repair(
    layout: &Layout,
    throne_running: bool,
) -> Result<bool, String> {
    if platform::portable_throne_db_path(layout).is_file() {
        return Ok(false);
    }
    let legacy = platform::legacy_throne_db_path(layout);
    if legacy.is_none() {
        return Ok(false);
    }
    ensure_legacy_migration_allowed(layout, throne_running)?;
    let migrated = platform::migrate_legacy_db(layout, legacy.as_deref())?;
    if migrated {
        let saved = layout.wireguard_conf();
        if saved.is_file() {
            let wg = wgconfig::parse_wg_config(&saved)?;
            let vps_addr = wg.resolve_vps_addr();
            throne_db::apply_config(layout, &wg, &vps_addr)?;
        }
    }
    Ok(migrated)
}

pub fn import_wireguard_config(layout: &Layout, source: &Path) -> Result<ApplyOutcome, String> {
    let wg = wgconfig::parse_wg_config(source)?;
    let source_bytes = fs::read(source)
        .map_err(|err| format!("cannot read WireGuard config {}: {}", source.display(), err))?;
    let vps_addr = wg.resolve_vps_addr();
    assets::ensure_extracted(layout)?;
    let saved = layout.wireguard_conf();
    fs::create_dir_all(&layout.config_dir)
        .map_err(|err| format!("failed to create {}: {}", layout.config_dir.display(), err))?;
    if !paths_equal(source, &saved) {
        write_secret_atomic(&saved, &source_bytes)?;
    }
    if let Ok(sidecar) = crate::sidecar_wg_config() {
        if !paths_equal(source, &sidecar) && !paths_equal(&saved, &sidecar) {
            let _ = write_secret_atomic(&sidecar, &source_bytes);
        }
    }
    Ok(ApplyOutcome { wg, vps_addr })
}

pub fn reset_settings(layout: &Layout) -> Result<Option<PathBuf>, String> {
    let path = crate::settings::settings_path(layout);
    let backup = if path.is_file() {
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let mut backup = crate::settings::settings_path(layout)
            .with_file_name(format!("llg-settings.json.backup-{stamp}"));
        let mut counter = 1;
        while backup.exists() && counter < 1000 {
            backup = crate::settings::settings_path(layout)
                .with_file_name(format!("llg-settings.json.backup-{stamp}-{counter}"));
            counter += 1;
        }
        fs::copy(&path, &backup)
            .map_err(|err| format!("failed to back up {}: {}", path.display(), err))?;
        Some(backup)
    } else {
        None
    };
    crate::settings::save_settings(layout, &crate::settings::default_settings())?;
    Ok(backup)
}

pub(crate) fn import_wireguard_config_with_running(
    layout: &Layout,
    source: &Path,
    throne_running: bool,
) -> Result<ApplyOutcome, String> {
    let wg = wgconfig::parse_wg_config(source)?;
    let source_bytes = fs::read(source)
        .map_err(|err| format!("cannot read WireGuard config {}: {}", source.display(), err))?;
    let vps_addr = wg.resolve_vps_addr();
    ensure_throne_closed(throne_running)?;
    ensure_legacy_migration_allowed(layout, throne_running)?;
    assets::ensure_extracted(layout)?;

    let db = platform::portable_throne_db_path(layout);
    if !db.is_file() {
        let legacy = platform::legacy_throne_db_path(&layout);
        platform::migrate_legacy_db(layout, legacy.as_deref())?;
    }
    if !db.is_file() {
        throne_db::reset_to_template(&db, &layout.template_db())?;
    }
    throne_db::apply_config(layout, &wg, &vps_addr)?;

    let saved = layout.wireguard_conf();
    if !paths_equal(source, &saved) {
        write_secret_atomic(&saved, &source_bytes)?;
    }
    if let Ok(sidecar) = crate::sidecar_wg_config() {
        if !paths_equal(source, &sidecar) && !paths_equal(&saved, &sidecar) {
            let _ = write_secret_atomic(&sidecar, &source_bytes);
        }
    }
    Ok(ApplyOutcome { wg, vps_addr })
}

#[allow(dead_code)]
pub fn reset_to_defaults(layout: &Layout) -> Result<Option<PathBuf>, String> {
    reset_to_defaults_with_running(layout, platform::throne_running_for_layout(layout))
}

pub(crate) fn reset_to_defaults_with_running(
    layout: &Layout,
    throne_running: bool,
) -> Result<Option<PathBuf>, String> {
    ensure_throne_closed(throne_running)?;
    assets::ensure_extracted(layout)?;
    let db = platform::portable_throne_db_path(layout);
    let backup = throne_db::reset_to_template(&db, &layout.template_db())?;
    let saved = layout.wireguard_conf();
    if saved.is_file() {
        let wg = wgconfig::parse_wg_config(&saved)?;
        let vps_addr = wg.resolve_vps_addr();
        throne_db::apply_config(layout, &wg, &vps_addr)?;
    }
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
            targets.push((
                format!("LLG {component_name} ({file_name})"),
                exe,
            ));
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

pub fn start_throne(layout: &Layout, manifest: &Manifest) -> Result<(), String> {
    for (name, component) in &manifest.components {
        if !deps::is_ready(layout, name, component) {
            return Err(
                "Dependencies are not installed. Run `llg setup` or use the LLG app's setup/update button first."
                    .to_string(),
            );
        }
    }
    ensure_component_firewall_rules(layout, manifest)?;
    let db = platform::portable_throne_db_path(layout);
    if !db.is_file() {
        migrate_legacy_db_and_repair(layout, platform::throne_running_for_layout(layout))?;
    }
    if !throne_db::is_configured(&db) {
        return Err(
            "Throne is not configured yet. Import a WireGuard config first (run `llg setup` or use the LLG app)."
                .to_string(),
        );
    }
    throne_db::ensure_start_selection(&db)?;
    let throne_component = manifest.components.get("throne").unwrap();
    let launcher = throne_component
        .paths
        .iter()
        .find(|path| {
            Path::new(path)
                .file_name()
                .and_then(|name| name.to_str())
                .map(|name| name == "Throne" || name.eq_ignore_ascii_case("Throne.exe"))
                .unwrap_or(false)
        })
        .or_else(|| throne_component.paths.first())
        .ok_or_else(|| "manifest throne component has no executable paths".to_string())?;
    let throne_exe = deps::component_exe(layout, "throne", launcher)
        .ok_or_else(|| "missing Throne executable; run `llg setup` or open the LLG app".to_string())?;
    platform::prepare_throne_start(layout)?;
    platform::launch_throne(layout, &throne_exe)
}

pub fn stop_throne(layout: &Layout) -> Result<(), String> {
    platform::stop_throne_for_layout(layout)
}

pub fn ensure_deps_installed(
    layout: &Layout,
    manifest: &Manifest,
    on_event: &mut dyn FnMut(deps::InstallEvent),
) -> Result<(), String> {
    let names: Vec<&str> = manifest.components.keys().map(String::as_str).collect();
    deps::ensure_installed(layout, manifest, &names, on_event)?;
    ensure_component_firewall_rules(layout, manifest)
}

pub fn update_dependencies(
    layout: &Layout,
    manifest: &Manifest,
    on_event: &mut dyn FnMut(deps::InstallEvent),
) -> Result<Vec<String>, String> {
    let changed = deps::update_installed(layout, manifest, on_event)?;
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

pub fn list_routed_apps(layout: &Layout) -> Result<Vec<throne_db::RoutedApp>, String> {
    let db = platform::portable_throne_db_path(layout);
    if !db.is_file() {
        return Ok(Vec::new());
    }
    throne_db::list_routed_apps(&db)
}

#[allow(dead_code)]
pub fn add_routed_app(
    layout: &Layout,
    name: &str,
    kind: throne_db::AppMatchKind,
    value: &str,
) -> Result<(), String> {
    add_routed_app_with_running(
        layout,
        name,
        kind,
        value,
        platform::throne_running_for_layout(layout),
    )
}

pub(crate) fn add_routed_app_with_running(
    layout: &Layout,
    name: &str,
    kind: throne_db::AppMatchKind,
    value: &str,
    throne_running: bool,
) -> Result<(), String> {
    ensure_throne_closed(throne_running)?;
    let db = platform::portable_throne_db_path(layout);
    if !db.is_file() {
        return Err(format!(
            "Throne database not found: {}. Run setup first or use Reset to defaults.",
            db.display()
        ));
    }
    throne_db::add_routed_app(&db, name, kind, value)
}

#[allow(dead_code)]
pub fn remove_routed_app(layout: &Layout, rule_order: i64) -> Result<(), String> {
    remove_routed_app_with_running(
        layout,
        rule_order,
        platform::throne_running_for_layout(layout),
    )
}

pub(crate) fn remove_routed_app_with_running(
    layout: &Layout,
    rule_order: i64,
    throne_running: bool,
) -> Result<(), String> {
    ensure_throne_closed(throne_running)?;
    let db = platform::portable_throne_db_path(layout);
    if !db.is_file() {
        return Err(format!(
            "Throne database not found: {}. Run setup first or use Reset to defaults.",
            db.display()
        ));
    }
    throne_db::remove_routed_app(&db, rule_order)
}

pub fn get_tier_selection(layout: &Layout) -> Result<Option<throne_db::TierSelection>, String> {
    let db = platform::portable_throne_db_path(layout);
    if !db.is_file() {
        return Ok(None);
    }
    throne_db::get_tier_selection(&db)
}

#[allow(dead_code)]
pub fn set_tier_selection(
    layout: &Layout,
    selection: throne_db::TierSelection,
) -> Result<(), String> {
    set_tier_selection_with_running(
        layout,
        selection,
        platform::throne_running_for_layout(layout),
    )
}

pub(crate) fn set_tier_selection_with_running(
    layout: &Layout,
    selection: throne_db::TierSelection,
    throne_running: bool,
) -> Result<(), String> {
    ensure_throne_closed(throne_running)?;
    let db = platform::portable_throne_db_path(layout);
    throne_db::set_tier_selection(&db, selection)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::Layout;
    use crate::manifest::Manifest;
    use rusqlite::Connection;
    use std::fs;
    use std::path::{Path, PathBuf};
    use tempfile::TempDir;

    fn template_path() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../client/config/throne-template.db")
    }

    fn test_layout(tmp: &TempDir) -> Layout {
        Layout::new(tmp.path().join("home"))
    }

    fn valid_conf_text() -> String {
        "[Interface]\r\nPrivateKey = test-private-key\r\nAddress = 10.0.0.2/32\r\nMTU = 1420\r\n[Peer]\r\nPublicKey = test-peer-public\r\nEndpoint = [2001:db8::1]:51820\r\nPersistentKeepalive = 25\r\n".to_string()
    }

    fn write_conf(tmp: &TempDir, name: &str, text: &str) -> PathBuf {
        let path = tmp.path().join(name);
        fs::write(&path, text).unwrap();
        path
    }

    fn seed_custom(db: &Path) {
        let conn = Connection::open(db).unwrap();
        conn.execute(
            "INSERT INTO route_rules (route_profile_id, rule_order, name, process_name_json, outbound_id) VALUES (5, 99, 'Minecraft', '[\"javaw.exe\"]', 64)",
            [],
        )
        .unwrap();
    }

    fn custom_rule_count(db: &Path) -> i64 {
        let conn = Connection::open(db).unwrap();
        conn.query_row(
            "SELECT count(*) FROM route_rules WHERE name = 'Minecraft'",
            [],
            |row| row.get(0),
        )
        .unwrap()
    }

    fn backup_count(dir: &Path) -> usize {
        fs::read_dir(dir)
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|entry| {
                        entry
                            .file_name()
                            .to_string_lossy()
                            .contains(".backup-")
                    })
                    .count()
            })
            .unwrap_or(0)
    }

    #[test]
    fn ensure_throne_closed_refuses_running_message() {
        let err = ensure_throne_closed(true).unwrap_err();
        assert_eq!(err, "Throne is running. Close it completely, then try again.");
        assert!(ensure_throne_closed(false).is_ok());
    }

    #[test]
    fn import_valid_config_creates_db_and_preserves_customisations() {
        let tmp = TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        let db = crate::platform::portable_throne_db_path(&layout);
        fs::create_dir_all(db.parent().unwrap()).unwrap();
        fs::copy(template_path(), &db).unwrap();
        seed_custom(&db);

        let source = write_conf(&tmp, "input.conf", &valid_conf_text());
        let outcome = import_wireguard_config_with_running(&layout, &source, false).unwrap();
        assert_eq!(outcome.vps_addr, "2001:db8::1");
        assert_eq!(outcome.wg.endpoint_host, "2001:db8::1");
        assert_eq!(outcome.wg.endpoint_port, 51820);
        assert!(outcome.wg.preshared_key.is_empty());
        assert!(crate::throne_db::is_configured(&db));
        assert_eq!(custom_rule_count(&db), 1);

        let saved = layout.wireguard_conf();
        assert!(saved.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&saved).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn import_invalid_config_changes_nothing() {
        let tmp = TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        let source = write_conf(&tmp, "valid.conf", &valid_conf_text());
        import_wireguard_config_with_running(&layout, &source, false).unwrap();
        let saved = layout.wireguard_conf();
        let db = crate::platform::portable_throne_db_path(&layout);
        let saved_before = fs::read(&saved).unwrap();
        let db_before = fs::read(&db).unwrap();
        let backups_before = backup_count(db.parent().unwrap());

        let bad = write_conf(
            &tmp,
            "bad.conf",
            "[Interface]\nAddress = 10.0.0.2/32\n[Peer]\nPublicKey = peer\nEndpoint = 203.0.113.1:51820\n",
        );
        let err = import_wireguard_config_with_running(&layout, &bad, false).unwrap_err();
        assert!(err.contains("PrivateKey"), "error was: {err}");
        assert_eq!(fs::read(&saved).unwrap(), saved_before);
        assert_eq!(fs::read(&db).unwrap(), db_before);
        assert_eq!(backup_count(db.parent().unwrap()), backups_before);
    }

    #[test]
    fn importing_saved_config_path_does_not_truncate_it() {
        let tmp = TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        let source = write_conf(&tmp, "valid.conf", &valid_conf_text());
        import_wireguard_config_with_running(&layout, &source, false).unwrap();
        let saved = layout.wireguard_conf();
        let bytes = fs::read(&saved).unwrap();
        assert!(!bytes.is_empty());
        let outcome = import_wireguard_config_with_running(&layout, &saved, false).unwrap();
        assert_eq!(outcome.wg.endpoint_port, 51820);
        assert_eq!(fs::read(&saved).unwrap(), bytes);
    }

    #[test]
    fn import_failure_on_foreign_db_preserves_previous_saved_config() {
        let tmp = TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        let saved = layout.wireguard_conf();
        fs::create_dir_all(saved.parent().unwrap()).unwrap();
        fs::write(&saved, &valid_conf_text()).unwrap();
        let before = fs::read(&saved).unwrap();
        let db = crate::platform::portable_throne_db_path(&layout);
        fs::create_dir_all(db.parent().unwrap()).unwrap();
        let conn = Connection::open(&db).unwrap();
        conn.execute("CREATE TABLE other (id INTEGER)", []).unwrap();
        drop(conn);
        let source = write_conf(&tmp, "new.conf", &valid_conf_text().replace("test-private-key", "new-private-key"));
        let err = import_wireguard_config_with_running(&layout, &source, false).unwrap_err();
        assert!(err.contains("Reset to defaults"), "error was: {err}");
        assert_eq!(fs::read(&saved).unwrap(), before);
    }

    #[test]
    fn reset_restores_template_and_reapplies_saved_config() {
        let tmp = TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        let source = write_conf(&tmp, "valid.conf", &valid_conf_text());
        import_wireguard_config_with_running(&layout, &source, false).unwrap();
        let db = crate::platform::portable_throne_db_path(&layout);
        seed_custom(&db);
        assert_eq!(custom_rule_count(&db), 1);

        let backup = reset_to_defaults_with_running(&layout, false).unwrap();
        assert!(backup.is_some());
        assert_eq!(custom_rule_count(&db), 0);
        assert!(crate::throne_db::is_configured(&db));
    }

    #[test]
    fn start_throne_fails_without_deps() {
        let tmp = TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        let manifest = Manifest::embedded().unwrap();
        let err = start_throne(&layout, &manifest).unwrap_err();
        assert!(err.to_lowercase().contains("setup") || err.to_lowercase().contains("update"));
    }
    #[test]
    fn list_routed_apps_missing_db_is_empty() {
        let tmp = TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        assert!(list_routed_apps(&layout).unwrap().is_empty());
    }

    #[test]
    fn add_routed_app_missing_db_errors() {
        let tmp = TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        let err = add_routed_app_with_running(
            &layout,
            "Dota 2",
            crate::throne_db::AppMatchKind::ProgramName,
            "dota2",
            false,
        )
        .unwrap_err();
        assert!(err.contains("not found"), "error was: {err}");
    }

    #[test]
    fn app_routing_ops_flow_requires_throne_closed() {
        let tmp = TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        let db = crate::platform::portable_throne_db_path(&layout);
        fs::create_dir_all(db.parent().unwrap()).unwrap();
        fs::copy(template_path(), &db).unwrap();
        let before = fs::read(&db).unwrap();
        let err = add_routed_app_with_running(
            &layout,
            "Dota 2",
            crate::throne_db::AppMatchKind::ProgramName,
            "dota2",
            true,
        )
        .unwrap_err();
        assert_eq!(err, "Throne is running. Close it completely, then try again.");
        assert_eq!(fs::read(&db).unwrap(), before);

        add_routed_app_with_running(
            &layout,
            "Dota 2",
            crate::throne_db::AppMatchKind::ProgramName,
            "dota2",
            false,
        )
        .unwrap();
        let apps = list_routed_apps(&layout).unwrap();
        assert!(apps.iter().any(|app| app.value == "dota2"));
        let dota_order = apps.iter().find(|app| app.value == "dota2").unwrap().rule_order;
        remove_routed_app_with_running(&layout, dota_order, false).unwrap();
        assert_eq!(list_routed_apps(&layout).unwrap().len(), 2);
    }

    #[test]
    fn tier_ops_missing_db_returns_none() {
        let tmp = TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        assert_eq!(get_tier_selection(&layout).unwrap(), None);
    }

    #[test]
    fn tier_ops_require_throne_closed() {
        let tmp = TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        let db = crate::platform::portable_throne_db_path(&layout);
        fs::create_dir_all(db.parent().unwrap()).unwrap();
        fs::copy(template_path(), &db).unwrap();
        let before = fs::read(&db).unwrap();
        let err = set_tier_selection_with_running(
            &layout,
            crate::throne_db::TierSelection { client: 2, server: 4 },
            true,
        )
        .unwrap_err();
        assert_eq!(err, "Throne is running. Close it completely, then try again.");
        assert_eq!(fs::read(&db).unwrap(), before);

        set_tier_selection_with_running(
            &layout,
            crate::throne_db::TierSelection { client: 2, server: 4 },
            false,
        )
        .unwrap();
        assert_eq!(
            get_tier_selection(&layout).unwrap(),
            Some(crate::throne_db::TierSelection { client: 2, server: 4 })
        );
    }

    #[test]
    fn stop_throne_errors_when_not_running() {
        let tmp = TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        let err = stop_throne(&layout).unwrap_err();
        assert!(err.contains("not running"), "error was: {err}");
    }


    #[test]
    fn legacy_migration_is_blocked_only_while_legacy_throne_runs() {
        assert!(legacy_migration_allowed(false, true, false, false));
        assert!(!legacy_migration_allowed(false, true, true, false));
        assert!(!legacy_migration_allowed(false, true, false, true));
        assert!(legacy_migration_allowed(true, true, true, true));
        assert!(legacy_migration_allowed(false, false, true, true));
    }

}
