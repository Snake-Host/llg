//! Pinned runtime dependency manifest.

use serde::Deserialize;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component as PathComponent, Path};
use std::time::Duration;

#[allow(dead_code)]
#[cfg(target_os = "linux")]
pub const REMOTE_MANIFEST_URL: &str =
    "https://github.com/snake-host/llg/releases/download/runtime/runtime-manifest.json";
#[cfg(target_os = "windows")]
pub const REMOTE_MANIFEST_URL: &str =
    "https://github.com/snake-host/llg/releases/download/runtime/runtime-manifest-windows.json";

const MAX_MANIFEST_BYTES: u64 = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArchiveKind {
    Zip,
    TarGz,
    Msi,
    Raw,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize)]
pub struct Component {
    pub version: String,
    pub urls: Vec<String>,
    pub sha256: String,
    pub archive: ArchiveKind,
    pub paths: Vec<String>,
    #[serde(default = "default_true")]
    pub required: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Manifest {
    pub schema: u32,
    pub components: BTreeMap<String, Component>,
}

fn is_safe_component(value: &str) -> bool {
    !value.is_empty()
        && value != "."
        && value != ".."
        && !value.starts_with('.')
        && !value.ends_with('.')
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '+'))
}

fn is_safe_relative_path(value: &str) -> bool {
    if value.trim().is_empty() {
        return false;
    }
    let path = Path::new(value);
    if path.is_absolute() {
        return false;
    }
    let mut saw_normal = false;
    for component in path.components() {
        match component {
            PathComponent::Normal(_) => saw_normal = true,
            _ => return false,
        }
    }
    saw_normal
}

fn validate(raw: Manifest) -> Result<Manifest, String> {
    if raw.schema != 1 {
        return Err(format!("unsupported manifest schema: {}", raw.schema));
    }
    if raw.components.is_empty() {
        return Err("manifest has no components".to_string());
    }
    for (name, component) in &raw.components {
        if !is_safe_component(name) {
            return Err(format!("manifest has an unsafe component name: {name:?}"));
        }
        if !is_safe_component(&component.version) {
            return Err(format!(
                "component {name} has an unsafe version: {:?}",
                component.version
            ));
        }
        match component.archive {
            ArchiveKind::Msi => {
                if !component.paths.is_empty() {
                    return Err(format!(
                        "component {name} is an installer and must have empty paths"
                    ));
                }
            }
            ArchiveKind::Raw => {
                if component.paths.len() != 1
                    || component
                        .paths
                        .iter()
                        .any(|path| !is_safe_relative_path(path))
                {
                    return Err(format!(
                        "component {name} raw component must have exactly one safe path"
                    ));
                }
            }
            ArchiveKind::Zip | ArchiveKind::TarGz => {
                if component.paths.is_empty()
                    || component
                        .paths
                        .iter()
                        .any(|path| !is_safe_relative_path(path))
                {
                    return Err(format!(
                        "component {name} has empty or unsafe paths"
                    ));
                }
            }
        }
        if !is_sha256(&component.sha256) {
            return Err(format!(
                "component {name} sha256 must be 64 hex characters"
            ));
        }
        if component.urls.is_empty() {
            return Err(format!("component {name} has no urls"));
        }
        for url in &component.urls {
            if !url.starts_with("https://") {
                return Err(format!(
                    "component {name} url must use https: {url}"
                ));
            }
        }
    }
    Ok(raw)
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64 && value.chars().all(|ch| ch.is_ascii_hexdigit())
}

fn parse_numeric_version(value: &str) -> Option<Vec<u64>> {
    let parts: Vec<&str> = value.split('.').collect();
    if parts.len() < 2 || parts.iter().any(|part| part.is_empty()) {
        return None;
    }
    parts
        .iter()
        .map(|part| {
            if !part.chars().all(|ch| ch.is_ascii_digit()) {
                None
            } else {
                part.parse::<u64>().ok()
            }
        })
        .collect()
}

pub fn version_in_test_line(remote: &str, tested: &str) -> bool {
    let Some(remote_parts) = parse_numeric_version(remote) else {
        return false;
    };
    let Some(tested_parts) = parse_numeric_version(tested) else {
        return false;
    };
    if remote_parts.len() != tested_parts.len() {
        return false;
    }
    if remote_parts[..remote_parts.len() - 1] != tested_parts[..tested_parts.len() - 1] {
        return false;
    }
    remote_parts >= tested_parts
}

pub fn compatible_remote_manifest_with_skipped(
    embedded: &Manifest,
    remote: &Manifest,
) -> (Manifest, Vec<String>) {
    let mut filtered = remote.clone();
    let mut skipped = Vec::new();
    filtered.components.retain(|name, component| {
        match embedded.components.get(name) {
            Some(tested) if version_in_test_line(&component.version, &tested.version) => true,
            Some(tested) => {
                skipped.push(format!(
                    "{name} {} (tested line {})",
                    component.version, tested.version
                ));
                false
            }
            None => {
                skipped.push(format!(
                    "{name} {} (not in embedded manifest)",
                    component.version
                ));
                false
            }
        }
    });
    (filtered, skipped)
}

pub fn compatible_remote_manifest(embedded: &Manifest, remote: &Manifest) -> Manifest {
    compatible_remote_manifest_with_skipped(embedded, remote).0
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Manifest, String> {
        let raw: Manifest =
            serde_json::from_str(text).map_err(|err| format!("invalid manifest JSON: {err}"))?;
        validate(raw)
    }

    fn merge_benchmark(mut runtime: Manifest, benchmark_text: &str) -> Result<Manifest, String> {
        let benchmark = Manifest::parse(benchmark_text)?;
        for (name, component) in benchmark.components {
            runtime.components.insert(name, component);
        }
        Ok(runtime)
    }

    pub fn embedded() -> Result<Manifest, String> {
        #[cfg(target_os = "linux")]
        {
            let runtime = Manifest::parse(include_str!("../manifests/runtime-manifest.json"))?;
            Manifest::merge_benchmark(runtime, include_str!("../manifests/benchmark-manifest.json"))
        }
        #[cfg(target_os = "windows")]
        {
            let runtime =
                Manifest::parse(include_str!("../manifests/runtime-manifest-windows.json"))?;
            Manifest::merge_benchmark(
                runtime,
                include_str!("../manifests/benchmark-manifest-windows.json"),
            )
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            Err("unsupported platform".to_string())
        }
    }

    pub fn fetch(url: &str) -> Result<Manifest, String> {
        if !url.starts_with("https://") {
            return Err(format!("manifest url must use https: {url}"));
        }
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(15)))
            .https_only(true)
            .build();
        let agent: ureq::Agent = config.into();
        let mut response = agent
            .get(url)
            .call()
            .map_err(|err| format!("failed to fetch manifest from {url}: {err}"))?;
        let mut reader = response
            .body_mut()
            .with_config()
            .limit(MAX_MANIFEST_BYTES)
            .reader();
        let mut text = String::new();
        reader
            .read_to_string(&mut text)
            .map_err(|err| format!("failed to read manifest response: {err}"))?;
        Manifest::parse(&text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &str = r#"{
        "schema": 1,
        "components": {
            "speederv2": {
                "version": "20261202.0",
                "urls": ["https://example.invalid/speederv2.tar.gz"],
                "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "archive": "targz",
                "paths": ["speederv2"]
            }
        }
    }"#;

    #[test]
    fn parse_accepts_valid_manifest() {
        let manifest = Manifest::parse(VALID).unwrap();
        assert_eq!(manifest.schema, 1);
        let component = manifest.components.get("speederv2").unwrap();
        assert_eq!(component.version, "20261202.0");
        assert_eq!(component.archive, ArchiveKind::TarGz);
        assert_eq!(component.paths, vec!["speederv2"]);
        assert_eq!(component.urls, vec!["https://example.invalid/speederv2.tar.gz"]);
    }

    #[test]
    fn parse_rejects_bad_schema() {
        let err = Manifest::parse(&VALID.replace("\"schema\": 1", "\"schema\": 2")).unwrap_err();
        assert!(err.to_lowercase().contains("schema"), "error was: {err}");
    }

    #[test]
    fn parse_rejects_bad_sha256() {
        let short = VALID.replace(
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        );
        let err = Manifest::parse(&short).unwrap_err();
        assert!(err.to_lowercase().contains("sha256"), "error was: {err}");

        let non_hex = VALID.replace(
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz",
        );
        let err = Manifest::parse(&non_hex).unwrap_err();
        assert!(err.to_lowercase().contains("sha256"), "error was: {err}");
    }

    #[test]
    fn parse_rejects_non_https_url() {
        let err = Manifest::parse(&VALID.replace(
            "https://example.invalid/speederv2.tar.gz",
            "http://example.invalid/speederv2.tar.gz",
        ))
        .unwrap_err();
        assert!(err.to_lowercase().contains("https"), "error was: {err}");
    }

    #[test]
    fn parse_rejects_empty_components() {
        let err = Manifest::parse(r#"{"schema": 1, "components": {}}"#).unwrap_err();
        assert!(err.to_lowercase().contains("components"), "error was: {err}");
    }

    #[test]
    fn parse_rejects_unsafe_component_names_versions_and_paths() {
        let bad_name = VALID.replace("\"speederv2\": {", "\"..\": {");
        assert!(Manifest::parse(&bad_name).is_err(), "unsafe component name accepted");
        let bad_version = VALID.replace("\"version\": \"20261202.0\"", "\"version\": \"../1.0\"");
        assert!(Manifest::parse(&bad_version).is_err(), "unsafe version accepted");
        let bad_path = VALID.replace("\"paths\": [\"speederv2\"]", "\"paths\": [\"../speederv2\"]");
        assert!(Manifest::parse(&bad_path).is_err(), "unsafe path accepted");
        let abs_path = VALID.replace("\"paths\": [\"speederv2\"]", "\"paths\": [\"/abs/speederv2\"]");
        assert!(Manifest::parse(&abs_path).is_err(), "absolute path accepted");
    }

    #[test]
    fn parse_rejects_invalid_json() {
        let err = Manifest::parse("<html>").unwrap_err();
        assert!(!err.is_empty());
    }

    #[test]
    fn embedded_manifest_omits_throne() {
        let manifest = Manifest::embedded().unwrap();
        assert!(!manifest.components.contains_key("throne"));
        let windows =
            Manifest::parse(include_str!("../manifests/runtime-manifest-windows.json")).unwrap();
        let mut keys: Vec<&str> = windows.components.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, vec!["sing-box", "speederv2", "wireguard"]);
    }

    #[test]
    fn embedded_manifest_parses() {
        let manifest = Manifest::embedded().unwrap();
        for name in ["speederv2", "sing-box", "iperf3"] {
            let component = manifest.components.get(name).unwrap_or_else(|| panic!("missing {name}"));
            assert!(!component.paths.is_empty(), "{name} has no paths");
            assert_eq!(component.sha256.len(), 64, "{name} sha256 length");
            assert!(
                component.sha256.chars().all(|ch| ch.is_ascii_hexdigit()),
                "{name} sha256 not hex"
            );
        }
    }

    #[test]
    fn parse_accepts_raw_single_file_component_and_rejects_bad_paths() {
        let raw = r#"{
            "schema": 1,
            "components": {
                "iperf3": {
                    "version": "3.22.2",
                    "urls": ["https://example.invalid/iperf3-amd64"],
                    "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                    "archive": "raw",
                    "paths": ["iperf3"],
                    "required": false
                }
            }
        }"#;
        let manifest = Manifest::parse(raw).unwrap();
        let component = &manifest.components["iperf3"];
        assert_eq!(component.archive, ArchiveKind::Raw);
        assert!(!component.required);
        assert_eq!(component.paths, vec!["iperf3"]);

        let empty = raw.replace("\"paths\": [\"iperf3\"]", "\"paths\": []");
        assert!(Manifest::parse(&empty).is_err(), "raw component accepted empty paths");
        let multiple = raw.replace(
            "\"paths\": [\"iperf3\"]",
            "\"paths\": [\"iperf3\", \"extra\"]",
        );
        assert!(Manifest::parse(&multiple).is_err(), "raw component accepted multiple paths");
    }

    #[test]
    fn embedded_manifest_includes_optional_iperf3_but_shared_runtime_manifests_stay_legacy() {
        let manifest = Manifest::embedded().unwrap();
        let iperf3 = manifest.components.get("iperf3").unwrap();
        assert_eq!(iperf3.version, "3.22.2");
        assert!(!iperf3.required);
        assert_eq!(iperf3.sha256.len(), 64);
        assert_eq!(manifest.components["speederv2"].required, true);

        let linux_shared = include_str!("../manifests/runtime-manifest.json");
        assert!(!linux_shared.contains("\"raw\""), "shared Linux manifest must stay legacy-parseable");
        let linux = Manifest::parse(linux_shared).unwrap();
        assert!(!linux.components.contains_key("iperf3"));
        assert!(linux.components["speederv2"].required);

        let windows_shared = include_str!("../manifests/runtime-manifest-windows.json");
        assert!(!windows_shared.contains("\"raw\""), "shared Windows manifest must stay legacy-parseable");
        let windows = Manifest::parse(windows_shared).unwrap();
        assert!(!windows.components.contains_key("iperf3"));
        assert!(windows.components["wireguard"].required);
    }

    #[test]
    fn fetch_rejects_non_https_url() {
        let err = Manifest::fetch("http://example.invalid/m.json").unwrap_err();
        assert!(err.to_lowercase().contains("https"), "error was: {err}");
    }
    #[test]
    fn parse_accepts_msi_component_with_empty_paths() {
        let msi = r#"{
            "schema": 1,
            "components": {
                "wireguard": {
                    "version": "1.1.1",
                    "urls": ["https://example.invalid/wireguard.msi"],
                    "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                    "archive": "msi",
                    "paths": []
                }
            }
        }"#;
        let manifest = Manifest::parse(msi).unwrap();
        assert_eq!(manifest.components["wireguard"].archive, ArchiveKind::Msi);
        assert!(manifest.components["wireguard"].paths.is_empty());
    }

    #[test]
    fn parse_rejects_empty_paths_for_archive_components() {
        let bad_zip = VALID.replace("\"paths\": [\"speederv2\"]", "\"paths\": []");
        assert!(Manifest::parse(&bad_zip).is_err());
        let bad_msi = VALID
            .replace("\"archive\": \"targz\"", "\"archive\": \"msi\"");
        assert!(Manifest::parse(&bad_msi).is_err());
    }

    #[test]
    fn windows_manifest_parses_on_all_hosts() {
        let manifest =
            Manifest::parse(include_str!("../manifests/runtime-manifest-windows.json")).unwrap();
        for name in ["speederv2", "sing-box", "wireguard"] {
            assert!(manifest.components.contains_key(name), "missing {name}");
        }
        assert_eq!(manifest.components["wireguard"].archive, ArchiveKind::Msi);
        assert!(manifest.components["wireguard"].paths.is_empty());
        assert_eq!(manifest.components["wireguard"].version, "1.1.1");
        assert_eq!(
            manifest.components["wireguard"].urls,
            vec!["https://download.wireguard.com/windows-client/wireguard-amd64-1.1.1.msi"]
        );
        assert_eq!(
            manifest.components["wireguard"].sha256,
            "7bfed60ad61b785c914b38b61555a975488e1d3ec472dbfb2fcdf498fca75242"
        );
        assert_eq!(manifest.components["speederv2"].version, "20261202.0");
        assert_eq!(manifest.components["speederv2"].paths, vec!["speederv2.exe"]);
        assert_eq!(
            manifest.components["speederv2"].sha256,
            "172b9cdf9bdd12184b0341a2df114a5ed14664f3488766ff41ab506b7cb30442"
        );
        assert_eq!(manifest.components["sing-box"].version, "1.14.11");
        assert_eq!(manifest.components["sing-box"].paths, vec!["sing-box.exe"]);
        assert_eq!(
            manifest.components["sing-box"].sha256,
            "8cccfc8e6c8f1fe5c52095f62140b86c0b507a94b94010db4281b7dec7c27405"
        );
        for (name, component) in &manifest.components {
            assert!(!component.sha256.is_empty(), "missing hash for {name}");
            assert!(component
                .urls
                .iter()
                .all(|url| url.starts_with("https://")));
        }
    }

    #[test]
    fn version_in_test_line_accepts_only_same_line_newer_or_embedded() {
        assert!(version_in_test_line("1.14.12", "1.14.11"));
        assert!(version_in_test_line("1.14.11", "1.14.11"));
        assert!(!version_in_test_line("1.15.0", "1.14.11"));
        assert!(!version_in_test_line("1.14.10", "1.14.11"));
        assert!(version_in_test_line("20261202.1", "20261202.0"));
        assert!(!version_in_test_line("20261203.0", "20261202.0"));
        assert!(!version_in_test_line("1.14.x", "1.14.11"));
        assert!(!version_in_test_line("", "1.14.11"));
    }

    #[test]
    fn compatible_remote_manifest_filters_incompatible_and_unknown_components() {
        let embedded = Manifest::parse(VALID).unwrap();
        let remote_text = VALID
            .replace("\"version\": \"20261202.0\"", "\"version\": \"20261202.1\"");
        let remote = Manifest::parse(&remote_text).unwrap();
        let filtered = compatible_remote_manifest(&embedded, &remote);
        assert_eq!(filtered.components["speederv2"].version, "20261202.1");
        assert!(!compatible_remote_manifest(&embedded, &embedded).components.is_empty());

        let incompatible = Manifest::parse(
            &VALID.replace("\"version\": \"20261202.0\"", "\"version\": \"20261203.0\""),
        )
        .unwrap();
        assert!(compatible_remote_manifest(&embedded, &incompatible)
            .components
            .is_empty());

        let mut extra = remote.clone();
        extra.components.insert(
            "other".to_string(),
            extra.components["speederv2"].clone(),
        );
        let filtered = compatible_remote_manifest(&embedded, &extra);
        assert!(!filtered.components.contains_key("other"));

        let (_, skipped) = compatible_remote_manifest_with_skipped(&embedded, &incompatible);
        assert_eq!(skipped.len(), 1);
        assert!(skipped[0].contains("speederv2"), "{skipped:?}");
        assert!(skipped[0].contains("20261203.0"), "{skipped:?}");
        assert!(skipped[0].contains("20261202.0"), "{skipped:?}");
        let (_, skipped_extra) = compatible_remote_manifest_with_skipped(&embedded, &extra);
        assert!(skipped_extra.iter().any(|line| line.contains("other")), "{skipped_extra:?}");
    }

}
