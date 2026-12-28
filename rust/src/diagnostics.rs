use crate::assets::Layout;
use crate::deps;
use crate::logging;
use crate::manifest::Manifest;
use crate::settings::{AppMatch, Settings, Tier};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;

#[derive(Clone, Debug, Serialize)]
pub struct AppSummary {
    pub name: String,
    pub match_kind: AppMatch,
    pub value: String,
}

pub const SYSTEM_REPORT_FILE: &str = "system-report.json";

#[derive(Clone, Debug, Serialize)]
pub struct DiagnosticsSummary {
    pub version: String,
    pub os: String,
    pub os_distro: String,
    pub os_version: String,
    pub os_build: String,
    pub kernel_version: String,
    pub arch: String,
    pub deps: BTreeMap<String, String>,
    pub tier: Tier,
    pub apps: Vec<AppSummary>,
    pub config_present: bool,
}

pub fn default_export_path(layout: &Layout) -> PathBuf {
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let base = layout.home.join(format!("llg-diagnostics-{stamp}.zip"));
    if !base.exists() {
        return base;
    }
    for index in 1..1000 {
        let candidate = layout
            .home
            .join(format!("llg-diagnostics-{stamp}-{index}.zip"));
        if !candidate.exists() {
            return candidate;
        }
    }
    layout
        .home
        .join(format!("llg-diagnostics-{stamp}-{}.zip", std::process::id()))
}

fn deps_summary_label(installed: Option<String>, ready: bool) -> String {
    installed.unwrap_or_else(|| if ready { "detected".to_string() } else { "none".to_string() })
}

pub fn export_diagnostics(
    layout: &Layout,
    manifest: &Manifest,
    settings: &Settings,
    destination: Option<&Path>,
) -> Result<PathBuf, String> {
    let destination = match destination {
        Some(path) => path.to_path_buf(),
        None => default_export_path(layout),
    };
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create {}: {}", parent.display(), err))?;
    }
    let mut deps_summary = BTreeMap::new();
    for (name, component) in &manifest.components {
        let installed = deps_summary_label(
            deps::installed_version(layout, name),
            deps::is_ready(layout, name, component),
        );
        deps_summary.insert(
            name.clone(),
            format!("installed={installed} target={}", component.version),
        );
    }
    let apps = settings
        .apps
        .iter()
        .map(|app| AppSummary {
            name: app.name.clone(),
            match_kind: app.match_kind,
            value: match app.match_kind {
                AppMatch::ProgramName => logging::redact_text(&app.value, &[], layout),
                AppMatch::ExactPath => {
                    let trimmed = app.value.trim().trim_end_matches(['/', '\\']);
                    let basename = trimmed
                        .rsplit(['/', '\\'])
                        .next()
                        .unwrap_or("")
                        .trim();
                    if basename.is_empty() || basename.chars().all(|ch| ch == '.') {
                        "<PATH>".to_string()
                    } else {
                        logging::redact_text(basename, &[], layout)
                    }
                }
            },
        })
        .collect();
    let system = crate::platform::system_info();
    let summary = DiagnosticsSummary {
        version: env!("CARGO_PKG_VERSION").to_string(),
        os: system.os,
        os_distro: system.distro,
        os_version: system.version,
        os_build: system.build,
        kernel_version: system.kernel_version,
        arch: system.arch,
        deps: deps_summary,
        tier: settings.tier,
        apps,
        config_present: layout.wireguard_conf().is_file(),
    };
    let summary_text = serde_json::to_string_pretty(&summary)
        .map_err(|err| format!("failed to serialize diagnostics metadata: {err}"))?;

    let file = File::create(&destination)
        .map_err(|err| format!("failed to create {}: {}", destination.display(), err))?;
    let mut zip = zip::ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    zip.start_file(SYSTEM_REPORT_FILE, options)
        .map_err(|err| format!("failed to write {SYSTEM_REPORT_FILE}: {err}"))?;
    zip.write_all(summary_text.as_bytes())
        .map_err(|err| format!("failed to write {SYSTEM_REPORT_FILE}: {err}"))?;

    let log_root = logging::log_dir(layout);
    if log_root.is_dir() {
        let mut log_names: Vec<String> = fs::read_dir(&log_root)
            .map_err(|err| format!("failed to read {}: {}", log_root.display(), err))?
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.ends_with(".log") {
                    Some(name)
                } else {
                    None
                }
            })
            .collect();
        log_names.sort();
        for name in log_names {
            let path = log_root.join(&name);
            let mut text = String::new();
            File::open(&path)
                .and_then(|mut file| file.read_to_string(&mut text))
                .map_err(|err| format!("failed to read log {}: {}", path.display(), err))?;
            let redacted = logging::redact_text(&text, &[], layout);
            zip.start_file(format!("logs/{name}"), options)
                .map_err(|err| format!("failed to add log {name}: {err}"))?;
            zip.write_all(redacted.as_bytes())
                .map_err(|err| format!("failed to write log {name}: {err}"))?;
        }
    }

    let runtime_path = layout.config_dir.join("llg-runtime.json");
    if runtime_path.is_file() {
        let text = fs::read_to_string(&runtime_path)
            .map_err(|err| format!("failed to read {}: {}", runtime_path.display(), err))?;
        let redacted = logging::redact_text(&text, &[], layout);
        zip.start_file("runtime.json", options)
            .map_err(|err| format!("failed to add runtime.json: {err}"))?;
        zip.write_all(redacted.as_bytes())
            .map_err(|err| format!("failed to write runtime.json: {err}"))?;
    }

    zip.finish()
        .map_err(|err| format!("failed to finalize {}: {}", destination.display(), err))?;
    Ok(destination)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Manifest;
    use crate::settings::{default_settings, AppMatch, RoutedApp};
    use std::fs;
    use std::io::Read;

    #[test]
    fn export_contains_metadata_and_redacted_logs() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = crate::assets::Layout::new(tmp.path().join("home"));
        let log_dir = crate::logging::log_dir(&layout);
        fs::create_dir_all(&log_dir).unwrap();
        let home = layout.home.to_string_lossy().to_string();
        fs::write(
            log_dir.join("llg.log"),
            format!(
                "PrivateKey=secretkey path={home}/Game/foo.exe vps=203.0.113.10\n"
            ),
        )
        .unwrap();
        crate::logging::register_redaction_secrets(&["secretkey".to_string()]);
        fs::create_dir_all(&layout.config_dir).unwrap();
        fs::write(
            layout.config_dir.join("llg-runtime.json"),
            format!("{{\"note\":\"{home}\",\"vps\":\"203.0.113.10\"}}\n"),
        )
        .unwrap();
        let mut settings = default_settings();
        settings.apps.push(RoutedApp {
            name: "Custom".to_string(),
            match_kind: AppMatch::ExactPath,
            value: format!("{home}/Game/custom.exe"),
        });
        let manifest = Manifest::embedded().unwrap();
        let path = export_diagnostics(&layout, &manifest, &settings, None).unwrap();
        assert!(path.is_file());
        let file = fs::File::open(&path).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let mut diagnostics_text = String::new();
        archive
            .by_name("system-report.json")
            .unwrap()
            .read_to_string(&mut diagnostics_text)
            .unwrap();
        let summary: serde_json::Value = serde_json::from_str(&diagnostics_text).unwrap();
        assert!(summary["version"].as_str().unwrap().contains(env!("CARGO_PKG_VERSION")));
        assert_eq!(summary["os"], std::env::consts::OS);
        assert_eq!(summary["arch"], std::env::consts::ARCH);
        for field in ["os_distro", "os_version", "os_build", "kernel_version"] {
            assert!(
                summary[field].as_str().is_some_and(|value| !value.is_empty()),
                "missing/empty {field}: {summary}"
            );
        }
        assert!(archive.by_name("diagnostics.json").is_err());
        assert!(summary["deps"].get("sing-box").is_some());
        assert_eq!(summary["tier"]["client"], 0);
        assert_eq!(summary["tier"]["server"], 1);
        assert_eq!(summary["apps"].as_array().unwrap().len(), 3);
        assert_eq!(summary["config_present"], false);

        let mut log_text = String::new();
        archive
            .by_name("logs/llg.log")
            .unwrap()
            .read_to_string(&mut log_text)
            .unwrap();
        let mut runtime_text = String::new();
        archive
            .by_name("runtime.json")
            .unwrap()
            .read_to_string(&mut runtime_text)
            .unwrap();
        for text in [&diagnostics_text, &log_text, &runtime_text] {
            assert!(!text.contains("secretkey"), "{text}");
            assert!(!text.contains(&home), "{text}");
            assert!(!text.contains("203.0.113.10"), "{text}");
        }
        assert!(log_text.contains("[REDACTED]"), "{log_text}");
        assert!(log_text.contains("<IP>"), "{log_text}");
    }

    #[test]
    fn deps_summary_labels_ready_components_as_detected() {
        assert_eq!(deps_summary_label(None, true), "detected");
        assert_eq!(deps_summary_label(None, false), "none");
        assert_eq!(deps_summary_label(Some("1.1.1".to_string()), false), "1.1.1");
    }

    #[test]
    fn export_redacts_out_of_home_exact_app_paths_to_basenames() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = crate::assets::Layout::new(tmp.path().join("home"));
        let mut settings = default_settings();
        settings.apps = vec![
            RoutedApp {
                name: "LinuxGame".to_string(),
                match_kind: AppMatch::ExactPath,
                value: "/opt/MyGame/game".to_string(),
            },
            RoutedApp {
                name: "WindowsGame".to_string(),
                match_kind: AppMatch::ExactPath,
                value: r"D:\Games\CS2\cs2.exe".to_string(),
            },
        ];
        let manifest = Manifest::embedded().unwrap();
        let path = export_diagnostics(&layout, &manifest, &settings, None).unwrap();
        let file = fs::File::open(&path).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let mut diagnostics_text = String::new();
        archive
            .by_name("system-report.json")
            .unwrap()
            .read_to_string(&mut diagnostics_text)
            .unwrap();
        let summary: serde_json::Value = serde_json::from_str(&diagnostics_text).unwrap();
        assert_eq!(summary["apps"][0]["value"], "game");
        assert_eq!(summary["apps"][1]["value"], "cs2.exe");
        assert!(!diagnostics_text.contains("MyGame"), "{diagnostics_text}");
        assert!(!diagnostics_text.contains("Games"), "{diagnostics_text}");
    }

    #[test]
    fn export_redacts_json_escaped_windows_log_paths() {
        let tmp = tempfile::TempDir::new().unwrap();
        let win_home = tmp.path().join(r"Users\Alice\AppData\Local\LLG");
        let layout = crate::assets::Layout::new(win_home.clone());
        let log_dir = crate::logging::log_dir(&layout);
        fs::create_dir_all(&log_dir).unwrap();
        let home_text = win_home.to_string_lossy().to_string();
        let line = serde_json::json!({
            "message": format!("{home_text}\\logs\\llg.log")
        })
        .to_string();
        fs::write(log_dir.join("llg.log"), line).unwrap();
        let manifest = Manifest::embedded().unwrap();
        let path = export_diagnostics(&layout, &manifest, &default_settings(), None).unwrap();
        let file = fs::File::open(&path).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let mut log_text = String::new();
        archive
            .by_name("logs/llg.log")
            .unwrap()
            .read_to_string(&mut log_text)
            .unwrap();
        assert!(!log_text.contains("Alice"), "{log_text}");
        assert!(!log_text.to_ascii_lowercase().contains("users"), "{log_text}");
        assert!(log_text.contains("<LLG_HOME>"), "{log_text}");
    }

    #[test]
    fn export_includes_component_logs() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = crate::assets::Layout::new(tmp.path().join("home"));
        let log_dir = crate::logging::log_dir(&layout);
        fs::create_dir_all(&log_dir).unwrap();
        let home = layout.home.to_string_lossy().to_string();
        crate::logging::register_redaction_secrets(&["component-secret".to_string()]);
        for name in ["llg.log", "sing-box.log", "speederv2.log", "wireguard.log"] {
            fs::write(
                log_dir.join(name),
                format!("{name} component-secret {home}/x vps=203.0.113.10\n"),
            )
            .unwrap();
        }
        let manifest = Manifest::embedded().unwrap();
        let path = export_diagnostics(&layout, &manifest, &default_settings(), None).unwrap();
        let file = fs::File::open(&path).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        assert!(archive.by_name("system-report.json").is_ok());
        assert!(archive.by_name("diagnostics.json").is_err());
        for name in ["llg.log", "sing-box.log", "speederv2.log", "wireguard.log"] {
            let mut text = String::new();
            archive
                .by_name(&format!("logs/{name}"))
                .unwrap()
                .read_to_string(&mut text)
                .unwrap();
            assert!(!text.contains("component-secret"), "{name}: {text}");
            assert!(!text.contains(&home), "{name}: {text}");
            assert!(!text.contains("203.0.113.10"), "{name}: {text}");
        }
    }

    #[test]
    fn default_export_path_is_unique_and_under_home() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = crate::assets::Layout::new(tmp.path().join("home"));
        let first = default_export_path(&layout);
        assert_eq!(first.parent(), Some(layout.home.as_path()));
        fs::create_dir_all(first.parent().unwrap()).unwrap();
        fs::write(&first, b"existing").unwrap();
        let second = default_export_path(&layout);
        assert_ne!(first, second);
        assert!(second.is_file() == false);
    }

    #[test]
    fn export_to_explicit_destination() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = crate::assets::Layout::new(tmp.path().join("home"));
        let destination = tmp.path().join("nested/diagnostics.zip");
        let manifest = Manifest::embedded().unwrap();
        let path = export_diagnostics(
            &layout,
            &manifest,
            &default_settings(),
            Some(&destination),
        )
        .unwrap();
        assert_eq!(path, destination);
        assert!(destination.is_file());
    }
}
