//! Linux in-place Throne database updates, backups, and resets.

use crate::assets::{self, Layout};
use crate::platform;
use crate::wgconfig::WgConfig;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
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
    let (profile_type, outbound_json): (String, String) = conn
        .query_row(
            "SELECT type, outbound_json FROM profiles WHERE id = 64",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|err| fail(&format!("profile 64: {err}")))?;
    let valid_profile = if profile_type == "wireguard" {
        true
    } else if profile_type == "direct" {
        serde_json::from_str::<serde_json::Value>(&outbound_json)
            .map(|value| {
                let tag = value.get("tag").and_then(|v| v.as_str());
                let bind_interface = value.get("bind_interface").and_then(|v| v.as_str());
                tag.is_some() && bind_interface == Some("llg-wg")
            })
            .unwrap_or(false)
    } else {
        false
    };
    if !valid_profile {
        return Err(fail("profile 64 is not the LLG WireGuard profile"));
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
    let _ = fs::remove_file(&tmp);
    let result = (|| -> Result<(), String> {
        fs::write(&tmp, text)
            .map_err(|err| format!("failed to write {}: {}", tmp.display(), err))?;
        assets::set_file_mode(&tmp, false, true)
            .map_err(|err| format!("failed to set permissions on {}: {}", tmp.display(), err))?;
        fs::rename(&tmp, endpoint_path)
            .map_err(|err| format!("failed to install {}: {}", endpoint_path.display(), err))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[allow(dead_code)]
pub fn apply_wireguard(
    db_path: &Path,
    endpoint_path: &Path,
    exe_path: &Path,
    wg: &WgConfig,
    vps_addr: &str,
) -> Result<(), String> {
    let conn = open_valid_db(db_path)?;
    let existing_tier = read_tier_selection(&conn)?;
    let (selected_group, selected_profile) = match existing_tier {
        Some(selection) => match lookup_tier_ids(&conn, selection)? {
            Some((group_id, profile_id)) => (group_id.to_string(), profile_id.to_string()),
            None => ("2".to_string(), "15".to_string()),
        },
        None => ("2".to_string(), "15".to_string()),
    };
    let mut conn = conn;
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
        ("current_group", selected_group),
        ("remember_id", selected_profile),
        ("remember_enable", "true".to_string()),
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

fn canonical_extra_core_args(name: &str) -> Option<String> {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() == 5
        && chars[0] == 'C'
        && chars[1].is_ascii_digit()
        && chars[2] == '-'
        && chars[3] == 'S'
        && chars[4].is_ascii_digit()
    {
        let client = chars[1].to_digit(10)?;
        let server = chars[4].to_digit(10)?;
        if client <= 7 && server <= 7 {
            return Some(format!("C{client} T{server}"));
        }
    }
    None
}

fn normalize_windows_extra_core_args(conn: &Connection) -> Result<(), String> {
    let extra_profiles: Vec<(i64, String)> = {
        let mut stmt = conn
            .prepare("SELECT id, name FROM profiles WHERE type = 'extracore'")
            .map_err(|err| format!("failed to read Extra Core profiles: {err}. Use Reset to defaults if this database is old or damaged."))?;
        let rows = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(|err| format!("failed to read Extra Core profiles: {err}. Use Reset to defaults if this database is old or damaged."))?;
        let mut profiles = Vec::new();
        for row in rows {
            profiles.push(row.map_err(|err| {
                format!("failed to read Extra Core profiles: {err}. Use Reset to defaults if this database is old or damaged.")
            })?);
        }
        profiles
    };
    for (id, name) in extra_profiles {
        if let Some(args) = canonical_extra_core_args(&name) {
            conn.execute(
                "UPDATE profiles SET outbound_json = json_set(outbound_json, '$.extra_core_args', ?1) WHERE id = ?2",
                params![args, id],
            )
            .map_err(|err| format!("failed to normalize Extra Core args for {name}: {err}. Use Reset to defaults if this database is old or damaged."))?;
        }
    }
    Ok(())
}

fn normalize_windows_process_rules(conn: &Connection) -> Result<(), String> {
    conn.execute(
        "UPDATE route_rules
         SET process_name_json = (
             SELECT json_group_array(
                 CASE WHEN value NOT LIKE '%.%' AND value NOT LIKE '%*%'
                      THEN value || '.exe' ELSE value END)
             FROM json_each(route_rules.process_name_json)
         )
         WHERE process_name_json IS NOT NULL
           AND process_name_json NOT IN ('', '[]', 'null')
           AND EXISTS (
               SELECT 1 FROM json_each(route_rules.process_name_json)
               WHERE value NOT LIKE '%.%' AND value NOT LIKE '%*%'
           )",
        [],
    )
    .map_err(|err| format!("failed to normalize process rules: {err}. Use Reset to defaults if this database is old or damaged."))?;
    Ok(())
}

pub fn apply_wireguard_windows_with_peer(
    db_path: &Path,
    endpoint_path: &Path,
    exe_path: &Path,
    wg: &WgConfig,
    vps_addr: &str,
    peer_ipv4: &str,
    kernel_conf_path: &Path,
) -> Result<(), String> {
    let mut conn = open_valid_db(db_path)?;
    let kernel_text = wg.render_kernel_config(peer_ipv4)?;
    backup_db(db_path)?;
    let staged_kernel =
        assets::stage_write_if_changed(kernel_conf_path, kernel_text.as_bytes(), true)?;
    let exe_text = exe_path.to_string_lossy().replace('\\', "/");
    let paths_json = serde_json::to_string(&vec![&exe_text])
        .map_err(|err| format!("failed to serialize extra_core_paths: {err}"))?;
    let direct_json = serde_json::to_string(&json!({
        "type": "direct",
        "tag": "llg-wg",
        "bind_interface": "llg-wg",
    }))
    .map_err(|err| format!("failed to serialize direct outbound: {err}"))?;
    let remote_dns = wg.choose_doh_resolver();
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|err| format!("failed to begin database transaction: {err}"))?;
    normalize_windows_extra_core_args(&tx)?;
    normalize_windows_process_rules(&tx)?;
    let existing_tier = read_tier_selection(&tx)?;
    let (selected_group, selected_profile) = match existing_tier {
        Some(selection) => match lookup_tier_ids(&tx, selection)? {
            Some((group_id, profile_id)) => (group_id.to_string(), profile_id.to_string()),
            None => ("2".to_string(), "15".to_string()),
        },
        None => ("2".to_string(), "15".to_string()),
    };
    tx.execute(
        "UPDATE profiles SET type = 'direct', name = 'llg-wg (kernel backend)', outbound_json = ?1, updated_at = strftime('%s','now') WHERE id = 64",
        params![direct_json],
    )
    .map_err(|err| format!("failed to update WireGuard profile: {err}. Use Reset to defaults if this database is old or damaged."))?;
    tx.execute(
        "UPDATE profiles SET outbound_json = json_set(outbound_json, '$.extra_core_path', ?1) WHERE type = 'extracore'",
        params![exe_text],
    )
    .map_err(|err| format!("failed to update Extra Core profiles: {err}. Use Reset to defaults if this database is old or damaged."))?;
    for (key, value) in [
        ("current_group", selected_group),
        ("remember_id", selected_profile),
        ("remember_enable", "true".to_string()),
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
    if let Some(staged) = staged_kernel {
        staged.commit()?;
    }
    write_endpoint_json(endpoint_path, vps_addr, wg)
}

pub fn apply_config(layout: &Layout, wg: &WgConfig, vps_addr: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        return apply_wireguard(
            &platform::portable_throne_db_path(layout),
            &layout.endpoint_json(),
            &layout.self_exe,
            wg,
            vps_addr,
        );
    }
    #[cfg(target_os = "windows")]
    {
        let db_path = platform::portable_throne_db_path(layout);
        let peer = platform::lan_ipv4()?;
        if peer.trim().is_empty() || peer == "127.0.0.1" {
            return Err(
                "Could not detect this PC's LAN IPv4 address for the local WireGuard peer."
                    .to_string(),
            );
        }
        return apply_wireguard_windows_with_peer(
            &db_path,
            &layout.endpoint_json(),
            &layout.self_exe,
            wg,
            vps_addr,
            &peer,
            &layout.kernel_wg_conf(),
        );
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = (layout, wg, vps_addr);
        Err("unsupported platform".to_string())
    }
}

pub(crate) fn check_configured_windows_db(db_path: &Path) -> Result<bool, String> {
    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|err| err.to_string())?;
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT type, outbound_json FROM profiles WHERE id = 64",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|err| err.to_string())?;
    let Some((profile_type, outbound_json)) = row else {
        return Ok(false);
    };
    if profile_type != "direct" {
        return Ok(false);
    }
    let Ok(out) = serde_json::from_str::<serde_json::Value>(&outbound_json) else {
        return Ok(false);
    };
    if out.get("tag").and_then(|v| v.as_str()) != Some("llg-wg")
        || out.get("bind_interface").and_then(|v| v.as_str()) != Some("llg-wg")
    {
        return Ok(false);
    }
    let paths_text: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'extra_core_paths'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|err| err.to_string())?;
    let Some(paths_text) = paths_text else {
        return Ok(false);
    };
    let Ok(paths) = serde_json::from_str::<serde_json::Value>(&paths_text) else {
        return Ok(false);
    };
    let Some(items) = paths.as_array() else {
        return Ok(false);
    };
    let all_valid = !items.is_empty()
        && items.iter().all(|item| {
            item.as_str()
                .map(|value| !value.trim().is_empty())
                .unwrap_or(false)
        });
    if !all_valid {
        return Ok(false);
    }
    let points_at_llg = items.iter().any(|item| {
        item.as_str()
            .map(|value| {
                value
                    .replace('\\', "/")
                    .rsplit('/')
                    .next()
                    .map(|name| name.eq_ignore_ascii_case("llg.exe"))
                    .unwrap_or(false)
            })
            .unwrap_or(false)
    });
    Ok(points_at_llg)
}

fn with_db_copy<T>(
    db_path: &Path,
    f: impl FnOnce(&Path) -> Result<T, String>,
) -> Result<T, String> {
    if !db_path.is_file() {
        return Err(format!(
            "Throne database not found: {}. Run setup first or use Reset to defaults.",
            db_path.display()
        ));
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
    fs::create_dir_all(&temp_dir)
        .map_err(|err| format!("failed to create {}: {}", temp_dir.display(), err))?;
    let temp_db = temp_dir.join("throne.db");
    let copy_result = (|| -> Result<(), String> {
        fs::copy(db_path, &temp_db)
            .map_err(|err| format!("failed to copy {}: {}", db_path.display(), err))?;
        assets::set_file_mode(&temp_db, false, true).map_err(|err| {
            format!("failed to set permissions on {}: {}", temp_db.display(), err)
        })?;
        for suffix in ["-wal", "-shm"] {
            let src = with_suffix(db_path, suffix);
            if src.is_file() {
                fs::copy(&src, with_suffix(&temp_db, suffix))
                    .map_err(|err| format!("failed to copy {}: {}", src.display(), err))?;
            }
        }
        Ok(())
    })();
    if let Err(err) = copy_result {
        let _ = fs::remove_dir_all(&temp_dir);
        return Err(err);
    }
    let result = f(&temp_db);
    let _ = fs::remove_dir_all(&temp_dir);
    result
}

fn validate_connection(conn: &Connection) -> Result<(), String> {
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
    validate_expected_db(conn)?;
    let fail = |detail: &str| {
        format!("Throne database does not look like LLG's expected setup ({detail}); use Reset to defaults.")
    };
    for (label, query) in [
        (
            "profiles",
            "SELECT id, type, gid, outbound_json FROM profiles LIMIT 1",
        ),
        ("groups", "SELECT id, name FROM groups LIMIT 1"),
        (
            "route_profiles",
            "SELECT id, name, default_outbound_id FROM route_profiles LIMIT 1",
        ),
        (
            "route_rules",
            "SELECT route_profile_id, rule_order, name, type, process_name_json, process_path_json, outbound_id FROM route_rules LIMIT 1",
        ),
        ("settings", "SELECT key, value FROM settings LIMIT 1"),
    ] {
        conn.prepare(query)
            .map_err(|err| fail(&format!("{label} schema: {err}")))?;
    }
    let llg_route_profile: i64 = conn
        .query_row(
            "SELECT count(*) FROM route_profiles WHERE id = 5",
            [],
            |row| row.get(0),
        )
        .map_err(|err| fail(&format!("LLG routing profile: {err}")))?;
    if llg_route_profile < 1 {
        return Err(fail("missing LLG routing profile"));
    }
    Ok(())
}

fn open_valid_db(db_path: &Path) -> Result<Connection, String> {
    if !db_path.is_file() {
        return Err(format!(
            "Throne database not found: {}. Run setup first or use Reset to defaults.",
            db_path.display()
        ));
    }
    let conn = Connection::open(db_path).map_err(|err| {
        format!(
            "cannot open Throne database {}: {err}. Use Reset to defaults.",
            db_path.display()
        )
    })?;
    validate_connection(&conn)?;
    Ok(conn)
}

fn open_read_valid_db(db_path: &Path) -> Result<Connection, String> {
    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|err| {
            format!(
                "cannot open Throne database {}: {err}. Use Reset to defaults.",
                db_path.display()
            )
        })?;
    validate_connection(&conn)?;
    Ok(conn)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppMatchKind {
    ProgramName,
    ExactPath,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoutedApp {
    pub rule_order: i64,
    pub name: String,
    pub kind: AppMatchKind,
    pub value: String,
    pub values: Vec<String>,
}

fn parse_string_array(raw: Option<&str>) -> Vec<String> {
    let Some(text) = raw else {
        return Vec::new();
    };
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(serde_json::Value::Array(items)) => items
            .into_iter()
            .filter_map(|item| item.as_str().map(|value| value.to_string()))
            .filter(|value| !value.trim().is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

fn read_routed_apps(conn: &Connection) -> Result<Vec<RoutedApp>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT rule_order, name, process_name_json, process_path_json
             FROM route_rules
             WHERE route_profile_id = 5 AND outbound_id = 64
               AND ((process_name_json IS NOT NULL AND process_name_json NOT IN ('', '[]', 'null'))
                 OR (process_path_json IS NOT NULL AND process_path_json NOT IN ('', '[]', 'null')))
             ORDER BY rule_order",
        )
        .map_err(|err| format!("failed to read routing rules: {err}"))?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })
        .map_err(|err| format!("failed to read routing rules: {err}"))?;
    let mut apps = Vec::new();
    for row in rows {
        let (rule_order, name, process_name, process_path) =
            row.map_err(|err| format!("failed to read routing rules: {err}"))?;
        let names = parse_string_array(process_name.as_deref());
        let paths = parse_string_array(process_path.as_deref());
        if !names.is_empty() {
            apps.push(RoutedApp {
                rule_order,
                name: name.unwrap_or_default(),
                kind: AppMatchKind::ProgramName,
                value: names.join(", "),
                values: names,
            });
        } else if !paths.is_empty() {
            apps.push(RoutedApp {
                rule_order,
                name: name.unwrap_or_default(),
                kind: AppMatchKind::ExactPath,
                value: paths.join(", "),
                values: paths,
            });
        }
    }
    Ok(apps)
}

pub fn list_routed_apps(db_path: &Path) -> Result<Vec<RoutedApp>, String> {
    with_db_copy(db_path, |temp_db| {
        let conn = open_read_valid_db(temp_db)?;
        read_routed_apps(&conn)
    })
}

fn existing_app_values(conn: &Connection, kind: AppMatchKind) -> Result<Vec<String>, String> {
    let sql = match kind {
        AppMatchKind::ProgramName => {
            "SELECT process_name_json FROM route_rules WHERE route_profile_id = 5 AND outbound_id = 64 AND process_name_json IS NOT NULL AND process_name_json NOT IN ('', '[]', 'null')"
        }
        AppMatchKind::ExactPath => {
            "SELECT process_path_json FROM route_rules WHERE route_profile_id = 5 AND outbound_id = 64 AND process_path_json IS NOT NULL AND process_path_json NOT IN ('', '[]', 'null')"
        }
    };
    let mut stmt = conn
        .prepare(sql)
        .map_err(|err| format!("failed to read routing rules: {err}"))?;
    let rows = stmt
        .query_map([], |row| row.get::<_, Option<String>>(0))
        .map_err(|err| format!("failed to read routing rules: {err}"))?;
    let mut values = Vec::new();
    for row in rows {
        let raw = row.map_err(|err| format!("failed to read routing rules: {err}"))?;
        for value in parse_string_array(raw.as_deref()) {
            values.push(value.trim().to_string());
        }
    }
    Ok(values)
}

pub fn add_routed_app(
    db_path: &Path,
    name: &str,
    kind: AppMatchKind,
    value: &str,
) -> Result<(), String> {
    let name = name.trim();
    let value = value.trim();
    if name.is_empty() {
        return Err("application name cannot be empty".to_string());
    }
    if value.is_empty() {
        return Err("application match value cannot be empty".to_string());
    }
    let mut conn = open_valid_db(db_path)?;
    let existing = existing_app_values(&conn, kind)?;
    if existing.iter().any(|item| item == value) {
        return Err("That application is already routed.".to_string());
    }
    backup_db(db_path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|err| format!("failed to begin database transaction: {err}"))?;
    let next_order: i64 = tx
        .query_row(
            "SELECT COALESCE(MAX(rule_order), -1) + 1 FROM route_rules WHERE route_profile_id = 5",
            [],
            |row| row.get(0),
        )
        .map_err(|err| format!("failed to allocate rule order: {err}"))?;
    let value_json = serde_json::to_string(&vec![value])
        .map_err(|err| format!("failed to serialize application rule: {err}"))?;
    match kind {
        AppMatchKind::ProgramName => tx.execute(
            "INSERT INTO route_rules (route_profile_id, rule_order, name, type, process_name_json, outbound_id) VALUES (5, ?1, ?2, 0, ?3, 64)",
            params![next_order, name, value_json],
        ),
        AppMatchKind::ExactPath => tx.execute(
            "INSERT INTO route_rules (route_profile_id, rule_order, name, type, process_path_json, outbound_id) VALUES (5, ?1, ?2, 0, ?3, 64)",
            params![next_order, name, value_json],
        ),
    }
    .map_err(|err| format!("failed to add application rule: {err}"))?;
    tx.commit()
        .map_err(|err| format!("failed to save application rule: {err}"))
}

pub fn remove_routed_app(db_path: &Path, rule_order: i64) -> Result<(), String> {
    let mut conn = open_valid_db(db_path)?;
    let row: Option<(Option<String>, Option<String>)> = conn
        .query_row(
            "SELECT process_name_json, process_path_json FROM route_rules WHERE route_profile_id = 5 AND rule_order = ?1 AND outbound_id = 64",
            params![rule_order],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|err| format!("failed to read routing rules: {err}"))?;
    let matches = match row {
        Some((process_name, process_path)) => {
            !parse_string_array(process_name.as_deref()).is_empty()
                || !parse_string_array(process_path.as_deref()).is_empty()
        }
        None => false,
    };
    if !matches {
        return Err(format!("Routed application rule not found (order {rule_order})"));
    }
    backup_db(db_path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|err| format!("failed to begin database transaction: {err}"))?;
    let deleted = tx
        .execute(
            "DELETE FROM route_rules WHERE route_profile_id = 5 AND rule_order = ?1 AND outbound_id = 64",
            params![rule_order],
        )
        .map_err(|err| format!("failed to remove application rule: {err}"))?;
    if deleted != 1 {
        return Err(format!("Routed application rule not found (order {rule_order})"));
    }
    tx.commit()
        .map_err(|err| format!("failed to save application rule removal: {err}"))
}

fn check_configured_db(db_path: &Path) -> Result<bool, String> {
    #[cfg(target_os = "windows")]
    {
        check_configured_windows_db(db_path)
    }
    #[cfg(not(target_os = "windows"))]
    {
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
}

pub fn is_configured(db_path: &Path) -> bool {
    if !db_path.is_file() {
        return false;
    }
    with_db_copy(db_path, |temp_db| {
        let _conn = open_read_valid_db(temp_db)?;
        check_configured_db(temp_db)
    })
    .unwrap_or(false)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TierSelection {
    pub client: u8,
    pub server: u8,
}

fn parse_server_tier(group_name: &str) -> Option<u8> {
    let rest = group_name.strip_prefix("Server T")?;
    if rest.len() != 1 || !rest.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    let value = rest.parse::<u8>().ok()?;
    if value <= 7 {
        Some(value)
    } else {
        None
    }
}

fn parse_extra_core_tier(args: &str) -> Option<(u8, u8)> {
    let mut parts = args.split_whitespace();
    let client = parts.next()?.strip_prefix('C')?;
    let server = parts.next()?.strip_prefix('T')?;
    if parts.next().is_some() || client.len() != 1 || server.len() != 1 {
        return None;
    }
    let client = client.parse::<u8>().ok()?;
    let server = server.parse::<u8>().ok()?;
    if client <= 7 && server <= 7 {
        Some((client, server))
    } else {
        None
    }
}

fn read_tier_selection(conn: &Connection) -> Result<Option<TierSelection>, String> {
    let group_text: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'current_group'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|err| format!("failed to read current_group: {err}"))?;
    let remember_text: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'remember_id'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|err| format!("failed to read remember_id: {err}"))?;
    let (Some(group_text), Some(remember_text)) = (group_text, remember_text) else {
        return Ok(None);
    };
    let (Ok(group_id), Ok(profile_id)) = (
        group_text.parse::<i64>(),
        remember_text.parse::<i64>(),
    ) else {
        return Ok(None);
    };
    let group_name: Option<String> = conn
        .query_row(
            "SELECT name FROM groups WHERE id = ?1",
            params![group_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|err| format!("failed to read server tier group: {err}"))?;
    let Some(server) = group_name.as_deref().and_then(parse_server_tier) else {
        return Ok(None);
    };
    let outbound: Option<String> = conn
        .query_row(
            "SELECT outbound_json FROM profiles WHERE id = ?1 AND gid = ?2 AND type = 'extracore'",
            params![profile_id, group_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|err| format!("failed to read tier profile: {err}"))?;
    let Some(outbound) = outbound else {
        return Ok(None);
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&outbound) else {
        return Ok(None);
    };
    let Some(args) = value.get("extra_core_args").and_then(|v| v.as_str()) else {
        return Ok(None);
    };
    let Some((client, server_from_profile)) = parse_extra_core_tier(args) else {
        return Ok(None);
    };
    if server_from_profile != server {
        return Ok(None);
    }
    Ok(Some(TierSelection { client, server }))
}

fn lookup_tier_ids(
    conn: &Connection,
    selection: TierSelection,
) -> Result<Option<(i64, i64)>, String> {
    if selection.client > 7 || selection.server > 7 {
        return Ok(None);
    }
    let group_name = format!("Server T{}", selection.server);
    let group_id: Option<i64> = conn
        .query_row(
            "SELECT id FROM groups WHERE name = ?1",
            params![group_name],
            |row| row.get(0),
        )
        .optional()
        .map_err(|err| {
            format!("failed to read server tier group: {err}. Use Reset to defaults if this database is old or damaged.")
        })?;
    let Some(group_id) = group_id else {
        return Ok(None);
    };
    let args = format!("C{} T{}", selection.client, selection.server);
    let profile_id: Option<i64> = conn
        .query_row(
            "SELECT id FROM profiles WHERE gid = ?1 AND type = 'extracore' AND json_extract(outbound_json, '$.extra_core_args') = ?2",
            params![group_id, args],
            |row| row.get(0),
        )
        .optional()
        .map_err(|err| {
            format!("failed to read tier profile: {err}. Use Reset to defaults if this database is old or damaged.")
        })?;
    Ok(profile_id.map(|profile_id| (group_id, profile_id)))
}

fn stored_tier_selection(conn: &Connection) -> Result<Option<TierSelection>, String> {
    let stored: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'llg_selected_tier'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|err| format!("failed to read llg_selected_tier: {err}"))?;
    let Some(stored) = stored else {
        return Ok(None);
    };
    let Some((client, server)) = parse_extra_core_tier(&stored) else {
        return Ok(None);
    };
    Ok(Some(TierSelection { client, server }))
}

fn current_group_server(conn: &Connection) -> Result<Option<u8>, String> {
    let group_text: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'current_group'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|err| format!("failed to read current_group: {err}"))?;
    let Some(group_text) = group_text else {
        return Ok(None);
    };
    let Ok(group_id) = group_text.parse::<i64>() else {
        return Ok(None);
    };
    let group_name: Option<String> = conn
        .query_row(
            "SELECT name FROM groups WHERE id = ?1",
            params![group_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|err| format!("failed to read server tier group: {err}"))?;
    Ok(group_name.as_deref().and_then(parse_server_tier))
}

fn default_tier_for_current_group(conn: &Connection) -> Result<TierSelection, String> {
    let fallback = TierSelection { client: 0, server: 1 };
    let Some(server) = current_group_server(conn)? else {
        return Ok(fallback);
    };
    let candidate = TierSelection { client: 0, server };
    if lookup_tier_ids(conn, candidate)?.is_some() {
        Ok(candidate)
    } else {
        Ok(fallback)
    }
}

pub fn ensure_start_selection(db_path: &Path) -> Result<TierSelection, String> {
    let conn = open_valid_db(db_path)?;
    let remember_enabled: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'remember_enable'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|err| format!("failed to read remember_enable: {err}"))?;
    let stored = stored_tier_selection(&conn)?;
    if let Some(selection) = read_tier_selection(&conn)? {
        if remember_enabled.as_deref() == Some("true") && stored == Some(selection) {
            return Ok(selection);
        }
        drop(conn);
        set_tier_selection(db_path, selection)?;
        return Ok(selection);
    }
    let stored_candidate = match stored {
        Some(candidate) if lookup_tier_ids(&conn, candidate)?.is_some() => Some(candidate),
        _ => None,
    };
    let selection = match stored_candidate {
        Some(candidate) => candidate,
        None => default_tier_for_current_group(&conn)?,
    };
    if lookup_tier_ids(&conn, selection)?.is_none() {
        return Err(format!(
            "Throne database is missing the Server T{} group or C{}-S{} profile; use Reset to defaults.",
            selection.server, selection.client, selection.server
        ));
    }
    drop(conn);
    set_tier_selection(db_path, selection)?;
    Ok(selection)
}

pub fn get_tier_selection(db_path: &Path) -> Result<Option<TierSelection>, String> {
    with_db_copy(db_path, |temp_db| {
        let conn = open_read_valid_db(temp_db)?;
        read_tier_selection(&conn)
    })
}

pub fn set_tier_selection(db_path: &Path, selection: TierSelection) -> Result<(), String> {
    if selection.client > 7 || selection.server > 7 {
        return Err("Tier values must be between 0 and 7".to_string());
    }
    let mut conn = open_valid_db(db_path)?;
    let Some((group_id, profile_id)) = lookup_tier_ids(&conn, selection)? else {
        return Err(format!(
            "Throne database is missing the Server T{} group or C{}-S{} profile; use Reset to defaults.",
            selection.server, selection.client, selection.server
        ));
    };
    backup_db(db_path)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|err| format!("failed to begin database transaction: {err}"))?;
    for (key, value) in [
        ("current_group", group_id.to_string()),
        ("remember_id", profile_id.to_string()),
        ("remember_enable", "true".to_string()),
        (
            "llg_selected_tier",
            format!("C{} T{}", selection.client, selection.server),
        ),
    ] {
        tx.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )
        .map_err(|err| format!("failed to update setting {key}: {err}"))?;
    }
    tx.commit()
        .map_err(|err| format!("failed to save tier selection: {err}"))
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

    fn apply_test_config(db: &Path, endpoint: &Path, wg: &WgConfig) {
        #[cfg(target_os = "windows")]
        {
            let kernel = endpoint.with_file_name("llg-wg.conf");
            apply_wireguard_windows_with_peer(
                db,
                endpoint,
                Path::new(r"C:\LLG\llg.exe"),
                wg,
                "203.0.113.9",
                "192.168.1.50",
                &kernel,
            )
            .unwrap();
        }
        #[cfg(not(target_os = "windows"))]
        {
            apply_wireguard(
                db,
                endpoint,
                Path::new("/opt/llg/llg"),
                wg,
                "203.0.113.9",
            )
            .unwrap();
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
        assert_eq!(setting(&db, "remember_enable"), "true");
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
        apply_test_config(&db, &endpoint, &fixture_wg("private", "", 51820));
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
    fn dir_snapshot(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        names
    }

    fn rule_row(db: &Path, rule_order: i64) -> (i64, String, Option<String>, Option<String>, String) {
        let conn = Connection::open(db).unwrap();
        conn.query_row(
            "SELECT type, name, process_name_json, process_path_json, outbound_id FROM route_rules WHERE route_profile_id = 5 AND rule_order = ?1",
            [rule_order],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get::<_, i64>(4)?.to_string())),
        )
        .unwrap()
    }

    #[test]
    fn list_routed_apps_lists_defaults() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        let apps = list_routed_apps(&db).unwrap();
        assert_eq!(
            apps,
            vec![
                RoutedApp {
                    rule_order: 0,
                    name: "CS2".to_string(),
                    kind: AppMatchKind::ProgramName,
                    value: "cs2".to_string(),
                    values: vec!["cs2".to_string()],
                },
                RoutedApp {
                    rule_order: 1,
                    name: "Firefox".to_string(),
                    kind: AppMatchKind::ProgramName,
                    value: "firefox".to_string(),
                    values: vec!["firefox".to_string()],
                },
            ]
        );
    }

    #[test]
    fn list_skips_empty_or_malformed_json_rules() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute(
                "INSERT INTO route_rules (route_profile_id, rule_order, name, process_name_json, outbound_id) VALUES (5, 10, 'BadJson', 'not-json', 64)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO route_rules (route_profile_id, rule_order, name, process_name_json, outbound_id) VALUES (5, 11, 'EmptyName', '[]', 64)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO route_rules (route_profile_id, rule_order, name, process_path_json, outbound_id) VALUES (5, 12, 'EmptyPath', '[]', 64)",
                [],
            )
            .unwrap();
        }
        let apps = list_routed_apps(&db).unwrap();
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].name, "CS2");
        assert_eq!(apps[1].name, "Firefox");
        add_routed_app(&db, "Dota 2", AppMatchKind::ProgramName, "dota2").unwrap();
        assert!(list_routed_apps(&db).unwrap().iter().any(|app| app.value == "dota2"));
    }

    #[test]
    fn add_routed_app_program_name() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        let backups_before = backup_files(db.parent().unwrap()).len();
        add_routed_app(&db, " Dota 2 ", AppMatchKind::ProgramName, " dota2 ").unwrap();
        let apps = list_routed_apps(&db).unwrap();
        let added = apps.iter().find(|app| app.name == "Dota 2").unwrap();
        assert_eq!(added.rule_order, 2);
        assert_eq!(added.kind, AppMatchKind::ProgramName);
        assert_eq!(added.value, "dota2");
        let (rule_type, name, process_name, process_path, outbound) = rule_row(&db, 2);
        assert_eq!(rule_type, 0);
        assert_eq!(name, "Dota 2");
        assert_eq!(process_name.as_deref(), Some("[\"dota2\"]"));
        assert!(process_path.is_none() || process_path.as_deref() == Some(""));
        assert_eq!(outbound, "64");
        assert_eq!(backup_files(db.parent().unwrap()).len(), backups_before + 1);
    }

    #[test]
    fn add_routed_app_exact_path() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        add_routed_app(&db, "My App", AppMatchKind::ExactPath, "/opt/My App/run").unwrap();
        let apps = list_routed_apps(&db).unwrap();
        let added = apps.iter().find(|app| app.name == "My App").unwrap();
        assert_eq!(added.kind, AppMatchKind::ExactPath);
        assert_eq!(added.value, "/opt/My App/run");
        let (_, _, process_name, process_path, outbound) = rule_row(&db, added.rule_order);
        assert!(process_name.is_none() || process_name.as_deref() == Some(""));
        assert_eq!(process_path.as_deref(), Some("[\"/opt/My App/run\"]"));
        assert_eq!(outbound, "64");
    }

    #[test]
    fn app_routing_preserves_custom_rules_and_other_profiles() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute(
                "INSERT INTO route_rules (route_profile_id, rule_order, name, domain_json, outbound_id) VALUES (5, 50, 'Custom', '[\"example.com\"]', 64)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO route_rules (route_profile_id, rule_order, name, process_name_json, outbound_id) VALUES (1, 0, 'Other', '[\"other\"]', -1)",
                [],
            )
            .unwrap();
        }
        add_routed_app(&db, "Dota 2", AppMatchKind::ProgramName, "dota2").unwrap();
        let added = list_routed_apps(&db)
            .unwrap()
            .into_iter()
            .find(|app| app.value == "dota2")
            .unwrap();
        remove_routed_app(&db, added.rule_order).unwrap();
        let conn = Connection::open(&db).unwrap();
        let custom: i64 = conn
            .query_row("SELECT count(*) FROM route_rules WHERE name = 'Custom' AND route_profile_id = 5", [], |r| r.get(0))
            .unwrap();
        let other: i64 = conn
            .query_row("SELECT count(*) FROM route_rules WHERE name = 'Other' AND route_profile_id = 1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(custom, 1);
        assert_eq!(other, 1);
    }

    #[test]
    fn add_rejects_duplicates_and_invalid_input() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        let bytes = fs::read(&db).unwrap();
        let backups = backup_files(db.parent().unwrap()).len();
        let err = add_routed_app(&db, "CS2 again", AppMatchKind::ProgramName, "cs2").unwrap_err();
        assert!(err.contains("already routed"), "error was: {err}");
        assert!(add_routed_app(&db, "  ", AppMatchKind::ProgramName, "x").is_err());
        assert!(add_routed_app(&db, "X", AppMatchKind::ProgramName, " ").is_err());
        assert_eq!(fs::read(&db).unwrap(), bytes);
        assert_eq!(backup_files(db.parent().unwrap()).len(), backups);

        add_routed_app(&db, "My App", AppMatchKind::ExactPath, "/opt/app").unwrap();
        let bytes = fs::read(&db).unwrap();
        let backups = backup_files(db.parent().unwrap()).len();
        let err = add_routed_app(&db, "Dup Path", AppMatchKind::ExactPath, "/opt/app").unwrap_err();
        assert!(err.contains("already routed"), "error was: {err}");
        assert_eq!(fs::read(&db).unwrap(), bytes);
        assert_eq!(backup_files(db.parent().unwrap()).len(), backups);
    }

    #[test]
    fn remove_deletes_only_target_and_errors_when_missing() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        let backups = backup_files(db.parent().unwrap()).len();
        remove_routed_app(&db, 0).unwrap();
        let apps = list_routed_apps(&db).unwrap();
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].name, "Firefox");
        assert_eq!(backup_files(db.parent().unwrap()).len(), backups + 1);

        let bytes = fs::read(&db).unwrap();
        let backups = backup_files(db.parent().unwrap()).len();
        let err = remove_routed_app(&db, 99).unwrap_err();
        assert!(err.contains("not found"), "error was: {err}");
        assert_eq!(fs::read(&db).unwrap(), bytes);
        assert_eq!(backup_files(db.parent().unwrap()).len(), backups);
    }

    #[test]
    fn list_and_mutate_reject_foreign_or_corrupt_db() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute("DELETE FROM route_profiles WHERE id = 5", []).unwrap();
        }
        let bytes = fs::read(&db).unwrap();
        let backups = backup_files(db.parent().unwrap()).len();
        let err = add_routed_app(&db, "Dota 2", AppMatchKind::ProgramName, "dota2").unwrap_err();
        assert!(err.contains("Reset to defaults"), "error was: {err}");
        assert_eq!(fs::read(&db).unwrap(), bytes);
        assert_eq!(backup_files(db.parent().unwrap()).len(), backups);

        let corrupt = tmp.path().join("corrupt.db");
        fs::write(&corrupt, b"not a database").unwrap();
        let before = fs::read(&corrupt).unwrap();
        assert!(list_routed_apps(&corrupt).is_err());
        assert!(add_routed_app(&corrupt, "X", AppMatchKind::ProgramName, "x").is_err());
        assert_eq!(fs::read(&corrupt).unwrap(), before);

        let missing = tmp.path().join("missing.db");
        assert!(list_routed_apps(&missing).unwrap_err().contains("not found"));
    }

    #[test]
    fn list_routed_apps_wal_readonly() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        {
            let conn = Connection::open(&db).unwrap();
            let _: String = conn
                .query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))
                .unwrap();
        }
        for suffix in ["-wal", "-shm"] {
            let _ = fs::remove_file(PathBuf::from(format!("{}{}", db.display(), suffix)));
        }
        let before = dir_snapshot(db.parent().unwrap());
        assert_eq!(list_routed_apps(&db).unwrap().len(), 2);
        assert_eq!(dir_snapshot(db.parent().unwrap()), before);
    }

    #[test]
    fn get_tier_selection_defaults_and_values() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        assert_eq!(get_tier_selection(&db).unwrap(), None);
        let endpoint = tmp.path().join("config/endpoint.json");
        apply_wireguard(
            &db,
            &endpoint,
            Path::new("/opt/llg/llg"),
            &fixture_wg("private", "", 51820),
            "203.0.113.9",
        )
        .unwrap();
        assert_eq!(
            get_tier_selection(&db).unwrap(),
            Some(TierSelection { client: 0, server: 1 })
        );
        set_tier_selection(&db, TierSelection { client: 3, server: 5 }).unwrap();
        assert_eq!(
            get_tier_selection(&db).unwrap(),
            Some(TierSelection { client: 3, server: 5 })
        );
    }

    #[test]
    fn set_tier_selection_updates_settings_and_backup() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        seed_custom(&db);
        let backups = backup_files(db.parent().unwrap()).len();
        set_tier_selection(&db, TierSelection { client: 3, server: 5 }).unwrap();
        let expected_group: i64 = {
            let conn = Connection::open(&db).unwrap();
            conn.query_row("SELECT id FROM groups WHERE name = 'Server T5'", [], |r| r.get(0)).unwrap()
        };
        let expected_profile: i64 = {
            let conn = Connection::open(&db).unwrap();
            conn.query_row(
                "SELECT id FROM profiles WHERE gid = ?1 AND json_extract(outbound_json, '$.extra_core_args') = 'C3 T5'",
                [expected_group],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(setting(&db, "current_group"), expected_group.to_string());
        assert_eq!(setting(&db, "remember_id"), expected_profile.to_string());
        assert_eq!(setting(&db, "remember_enable"), "true");
        assert_eq!(setting(&db, "theme"), "Dark");
        assert_eq!(custom_rule_count(&db), 1);
        assert_eq!(backup_files(db.parent().unwrap()).len(), backups + 1);
    }

    #[test]
    fn ensure_start_selection_repairs_throne_reset_remember_id() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        set_tier_selection(&db, TierSelection { client: 3, server: 5 }).unwrap();
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute("UPDATE settings SET value = '-1919' WHERE key = 'remember_id'", [])
                .unwrap();
        }
        assert_eq!(
            ensure_start_selection(&db).unwrap(),
            TierSelection { client: 3, server: 5 }
        );
        assert_eq!(
            get_tier_selection(&db).unwrap(),
            Some(TierSelection { client: 3, server: 5 })
        );
        assert_eq!(setting(&db, "remember_enable"), "true");
        assert_eq!(setting(&db, "llg_selected_tier"), "C3 T5");
        assert_ne!(setting(&db, "remember_id"), "-1919");
    }

    #[test]
    fn ensure_start_selection_uses_current_group_when_no_saved_tier() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute("UPDATE settings SET value = '1' WHERE key = 'current_group'", [])
                .unwrap();
            conn.execute("UPDATE settings SET value = '-1919' WHERE key = 'remember_id'", [])
                .unwrap();
        }
        assert_eq!(
            ensure_start_selection(&db).unwrap(),
            TierSelection { client: 0, server: 0 }
        );
        assert_eq!(
            get_tier_selection(&db).unwrap(),
            Some(TierSelection { client: 0, server: 0 })
        );
    }

    #[test]
    fn set_tier_selection_rejects_out_of_range_and_missing_rows() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        assert!(set_tier_selection(&db, TierSelection { client: 8, server: 0 })
            .unwrap_err()
            .contains("between 0 and 7"));
        assert!(set_tier_selection(&db, TierSelection { client: 0, server: 8 })
            .unwrap_err()
            .contains("between 0 and 7"));

        {
            let conn = Connection::open(&db).unwrap();
            conn.execute(
                "DELETE FROM profiles WHERE json_extract(outbound_json, '$.extra_core_args') = 'C3 T5'",
                [],
            )
            .unwrap();
        }
        let bytes = fs::read(&db).unwrap();
        let backups = backup_files(db.parent().unwrap()).len();
        let err = set_tier_selection(&db, TierSelection { client: 3, server: 5 }).unwrap_err();
        assert!(err.contains("Reset to defaults"), "error was: {err}");
        assert_eq!(fs::read(&db).unwrap(), bytes);
        assert_eq!(backup_files(db.parent().unwrap()).len(), backups);

        let group_tmp = TempDir::new().unwrap();
        let group_db = copy_template(&group_tmp);
        {
            let conn = Connection::open(&group_db).unwrap();
            conn.execute("UPDATE groups SET name = 'Renamed' WHERE name = 'Server T4'", [])
                .unwrap();
        }
        let bytes = fs::read(&group_db).unwrap();
        let backups = backup_files(group_db.parent().unwrap()).len();
        let err = set_tier_selection(&group_db, TierSelection { client: 0, server: 4 }).unwrap_err();
        assert!(err.contains("Reset to defaults"), "error was: {err}");
        assert_eq!(fs::read(&group_db).unwrap(), bytes);
        assert_eq!(backup_files(group_db.parent().unwrap()).len(), backups);
    }

    #[test]
    fn get_tier_selection_wal_readonly() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        {
            let conn = Connection::open(&db).unwrap();
            let _: String = conn
                .query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))
                .unwrap();
        }
        for suffix in ["-wal", "-shm"] {
            let _ = fs::remove_file(PathBuf::from(format!("{}{}", db.display(), suffix)));
        }
        let before = dir_snapshot(db.parent().unwrap());
        assert_eq!(get_tier_selection(&db).unwrap(), None);
        assert_eq!(dir_snapshot(db.parent().unwrap()), before);
    }

    #[test]
    fn add_routed_app_comma_space_values_are_not_split() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        let path = "/home/u/My Games, Inc/game";
        add_routed_app(&db, "Game", AppMatchKind::ExactPath, path).unwrap();
        let bytes = fs::read(&db).unwrap();
        let backups = backup_files(db.parent().unwrap()).len();
        let err = add_routed_app(&db, "Dup", AppMatchKind::ExactPath, path).unwrap_err();
        assert!(err.contains("already routed"), "error was: {err}");
        assert_eq!(fs::read(&db).unwrap(), bytes);
        assert_eq!(backup_files(db.parent().unwrap()).len(), backups);
        add_routed_app(&db, "Prefix", AppMatchKind::ExactPath, "/home/u/My Games").unwrap();
        add_routed_app(&db, "Suffix", AppMatchKind::ExactPath, "/home/u/My Games, Inc/game2").unwrap();

        add_routed_app(&db, "Comma Prog", AppMatchKind::ProgramName, "foo, bar").unwrap();
        assert!(add_routed_app(&db, "Comma Dup", AppMatchKind::ProgramName, "foo, bar")
            .unwrap_err()
            .contains("already routed"));
        add_routed_app(&db, "Foo Prog", AppMatchKind::ProgramName, "foo").unwrap();
    }

    #[test]
    fn list_and_mutate_reject_foreign_or_corrupt_db_strict() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute("DELETE FROM route_profiles WHERE id = 5", []).unwrap();
        }
        let bytes = fs::read(&db).unwrap();
        let backups = backup_files(db.parent().unwrap()).len();
        let err = list_routed_apps(&db).unwrap_err();
        assert!(err.contains("Reset to defaults"), "list error was: {err}");
        let err = remove_routed_app(&db, 0).unwrap_err();
        assert!(err.contains("Reset to defaults"), "remove error was: {err}");
        let err = add_routed_app(&db, "Dota 2", AppMatchKind::ProgramName, "dota2").unwrap_err();
        assert!(err.contains("Reset to defaults"), "add error was: {err}");
        assert_eq!(fs::read(&db).unwrap(), bytes);
        assert_eq!(backup_files(db.parent().unwrap()).len(), backups);

        let corrupt = tmp.path().join("corrupt.db");
        fs::write(&corrupt, b"not a database").unwrap();
        let before = fs::read(&corrupt).unwrap();
        let err = list_routed_apps(&corrupt).unwrap_err();
        assert!(err.contains("Reset to defaults"), "corrupt list error was: {err}");
        let err = remove_routed_app(&corrupt, 0).unwrap_err();
        assert!(err.contains("Reset to defaults"), "corrupt remove error was: {err}");
        assert!(add_routed_app(&corrupt, "X", AppMatchKind::ProgramName, "x").is_err());
        assert_eq!(fs::read(&corrupt).unwrap(), before);
    }

    #[test]
    fn tier_ops_reject_corrupt_db() {
        let tmp = TempDir::new().unwrap();
        let corrupt = tmp.path().join("corrupt.db");
        fs::write(&corrupt, b"not a database").unwrap();
        let before = fs::read(&corrupt).unwrap();
        let err = get_tier_selection(&corrupt).unwrap_err();
        assert!(err.contains("Reset to defaults"), "get error was: {err}");
        let err = set_tier_selection(&corrupt, TierSelection { client: 1, server: 2 }).unwrap_err();
        assert!(err.contains("Reset to defaults"), "set error was: {err}");
        assert_eq!(fs::read(&corrupt).unwrap(), before);
    }

    #[test]
    fn apply_wireguard_preserves_valid_tier_and_resets_invalid() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        let endpoint = tmp.path().join("config/endpoint.json");
        set_tier_selection(&db, TierSelection { client: 3, server: 5 }).unwrap();
        let expected_group: i64 = {
            let conn = Connection::open(&db).unwrap();
            conn.query_row("SELECT id FROM groups WHERE name = 'Server T5'", [], |r| r.get(0)).unwrap()
        };
        let expected_profile: i64 = {
            let conn = Connection::open(&db).unwrap();
            conn.query_row(
                "SELECT id FROM profiles WHERE gid = ?1 AND json_extract(outbound_json, '$.extra_core_args') = 'C3 T5'",
                [expected_group],
                |r| r.get(0),
            )
            .unwrap()
        };
        apply_wireguard(
            &db,
            &endpoint,
            Path::new("/opt/llg/llg"),
            &fixture_wg("private", "", 51820),
            "203.0.113.9",
        )
        .unwrap();
        assert_eq!(setting(&db, "current_group"), expected_group.to_string());
        assert_eq!(setting(&db, "remember_id"), expected_profile.to_string());
        assert_eq!(setting(&db, "remember_enable"), "true");
        assert_eq!(
            get_tier_selection(&db).unwrap(),
            Some(TierSelection { client: 3, server: 5 })
        );

        {
            let conn = Connection::open(&db).unwrap();
            conn.execute("UPDATE settings SET value = '99' WHERE key = 'current_group'", [])
                .unwrap();
            conn.execute("UPDATE settings SET value = '999' WHERE key = 'remember_id'", [])
                .unwrap();
        }
        apply_wireguard(
            &db,
            &endpoint,
            Path::new("/opt/llg/llg"),
            &fixture_wg("private", "", 51820),
            "203.0.113.9",
        )
        .unwrap();
        assert_eq!(setting(&db, "current_group"), "2");
        assert_eq!(setting(&db, "remember_id"), "15");
    }

    #[test]
    fn is_configured_rejects_foreign_route_schema() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        let endpoint = tmp.path().join("config/endpoint.json");
        apply_test_config(&db, &endpoint, &fixture_wg("private", "", 51820));
        assert!(is_configured(&db));
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute("DELETE FROM route_profiles WHERE id = 5", []).unwrap();
        }
        assert!(!is_configured(&db));

        let corrupt = tmp.path().join("corrupt.db");
        fs::write(&corrupt, b"not a database").unwrap();
        assert!(!is_configured(&corrupt));
    }

    #[test]
    fn windows_apply_updates_profile_and_normalizes() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        seed_custom(&db);
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute(
                "INSERT INTO route_rules (route_profile_id, rule_order, name, process_name_json, outbound_id) VALUES (5, 98, 'Bare', '[\"cs2\"]', 64)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO route_rules (route_profile_id, rule_order, name, process_name_json, outbound_id) VALUES (5, 97, 'Wild', '[\"*.exe\"]', 64)",
                [],
            )
            .unwrap();
            conn.execute(
                "UPDATE profiles SET outbound_json = json_set(outbound_json, '$.extra_core_args', '-NoProfile -ExecutionPolicy Bypass -File \"C:/tmp/throne-udpspeeder.ps1\" C0 T1') WHERE name = 'C0-S1'",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO profiles (id, type, name, gid, outbound_json) VALUES (999, 'extracore', 'CustomProfile', 2, '{\"type\":\"extracore\",\"name\":\"CustomProfile\",\"extra_core_args\":\"--custom arg\"}')",
                [],
            )
            .unwrap();
        }
        let endpoint = tmp.path().join("config/endpoint.json");
        let kernel = tmp.path().join("llg-wg.conf");
        let exe = Path::new(r"C:\Users\u\AppData\Local\LLG\llg.exe");
        let wg = fixture_wg("priv", "psk", 51820);
        assert!(!check_configured_windows_db(&db).unwrap());
        apply_wireguard_windows_with_peer(
            &db,
            &endpoint,
            exe,
            &wg,
            "203.0.113.9",
            "192.168.1.50",
            &kernel,
        )
        .unwrap();

        let conn = Connection::open(&db).unwrap();
        let (ptype, pname, out_json): (String, String, String) = conn
            .query_row(
                "SELECT type, name, outbound_json FROM profiles WHERE id = 64",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(ptype, "direct");
        assert_eq!(pname, "llg-wg (kernel backend)");
        let out: serde_json::Value = serde_json::from_str(&out_json).unwrap();
        assert_eq!(out["type"], "direct");
        assert_eq!(out["tag"], "llg-wg");
        assert_eq!(out["bind_interface"], "llg-wg");
        let (ec_path, ec_args): (String, String) = conn
            .query_row(
                "SELECT json_extract(outbound_json, '$.extra_core_path'), json_extract(outbound_json, '$.extra_core_args') FROM profiles WHERE name = 'C0-S1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(ec_path, "C:/Users/u/AppData/Local/LLG/llg.exe");
        assert_eq!(ec_args, "C0 T1");
        let custom_args: String = conn
            .query_row(
                "SELECT json_extract(outbound_json, '$.extra_core_args') FROM profiles WHERE id = 999",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(custom_args, "--custom arg");
        let bare: String = conn
            .query_row("SELECT process_name_json FROM route_rules WHERE name = 'Bare'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(bare, "[\"cs2.exe\"]");
        let wild: String = conn
            .query_row("SELECT process_name_json FROM route_rules WHERE name = 'Wild'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(wild, "[\"*.exe\"]");
        let custom_rule: String = conn
            .query_row("SELECT process_name_json FROM route_rules WHERE name = 'Minecraft'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(custom_rule, "[\"javaw.exe\"]");
        drop(conn);

        assert_eq!(setting(&db, "remember_enable"), "true");
        assert_eq!(setting(&db, "tun_mode_enabled"), "true");
        assert_eq!(setting(&db, "current_group"), "2");
        assert_eq!(setting(&db, "remember_id"), "15");
        assert_eq!(setting(&db, "theme"), "Dark");
        let kernel_text = fs::read_to_string(&kernel).unwrap();
        assert!(kernel_text.contains("Endpoint = 192.168.1.50:3333"));
        assert!(kernel_text.contains("AllowedIPs = 0.0.0.0/0"));
        let endpoint_value: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&endpoint).unwrap()).unwrap();
        assert_eq!(endpoint_value["vps_addr"], "203.0.113.9");
        assert!(check_configured_windows_db(&db).unwrap());
    }

    #[test]
    fn windows_apply_repairs_legacy_madrid_wg_profile() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute(
                "UPDATE profiles SET type = 'direct', name = 'madrid-wg (kernel backend)', outbound_json = '{\"type\":\"direct\",\"tag\":\"madrid-wg\",\"bind_interface\":\"llg-wg\"}' WHERE id = 64",
                [],
            )
            .unwrap();
        }
        let endpoint = tmp.path().join("config/endpoint.json");
        let kernel = tmp.path().join("llg-wg.conf");
        let exe = Path::new(r"C:\Users\u\AppData\Local\LLG\llg.exe");
        apply_wireguard_windows_with_peer(
            &db,
            &endpoint,
            exe,
            &fixture_wg("priv", "", 51820),
            "203.0.113.9",
            "192.168.1.50",
            &kernel,
        )
        .unwrap();
        let conn = Connection::open(&db).unwrap();
        let (name, out_json): (String, String) = conn
            .query_row(
                "SELECT name, outbound_json FROM profiles WHERE id = 64",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(name, "llg-wg (kernel backend)");
        let out: serde_json::Value = serde_json::from_str(&out_json).unwrap();
        assert_eq!(out["tag"], "llg-wg");
        assert_eq!(out["bind_interface"], "llg-wg");
        assert!(check_configured_windows_db(&db).unwrap());
    }

    #[test]
    fn windows_apply_is_idempotent_and_preserves_tier() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        let endpoint = tmp.path().join("config/endpoint.json");
        let kernel = tmp.path().join("llg-wg.conf");
        let exe = Path::new(r"C:\Users\u\AppData\Local\LLG\llg.exe");
        let wg = fixture_wg("priv", "psk", 51820);
        set_tier_selection(&db, TierSelection { client: 3, server: 5 }).unwrap();
        apply_wireguard_windows_with_peer(&db, &endpoint, exe, &wg, "203.0.113.9", "192.168.1.50", &kernel).unwrap();
        apply_wireguard_windows_with_peer(&db, &endpoint, exe, &wg, "203.0.113.9", "192.168.1.50", &kernel).unwrap();
        assert_eq!(
            get_tier_selection(&db).unwrap(),
            Some(TierSelection { client: 3, server: 5 })
        );
        let conn = Connection::open(&db).unwrap();
        let (cs2, firefox): (String, String) = {
            let cs2 = conn.query_row("SELECT process_name_json FROM route_rules WHERE name = 'CS2'", [], |r| r.get(0)).unwrap();
            let firefox = conn.query_row("SELECT process_name_json FROM route_rules WHERE name = 'Firefox'", [], |r| r.get(0)).unwrap();
            (cs2, firefox)
        };
        assert_eq!(cs2, "[\"cs2.exe\"]");
        assert_eq!(firefox, "[\"firefox.exe\"]");
        let ptype: String = conn.query_row("SELECT type FROM profiles WHERE id = 64", [], |r| r.get(0)).unwrap();
        assert_eq!(ptype, "direct");
    }


    #[test]
    fn windows_apply_preserves_tier_for_legacy_wrapper_args() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        let (group_id, profile_id): (i64, i64) = {
            let conn = Connection::open(&db).unwrap();
            let group_id: i64 = conn
                .query_row("SELECT id FROM groups WHERE name = 'Server T5'", [], |r| r.get(0))
                .unwrap();
            let profile_id: i64 = conn
                .query_row(
                    "SELECT id FROM profiles WHERE gid = ?1 AND type = 'extracore' AND name = 'C3-S5'",
                    [group_id],
                    |r| r.get(0),
                )
                .unwrap();
            conn.execute(
                "UPDATE profiles SET outbound_json = json_set(outbound_json, '$.extra_core_args', '-NoProfile -ExecutionPolicy Bypass -File \"C:/old/throne-udpspeeder.ps1\" C3 T5') WHERE id = ?1",
                [profile_id],
            )
            .unwrap();
            conn.execute(
                "UPDATE settings SET value = ?1 WHERE key = 'current_group'",
                [group_id.to_string()],
            )
            .unwrap();
            conn.execute(
                "UPDATE settings SET value = ?1 WHERE key = 'remember_id'",
                [profile_id.to_string()],
            )
            .unwrap();
            (group_id, profile_id)
        };
        let endpoint = tmp.path().join("config/endpoint.json");
        let kernel = tmp.path().join("llg-wg.conf");
        let exe = Path::new(r"C:\Users\u\AppData\Local\LLG\llg.exe");
        apply_wireguard_windows_with_peer(
            &db,
            &endpoint,
            exe,
            &fixture_wg("priv", "psk", 51820),
            "203.0.113.9",
            "192.168.1.50",
            &kernel,
        )
        .unwrap();
        assert_eq!(setting(&db, "current_group"), group_id.to_string());
        assert_eq!(setting(&db, "remember_id"), profile_id.to_string());
        assert_eq!(
            get_tier_selection(&db).unwrap(),
            Some(TierSelection { client: 3, server: 5 })
        );
        let conn = Connection::open(&db).unwrap();
        let args: String = conn
            .query_row(
                "SELECT json_extract(outbound_json, '$.extra_core_args') FROM profiles WHERE id = ?1",
                [profile_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(args, "C3 T5");
    }

    #[test]
    fn windows_apply_rejects_foreign_or_corrupt_db_without_mutation() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute("DELETE FROM profiles WHERE id = 64", []).unwrap();
        }
        let before = fs::read(&db).unwrap();
        let endpoint = tmp.path().join("config/endpoint.json");
        let kernel = tmp.path().join("llg-wg.conf");
        let err = apply_wireguard_windows_with_peer(
            &db,
            &endpoint,
            Path::new(r"C:\LLG\llg.exe"),
            &fixture_wg("p", "", 1),
            "203.0.113.9",
            "192.168.1.50",
            &kernel,
        )
        .unwrap_err();
        assert!(err.contains("Reset to defaults"), "error was: {err}");
        assert_eq!(fs::read(&db).unwrap(), before);
        assert!(backup_files(db.parent().unwrap()).is_empty());
        assert!(!endpoint.exists());
        assert!(!kernel.exists());

        let corrupt = tmp.path().join("corrupt.db");
        fs::write(&corrupt, b"not a database").unwrap();
        let before_corrupt = fs::read(&corrupt).unwrap();
        let err = apply_wireguard_windows_with_peer(
            &corrupt,
            &endpoint,
            Path::new(r"C:\LLG\llg.exe"),
            &fixture_wg("p", "", 1),
            "203.0.113.9",
            "192.168.1.50",
            &kernel,
        )
        .unwrap_err();
        assert!(err.contains("Reset to defaults"), "error was: {err}");
        assert_eq!(fs::read(&corrupt).unwrap(), before_corrupt);
    }

    #[test]
    fn check_configured_windows_rejects_legacy_or_malformed_paths() {
        let tmp = TempDir::new().unwrap();
        let db = copy_template(&tmp);
        let endpoint = tmp.path().join("config/endpoint.json");
        let kernel = tmp.path().join("llg-wg.conf");
        apply_wireguard_windows_with_peer(
            &db,
            &endpoint,
            Path::new(r"C:\LLG\llg.exe"),
            &fixture_wg("p", "", 1),
            "203.0.113.9",
            "192.168.1.50",
            &kernel,
        )
        .unwrap();
        assert!(check_configured_windows_db(&db).unwrap());
        for bad in [
            r#"["C:/Windows/System32/WindowsPowerShell/v1.0/powershell.exe"]"#,
            r#"[123]"#,
            r#"[""]"#,
            "[]",
        ] {
            let conn = Connection::open(&db).unwrap();
            conn.execute(
                "UPDATE settings SET value = ?1 WHERE key = 'extra_core_paths'",
                [bad],
            )
            .unwrap();
            drop(conn);
            assert!(!check_configured_windows_db(&db).unwrap(), "accepted {bad}");
        }
    }

}
