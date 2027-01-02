//! Portable dependency installation and updates.

use crate::assets::{self, Layout};
use crate::manifest::{ArchiveKind, Component, Manifest};
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component as PathComponent, Path, PathBuf};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallEvent {
    Started { component: String },
    Downloading { component: String, downloaded: u64, total: Option<u64> },
    Verifying { component: String },
    #[allow(dead_code)]
    Installing { component: String },
    Extracting { component: String },
    Done { component: String },
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct InstalledState {
    schema: u32,
    components: BTreeMap<String, String>,
}

pub fn deps_root(layout: &Layout) -> PathBuf {
    layout.deps_dir()
}

pub fn component_dir(layout: &Layout, name: &str, version: &str) -> PathBuf {
    deps_root(layout).join(name).join(version)
}

fn state_path(layout: &Layout) -> PathBuf {
    deps_root(layout).join("installed.json")
}

fn read_state(layout: &Layout) -> InstalledState {
    match fs::read_to_string(state_path(layout)) {
        Ok(text) => serde_json::from_str::<InstalledState>(&text).unwrap_or(InstalledState {
            schema: 1,
            components: BTreeMap::new(),
        }),
        Err(_) => InstalledState {
            schema: 1,
            components: BTreeMap::new(),
        },
    }
}

fn write_state(layout: &Layout, state: &InstalledState) -> Result<(), String> {
    let root = deps_root(layout);
    fs::create_dir_all(&root)
        .map_err(|err| format!("failed to create {}: {}", root.display(), err))?;
    let text = serde_json::to_string_pretty(state)
        .map_err(|err| format!("failed to serialize installed state: {err}"))?;
    let tmp = root.join(format!(".installed-{}.tmp", std::process::id()));
    fs::write(&tmp, format!("{text}\n"))
        .map_err(|err| format!("failed to write {}: {}", tmp.display(), err))?;
    assets::set_file_mode(&tmp, false, false)
        .map_err(|err| format!("failed to set mode on {}: {}", tmp.display(), err))?;
    let dest = state_path(layout);
    if let Err(err) = fs::rename(&tmp, &dest) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("failed to save installed state: {err}"));
    }
    Ok(())
}

pub fn installed_version(layout: &Layout, name: &str) -> Option<String> {
    read_state(layout).components.get(name).cloned()
}

pub fn component_exe(layout: &Layout, name: &str, rel: &str) -> Option<PathBuf> {
    let version = installed_version(layout, name)?;
    let path = component_dir(layout, name, &version).join(rel);
    if path.is_file() {
        Some(path)
    } else {
        None
    }
}

pub fn component_primary_exe(
    layout: &Layout,
    manifest: &Manifest,
    name: &str,
) -> Option<PathBuf> {
    let component = manifest.components.get(name)?;
    if installed_version(layout, name).as_deref() != Some(component.version.as_str()) {
        return None;
    }
    let dir = component_dir(layout, name, &component.version);
    component
        .paths
        .iter()
        .map(|rel| dir.join(rel))
        .find(|path| path.is_file())
}

pub fn msi_install_args(msi_path: &Path) -> Vec<String> {
    vec![
        "/i".to_string(),
        msi_path.to_string_lossy().to_string(),
        "/qn".to_string(),
        "/norestart".to_string(),
        "DO_NOT_LAUNCH=1".to_string(),
    ]
}

pub fn msi_exit_code_success(code: i32) -> bool {
    matches!(code, 0 | 3010)
}

pub fn msi_component_ready(name: &str, program_files: &Path) -> bool {
    name == "wireguard"
        && program_files
            .join("WireGuard")
            .join("wireguard.exe")
            .is_file()
}

pub fn is_ready(layout: &Layout, name: &str, component: &Component) -> bool {
    if component.archive == ArchiveKind::Msi {
        #[cfg(target_os = "windows")]
        {
            return msi_component_ready(name, Path::new(r"C:\Program Files"));
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (layout, name, component);
            return false;
        }
    }
    if installed_version(layout, name).as_deref() != Some(component.version.as_str()) {
        return false;
    }
    let dir = component_dir(layout, name, &component.version);
    component.paths.iter().all(|rel| dir.join(rel).is_file())
}

pub fn verify_sha256(path: &Path, expected_hex: &str) -> Result<(), String> {
    let mut file =
        File::open(path).map_err(|err| format!("cannot open {} for hashing: {}", path.display(), err))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|err| format!("failed to read {}: {}", path.display(), err))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let actual: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let expected = expected_hex.trim().to_ascii_lowercase();
    if actual != expected {
        return Err(format!(
            "sha256 mismatch for {}: expected {}, got {}",
            path.display(),
            expected,
            actual
        ));
    }
    Ok(())
}

fn safe_relative(name: &str) -> Result<PathBuf, String> {
    if name.trim().is_empty() {
        return Err("archive contains an empty path".to_string());
    }
    let path = Path::new(name);
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            PathComponent::Normal(part) => clean.push(part),
            PathComponent::CurDir => {}
            PathComponent::ParentDir | PathComponent::RootDir | PathComponent::Prefix(_) => {
                return Err(format!("unsafe archive entry path: {name}"));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(format!("unsafe archive entry path: {name}"));
    }
    Ok(clean)
}

fn flatten_single_top_dir(dest: &Path) -> Result<(), String> {
    let entries: Vec<fs::DirEntry> = fs::read_dir(dest)
        .map_err(|err| format!("failed to read {}: {}", dest.display(), err))?
        .filter_map(|entry| entry.ok())
        .collect();
    if entries.len() != 1 {
        return Ok(());
    }
    let only = entries[0].path();
    let is_dir = fs::symlink_metadata(&only)
        .map(|meta| meta.file_type().is_dir())
        .unwrap_or(false);
    if !is_dir {
        return Ok(());
    }
    let tmp = dest
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!(".flatten-{}", std::process::id()));
    if tmp.exists() {
        let _ = fs::remove_dir_all(&tmp);
    }
    fs::rename(&only, &tmp)
        .map_err(|err| format!("failed to flatten archive root: {err}"))?;
    let children: Vec<fs::DirEntry> = fs::read_dir(&tmp)
        .map_err(|err| format!("failed to read {}: {}", tmp.display(), err))?
        .filter_map(|entry| entry.ok())
        .collect();
    for child in children {
        let target = dest.join(child.file_name());
        fs::rename(child.path(), target)
            .map_err(|err| format!("failed to flatten archive root: {err}"))?;
    }
    fs::remove_dir_all(&tmp).map_err(|err| format!("failed to clean temp dir: {err}"))?;
    Ok(())
}

fn apply_extracted_mode(path: &Path, mode: Option<u32>) -> Result<(), String> {
    let executable = mode.map(|value| value & 0o111 != 0).unwrap_or(false);
    assets::set_file_mode(path, executable, false)
        .map_err(|err| format!("failed to set mode on {}: {}", path.display(), err))
}

fn extract_tar_gz(archive_path: &Path, dest: &Path) -> Result<(), String> {
    let file = File::open(archive_path)
        .map_err(|err| format!("cannot open archive {}: {}", archive_path.display(), err))?;
    let decoder = GzDecoder::new(file);
    let mut archive = tar::Archive::new(decoder);
    let entries = archive
        .entries()
        .map_err(|err| format!("invalid tar archive {}: {}", archive_path.display(), err))?;
    for entry in entries {
        let mut entry =
            entry.map_err(|err| format!("invalid tar archive {}: {}", archive_path.display(), err))?;
        let entry_type = entry.header().entry_type();
        if entry_type.is_symlink() || entry_type.is_hard_link() {
            return Err("archive contains a symlink or hard link".to_string());
        }
        let raw_path = entry.path_bytes();
        let name = std::str::from_utf8(&raw_path)
            .map_err(|_| "archive contains a non-UTF-8 path".to_string())?;
        let rel = safe_relative(name)?;
        let out_path = dest.join(&rel);
        if entry_type.is_dir() {
            fs::create_dir_all(&out_path)
                .map_err(|err| format!("failed to create {}: {}", out_path.display(), err))?;
        } else if entry_type.is_file() {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|err| format!("failed to create {}: {}", parent.display(), err))?;
            }
            let mode = entry.header().mode().ok();
            let mut out = File::create(&out_path)
                .map_err(|err| format!("failed to write {}: {}", out_path.display(), err))?;
            io::copy(&mut entry, &mut out)
                .map_err(|err| format!("failed to extract {}: {}", out_path.display(), err))?;
            apply_extracted_mode(&out_path, mode)?;
        } else {
            return Err("archive contains an unsupported entry type".to_string());
        }
    }
    Ok(())
}

fn extract_zip(archive_path: &Path, dest: &Path) -> Result<(), String> {
    let file = File::open(archive_path)
        .map_err(|err| format!("cannot open archive {}: {}", archive_path.display(), err))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|err| format!("invalid zip archive {}: {}", archive_path.display(), err))?;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|err| format!("invalid zip entry in {}: {}", archive_path.display(), err))?;
        if entry.is_symlink() {
            return Err("archive contains a symlink".to_string());
        }
        let name = entry
            .name()
            .map_err(|err| format!("invalid zip entry name: {err}"))?
            .to_string();
        let rel = safe_relative(&name)?;
        let out_path = dest.join(&rel);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)
                .map_err(|err| format!("failed to create {}: {}", out_path.display(), err))?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|err| format!("failed to create {}: {}", parent.display(), err))?;
            }
            let mode = entry.unix_mode();
            let mut out = File::create(&out_path)
                .map_err(|err| format!("failed to write {}: {}", out_path.display(), err))?;
            io::copy(&mut entry, &mut out)
                .map_err(|err| format!("failed to extract {}: {}", out_path.display(), err))?;
            apply_extracted_mode(&out_path, mode)?;
        }
    }
    Ok(())
}

pub fn extract_archive(archive_path: &Path, kind: ArchiveKind, dest: &Path) -> Result<(), String> {
    fs::create_dir_all(dest)
        .map_err(|err| format!("failed to create {}: {}", dest.display(), err))?;
    match kind {
        ArchiveKind::TarGz => extract_tar_gz(archive_path, dest)?,
        ArchiveKind::Zip => extract_zip(archive_path, dest)?,
        ArchiveKind::Msi => {
            return Err("MSI components can only be installed on Windows".to_string());
        }
        ArchiveKind::Raw => {
            return Err("raw components must be installed directly".to_string());
        }
    }
    flatten_single_top_dir(dest)
}

#[allow(dead_code)]
pub fn try_download(
    urls: &[String],
    dest: &Path,
    fetch: &mut dyn FnMut(&str, &Path) -> Result<(), String>,
) -> Result<(), String> {
    if urls.is_empty() {
        return Err("no download URLs configured".to_string());
    }
    let mut last_error = String::new();
    for url in urls {
        match fetch(url, dest) {
            Ok(()) => return Ok(()),
            Err(err) => last_error = err,
        }
    }
    Err(format!("all download URLs failed: {last_error}"))
}

fn default_fetch_url(
    url: &str,
    dest: &Path,
    on_event: &mut dyn FnMut(InstallEvent),
) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err(format!("download url must use https: {url}"));
    }
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(600)))
        .https_only(true)
        .build();
    let agent: ureq::Agent = config.into();
    let response = agent
        .get(url)
        .call()
        .map_err(|err| format!("failed to download {url}: {err}"))?;
    let total = response.body().content_length();
    let mut reader = response.into_body().into_reader();
    let mut file = File::create(dest)
        .map_err(|err| format!("failed to create {}: {}", dest.display(), err))?;
    let mut downloaded = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|err| format!("failed while downloading {url}: {err}"))?;
        if read == 0 {
            break;
        }
        file.write_all(&buffer[..read])
            .map_err(|err| format!("failed to write {}: {}", dest.display(), err))?;
        downloaded += read as u64;
        on_event(InstallEvent::Downloading {
            component: String::new(),
            downloaded,
            total,
        });
    }
    Ok(())
}

#[allow(dead_code)]
fn record_installed_state(
    layout: &Layout,
    name: &str,
    version: &str,
) -> Result<(), String> {
    let mut state = read_state(layout);
    state.schema = 1;
    state.components.insert(name.to_string(), version.to_string());
    write_state(layout, &state)
}

#[cfg(target_os = "windows")]
fn install_msi_archive(
    layout: &Layout,
    name: &str,
    component: &Component,
    archive_path: &Path,
    on_event: &mut dyn FnMut(InstallEvent),
) -> Result<PathBuf, String> {
    on_event(InstallEvent::Installing {
        component: name.to_string(),
    });
    let output = std::process::Command::new("msiexec.exe")
        .args(msi_install_args(archive_path))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|err| format!("failed to run msiexec.exe for {name}: {err}"))?;
    let code = output.status.code().ok_or_else(|| {
        format!("msiexec.exe for {name} was terminated before completing")
    })?;
    if !msi_exit_code_success(code) {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("installing {name} failed (msiexec exit code {code})")
        } else {
            format!("installing {name} failed (msiexec exit code {code}): {stderr}")
        });
    }
    let dest = component_dir(layout, name, &component.version);
    fs::create_dir_all(&dest)
        .map_err(|err| format!("failed to create {}: {}", dest.display(), err))?;
    record_installed_state(layout, name, &component.version)?;
    Ok(dest)
}

#[cfg(not(target_os = "windows"))]
fn install_msi_archive(
    _layout: &Layout,
    _name: &str,
    _component: &Component,
    _archive_path: &Path,
    _on_event: &mut dyn FnMut(InstallEvent),
) -> Result<PathBuf, String> {
    Err("MSI components can only be installed on Windows".to_string())
}

pub fn install_from_archive(
    layout: &Layout,
    name: &str,
    component: &Component,
    archive_path: &Path,
    on_event: &mut dyn FnMut(InstallEvent),
) -> Result<PathBuf, String> {
    if name.trim().is_empty() {
        return Err("component name is empty".to_string());
    }
    on_event(InstallEvent::Verifying {
        component: name.to_string(),
    });
    verify_sha256(archive_path, &component.sha256)
        .map_err(|err| format!("component {name}: {err}"))?;

    if component.archive == ArchiveKind::Msi {
        let dest = install_msi_archive(layout, name, component, archive_path, on_event)?;
        on_event(InstallEvent::Done {
            component: name.to_string(),
        });
        return Ok(dest);
    }

    let root = deps_root(layout);
    let name_dir = root.join(name);
    fs::create_dir_all(&name_dir)
        .map_err(|err| format!("failed to create {}: {}", name_dir.display(), err))?;
    let tmp_dir = name_dir.join(format!(
        ".tmp-{}-{}",
        component.version,
        std::process::id()
    ));
    if tmp_dir.exists() {
        let _ = fs::remove_dir_all(&tmp_dir);
    }
    on_event(InstallEvent::Extracting {
        component: name.to_string(),
    });
    let result = (|| -> Result<PathBuf, String> {
        if component.archive == ArchiveKind::Raw {
            let rel = component.paths.first().ok_or_else(|| {
                format!("component {name} raw component is missing its declared path")
            })?;
            fs::create_dir_all(&tmp_dir)
                .map_err(|err| format!("failed to create {}: {}", tmp_dir.display(), err))?;
            let out_path = tmp_dir.join(rel);
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|err| format!("failed to create {}: {}", parent.display(), err))?;
            }
            fs::copy(archive_path, &out_path).map_err(|err| {
                format!(
                    "failed to install raw component {name} to {}: {err}",
                    out_path.display()
                )
            })?;
        } else {
            extract_archive(archive_path, component.archive, &tmp_dir)
                .map_err(|err| format!("component {name}: {err}"))?;
        }
        for rel in &component.paths {
            let path = tmp_dir.join(rel);
            if !path.is_file() {
                return Err(format!(
                    "component {name} archive is missing declared path {rel}"
                ));
            }
            assets::set_file_mode(&path, true, false).map_err(|err| {
                format!("failed to set executable mode on {}: {}", path.display(), err)
            })?;
        }
        let dest = component_dir(layout, name, &component.version);
        if dest.exists() {
            fs::remove_dir_all(&dest)
                .map_err(|err| format!("failed to replace {}: {}", dest.display(), err))?;
        }
        fs::rename(&tmp_dir, &dest)
            .map_err(|err| format!("failed to install {}: {}", dest.display(), err))?;

        let mut state = read_state(layout);
        state.schema = 1;
        state
            .components
            .insert(name.to_string(), component.version.clone());
        if let Err(err) = write_state(layout, &state) {
            let _ = fs::remove_dir_all(&dest);
            return Err(err);
        }

        if let Ok(entries) = fs::read_dir(&name_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path == dest || !path.is_dir() {
                    continue;
                }
                let file_name = entry.file_name();
                if file_name.to_string_lossy().starts_with('.') {
                    continue;
                }
                let _ = fs::remove_dir_all(path);
            }
        }
        Ok(dest)
    })();
    if result.is_err() && tmp_dir.exists() {
        let _ = fs::remove_dir_all(&tmp_dir);
    }
    let dest = result?;
    on_event(InstallEvent::Done {
        component: name.to_string(),
    });
    Ok(dest)
}

pub fn ensure_installed_with_fetcher(
    layout: &Layout,
    manifest: &Manifest,
    names: &[&str],
    fetch: &mut dyn FnMut(&str, &Path, &mut dyn FnMut(InstallEvent)) -> Result<(), String>,
    on_event: &mut dyn FnMut(InstallEvent),
) -> Result<(), String> {
    for name in names {
        let component = manifest
            .components
            .get(*name)
            .ok_or_else(|| format!("manifest has no component '{name}'"))?;
        if is_ready(layout, name, component) {
            continue;
        }
        if component.urls.is_empty() {
            return Err(format!("component {name} has no download URLs"));
        }
        on_event(InstallEvent::Started {
            component: (*name).to_string(),
        });
        let name_dir = deps_root(layout).join(name);
        fs::create_dir_all(&name_dir)
            .map_err(|err| format!("failed to create {}: {}", name_dir.display(), err))?;
        let archive = name_dir.join(format!(
            ".download-{}-{}.part",
            component.version,
            std::process::id()
        ));
        let mut last_error = String::new();
        let mut installed = false;
        for url in &component.urls {
            if !url.starts_with("https://") {
                last_error = format!("download url must use https: {url}");
                continue;
            }
            let _ = fs::remove_file(&archive);
            let result = (|| -> Result<(), String> {
                {
                    let mut wrapped = |event: InstallEvent| match event {
                        InstallEvent::Downloading {
                            component: _,
                            downloaded,
                            total,
                        } => on_event(InstallEvent::Downloading {
                            component: (*name).to_string(),
                            downloaded,
                            total,
                        }),
                        other => on_event(other),
                    };
                    fetch(url, &archive, &mut wrapped).map_err(|err| {
                        format!("failed to download {name} from {url}: {err}")
                    })?;
                    install_from_archive(layout, name, component, &archive, &mut wrapped)?;
                    Ok(())
                }
            })();
            let _ = fs::remove_file(&archive);
            match result {
                Ok(()) => {
                    installed = true;
                    break;
                }
                Err(err) => last_error = err,
            }
        }
        if !installed {
            return Err(format!("failed to install {name}: {last_error}"));
        }
    }
    Ok(())
}

pub fn ensure_installed(
    layout: &Layout,
    manifest: &Manifest,
    names: &[&str],
    on_event: &mut dyn FnMut(InstallEvent),
) -> Result<(), String> {
    ensure_installed_with_fetcher(
        layout,
        manifest,
        names,
        &mut |url, dest, events| default_fetch_url(url, dest, events),
        on_event,
    )
}

pub fn update_installed_with_fetcher(
    layout: &Layout,
    manifest: &Manifest,
    fetch: &mut dyn FnMut(&str, &Path, &mut dyn FnMut(InstallEvent)) -> Result<(), String>,
    on_event: &mut dyn FnMut(InstallEvent),
) -> Result<Vec<String>, String> {
    let mut before = BTreeMap::new();
    for name in manifest.components.keys() {
        before.insert(name.clone(), installed_version(layout, name));
    }
    let names: Vec<&str> = manifest.components.keys().map(String::as_str).collect();
    ensure_installed_with_fetcher(layout, manifest, &names, fetch, on_event)?;
    let mut changed = Vec::new();
    for name in manifest.components.keys() {
        let after = installed_version(layout, name);
        if after.is_some() && after != *before.get(name).unwrap() {
            changed.push(name.clone());
        }
    }
    Ok(changed)
}

pub fn update_installed(
    layout: &Layout,
    manifest: &Manifest,
    on_event: &mut dyn FnMut(InstallEvent),
) -> Result<Vec<String>, String> {
    update_installed_with_fetcher(
        layout,
        manifest,
        &mut |url, dest, events| default_fetch_url(url, dest, events),
        on_event,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::Layout;
    use crate::manifest::{ArchiveKind, Component, Manifest};
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::collections::BTreeMap;
    use std::fs;
    use std::io::Write;
    use tempfile::TempDir;

    fn layout_for(tmp: &TempDir) -> Layout {
        Layout::new(tmp.path().join("home"))
    }

    fn tar_gz_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let encoder = GzEncoder::new(Vec::new(), Compression::default());
        let mut builder = tar::Builder::new(encoder);
        for (name, data) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            let raw = name.as_bytes();
            let gnu = header.as_gnu_mut().unwrap();
            gnu.name[..raw.len()].copy_from_slice(raw);
            header.set_cksum();
            builder.append(&header, *data).unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap()
    }

    fn zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut cursor);
            let options = zip::write::SimpleFileOptions::default();
            for (name, data) in entries {
                writer.start_file(*name, options).unwrap();
                writer.write_all(data).unwrap();
            }
            writer.finish().unwrap();
        }
        cursor.into_inner()
    }

    fn component(version: &str, archive: ArchiveKind, bytes: &[u8], path: &str) -> Component {
        Component {
            version: version.to_string(),
            urls: vec!["https://example.invalid/archive".to_string()],
            sha256: hex_sha256(bytes),
            archive,
            paths: vec![path.to_string()],
            required: true,
        }
    }

    fn hex_sha256(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        let digest = hasher.finalize();
        digest.iter().map(|b| format!("{b:02x}")).collect()
    }


    #[test]
    fn verify_sha256_accepts_and_rejects() {
        let tmp = TempDir::new().unwrap();
        let file = tmp.path().join("f");
        fs::write(&file, b"hello").unwrap();
        let good = hex_sha256(b"hello");
        verify_sha256(&file, &good).unwrap();
        let bad = hex_sha256(b"other");
        let err = verify_sha256(&file, &bad).unwrap_err();
        assert!(err.to_lowercase().contains("sha256"), "error was: {err}");
    }

    #[test]
    fn extract_strips_single_top_dir() {
        let tmp = TempDir::new().unwrap();
        let tar_path = tmp.path().join("a.tar.gz");
        fs::write(&tar_path, tar_gz_bytes(&[("pkg/speederv2", b"bin")])).unwrap();
        let dest_tar = tmp.path().join("dest-tar");
        extract_archive(&tar_path, ArchiveKind::TarGz, &dest_tar).unwrap();
        assert_eq!(fs::read(dest_tar.join("speederv2")).unwrap(), b"bin");

        let zip_path = tmp.path().join("a.zip");
        fs::write(&zip_path, zip_bytes(&[("Sample/Sample.exe", b"exe")])).unwrap();
        let dest_zip = tmp.path().join("dest-zip");
        extract_archive(&zip_path, ArchiveKind::Zip, &dest_zip).unwrap();
        assert_eq!(fs::read(dest_zip.join("Sample.exe")).unwrap(), b"exe");
    }

    #[test]
    fn raw_component_installs_verified_executable() {
        let tmp = TempDir::new().unwrap();
        let layout = layout_for(&tmp);
        let bytes = b"#!/bin/sh\nexit 0\n";
        let archive = tmp.path().join("iperf3-download");
        fs::write(&archive, bytes).unwrap();
        let comp = component("3.22.2", ArchiveKind::Raw, bytes, "iperf3");
        let mut events = Vec::new();
        let dir = install_from_archive(&layout, "iperf3", &comp, &archive, &mut |e| {
            events.push(e)
        })
        .unwrap();
        let exe = dir.join("iperf3");
        assert_eq!(fs::read(&exe).unwrap(), bytes);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&exe).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o755);
        }
        assert_eq!(installed_version(&layout, "iperf3"), Some("3.22.2".to_string()));
        assert_eq!(
            events.last(),
            Some(&InstallEvent::Done {
                component: "iperf3".to_string()
            })
        );
    }

    #[test]
    fn raw_component_rejects_bad_hash() {
        let tmp = TempDir::new().unwrap();
        let layout = layout_for(&tmp);
        let bytes = b"#!/bin/sh\nexit 0\n";
        let archive = tmp.path().join("iperf3-download");
        fs::write(&archive, bytes).unwrap();
        let mut comp = component("3.22.2", ArchiveKind::Raw, bytes, "iperf3");
        comp.sha256 = hex_sha256(b"different bytes");
        let err = install_from_archive(&layout, "iperf3", &comp, &archive, &mut |_| {})
            .unwrap_err();
        assert!(err.to_lowercase().contains("sha256"), "error was: {err}");
        assert!(!component_dir(&layout, "iperf3", "3.22.2").exists());
        assert_eq!(installed_version(&layout, "iperf3"), None);
    }

    #[test]
    fn extract_rejects_path_traversal() {
        for entry in ["../evil", "/abs/evil"] {
            let tmp = TempDir::new().unwrap();
            let tar_path = tmp.path().join("a.tar.gz");
            fs::write(&tar_path, tar_gz_bytes(&[(entry, b"bad")])).unwrap();
            let dest = tmp.path().join("dest");
            assert!(
                extract_archive(&tar_path, ArchiveKind::TarGz, &dest).is_err(),
                "tar entry {entry} should be rejected"
            );
            assert!(!tmp.path().join("evil").exists());

            let zip_path = tmp.path().join("a.zip");
            fs::write(&zip_path, zip_bytes(&[(entry, b"bad")])).unwrap();
            let dest = tmp.path().join("dest");
            assert!(
                extract_archive(&zip_path, ArchiveKind::Zip, &dest).is_err(),
                "zip entry {entry} should be rejected"
            );
            assert!(!tmp.path().join("evil").exists());
        }
    }

    #[test]
    fn try_download_tries_fallback_and_reports_failure() {
        let tmp = TempDir::new().unwrap();
        let dest = tmp.path().join("out");
        let mut calls = 0;
        try_download(
            &[
                "https://example.invalid/one".to_string(),
                "https://example.invalid/two".to_string(),
            ],
            &dest,
            &mut |url, out| {
                calls += 1;
                if url.ends_with("one") {
                    Err("first failed".to_string())
                } else {
                    fs::write(out, b"ok").unwrap();
                    Ok(())
                }
            },
        )
        .unwrap();
        assert_eq!(calls, 2);
        assert_eq!(fs::read(&dest).unwrap(), b"ok");

        let dest2 = tmp.path().join("out2");
        let err = try_download(
            &["https://example.invalid/fail".to_string()],
            &dest2,
            &mut |_, _| Err("last failed".to_string()),
        )
        .unwrap_err();
        assert!(err.contains("last failed"), "error was: {err}");
    }

    #[test]
    fn install_happy_path_sets_modes_and_state() {
        let tmp = TempDir::new().unwrap();
        let layout = layout_for(&tmp);
        let bytes = tar_gz_bytes(&[("speederv2", b"bin")]);
        let archive = tmp.path().join("archive.tar.gz");
        fs::write(&archive, &bytes).unwrap();
        let comp = component("1.0", ArchiveKind::TarGz, &bytes, "speederv2");
        let mut events = Vec::new();
        let dir = install_from_archive(&layout, "speederv2", &comp, &archive, &mut |e| {
            events.push(e)
        })
        .unwrap();
        assert_eq!(dir, component_dir(&layout, "speederv2", "1.0"));
        let exe = dir.join("speederv2");
        assert!(exe.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&exe).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o755);
        }
        assert_eq!(installed_version(&layout, "speederv2"), Some("1.0".to_string()));
        assert_eq!(
            component_exe(&layout, "speederv2", "speederv2"),
            Some(exe)
        );
        assert_eq!(
            events.last(),
            Some(&InstallEvent::Done {
                component: "speederv2".to_string()
            })
        );
    }

    #[test]
    fn install_reports_component_name_on_bad_archive() {
        let tmp = TempDir::new().unwrap();
        let layout = layout_for(&tmp);
        let bytes = b"not an archive".to_vec();
        let archive = tmp.path().join("bad.tar.gz");
        fs::write(&archive, &bytes).unwrap();
        let comp = component("1.0", ArchiveKind::TarGz, &bytes, "speederv2");
        let err = install_from_archive(&layout, "speederv2", &comp, &archive, &mut |_| {}).unwrap_err();
        assert!(err.contains("speederv2"), "error was: {err}");
    }

    #[test]
    fn install_removes_old_version_only_after_success() {
        let tmp = TempDir::new().unwrap();
        let layout = layout_for(&tmp);
        let one = tar_gz_bytes(&[("speederv2", b"one")]);
        let two = tar_gz_bytes(&[("speederv2", b"two")]);
        let one_path = tmp.path().join("one.tar.gz");
        let two_path = tmp.path().join("two.tar.gz");
        fs::write(&one_path, &one).unwrap();
        fs::write(&two_path, &two).unwrap();
        install_from_archive(
            &layout,
            "speederv2",
            &component("1.0", ArchiveKind::TarGz, &one, "speederv2"),
            &one_path,
            &mut |_| {},
        )
        .unwrap();
        install_from_archive(
            &layout,
            "speederv2",
            &component("2.0", ArchiveKind::TarGz, &two, "speederv2"),
            &two_path,
            &mut |_| {},
        )
        .unwrap();
        assert!(!component_dir(&layout, "speederv2", "1.0").exists());
        assert!(component_dir(&layout, "speederv2", "2.0").exists());
        assert_eq!(installed_version(&layout, "speederv2"), Some("2.0".to_string()));

        let three = tar_gz_bytes(&[("speederv2", b"three")]);
        let three_path = tmp.path().join("three.tar.gz");
        fs::write(&three_path, &three).unwrap();
        let mut bad = component("3.0", ArchiveKind::TarGz, &three, "speederv2");
        bad.sha256 = hex_sha256(b"wrong");
        assert!(install_from_archive(&layout, "speederv2", &bad, &three_path, &mut |_| {}).is_err());
        assert!(component_dir(&layout, "speederv2", "2.0").exists());
        assert_eq!(installed_version(&layout, "speederv2"), Some("2.0".to_string()));
    }

    #[test]
    fn ensure_skips_ready_component_without_fetching() {
        let tmp = TempDir::new().unwrap();
        let layout = layout_for(&tmp);
        let bytes = tar_gz_bytes(&[("speederv2", b"bin")]);
        let archive = tmp.path().join("a.tar.gz");
        fs::write(&archive, &bytes).unwrap();
        let comp = component("1.0", ArchiveKind::TarGz, &bytes, "speederv2");
        install_from_archive(&layout, "speederv2", &comp, &archive, &mut |_| {}).unwrap();

        let mut manifest = Manifest {
            schema: 1,
            components: BTreeMap::new(),
        };
        manifest.components.insert("speederv2".to_string(), comp);
        ensure_installed_with_fetcher(
            &layout,
            &manifest,
            &["speederv2"],
            &mut |_, _, _| panic!("fetcher should not be called for ready component"),
            &mut |_| {},
        )
        .unwrap();
    }

    #[test]
    fn component_primary_exe_uses_manifest_paths() {
        let tmp = TempDir::new().unwrap();
        let layout = layout_for(&tmp);
        let bytes = tar_gz_bytes(&[("speederv2_amd64", b"bin")]);
        let archive = tmp.path().join("a.tar.gz");
        fs::write(&archive, &bytes).unwrap();
        let comp = component("1.0", ArchiveKind::TarGz, &bytes, "speederv2_amd64");
        install_from_archive(&layout, "speederv2", &comp, &archive, &mut |_| {}).unwrap();
        let mut manifest = Manifest {
            schema: 1,
            components: BTreeMap::new(),
        };
        manifest.components.insert("speederv2".to_string(), comp);
        assert_eq!(
            component_primary_exe(&layout, &manifest, "speederv2"),
            Some(component_dir(&layout, "speederv2", "1.0").join("speederv2_amd64"))
        );
        assert!(component_primary_exe(&layout, &manifest, "missing").is_none());
    }

    #[test]
    fn ensure_tries_fallback_url_when_first_hash_mismatch() {
        let tmp = TempDir::new().unwrap();
        let layout = layout_for(&tmp);
        let good = tar_gz_bytes(&[("speederv2", b"good")]);
        let mut comp = component("1.0", ArchiveKind::TarGz, &good, "speederv2");
        comp.urls = vec![
            "https://example.invalid/bad".to_string(),
            "https://example.invalid/good".to_string(),
        ];
        let mut manifest = Manifest {
            schema: 1,
            components: BTreeMap::new(),
        };
        manifest.components.insert("speederv2".to_string(), comp);
        let mut urls = Vec::new();
        ensure_installed_with_fetcher(
            &layout,
            &manifest,
            &["speederv2"],
            &mut |url, dest, _| {
                urls.push(url.to_string());
                if url.ends_with("bad") {
                    fs::write(dest, b"corrupt").unwrap();
                } else {
                    fs::write(dest, &good).unwrap();
                }
                Ok(())
            },
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(
            urls,
            vec![
                "https://example.invalid/bad".to_string(),
                "https://example.invalid/good".to_string()
            ]
        );
        assert!(component_dir(&layout, "speederv2", "1.0")
            .join("speederv2")
            .is_file());
    }

    #[test]
    fn update_returns_only_changed_components() {
        let tmp = TempDir::new().unwrap();
        let layout = layout_for(&tmp);
        let a_old = tar_gz_bytes(&[("a", b"old")]);
        let a_new = tar_gz_bytes(&[("a", b"new")]);
        let b_new = tar_gz_bytes(&[("b", b"new")]);
        let a_old_path = tmp.path().join("a_old.tar.gz");
        fs::write(&a_old_path, &a_old).unwrap();
        let comp_a_old = component("1.0", ArchiveKind::TarGz, &a_old, "a");
        install_from_archive(&layout, "a", &comp_a_old, &a_old_path, &mut |_| {}).unwrap();

        let mut manifest = Manifest {
            schema: 1,
            components: BTreeMap::new(),
        };
        let mut comp_a = component("1.0", ArchiveKind::TarGz, &a_new, "a");
        comp_a.urls = vec!["https://example.invalid/a".to_string()];
        let mut comp_b = component("2.0", ArchiveKind::TarGz, &b_new, "b");
        comp_b.urls = vec!["https://example.invalid/b".to_string()];
        manifest.components.insert("a".to_string(), comp_a);
        manifest.components.insert("b".to_string(), comp_b);

        let mut fetched = Vec::new();
        let changed = update_installed_with_fetcher(
            &layout,
            &manifest,
            &mut |url, dest, _| {
                fetched.push(url.to_string());
                let bytes = if url.ends_with("/a") { &a_new } else { &b_new };
                fs::write(dest, bytes).unwrap();
                Ok(())
            },
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(fetched, vec!["https://example.invalid/b".to_string()]);
        assert_eq!(changed, vec!["b".to_string()]);
        assert!(component_dir(&layout, "a", "1.0").exists());
        assert!(component_dir(&layout, "b", "2.0").exists());
    }
    #[test]
    fn msi_install_args_and_exit_codes() {
        let args = msi_install_args(Path::new("/tmp/wg.msi"));
        assert_eq!(
            args,
            vec!["/i", "/tmp/wg.msi", "/qn", "/norestart", "DO_NOT_LAUNCH=1"]
        );
        assert!(msi_exit_code_success(0));
        assert!(msi_exit_code_success(3010));
        assert!(!msi_exit_code_success(1));
        assert!(!msi_exit_code_success(1603));
    }

    #[test]
    fn msi_component_ready_checks_program_files() {
        let tmp = TempDir::new().unwrap();
        assert!(!msi_component_ready("wireguard", tmp.path()));
        let dir = tmp.path().join("WireGuard");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("wireguard.exe"), b"exe").unwrap();
        assert!(msi_component_ready("wireguard", tmp.path()));
        assert!(!msi_component_ready("sample", tmp.path()));
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn msi_install_rejected_on_non_windows() {
        let tmp = TempDir::new().unwrap();
        let layout = layout_for(&tmp);
        let bytes = b"dummy msi".to_vec();
        let archive = tmp.path().join("wg.msi");
        fs::write(&archive, &bytes).unwrap();
        let component = Component {
            version: "1.1.1".to_string(),
            urls: vec!["https://example.invalid/wg.msi".to_string()],
            sha256: hex_sha256(&bytes),
            archive: ArchiveKind::Msi,
            paths: vec![],
            required: true,
        };
        let mut events = Vec::new();
        let err =
            install_from_archive(&layout, "wireguard", &component, &archive, &mut |event| {
                events.push(event)
            })
            .unwrap_err();
        assert!(
            err.contains("only be installed on Windows"),
            "error was: {err}"
        );
        assert_eq!(installed_version(&layout, "wireguard"), None);
        assert!(!component_dir(&layout, "wireguard", "1.1.1").exists());
        assert!(!events
            .iter()
            .any(|event| matches!(event, InstallEvent::Installing { .. })));
    }

}
