//! Pure Windows process/path/network helpers.

use crate::platform::RunningProcess;
use std::path::Path;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WinProcessInfo {
    pub pid: u32,
    pub parent_pid: u32,
    pub name: String,
    pub path: Option<String>,
    pub command_line: Option<String>,
}

pub fn normalize_win_path(path: &str) -> String {
    let cleaned = path
        .trim()
        .trim_matches('"')
        .replace('/', "\\")
        .to_ascii_lowercase();
    let trimmed = cleaned.trim_end_matches('\\').to_string();
    if trimmed.is_empty() {
        cleaned
    } else {
        trimmed
    }
}

pub fn collect_running_processes(
    processes: &[WinProcessInfo],
    system_root: &Path,
) -> Vec<RunningProcess> {
    let root = normalize_win_path(&system_root.to_string_lossy());
    let root_prefix = if root.ends_with('\\') {
        root.clone()
    } else {
        format!("{root}\\")
    };
    let powershell_prefixes = [
        format!("{root_prefix}system32\\windowspowershell\\"),
        format!("{root_prefix}syswow64\\windowspowershell\\"),
    ];
    let mut seen = std::collections::HashSet::new();
    let mut result = Vec::new();
    for process in processes {
        let Some(path) = &process.path else {
            continue;
        };
        if process.name.trim().is_empty() || path.trim().is_empty() {
            continue;
        }
        let normalized = normalize_win_path(path);
        let under_system_root = normalized.starts_with(&root_prefix) || normalized == root;
        let windows_powershell = powershell_prefixes
            .iter()
            .any(|prefix| normalized.starts_with(prefix));
        if under_system_root && !windows_powershell {
            continue;
        }
        let key = (process.name.to_ascii_lowercase(), normalized);
        if seen.insert(key) {
            result.push(RunningProcess {
                name: process.name.clone(),
                path: path.clone(),
            });
        }
    }
    result.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| {
                a.path
                    .to_ascii_lowercase()
                    .cmp(&b.path.to_ascii_lowercase())
            })
            .then_with(|| a.path.cmp(&b.path))
    });
    result
}

pub fn app_name_from_path(path: &Path) -> Option<String> {
    let text = path.to_string_lossy();
    let trimmed = text.trim().trim_end_matches(['/', '\\']);
    if trimmed.is_empty() || trimmed.ends_with(':') {
        return None;
    }
    let name = trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

pub fn strip_windows_verbatim_prefix(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        path.to_string()
    }
}

pub fn validate_lan_ipv4(candidate: &str) -> Result<String, String> {
    let trimmed = candidate.trim();
    let addr: std::net::Ipv4Addr = trimmed
        .parse()
        .map_err(|_| format!("detected an invalid LAN IPv4 address: '{trimmed}'."))?;
    if addr.is_loopback() || addr.is_unspecified() {
        return Err(format!(
            "could not detect this PC's LAN IPv4 address (got {trimmed})."
        ));
    }
    Ok(trimmed.to_string())
}

pub fn wireguard_manager_registry_target() -> (&'static str, &'static str, u32) {
    (r"SYSTEM\CurrentControlSet\Services\WireGuardManager", "Start", 0)
}

pub const NET_FW_POLICY2_CLSID_U128: u128 = 0xe2b3c97f_6ae1_41ac_817a_f6f92166d7dd;
pub const NET_FW_RULE_CLSID_U128: u128 = 0x2c5bc43e_3369_4c33_ab0c_be9469677af4;

fn windows_release_prefix(build: u32) -> Option<&'static str> {
    if build == 0 {
        None
    } else if build >= 22000 {
        Some("Windows 11")
    } else {
        Some("Windows 10")
    }
}

fn windows_edition_from_id(edition_id: &str) -> String {
    let trimmed = edition_id.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "core" | "corecountryspecific" | "coresinglelanguage" => "Home".to_string(),
        "professional" | "professionaln" | "professionaleducation" => "Pro".to_string(),
        "education" | "educationn" | "educationcountryspecific" => "Education".to_string(),
        "enterprise" | "enterprisen" | "enterpriseeducation" => "Enterprise".to_string(),
        "iotenterprise" => "IoT Enterprise".to_string(),
        "" => String::new(),
        _ => trimmed.to_string(),
    }
}

pub fn format_windows_distro(product_name: &str, edition_id: &str, build: u32) -> String {
    let product = product_name.trim();
    for prefix in ["Windows 11", "Windows 10"] {
        if let Some(rest) = product.strip_prefix(prefix) {
            let rest = rest.trim();
            let Some(release) = windows_release_prefix(build) else {
                return product.to_string();
            };
            if !rest.is_empty() {
                return format!("{release} {rest}");
            }
            return release.to_string();
        }
    }
    if !product.is_empty() {
        return product.to_string();
    }
    let edition = windows_edition_from_id(edition_id);
    match windows_release_prefix(build) {
        Some(release) if edition.is_empty() => release.to_string(),
        Some(release) => format!("{release} {edition}"),
        None if edition.is_empty() => "Windows".to_string(),
        None => format!("Windows {edition}"),
    }
}

pub fn format_windows_build(current_build: &str, ubr: Option<u32>) -> String {
    let build = current_build.trim();
    if build.is_empty() {
        return "unknown".to_string();
    }
    match ubr {
        Some(ubr) if !build.contains('.') => format!("{build}.{ubr}"),
        _ => build.to_string(),
    }
}

pub fn format_windows_kernel(major: u32, minor: u32, build: &str, ubr: Option<u32>) -> String {
    let build = build.trim();
    if build.is_empty() {
        return "unknown".to_string();
    }
    let base = format!("{major}.{minor}.{build}");
    match ubr {
        Some(ubr) if !build.contains('.') => format!("{base}.{ubr}"),
        _ => base,
    }
}

fn tokenize_windows_command_line(command: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut has_token = false;
    for ch in command.chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                has_token = true;
            }
            ' ' | '\t' if !in_quotes => {
                if has_token {
                    tokens.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            _ => {
                current.push(ch);
                has_token = true;
            }
        }
    }
    if has_token {
        tokens.push(current);
    }
    tokens
}

pub fn service_command_matches_config(registered_binary_path: &str, config_path: &Path) -> bool {
    let desired = normalize_win_path(&config_path.to_string_lossy());
    if desired.is_empty() {
        return false;
    }
    tokenize_windows_command_line(registered_binary_path)
        .into_iter()
        .any(|token| normalize_win_path(&token) == desired)
}

pub fn retry_with_timeout<T>(
    timeout: Duration,
    interval: Duration,
    mut attempt: impl FnMut() -> Result<T, String>,
) -> Result<T, String> {
    let deadline = Instant::now() + timeout;
    loop {
        match attempt() {
            Ok(value) => return Ok(value),
            Err(err) => {
                if Instant::now() >= deadline {
                    return Err(err);
                }
                std::thread::sleep(interval);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collect_running_processes_filters_dedupes_and_sorts() {
        let system_root = Path::new(r"C:\Windows");
        let processes = vec![
            WinProcessInfo {
                pid: 1,
                parent_pid: 0,
                name: "Zeta.exe".to_string(),
                path: Some(r"C:\Program Files\Zeta\Zeta.exe".to_string()),
                command_line: None,
            },
            WinProcessInfo {
                pid: 2,
                parent_pid: 0,
                name: "alpha.exe".to_string(),
                path: Some(r"C:\Program Files\Alpha\alpha.exe".to_string()),
                command_line: None,
            },
            WinProcessInfo {
                pid: 3,
                parent_pid: 0,
                name: "ALPHA.EXE".to_string(),
                path: Some(r"c:/program files/alpha/ALPHA.EXE".to_string()),
                command_line: None,
            },
            WinProcessInfo {
                pid: 4,
                parent_pid: 0,
                name: "svchost.exe".to_string(),
                path: Some(r"C:\Windows\System32\svchost.exe".to_string()),
                command_line: None,
            },
            WinProcessInfo {
                pid: 5,
                parent_pid: 0,
                name: "nopath.exe".to_string(),
                path: None,
                command_line: None,
            },
            WinProcessInfo {
                pid: 6,
                parent_pid: 0,
                name: "beta.exe".to_string(),
                path: Some(r"C:\Users\u\Beta\beta.exe".to_string()),
                command_line: None,
            },
        ];
        assert_eq!(
            collect_running_processes(&processes, system_root),
            vec![
                RunningProcess {
                    name: "alpha.exe".to_string(),
                    path: r"C:\Program Files\Alpha\alpha.exe".to_string(),
                },
                RunningProcess {
                    name: "beta.exe".to_string(),
                    path: r"C:\Users\u\Beta\beta.exe".to_string(),
                },
                RunningProcess {
                    name: "Zeta.exe".to_string(),
                    path: r"C:\Program Files\Zeta\Zeta.exe".to_string(),
                },
            ]
        );
    }

    #[test]
    fn collect_running_processes_includes_windows_powershell_from_system_root() {
        let system_root = Path::new(r"C:\Windows");
        let processes = vec![
            WinProcessInfo {
                pid: 1,
                parent_pid: 0,
                name: "powershell.exe".to_string(),
                path: Some(
                    r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe".to_string(),
                ),
                command_line: None,
            },
            WinProcessInfo {
                pid: 2,
                parent_pid: 0,
                name: "svchost.exe".to_string(),
                path: Some(r"C:\Windows\System32\svchost.exe".to_string()),
                command_line: None,
            },
            WinProcessInfo {
                pid: 3,
                parent_pid: 0,
                name: "powershell.exe".to_string(),
                path: Some(
                    r"C:\Windows\SysWOW64\WindowsPowerShell\v1.0\powershell.exe".to_string(),
                ),
                command_line: None,
            },
        ];
        assert_eq!(
            collect_running_processes(&processes, system_root),
            vec![
                RunningProcess {
                    name: "powershell.exe".to_string(),
                    path: r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"
                        .to_string(),
                },
                RunningProcess {
                    name: "powershell.exe".to_string(),
                    path: r"C:\Windows\SysWOW64\WindowsPowerShell\v1.0\powershell.exe"
                        .to_string(),
                },
            ]
        );
    }

    #[test]
    fn path_normalization_and_app_name() {
        assert_eq!(
            normalize_win_path(r#""C:\Program Files\Example App\""#),
            r"c:\program files\example app"
        );
        assert_eq!(
            normalize_win_path("C:/Program Files/Example App"),
            r"c:\program files\example app"
        );
        assert_eq!(
            app_name_from_path(Path::new(r"C:\Program Files\Firefox\firefox.exe")),
            Some("firefox.exe".to_string())
        );
        assert_eq!(app_name_from_path(Path::new("C:\\")), None);
    }

    #[test]
    fn windows_distro_and_build_formatting() {
        assert_eq!(
            format_windows_distro("Windows 10 Pro", "Professional", 26100),
            "Windows 11 Pro"
        );
        assert_eq!(
            format_windows_distro("Windows 10 Pro", "Professional", 19045),
            "Windows 10 Pro"
        );
        assert_eq!(
            format_windows_distro("", "Professional", 26100),
            "Windows 11 Pro"
        );
        assert_eq!(
            format_windows_distro("", "Core", 26100),
            "Windows 11 Home"
        );
        assert_eq!(format_windows_distro("", "", 26100), "Windows 11");
        assert_eq!(format_windows_distro("", "", 0), "Windows");
        assert_eq!(
            format_windows_distro("", "Professional", 0),
            "Windows Pro"
        );
        assert_eq!(
            format_windows_build("26100", Some(4652)),
            "26100.4652"
        );
        assert_eq!(format_windows_build("26100", None), "26100");
        assert_eq!(format_windows_build("", None), "unknown");
        assert_eq!(
            format_windows_kernel(10, 0, "26100", Some(4652)),
            "10.0.26100.4652"
        );
        assert_eq!(
            format_windows_kernel(10, 0, "26100", None),
            "10.0.26100"
        );
        assert_eq!(format_windows_kernel(10, 0, "", Some(1)), "unknown");
    }

    #[test]
    fn wireguard_manager_registry_target_disables_management_ui() {
        assert_eq!(
            wireguard_manager_registry_target(),
            (r"SYSTEM\CurrentControlSet\Services\WireGuardManager", "Start", 0)
        );
    }

    #[test]
    fn firewall_com_clsid_constants_match_windows_registry() {
        assert_eq!(NET_FW_POLICY2_CLSID_U128, 0xe2b3c97f_6ae1_41ac_817a_f6f92166d7dd);
        assert_eq!(NET_FW_RULE_CLSID_U128, 0x2c5bc43e_3369_4c33_ab0c_be9469677af4);
    }

    #[test]
    fn service_command_matches_only_exact_config_path() {
        let conf = Path::new(r"C:\Users\Alice\AppData\Local\LLG\client\windows\llg-wg.conf");
        assert!(service_command_matches_config(
            r#""C:\Program Files\WireGuard\wireguard.exe" /service "C:\Users\Alice\AppData\Local\LLG\client\windows\llg-wg.conf""#,
            conf
        ));
        assert!(service_command_matches_config(
            r"C:\Program Files\WireGuard\wireguard.exe /service c:/users/alice/appdata/local/llg/client/windows/llg-wg.conf",
            conf
        ));
        assert!(!service_command_matches_config(
            r#""C:\Program Files\WireGuard\wireguard.exe" /service "C:\Users\Bob\AppData\Local\LLG\client\windows\llg-wg.conf""#,
            conf
        ));
        assert!(!service_command_matches_config(
            r#""C:\Program Files\WireGuard\wireguard.exe" /service "C:\Users\Alice\AppData\Local\LLG\client\windows\llg-wg.conf.bak""#,
            conf
        ));
        assert!(!service_command_matches_config("", conf));
    }

    #[test]
    fn retry_with_timeout_is_bounded_and_returns_last_error() {
        let attempts = std::cell::Cell::new(0);
        let value = retry_with_timeout::<u32>(
            Duration::from_millis(200),
            Duration::from_millis(5),
            || {
                let next = attempts.get() + 1;
                attempts.set(next);
                if next >= 3 {
                    Ok(next)
                } else {
                    Err("not ready".to_string())
                }
            },
        )
        .unwrap();
        assert_eq!(value, 3);
        let err = retry_with_timeout::<()>(
            Duration::from_millis(30),
            Duration::from_millis(5),
            || Err("still not ready".to_string()),
        )
        .unwrap_err();
        assert_eq!(err, "still not ready");
    }

    #[test]
    fn verbatim_and_lan_ipv4_helpers() {
        assert_eq!(
            strip_windows_verbatim_prefix(r"\\?\C:\Program Files\app.exe"),
            r"C:\Program Files\app.exe"
        );
        assert_eq!(
            strip_windows_verbatim_prefix(r"\\?\UNC\server\share\app.exe"),
            r"\\server\share\app.exe"
        );
        assert_eq!(validate_lan_ipv4(" 192.168.10.25 ").unwrap(), "192.168.10.25");
        assert!(validate_lan_ipv4("127.0.0.1").is_err());
        assert!(validate_lan_ipv4("not-an-ip").is_err());
        assert!(validate_lan_ipv4("192.168.1.999").is_err());
    }
}
