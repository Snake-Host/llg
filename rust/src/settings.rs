use crate::assets::Layout;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Tier {
    pub client: u8,
    pub server: u8,
}

impl Tier {
    pub const DEFAULT: Tier = Tier { client: 0, server: 1 };

    pub fn validate(&self) -> Result<(), String> {
        if self.client > 7 || self.server > 7 {
            return Err(format!(
                "tier out of range: C{} / S{} (expected C0..C7 / S0..S7)",
                self.client, self.server
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum AppMatch {
    ProgramName,
    ExactPath,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RoutedApp {
    pub name: String,
    pub match_kind: AppMatch,
    pub value: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Settings {
    pub schema: u32,
    pub tier: Tier,
    pub apps: Vec<RoutedApp>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppliedConfig {
    pub tier: Tier,
    pub apps: Vec<RoutedApp>,
}

impl AppliedConfig {
    pub fn from_settings(settings: &Settings) -> Self {
        Self {
            tier: settings.tier,
            apps: settings.apps.clone(),
        }
    }

    pub fn matches(&self, settings: &Settings) -> bool {
        self.tier == settings.tier && self.apps == settings.apps
    }

    pub fn apply_to(&self, settings: &mut Settings) {
        settings.tier = self.tier;
        settings.apps = self.apps.clone();
    }
}

pub fn default_settings() -> Settings {
    let (cs2, firefox) = if cfg!(windows) {
        ("cs2.exe", "firefox.exe")
    } else {
        ("cs2", "firefox")
    };
    Settings {
        schema: 1,
        tier: Tier::DEFAULT,
        apps: vec![
            RoutedApp {
                name: "CS2".to_string(),
                match_kind: AppMatch::ProgramName,
                value: cs2.to_string(),
            },
            RoutedApp {
                name: "Firefox".to_string(),
                match_kind: AppMatch::ProgramName,
                value: firefox.to_string(),
            },
        ],
    }
}

pub fn settings_path(layout: &Layout) -> PathBuf {
    layout.config_dir.join("llg-settings.json")
}

pub fn validate_settings(settings: &Settings) -> Result<(), String> {
    if settings.schema != 1 {
        return Err(format!(
            "unsupported settings schema {} (expected 1)",
            settings.schema
        ));
    }
    settings.tier.validate()?;
    let mut seen = HashSet::new();
    for app in &settings.apps {
        if app.name.trim().is_empty() {
            return Err("application name cannot be empty".to_string());
        }
        if app.value.trim().is_empty() {
            return Err(format!("application '{}' match value cannot be empty", app.name));
        }
        let key = (app.match_kind, app.value.trim().to_string());
        if !seen.insert(key) {
            return Err(format!(
                "duplicate application rule: {} '{}'",
                app.name,
                app.value.trim()
            ));
        }
    }
    Ok(())
}

fn normalized(settings: &Settings) -> Settings {
    let mut copy = settings.clone();
    for app in &mut copy.apps {
        app.name = app.name.trim().to_string();
        app.value = app.value.trim().to_string();
    }
    copy
}

pub fn load_settings(layout: &Layout) -> Result<Settings, String> {
    let path = settings_path(layout);
    if !path.is_file() {
        return Ok(default_settings());
    }
    let text = fs::read_to_string(&path)
        .map_err(|err| format!("cannot read settings {}: {}", path.display(), err))?;
    let settings: Settings = serde_json::from_str(&text)
        .map_err(|err| format!("invalid settings {}: {}", path.display(), err))?;
    validate_settings(&settings)
        .map_err(|err| format!("invalid settings {}: {}", path.display(), err))?;
    Ok(settings)
}

pub fn save_settings(layout: &Layout, settings: &Settings) -> Result<(), String> {
    let settings = normalized(settings);
    validate_settings(&settings)?;
    fs::create_dir_all(&layout.config_dir).map_err(|err| {
        format!(
            "failed to create {}: {}",
            layout.config_dir.display(),
            err
        )
    })?;
    let path = settings_path(layout);
    let mut text = serde_json::to_string_pretty(&settings)
        .map_err(|err| format!("failed to serialize settings: {err}"))?;
    text.push('\n');
    let tmp = layout
        .config_dir
        .join(format!(".llg-settings.json.tmp-{}", std::process::id()));
    let _ = fs::remove_file(&tmp);
    let result = (|| -> Result<(), String> {
        let mut file = fs::File::create(&tmp)
            .map_err(|err| format!("failed to create {}: {}", tmp.display(), err))?;
        file.write_all(text.as_bytes())
            .map_err(|err| format!("failed to write {}: {}", tmp.display(), err))?;
        file.sync_all()
            .map_err(|err| format!("failed to sync {}: {}", tmp.display(), err))?;
        drop(file);
        crate::assets::set_file_mode(&tmp, false, false)
            .map_err(|err| format!("failed to set permissions on {}: {}", tmp.display(), err))?;
        fs::rename(&tmp, &path)
            .map_err(|err| format!("failed to install {}: {}", path.display(), err))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_settings_uses_platform_app_names() {
        let settings = default_settings();
        assert_eq!(settings.schema, 1);
        assert_eq!(settings.tier, Tier::DEFAULT);
        assert_eq!(settings.apps.len(), 2);
        assert_eq!(settings.apps[0].name, "CS2");
        assert_eq!(settings.apps[0].match_kind, AppMatch::ProgramName);
        assert_eq!(settings.apps[1].name, "Firefox");
        assert_eq!(settings.apps[1].match_kind, AppMatch::ProgramName);
        #[cfg(windows)]
        {
            assert_eq!(settings.apps[0].value, "cs2.exe");
            assert_eq!(settings.apps[1].value, "firefox.exe");
        }
        #[cfg(not(windows))]
        {
            assert_eq!(settings.apps[0].value, "cs2");
            assert_eq!(settings.apps[1].value, "firefox");
        }
    }

    #[test]
    fn settings_round_trip_and_atomic_save() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = crate::assets::Layout::new(tmp.path().join("home"));
        assert_eq!(load_settings(&layout).unwrap(), default_settings());

        let mut settings = default_settings();
        settings.tier = Tier { client: 3, server: 5 };
        settings.apps.push(RoutedApp {
            name: "RustDesk".to_string(),
            match_kind: AppMatch::ExactPath,
            value: "C:\\Program Files\\RustDesk\\RustDesk.exe".to_string(),
        });
        save_settings(&layout, &settings).unwrap();
        assert_eq!(load_settings(&layout).unwrap(), settings);
        let path = settings_path(&layout);
        assert!(path.is_file());
        let leftovers: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o644);
        }

        std::fs::write(&path, "{not json").unwrap();
        let err = load_settings(&layout).unwrap_err();
        assert!(err.contains(&path.display().to_string()), "error was: {err}");
    }

    #[test]
    fn settings_validation_rejects_bad_schema_tier_empty_duplicate() {
        let mut settings = default_settings();
        settings.schema = 2;
        assert!(validate_settings(&settings).unwrap_err().contains("schema"));
        settings.schema = 1;
        settings.tier.client = 8;
        let err = validate_settings(&settings).unwrap_err();
        assert!(err.contains("S0..S7"), "error was: {err}");
        settings.tier = Tier::DEFAULT;
        settings.apps[0].name = "   ".to_string();
        assert!(validate_settings(&settings).unwrap_err().contains("name"));
        settings.apps[0].name = "CS2".to_string();
        settings.apps[0].value = " ".to_string();
        assert!(validate_settings(&settings).unwrap_err().contains("value"));
        settings.apps[0].value = "cs2".to_string();
        settings.apps.push(settings.apps[0].clone());
        assert!(validate_settings(&settings).unwrap_err().contains("duplicate"));
    }

    #[test]
    fn applied_config_matches_and_applies_tier_and_apps_only() {
        let mut settings = default_settings();
        settings.tier = Tier { client: 3, server: 5 };
        settings.apps.push(RoutedApp {
            name: "RustDesk".to_string(),
            match_kind: AppMatch::ExactPath,
            value: "/opt/rustdesk".to_string(),
        });
        let applied = AppliedConfig::from_settings(&settings);
        assert!(applied.matches(&settings));
        let mut changed = settings.clone();
        changed.tier = Tier { client: 1, server: 1 };
        assert!(!applied.matches(&changed));
        changed = settings.clone();
        changed.apps.pop();
        assert!(!applied.matches(&changed));
        changed.schema = 99;
        changed.tier = Tier::DEFAULT;
        changed.apps.clear();
        applied.apply_to(&mut changed);
        assert_eq!(changed.schema, 99);
        assert_eq!(changed.tier, settings.tier);
        assert_eq!(changed.apps, settings.apps);
    }
}
