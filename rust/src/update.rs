//! LLG self-update: check releases, verify downloads, stage, and replace.

use crate::assets;
use crate::deps;
use serde::Deserialize;
use std::cmp::Ordering;
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub const RELEASES_API_URL: &str =
    "https://api.github.com/repos/Snake-Host/llg/releases/latest";

const MAX_RELEASE_JSON_BYTES: u64 = 512 * 1024;
const MAX_SUMS_BYTES: u64 = 256 * 1024;
const MAX_ASSET_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateInfo {
    pub version: String,
    pub tag: String,
    pub release_url: String,
    pub asset_name: String,
    pub asset_url: String,
    pub checksums_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedUpdate {
    pub info: UpdateInfo,
    pub staged_path: PathBuf,
}

#[derive(Deserialize)]
struct ReleaseResponse {
    tag_name: String,
    html_url: String,
    assets: Vec<ReleaseAsset>,
}

#[derive(Deserialize)]
struct ReleaseAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Version {
    core: [u64; 3],
    pre: Vec<String>,
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.core
            .cmp(&other.core)
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => compare_pre(&self.pre, &other.pre),
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_pre(a: &[String], b: &[String]) -> Ordering {
    for (left, right) in a.iter().zip(b.iter()) {
        let ordering = match (left.parse::<u64>(), right.parse::<u64>()) {
            (Ok(l), Ok(r)) => l.cmp(&r),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => left.cmp(right),
        };
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    a.len().cmp(&b.len())
}

fn parse_version(value: &str) -> Result<Version, String> {
    let value = value.trim();
    if value.is_empty() {
        return Err("empty version".to_string());
    }
    let without_build = value.split('+').next().unwrap_or(value);
    let (core_text, pre_text) = match without_build.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (without_build, None),
    };
    let mut parts = core_text.split('.');
    let mut core = [0u64; 3];
    for slot in &mut core {
        let part = parts
            .next()
            .ok_or_else(|| format!("invalid version '{value}'"))?;
        if part.is_empty() || !part.chars().all(|ch| ch.is_ascii_digit()) {
            return Err(format!("invalid version '{value}'"));
        }
        *slot = part
            .parse::<u64>()
            .map_err(|_| format!("invalid version '{value}'"))?;
    }
    if parts.next().is_some() {
        return Err(format!("invalid version '{value}'"));
    }
    let pre = match pre_text {
        Some(pre) if pre.is_empty() => return Err(format!("invalid version '{value}'")),
        Some(pre) => pre.split('.').map(str::to_string).collect(),
        None => Vec::new(),
    };
    Ok(Version { core, pre })
}

pub fn asset_version(version: &str) -> String {
    let split = version
        .find(|ch| ch == '-' || ch == '+')
        .unwrap_or(version.len());
    let core = &version[..split];
    let suffix = version[split..].replace('.', "");
    format!("{core}{suffix}")
}

pub fn release_asset_name_for_os(version: &str, os: &str) -> String {
    let asset_version = asset_version(version);
    match os {
        "linux" => format!("llg-{asset_version}-linux-x86_64"),
        "windows" => format!("llg-{asset_version}-windows-x86_64.exe"),
        other => format!("llg-{asset_version}-{other}-x86_64"),
    }
}

pub fn is_version_newer(candidate: &str, current: &str) -> Result<bool, String> {
    let candidate = parse_version(candidate)?;
    let current = parse_version(current)?;
    Ok(candidate > current)
}

pub fn parse_latest_release_for_os(
    body: &str,
    current: &str,
    os: &str,
) -> Result<Option<UpdateInfo>, String> {
    let release: ReleaseResponse =
        serde_json::from_str(body).map_err(|err| format!("invalid release JSON: {err}"))?;
    let version = release
        .tag_name
        .strip_prefix('v')
        .unwrap_or(&release.tag_name)
        .trim()
        .to_string();
    if !is_version_newer(&version, current)? {
        return Ok(None);
    }
    let asset_name = release_asset_name_for_os(&version, os);
    let asset = release
        .assets
        .iter()
        .find(|asset| asset.name == asset_name)
        .ok_or_else(|| format!("release {} has no asset {asset_name}", release.tag_name))?;
    let checksums = release
        .assets
        .iter()
        .find(|asset| asset.name == "SHA256SUMS")
        .ok_or_else(|| format!("release {} has no SHA256SUMS asset", release.tag_name))?;
    Ok(Some(UpdateInfo {
        version,
        tag: release.tag_name,
        release_url: release.html_url,
        asset_name,
        asset_url: asset.browser_download_url.clone(),
        checksums_url: checksums.browser_download_url.clone(),
    }))
}

fn ensure_https(url: &str) -> Result<(), String> {
    if url.starts_with("https://") {
        Ok(())
    } else {
        Err(format!("update URL must use https: {url}"))
    }
}

fn fetch_text(url: &str, limit: u64, timeout_secs: u64) -> Result<String, String> {
    ensure_https(url)?;
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(timeout_secs)))
        .https_only(true)
        .build();
    let agent: ureq::Agent = config.into();
    let mut response = agent
        .get(url)
        .header("User-Agent", format!("llg/{}", crate::VERSION))
        .call()
        .map_err(|err| format!("failed to fetch {url}: {err}"))?;
    let mut reader = response
        .body_mut()
        .with_config()
        .limit(limit)
        .reader();
    let mut text = String::new();
    reader
        .read_to_string(&mut text)
        .map_err(|err| format!("failed to read response from {url}: {err}"))?;
    Ok(text)
}

fn download_file(url: &str, dest: &Path) -> Result<(), String> {
    ensure_https(url)?;
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .https_only(true)
        .build();
    let agent: ureq::Agent = config.into();
    let mut response = agent
        .get(url)
        .header("User-Agent", format!("llg/{}", crate::VERSION))
        .call()
        .map_err(|err| format!("failed to download {url}: {err}"))?;
    let mut reader = response
        .body_mut()
        .with_config()
        .limit(MAX_ASSET_BYTES)
        .reader();
    let mut file = File::create(dest)
        .map_err(|err| format!("failed to create {}: {}", dest.display(), err))?;
    io::copy(&mut reader, &mut file)
        .map_err(|err| format!("failed to download {url} to {}: {}", dest.display(), err))?;
    file.sync_all()
        .map_err(|err| format!("failed to sync {}: {}", dest.display(), err))?;
    Ok(())
}

pub fn check_for_update(current: &str) -> Result<Option<UpdateInfo>, String> {
    let body = fetch_text(RELEASES_API_URL, MAX_RELEASE_JSON_BYTES, 15)?;
    parse_latest_release_for_os(&body, current, env::consts::OS)
}

pub fn parse_sha256sums(text: &str, asset_name: &str) -> Result<String, String> {
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(name) = parts.next() else {
            continue;
        };
        let name = name.trim_start_matches('*');
        if name != asset_name {
            continue;
        }
        if hash.len() != 64 || !hash.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return Err(format!("invalid sha256 entry for {asset_name}"));
        }
        return Ok(hash.to_ascii_lowercase());
    }
    Err(format!("SHA256SUMS has no entry for {asset_name}"))
}

pub fn verify_file_checksum(path: &Path, sums_text: &str, asset_name: &str) -> Result<(), String> {
    let expected = parse_sha256sums(sums_text, asset_name)?;
    deps::verify_sha256(path, &expected)
}

pub fn verify_executable_dir_writable(current_exe: &Path) -> Result<(), String> {
    let parent = current_exe
        .parent()
        .filter(|parent| parent.is_dir())
        .ok_or_else(|| {
            format!(
                "cannot update {} (executable directory is missing)",
                current_exe.display()
            )
        })?;
    let probe = parent.join(format!(".llg-update-probe-{}", std::process::id()));
    let result = (|| -> Result<(), String> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
            .map_err(|err| {
                format!(
                    "cannot write an update inside {}: {err}",
                    parent.display()
                )
            })?;
        file.write_all(b"probe")
            .map_err(|err| format!("cannot write an update inside {}: {err}", parent.display()))?;
        file.sync_all()
            .map_err(|err| format!("cannot sync update probe in {}: {err}", parent.display()))
    })();
    let _ = fs::remove_file(&probe);
    result
}

fn staged_path_for(current_exe: &Path) -> Result<PathBuf, String> {
    #[cfg(target_os = "windows")]
    {
        let _ = current_exe;
        Ok(env::temp_dir().join(format!("llg-update-{}.exe", std::process::id())))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let parent = current_exe
            .parent()
            .filter(|parent| parent.is_dir())
            .ok_or_else(|| {
                format!(
                    "cannot write update next to {} (directory is missing)",
                    current_exe.display()
                )
            })?;
        let file_name = current_exe
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| format!("invalid executable path: {}", current_exe.display()))?;
        Ok(parent.join(format!(".{file_name}.update-{}", std::process::id())))
    }
}

pub fn prepare_update_with_fetcher(
    info: &UpdateInfo,
    current_exe: &Path,
    fetch_text: &mut dyn FnMut(&str) -> Result<String, String>,
    fetch_file: &mut dyn FnMut(&str, &Path) -> Result<(), String>,
) -> Result<PreparedUpdate, String> {
    ensure_https(&info.checksums_url)?;
    ensure_https(&info.asset_url)?;
    verify_executable_dir_writable(current_exe)?;
    let sums_text = fetch_text(&info.checksums_url)?;
    let expected = parse_sha256sums(&sums_text, &info.asset_name)?;
    let staged_path = staged_path_for(current_exe)?;
    let _ = fs::remove_file(&staged_path);
    let result = (|| -> Result<(), String> {
        fetch_file(&info.asset_url, &staged_path)?;
        deps::verify_sha256(&staged_path, &expected)?;
        assets::set_file_mode(&staged_path, true, false)
            .map_err(|err| format!("failed to set mode on {}: {}", staged_path.display(), err))?;
        Ok(())
    })();
    if let Err(err) = result {
        let _ = fs::remove_file(&staged_path);
        return Err(err);
    }
    Ok(PreparedUpdate {
        info: info.clone(),
        staged_path,
    })
}

pub fn prepare_update(info: &UpdateInfo, current_exe: &Path) -> Result<PreparedUpdate, String> {
    prepare_update_with_fetcher(
        info,
        current_exe,
        &mut |url| fetch_text(url, MAX_SUMS_BYTES, 15),
        &mut |url, dest| download_file(url, dest),
    )
}

pub fn replace_binary(staged: &Path, target: &Path) -> Result<(), String> {
    if !staged.is_file() {
        return Err(format!("staged update is missing: {}", staged.display()));
    }
    fs::rename(staged, target).map_err(|err| {
        let _ = fs::remove_file(staged);
        format!(
            "failed to replace {} with {}: {err}",
            target.display(),
            staged.display()
        )
    })
}

pub fn discard_prepared(prepared: &PreparedUpdate) {
    let _ = fs::remove_file(&prepared.staged_path);
}

pub fn install_prepared(prepared: PreparedUpdate, current_exe: &Path) -> Result<(), String> {
    let identity = match crate::platform::process_identity(std::process::id()) {
        Some(identity) => identity,
        None => {
            discard_prepared(&prepared);
            return Err(
                "could not identify the running LLG process for update restart".to_string(),
            );
        }
    };
    #[cfg(not(target_os = "windows"))]
    {
        replace_binary(&prepared.staged_path, current_exe)?;
        Command::new(current_exe)
            .arg("--relaunch-after-exit")
            .arg(identity.pid.to_string())
            .arg(identity.start_time.to_string())
            .arg(&identity.name)
            .arg(current_exe)
            .spawn()
            .map_err(|err| format!("updated LLG was installed but failed to restart: {err}"))?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        match Command::new(&prepared.staged_path)
            .arg("--apply-update-helper")
            .arg(identity.pid.to_string())
            .arg(identity.start_time.to_string())
            .arg(&identity.name)
            .arg(current_exe)
            .spawn()
        {
            Ok(_) => Ok(()),
            Err(err) => {
                discard_prepared(&prepared);
                Err(format!("failed to start the LLG update helper: {err}"))
            }
        }
    }
}

pub fn cleanup_update_artifacts(current_exe: &Path) {
    #[cfg(not(target_os = "windows"))]
    {
        let Some(parent) = current_exe.parent() else {
            return;
        };
        let Some(file_name) = current_exe.file_name().and_then(|name| name.to_str()) else {
            return;
        };
        let prefix = format!(".{file_name}.update-");
        if let Ok(entries) = fs::read_dir(parent) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                if name.to_string_lossy().starts_with(&prefix) {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        let old = append_suffix(current_exe, ".old");
        if current_exe.is_file() {
            let _ = fs::remove_file(old);
        }
        if let Ok(entries) = fs::read_dir(env::temp_dir()) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.starts_with("llg-update-") && name.ends_with(".exe") {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
    }
}

fn wait_for_parent_exit(args: &[String]) -> Result<PathBuf, String> {
    if args.len() != 5 {
        return Err("invalid update helper arguments".to_string());
    }
    let pid = args[1]
        .parse::<u32>()
        .map_err(|_| "invalid update helper parent pid".to_string())?;
    let start_time = args[2]
        .parse::<u64>()
        .map_err(|_| "invalid update helper parent start time".to_string())?;
    let name = args[3].clone();
    let target = PathBuf::from(&args[4]);
    let parent = crate::platform::ProcessIdentity {
        pid,
        name,
        start_time,
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while crate::platform::process_alive(&parent) {
        if std::time::Instant::now() >= deadline {
            return Err("timed out waiting for the old LLG process to exit".to_string());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(target)
}

#[cfg(not(target_os = "windows"))]
pub fn maybe_run_update_helper(args: &[String]) -> Option<Result<(), String>> {
    match args.first().map(String::as_str) {
        Some("--relaunch-after-exit") => Some(
            wait_for_parent_exit(args).and_then(|target| {
                Command::new(target)
                    .spawn()
                    .map(|_| ())
                    .map_err(|err| format!("failed to start updated LLG: {err}"))
            }),
        ),
        Some("--apply-update-helper") => None,
        _ => None,
    }
}

#[cfg(target_os = "windows")]
fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    name.push(suffix);
    path.with_file_name(name)
}

#[cfg(target_os = "windows")]
pub fn maybe_run_update_helper(args: &[String]) -> Option<Result<(), String>> {
    if args.first().map(String::as_str) != Some("--apply-update-helper") {
        return None;
    }
    Some(run_update_helper(args))
}

#[cfg(target_os = "windows")]
fn run_update_helper(args: &[String]) -> Result<(), String> {
    let target = wait_for_parent_exit(args)?;
    let old = append_suffix(&target, ".old");
    let _ = fs::remove_file(&old);
    fs::rename(&target, &old)
        .map_err(|err| format!("failed to back up {}: {err}", target.display()))?;
    let helper = env::current_exe().map_err(|err| format!("cannot locate update helper: {err}"))?;
    if let Err(err) = fs::copy(&helper, &target) {
        let _ = fs::rename(&old, &target);
        return Err(format!("failed to install {}: {err}", target.display()));
    }
    match Command::new(&target).spawn() {
        Ok(_) => {
            let _ = fs::remove_file(&old);
            let _ = fs::remove_file(&helper);
            Ok(())
        }
        Err(err) => {
            let _ = fs::remove_file(&target);
            let _ = fs::rename(&old, &target);
            Err(format!("updated LLG was installed but failed to restart: {err}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use tempfile::TempDir;

    #[test]
    fn asset_names_match_build_sh_rules() {
        assert_eq!(asset_version("0.2.3"), "0.2.3");
        assert_eq!(asset_version("0.2.3-rc.4"), "0.2.3-rc4");
        assert_eq!(
            release_asset_name_for_os("0.2.4", "linux"),
            "llg-0.2.4-linux-x86_64"
        );
        assert_eq!(
            release_asset_name_for_os("0.2.4", "windows"),
            "llg-0.2.4-windows-x86_64.exe"
        );
    }

    #[test]
    fn semver_comparison_handles_prereleases_and_no_downgrade() {
        assert!(is_version_newer("0.2.4", "0.2.3").unwrap());
        assert!(is_version_newer("0.2.3", "0.2.3-rc.4").unwrap());
        assert!(!is_version_newer("0.2.3-rc.4", "0.2.3").unwrap());
        assert!(is_version_newer("0.2.3-rc.10", "0.2.3-rc.2").unwrap());
        assert!(!is_version_newer("0.2.3", "0.2.3").unwrap());
        assert!(is_version_newer("bad", "0.2.3").is_err());
    }

    #[test]
    fn parse_latest_release_finds_platform_asset_and_checksums() {
        let body = r#"{
            "tag_name": "v0.2.4",
            "html_url": "https://github.com/Snake-Host/llg/releases/tag/v0.2.4",
            "assets": [
                {"name": "llg-0.2.4-linux-x86_64", "browser_download_url": "https://example.invalid/llg-linux"},
                {"name": "llg-0.2.4-windows-x86_64.exe", "browser_download_url": "https://example.invalid/llg-win"},
                {"name": "SHA256SUMS", "browser_download_url": "https://example.invalid/SHA256SUMS"}
            ]
        }"#;
        let info = parse_latest_release_for_os(body, "0.2.3", "linux")
            .unwrap()
            .unwrap();
        assert_eq!(info.version, "0.2.4");
        assert_eq!(info.asset_name, "llg-0.2.4-linux-x86_64");
        assert_eq!(info.asset_url, "https://example.invalid/llg-linux");
        assert!(parse_latest_release_for_os(body, "0.2.4", "linux")
            .unwrap()
            .is_none());
        let missing = body.replace("SHA256SUMS", "OTHER");
        assert!(parse_latest_release_for_os(&missing, "0.2.3", "linux").is_err());
        assert!(parse_latest_release_for_os("{not json", "0.2.3", "linux").is_err());
    }

    #[test]
    fn checksum_parsing_and_verification_reject_mismatch() {
        let tmp = TempDir::new().unwrap();
        let file = tmp.path().join("asset.bin");
        std::fs::write(&file, b"hello").unwrap();
        let hash = {
            use sha2::{Digest, Sha256};
            let mut hasher = Sha256::new();
            hasher.update(b"hello");
            hasher
                .finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        let sums = format!("{hash}  asset.bin\n");
        assert_eq!(parse_sha256sums(&sums, "asset.bin").unwrap(), hash);
        verify_file_checksum(&file, &sums, "asset.bin").unwrap();
        let bad = format!("{}  asset.bin\n", "0".repeat(64));
        assert!(verify_file_checksum(&file, &bad, "asset.bin")
            .unwrap_err()
            .contains("sha256"));
        assert!(parse_sha256sums(&sums, "other.bin").is_err());
    }

    #[test]
    fn prepare_failure_removes_staged_file_and_leaves_target_untouched() {
        let tmp = TempDir::new().unwrap();
        let current = tmp.path().join("llg-linux-x86_64");
        std::fs::write(&current, b"old").unwrap();
        let info = UpdateInfo {
            version: "0.2.4".to_string(),
            tag: "v0.2.4".to_string(),
            release_url: "https://example.invalid/release".to_string(),
            asset_name: "llg-0.2.4-linux-x86_64".to_string(),
            asset_url: "https://example.invalid/llg".to_string(),
            checksums_url: "https://example.invalid/SHA256SUMS".to_string(),
        };
        let mut fetch_text =
            |_url: &str| Ok(format!("{}  llg-0.2.4-linux-x86_64\n", "0".repeat(64)));
        let mut fetch_file = |_url: &str, dest: &Path| {
            std::fs::write(dest, b"new").map_err(|err| err.to_string())
        };
        let err = prepare_update_with_fetcher(&info, &current, &mut fetch_text, &mut fetch_file)
            .unwrap_err();
        assert!(err.contains("sha256"), "{err}");
        assert_eq!(std::fs::read(&current).unwrap(), b"old");
        let leftovers: Vec<_> = std::fs::read_dir(tmp.path())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".update-"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn prepare_success_and_replace_binary_are_atomic() {
        let tmp = TempDir::new().unwrap();
        let current = tmp.path().join("llg-linux-x86_64");
        std::fs::write(&current, b"old").unwrap();
        let new_bytes = b"new-binary";
        let hash = {
            use sha2::{Digest, Sha256};
            let mut h = Sha256::new();
            h.update(new_bytes);
            h.finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        let info = UpdateInfo {
            version: "0.2.4".to_string(),
            tag: "v0.2.4".to_string(),
            release_url: "https://example.invalid/release".to_string(),
            asset_name: "llg-0.2.4-linux-x86_64".to_string(),
            asset_url: "https://example.invalid/llg".to_string(),
            checksums_url: "https://example.invalid/SHA256SUMS".to_string(),
        };
        let mut fetch_text = |_url: &str| Ok(format!("{hash}  llg-0.2.4-linux-x86_64\n"));
        let mut fetch_file = |_url: &str, dest: &Path| {
            std::fs::write(dest, new_bytes).map_err(|err| err.to_string())
        };
        let prepared = prepare_update_with_fetcher(&info, &current, &mut fetch_text, &mut fetch_file)
            .unwrap();
        assert_eq!(std::fs::read(&prepared.staged_path).unwrap(), new_bytes);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&prepared.staged_path).unwrap().permissions().mode() & 0o777,
                0o755
            );
        }
        replace_binary(&prepared.staged_path, &current).unwrap();
        assert_eq!(std::fs::read(&current).unwrap(), new_bytes);
        let err = replace_binary(&tmp.path().join("missing"), &current).unwrap_err();
        assert!(!err.is_empty());
        assert_eq!(std::fs::read(&current).unwrap(), new_bytes);
    }

    fn sample_info() -> UpdateInfo {
        UpdateInfo {
            version: "0.2.4".to_string(),
            tag: "v0.2.4".to_string(),
            release_url: "https://example.invalid/release".to_string(),
            asset_name: "llg-0.2.4-linux-x86_64".to_string(),
            asset_url: "https://example.invalid/llg".to_string(),
            checksums_url: "https://example.invalid/SHA256SUMS".to_string(),
        }
    }

    #[test]
    fn preflight_rejects_missing_executable_directory_before_download() {
        let tmp = TempDir::new().unwrap();
        let current = tmp.path().join("missing-dir").join("llg-linux-x86_64");
        let mut fetch_text_called = false;
        let mut fetch_text = |_url: &str| {
            fetch_text_called = true;
            Ok(String::new())
        };
        let mut fetch_file = |_url: &str, _dest: &Path| Ok(());
        let err = prepare_update_with_fetcher(
            &sample_info(),
            &current,
            &mut fetch_text,
            &mut fetch_file,
        )
        .unwrap_err();
        assert!(err.contains("missing-dir") || err.contains("directory"), "{err}");
        assert!(!fetch_text_called);
        assert!(!tmp.path().join("missing-dir").exists());
    }

    #[test]
    fn replace_failure_removes_staged_file_and_leaves_target_intact() {
        let tmp = TempDir::new().unwrap();
        let staged = tmp.path().join("staged.bin");
        std::fs::write(&staged, b"new").unwrap();
        let target_dir = tmp.path().join("target-dir");
        std::fs::create_dir(&target_dir).unwrap();
        assert!(replace_binary(&staged, &target_dir).is_err());
        assert!(!staged.exists());
        assert!(target_dir.is_dir());
    }

    #[test]
    fn discard_prepared_removes_staged_file() {
        let tmp = TempDir::new().unwrap();
        let staged_path = tmp.path().join("staged.bin");
        std::fs::write(&staged_path, b"new").unwrap();
        let prepared = PreparedUpdate {
            info: sample_info(),
            staged_path: staged_path.clone(),
        };
        discard_prepared(&prepared);
        assert!(!staged_path.exists());
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn cleanup_update_artifacts_removes_stale_staged_files() {
        let tmp = TempDir::new().unwrap();
        let current = tmp.path().join("llg-linux-x86_64");
        std::fs::write(&current, b"old").unwrap();
        let stale = tmp.path().join(".llg-linux-x86_64.update-999");
        std::fs::write(&stale, b"stale").unwrap();
        let unrelated = tmp.path().join("other");
        std::fs::write(&unrelated, b"keep").unwrap();
        cleanup_update_artifacts(&current);
        assert!(!stale.exists());
        assert!(unrelated.exists());
    }
}
