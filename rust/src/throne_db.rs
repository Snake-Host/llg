//! Linux in-place Throne database updates, backups, and resets.

use crate::assets;
use crate::wgconfig::WgConfig;
use rusqlite::{params, Connection, OpenFlags, TransactionBehavior};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    PathBuf::from(value)
}

fn unique_backup_base(db_path: &Path) -> PathBuf {
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let base = with_suffix(db_path, &format!(".backup-{stamp}"));
    if !base.exists() {
        return base;
    }
    for n in 1..1000 {
        let candidate = with_suffix(db_path, &format!(".backup-{stamp}-{n}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    with_suffix(
        db_path,
        &format!(".backup-{stamp}-{}", std::process::id()),
    )
}

fn copy_secret_file(src: &Path, dst: &Path) -> Result<(), String> {
    let parent = dst
        .parent()
        .ok_or_else(|| format!("invalid backup path: {}", dst.display()))?;
    let file_name = dst
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("backup");
    let tmp = parent.join(format!(".{}.tmp-{}", file_name, std::process::id()));
    let _ = fs::remove_file(&tmp);
    let copy_result = fs::copy(src, &tmp)
        .map_err(|err| format!("failed to copy {} to {}: {}", src.display(), tmp.display(), err))
        .and_then(|_| {
            assets::set_file_mode(&tmp, false, true)
                .map_err(|err| format!("failed to set permissions on {}: {}", tmp.display(), err))
        })
        .and_then(|_| {
            fs::rename(&tmp, dst)
                .map_err(|err| format!("failed to install {}: {}", dst.display(), err))
        });
    if copy_result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    copy_result
}

pub fn backup_db(db_path: &Path) -> Result<Option<PathBuf>, String> {
    if !db_path.is_file() {
        return Ok(None);
    }
    let backup = unique_backup_base(db_path);
    copy_secret_file(db_path, &backup)
        .map_err(|err| format!("failed to back up Throne database: {err}"))?;
    let mut created = vec![backup.clone()];
    for suffix in ["-wal", "-shm"] {
        let src = with_suffix(db_path, suffix);
        if src.is_file() {
            let dst = with_suffix(&backup, suffix);
            if let Err(err) = copy_secret_file(&src, &dst) {
                for path in &created {
                    let _ = fs::remove_file(path);
                }
                let _ = fs::remove_file(&dst);
                return Err(format!(
                    "failed to back up Throne database sidecar {}: {}",
                    src.display(),
                    err
                ));
            }
            created.push(dst);
        }
    }
    Ok(Some(backup))
}

pub fn reset_to_template(
    db_path: &Path,
    template_path: &Path,
) -> Result<Option<PathBuf>, String> {
    if !template_path.is_file() {
        return Err(format!(
            "Missing template database: {}",
            template_path.display()
        ));
    }
    let parent = db_path
        .parent()
        .ok_or_else(|| format!("invalid Throne database path: {}", db_path.display()))?;
    fs::create_dir_all(parent)
        .map_err(|err| format!("failed to create {}: {}", parent.display(), err))?;
    let backup = backup_db(db_path)?;
    for suffix in ["-wal", "-shm", "-journal"] {
        let stale = with_suffix(db_path, suffix);
        if stale.exists() {
            fs::remove_file(&stale).map_err(|err| {
                format!("failed to remove stale database file {}: {}", stale.display(), err)
            })?;
        }
    }
    let tmp = parent.join(format!(".throne.db.tmp-{}", std::process::id()));
    let _ = fs::remove_file(&tmp);
    fs::copy(template_path, &tmp).map_err(|err| {
        format!(
            "failed to copy template database {}: {}",
            template_path.display(),
            err
        )
    })?;
    if let Err(err) = assets::set_file_mode(&tmp, false, true) {
        let _ = fs::remove_file(&tmp);
        return Err(format!(
            "failed to set permissions on {}: {}",
            tmp.display(),
            err
        ));
    }
    if let Err(err) = fs::rename(&tmp, db_path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!(
            "failed to install template database {}: {}",
            db_path.display(),
            err
        ));
    }
    Ok(backup)
}

fn validate_expected_db(conn: &Connection) -> Result<(), String> {
    let fail = |detail: &str| {
        format!("Throne database does not look like LLG's expected setup ({detail}); use Reset to defaults.")
    };
    let profile_type: String = conn
        .query_row("SELECT type FROM profiles WHERE id = 64", [], |row| row.get(0))
        .map_err(|err| fail(&format!("profile 64: {err}")))?;
    if profile_type != "wireguard" {
        return Err(fail("profile 64 is not the WireGuard profile"));
    }
    let extra_count: i64 = conn
        .query_row(
            "SELECT count(*) FROM profiles WHERE type = 'extracore'",
            [],
            |row| row.get(0),
        )
        .map_err(|err| fail(&format!("extracore profiles: {err}")))?;
    if extra_count < 1 {
        return Err(fail("no Extra Core profiles"));
    }
    let settings_table: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'settings'",
            [],
            |row| row.get(0),
        )
        .map_err(|err| fail(&format!("settings table: {err}")))?;
    if settings_table < 1 {
        return Err(fail("missing settings table"));
    }
    Ok(())
}

fn write_endpoint_json(
    endpoint_path: &Path,
    vps_addr: &str,
    wg: &WgConfig,
) -> Result<(), String> {
    let value = json!({
        "vps_addr": vps_addr,
        "wg_endpoint_host": wg.endpoint_host,
        "wg_endpoint_port": wg.endpoint_port,
    });
    let mut text = serde_json::to_string_pretty(&value)
        .map_err(|err| format!("failed to serialize endpoint.json: {err}"))?;
    text.push('\n');
    let parent = endpoint_path
        .parent()
        .ok_or_else(|| format!("invalid endpoint path: {}", endpoint_path.display()))?;
    fs::create_dir_all(parent)
        .map_err(|err| format!("failed to create {}: {}", parent.display(), err))?;
    let file_name = endpoint_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("endpoint.json");
    let tmp = parent.join(format!(".{}.tmp-{}", file_name, std::process::id()));
    fs::write(&tmp, text)
        .map_err(|err| format!("failed to write {}: {}", tmp.display(), err))?;
    assets::set_file_mode(&tmp, false, true)
        .map_err(|err| format!("failed to set permissions on {}: {}", tmp.display(), err))?;
    fs::rename(&tmp, endpoint_path)
        .map_err(|err| format!("failed to install {}: {}", endpoint_path.display(), err))
}

pub fn apply_wireguard(
    db_path: &Path,
    endpoint_path: &Path,
    exe_path: &Path,
    wg: &WgConfig,
    vps_addr: &str,
) -> Result<(), String> {
    if !db_path.is_file() {
        return Err(format!(
            "Throne database not found: {}. Run setup first or use Reset to defaults.",
            db_path.display()
        ));
    }
    let mut conn = Connection::open(db_path)
        .map_err(|err| format!("cannot open Throne database {}: {err}. Use Reset to defaults.", db_path.display()))?;
    let integrity: Result<String, rusqlite::Error> =
        conn.query_row("PRAGMA integrity_check", [], |row| row.get(0));
    match integrity {
        Ok(value) if value.eq_ignore_ascii_case("ok") => {}
        Ok(value) => {
            return Err(format!(
                "Throne database failed integrity check ({value}); use Reset to defaults."
            ))
        }
        Err(err) => {
            return Err(format!(
                "Throne database is unreadable ({err}); use Reset to defaults."
            ))
        }
    }
    validate_expected_db(&conn)?;
    backup_db(db_path)?;

    let addresses_json = serde_json::to_string(&wg.address)
        .map_err(|err| format!("failed to serialize addresses: {err}"))?;
    let peers_json = serde_json::to_string(&json!([{
        "address": "127.0.0.1",
        "port": 3333,
        "public_key": &wg.public_key,
        "pre_shared_key": &wg.preshared_key,
        "persistent_keepalive_interval": wg.keepalive,
    }]))
    .map_err(|err| format!("failed to serialize WireGuard peers: {err}"))?;
    let exe_text = exe_path.to_string_lossy().to_string();
    let paths_json = serde_json::to_string(&vec![&exe_text])
        .map_err(|err| format!("failed to serialize extra_core_paths: {err}"))?;
    let remote_dns = wg.choose_doh_resolver();

    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|err| format!("failed to begin database transaction: {err}"))?;
    tx.execute(
        "UPDATE profiles SET outbound_json = json_set(outbound_json,
            '$.type', 'wireguard',
            '$.tag', 'llg-wg',
            '$.system', json('true'),
            '$.address', json(?1),
            '$.mtu', ?2,
            '$.private_key', ?3,
            '$.peers', json(?4)
         ), updated_at = strftime('%s','now') WHERE id = 64",
        params![addresses_json, wg.mtu, wg.private_key, peers_json],
    )
    .map_err(|err| format!("failed to update WireGuard profile: {err}. Use Reset to defaults if this database is old or damaged."))?;
    tx.execute(
        "UPDATE profiles SET outbound_json = json_set(outbound_json, '$.extra_core_path', ?1) WHERE type = 'extracore'",
        params![exe_text],
    )
    .map_err(|err| format!("failed to update Extra Core profiles: {err}. Use Reset to defaults if this database is old or damaged."))?;
    for (key, value) in [
        ("current_group", "2".to_string()),
        ("remember_id", "15".to_string()),
        ("tun_mode_enabled", "true".to_string()),
        ("remote_dns", remote_dns),
        ("extra_core_paths", paths_json),
    ] {
        tx.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )
        .map_err(|err| format!("failed to update setting {key}: {err}. Use Reset to defaults if this database is old or damaged."))?;
    }
    tx.commit()
        .map_err(|err| format!("failed to save Throne database changes: {err}"))?;

    write_endpoint_json(endpoint_path, vps_addr, wg)
}

fn check_configured_db(db_path: &Path) -> Result<bool, String> {
    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|err| err.to_string())?;
    let raw: String = conn
        .query_row(
            "SELECT outbound_json FROM profiles WHERE id = 64",
            [],
            |row| row.get(0),
        )
        .map_err(|err| err.to_string())?;
    let out: serde_json::Value = serde_json::from_str(&raw).map_err(|err| err.to_string())?;
    let has_key = out
        .get("private_key")
        .and_then(|v| v.as_str())
        .map(|s| !s.is_empty())
        .unwrap_or(false);
    let has_peers = out
        .get("peers")
        .and_then(|v| v.as_array())
        .map(|a| !a.is_empty())
        .unwrap_or(false);
    if !has_key || !has_peers {
        return Ok(false);
    }
    let paths_text: String = conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'extra_core_paths'",
            [],
            |row| row.get(0),
        )
        .map_err(|err| err.to_string())?;
    let paths: serde_json::Value =
        serde_json::from_str(&paths_text).map_err(|err| err.to_string())?;
    Ok(paths.as_array().map(|a| !a.is_empty()).unwrap_or(false))
}

pub fn is_configured(db_path: &Path) -> bool {
    if !db_path.is_file() {
        return false;
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let temp_dir = std::env::temp_dir().join(format!(
        "llg-status-{}-{}",
        std::process::id(),
        nanos
    ));
    if fs::create_dir_all(&temp_dir).is_err() {
        return false;
    }
    let temp_db = temp_dir.join("throne.db");
    let mut copied = fs::copy(db_path, &temp_db).is_ok();
    if copied {
        let _ = assets::set_file_mode(&temp_db, false, true);
        for suffix in ["-wal", "-shm"] {
            let src = with_suffix(db_path, suffix);
            if src.is_file() && fs::copy(&src, with_suffix(&temp_db, suffix)).is_err() {
                copied = false;
                break;
            }
        }
    }
    let result = if copied {
        check_configured_db(&temp_db).unwrap_or(false)
    } else {
        false
    };
    let _ = fs::remove_dir_all(&temp_dir);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wgconfig::WgConfig;
    use rusqlite::Connection;
    use std::fs;
    use std::path::{Path, PathBuf};
    use tempfile::TempDir;

    fn template_path() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../client/config/throne-template.db")
    }

    fn copy_template(tmp: &TempDir) -> PathBuf {
        let db = tmp.path().join("config/throne.db");
        fs::create_dir_all(db.parent().unwrap()).unwrap();
        fs::copy(template_path(), &db).unwrap();
        db
    }

    fn fixture_wg(private: &str, preshared: &str, port: u16) -> WgConfig {
        WgConfig {
            private_key: private.to_string(),
            address: vec!["10.0.0.2/32".to_string()],
            mtu: 1400,
            configured_mtu: 1420,
            dns: vec![],
            public_key: "peer-public-key".to_string(),
            preshared_key: preshared.to_string(),
            endpoint_host: "vpn.example.com".to_string(),
            endpoint_port: port,
            keepalive: 25,
        }
    }

    fn seed_custom(db: &Path) {
        let conn = Connection::open(db).unwrap();
        conn.execute(
            "INSERT INTO route_rules (route_profile_id, rule_order, name, process_name_json, outbound_id) VALUES (5, 99, 'Minecraft', '[\"javaw.exe\"]', 64)",
            [],
        )
        .unwrap();
        conn.execute("UPDATE settings SET value = 'Dark' WHERE key = 'theme'", [])
            .unwrap();
    }

    fn setting(db: &Path, key: &str) -> String {
        let conn = Connection::open(db).unwrap();
        conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| row.get(0))
            .unwrap()
    }

    fn profile64(db: &Path) -> serde_json::Value {
        let conn = Connection::open(db).unwrap();
        let raw: String = conn
            .query_row("SELECT outbound_json FROM profiles WHERE id = 64", [], |row| row.get(0))
            .unwrap();
        serde_json::from_str(&raw).unwrap()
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

    fn backup_files(dir: &Path) -> Vec<PathBuf> {
        fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.contains(".backup-"))
                    .unwrap_or(false)
            })
            .collect()
    }

    #[test]
    fn apply_patches_wg_fields_and_creates_endpoint() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        seed_custom(&db);
        let endpoint = tmp.path().join("config/endpoint.json");
        let wg = fixture_wg("new-private-key", "new-psk", 51820);
        apply_wireguard(&db, &endpoint, Path::new("/opt/llg/llg"), &wg, "203.0.113.9").unwrap();

        let out = profile64(&db);
        assert_eq!(out["type"], "wireguard");
        assert_eq!(out["tag"], "llg-wg");
        assert_eq!(out["system"], true);
        assert_eq!(out["private_key"], "new-private-key");
        assert_eq!(out["mtu"], 1400);
        assert_eq!(out["address"], serde_json::json!(["10.0.0.2/32"]));
        assert_eq!(out["peers"][0]["public_key"], "peer-public-key");
        assert_eq!(out["peers"][0]["pre_shared_key"], "new-psk");
        assert!(out["peers"][0].get("preshared_key").is_none());
        assert_eq!(out["peers"][0]["port"], 3333);
        assert_eq!(out["peers"][0]["persistent_keepalive_interval"], 25);

        let conn = Connection::open(&db).unwrap();
        let path: String = conn
            .query_row(
                "SELECT json_extract(outbound_json, '$.extra_core_path') FROM profiles WHERE type = 'extracore' LIMIT 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(path, "/opt/llg/llg");
        drop(conn);

        assert_eq!(setting(&db, "current_group"), "2");
        assert_eq!(setting(&db, "remember_id"), "15");
        assert_eq!(setting(&db, "tun_mode_enabled"), "true");
        assert_eq!(setting(&db, "remote_dns"), "https://1.1.1.1/dns-query");
        assert_eq!(setting(&db, "extra_core_paths"), "[\"/opt/llg/llg\"]");
        assert_eq!(custom_rule_count(&db), 1);
        assert_eq!(setting(&db, "theme"), "Dark");
        assert!(!backup_files(db.parent().unwrap()).is_empty());

        let endpoint_value: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&endpoint).unwrap()).unwrap();
        assert_eq!(endpoint_value["vps_addr"], "203.0.113.9");
        assert_eq!(endpoint_value["wg_endpoint_host"], "vpn.example.com");
        assert_eq!(endpoint_value["wg_endpoint_port"], 51820);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&endpoint).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn apply_updates_only_changed_values() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        seed_custom(&db);
        let endpoint = tmp.path().join("config/endpoint.json");
        apply_wireguard(
            &db,
            &endpoint,
            Path::new("/opt/llg/llg"),
            &fixture_wg("first-private", "first-psk", 51820),
            "203.0.113.9",
        )
        .unwrap();
        apply_wireguard(
            &db,
            &endpoint,
            Path::new("/opt/llg/llg"),
            &fixture_wg("second-private", "second-psk", 51821),
            "203.0.113.10",
        )
        .unwrap();
        let out = profile64(&db);
        assert_eq!(out["private_key"], "second-private");
        assert_eq!(out["peers"][0]["pre_shared_key"], "second-psk");
        assert_eq!(custom_rule_count(&db), 1);
        let endpoint_value: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&endpoint).unwrap()).unwrap();
        assert_eq!(endpoint_value["wg_endpoint_port"], 51821);
        assert_eq!(endpoint_value["vps_addr"], "203.0.113.10");
    }

    #[test]
    fn apply_rejects_foreign_db() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute("DELETE FROM profiles WHERE id = 64", []).unwrap();
        }
        let before = fs::read(&db).unwrap();
        let endpoint = tmp.path().join("config/endpoint.json");
        let err = apply_wireguard(
            &db,
            &endpoint,
            Path::new("/opt/llg/llg"),
            &fixture_wg("p", "", 1),
            "203.0.113.9",
        )
        .unwrap_err();
        assert!(err.contains("Reset to defaults"), "error was: {err}");
        assert_eq!(fs::read(&db).unwrap(), before);
        assert!(backup_files(db.parent().unwrap()).is_empty());

        let foreign = tmp.path().join("foreign.db");
        {
            let conn = Connection::open(&foreign).unwrap();
            conn.execute("CREATE TABLE other (id INTEGER)", []).unwrap();
        }
        let before_foreign = fs::read(&foreign).unwrap();
        let err = apply_wireguard(
            &foreign,
            &endpoint,
            Path::new("/opt/llg/llg"),
            &fixture_wg("p", "", 1),
            "203.0.113.9",
        )
        .unwrap_err();
        assert!(err.contains("Reset to defaults"), "error was: {err}");
        assert_eq!(fs::read(&foreign).unwrap(), before_foreign);
    }

    #[test]
    fn apply_rejects_truncated_db() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        let bytes = fs::read(&db).unwrap();
        fs::write(&db, &bytes[..bytes.len() - 16]).unwrap();
        let before = fs::read(&db).unwrap();
        let endpoint = tmp.path().join("config/endpoint.json");
        let err = apply_wireguard(
            &db,
            &endpoint,
            Path::new("/opt/llg/llg"),
            &fixture_wg("p", "", 1),
            "203.0.113.9",
        )
        .unwrap_err();
        assert!(err.contains("Reset to defaults"), "error was: {err}");
        assert_eq!(fs::read(&db).unwrap(), before);
        assert!(backup_files(db.parent().unwrap()).is_empty());
    }

    #[test]
    fn apply_rejects_corrupt_file() {
        let tmp = TempDir::new().unwrap();
        let db = tmp.path().join("throne.db");
        fs::write(&db, b"this is not a sqlite database").unwrap();
        let before = fs::read(&db).unwrap();
        let endpoint = tmp.path().join("endpoint.json");
        let err = apply_wireguard(
            &db,
            &endpoint,
            Path::new("/opt/llg/llg"),
            &fixture_wg("p", "", 1),
            "203.0.113.9",
        )
        .unwrap_err();
        assert!(!err.is_empty());
        assert_eq!(fs::read(&db).unwrap(), before);
        assert!(backup_files(tmp.path()).is_empty());
    }

    #[test]
    fn is_configured_detects_applied_vs_template() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        assert!(!is_configured(&db));
        assert!(!is_configured(&tmp.path().join("missing.db")));
        let endpoint = tmp.path().join("config/endpoint.json");
        apply_wireguard(
            &db,
            &endpoint,
            Path::new("/opt/llg/llg"),
            &fixture_wg("private", "", 51820),
            "203.0.113.9",
        )
        .unwrap();
        assert!(is_configured(&db));
    }

    #[test]
    fn is_configured_does_not_create_sidecars_on_wal_db() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        {
            let conn = Connection::open(&db).unwrap();
            let _: String = conn
                .query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))
                .unwrap();
        }
        for suffix in ["-wal", "-shm"] {
            let path = PathBuf::from(format!("{}{}", db.display(), suffix));
            let _ = fs::remove_file(path);
        }
        let snapshot = |dir: &Path| -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(dir)
                .unwrap()
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().to_string())
                .collect();
            names.sort();
            names
        };
        let before = snapshot(db.parent().unwrap());
        assert!(!is_configured(&db));
        assert_eq!(snapshot(db.parent().unwrap()), before);
    }

    #[test]
    fn reset_backs_up_and_restores_template() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        seed_custom(&db);
        let wal = PathBuf::from(format!("{}-wal", db.display()));
        let shm = PathBuf::from(format!("{}-shm", db.display()));
        let journal = PathBuf::from(format!("{}-journal", db.display()));
        fs::write(&wal, b"wal").unwrap();
        fs::write(&shm, b"shm").unwrap();
        fs::write(&journal, b"journal").unwrap();

        let backup = reset_to_template(&db, &template_path()).unwrap().unwrap();
        assert!(backup.is_file());
        assert_eq!(custom_rule_count(&backup), 1);
        assert_eq!(custom_rule_count(&db), 0);
        assert_eq!(setting(&db, "current_group"), "9");
        assert!(!wal.exists());
        assert!(!shm.exists());
        assert!(!journal.exists());
    }
}
