use crate::settings::{AppMatch, RoutedApp, Settings};
use serde::Deserialize;
use std::collections::HashSet;
use std::sync::OnceLock;

const BUILTIN_PRESETS: &str = include_str!("../assets/app-presets.json");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresetMerge {
    pub added: usize,
    pub skipped: usize,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct AppPreset {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub platforms: Vec<String>,
    pub apps: Vec<RoutedApp>,
}

#[derive(Deserialize)]
struct PresetCatalogFile {
    schema: u32,
    presets: Vec<AppPreset>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresetCatalog {
    presets: Vec<AppPreset>,
}

impl PresetCatalog {
    pub fn parse(text: &str) -> Result<Self, String> {
        let file: PresetCatalogFile = serde_json::from_str(text)
            .map_err(|err| format!("invalid app preset catalog: {err}"))?;
        if file.schema != 1 {
            return Err(format!(
                "unsupported app preset catalog schema {} (expected 1)",
                file.schema
            ));
        }
        let mut seen_ids = HashSet::new();
        for preset in &file.presets {
            let id = preset.id.trim();
            if id.is_empty() {
                return Err("app preset id cannot be empty".to_string());
            }
            if !seen_ids.insert(id.to_string()) {
                return Err(format!("duplicate app preset id: '{id}'"));
            }
            if preset.name.trim().is_empty() {
                return Err(format!("app preset '{id}' name cannot be empty"));
            }
            for platform in &preset.platforms {
                if !matches!(platform.as_str(), "windows" | "linux") {
                    return Err(format!(
                        "app preset '{id}' has unsupported platform '{platform}'"
                    ));
                }
            }
            if preset.apps.is_empty() {
                return Err(format!(
                    "app preset '{id}' must contain at least one application"
                ));
            }
            let mut seen_apps = HashSet::new();
            for app in &preset.apps {
                if app.name.trim().is_empty() {
                    return Err(format!(
                        "app preset '{id}' application name cannot be empty"
                    ));
                }
                if app.value.trim().is_empty() {
                    return Err(format!(
                        "app preset '{id}' application '{}' match value cannot be empty",
                        app.name
                    ));
                }
                let key = (app.match_kind, app.value.trim().to_string());
                if !seen_apps.insert(key) {
                    return Err(format!(
                        "app preset '{id}' has duplicate application rule: {} '{}'",
                        app.name,
                        app.value.trim()
                    ));
                }
            }
        }
        Ok(Self {
            presets: file.presets,
        })
    }

    pub fn presets(&self) -> &[AppPreset] {
        &self.presets
    }

    pub fn available_for(&self, os: &str) -> Vec<&AppPreset> {
        self.presets()
            .iter()
            .filter(|preset| {
                preset.platforms.is_empty() || preset.platforms.iter().any(|platform| platform == os)
            })
            .collect()
    }

    pub fn find(&self, id: &str) -> Option<&AppPreset> {
        self.presets.iter().find(|preset| preset.id == id)
    }
}

pub fn builtin_catalog() -> &'static PresetCatalog {
    static CATALOG: OnceLock<PresetCatalog> = OnceLock::new();
    CATALOG.get_or_init(|| PresetCatalog::parse(BUILTIN_PRESETS).expect("invalid embedded app presets"))
}

fn existing_app_keys(apps: &[RoutedApp]) -> HashSet<(AppMatch, String)> {
    apps.iter()
        .map(|app| (app.match_kind, app.value.trim().to_string()))
        .collect()
}

pub fn preview_preset(preset: &AppPreset, apps: &[RoutedApp]) -> PresetMerge {
    let mut existing = existing_app_keys(apps);
    let mut added = 0;
    let mut skipped = 0;
    for app in &preset.apps {
        let key = (app.match_kind, app.value.trim().to_string());
        if existing.contains(&key) {
            skipped += 1;
        } else {
            existing.insert(key);
            added += 1;
        }
    }
    PresetMerge { added, skipped }
}

pub fn merge_preset(settings: &mut Settings, preset: &AppPreset) -> PresetMerge {
    let mut existing = existing_app_keys(&settings.apps);
    let mut added = 0;
    let mut skipped = 0;
    for app in &preset.apps {
        let key = (app.match_kind, app.value.trim().to_string());
        if existing.contains(&key) {
            skipped += 1;
        } else {
            existing.insert(key);
            settings.apps.push(app.clone());
            added += 1;
        }
    }
    PresetMerge { added, skipped }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_catalog_contains_tarkov_preset_with_all_components() {
        let catalog = PresetCatalog::parse(include_str!("../assets/app-presets.json")).unwrap();
        let preset = catalog.find("escape-from-tarkov").unwrap();
        assert_eq!(preset.name, "Escape from Tarkov");
        assert!(!catalog.available_for("windows").is_empty());
        assert!(!catalog
            .available_for("windows")
            .iter()
            .any(|p| p.id != "escape-from-tarkov"));
        assert!(catalog.available_for("linux").is_empty());
        assert_eq!(
            preset.apps,
            vec![
                RoutedApp {
                    name: "BEService.exe".into(),
                    match_kind: AppMatch::ProgramName,
                    value: "BEService.exe".into()
                },
                RoutedApp {
                    name: "BsgLauncher.exe".into(),
                    match_kind: AppMatch::ProgramName,
                    value: "BsgLauncher.exe".into()
                },
                RoutedApp {
                    name: "EscapeFromTarkov.exe".into(),
                    match_kind: AppMatch::ProgramName,
                    value: "EscapeFromTarkov.exe".into()
                },
                RoutedApp {
                    name: "EscapeFromTarkov_BE.exe".into(),
                    match_kind: AppMatch::ProgramName,
                    value: "EscapeFromTarkov_BE.exe".into()
                },
                RoutedApp {
                    name: "Vuplex WebView.vuplex".into(),
                    match_kind: AppMatch::ProgramName,
                    value: "Vuplex WebView.vuplex".into()
                },
                RoutedApp {
                    name: "powershell.exe".into(),
                    match_kind: AppMatch::ProgramName,
                    value: "powershell.exe".into()
                },
            ]
        );
        assert_eq!(
            builtin_catalog()
                .find("escape-from-tarkov")
                .unwrap()
                .name,
            "Escape from Tarkov"
        );
    }

    #[test]
    fn catalog_parse_rejects_bad_schema_duplicate_ids_and_invalid_apps() {
        let bad_catalogs = [
            r#"{"schema":2,"presets":[{"id":"x","name":"X","apps":[{"name":"a.exe","match_kind":"program_name","value":"a.exe"}]}]}"#,
            r#"{"schema":1,"presets":[{"id":"x","name":"X","apps":[{"name":"a.exe","match_kind":"program_name","value":"a.exe"}]},{"id":"x","name":"Y","apps":[{"name":"b.exe","match_kind":"program_name","value":"b.exe"}]}]}"#,
            r#"{"schema":1,"presets":[{"id":"x","name":"X","platforms":["macos"],"apps":[{"name":"a.exe","match_kind":"program_name","value":"a.exe"}]}]}"#,
            r#"{"schema":1,"presets":[{"id":"x","name":"  ","apps":[{"name":"a.exe","match_kind":"program_name","value":"a.exe"}]}]}"#,
            r#"{"schema":1,"presets":[{"id":"x","name":"X","apps":[{"name":"a.exe","match_kind":"program_name","value":"  "}]}]}"#,
            r#"{"schema":1,"presets":[{"id":"x","name":"X","apps":[{"name":"a.exe","match_kind":"program_name","value":"a.exe"},{"name":"A","match_kind":"program_name","value":" a.exe "}]}]}"#,
        ];
        for json in bad_catalogs {
            assert!(
                PresetCatalog::parse(json).is_err(),
                "expected invalid catalog: {json}"
            );
        }
    }

    #[test]
    fn merge_preset_skips_existing_preserves_order_and_is_idempotent() {
        let preset = builtin_catalog().find("escape-from-tarkov").unwrap();
        let mut settings = Settings {
            schema: 1,
            tier: crate::settings::Tier::DEFAULT,
            apps: vec![
                RoutedApp {
                    name: "Custom".into(),
                    match_kind: AppMatch::ProgramName,
                    value: "custom.exe".into(),
                },
                RoutedApp {
                    name: "EscapeFromTarkov.exe".into(),
                    match_kind: AppMatch::ProgramName,
                    value: "EscapeFromTarkov.exe".into(),
                },
            ],
        };
        let first = merge_preset(&mut settings, preset);
        assert_eq!(first, PresetMerge { added: 5, skipped: 1 });
        assert_eq!(settings.apps[0].value, "custom.exe");
        assert_eq!(settings.apps[1].value, "EscapeFromTarkov.exe");
        assert_eq!(
            settings
                .apps
                .iter()
                .filter(|a| a.value == "EscapeFromTarkov.exe")
                .count(),
            1
        );
        let before = settings.apps.clone();
        let second = merge_preset(&mut settings, preset);
        assert_eq!(second, PresetMerge { added: 0, skipped: 6 });
        assert_eq!(settings.apps, before);
        assert_eq!(preview_preset(preset, &settings.apps), second);
    }
}
