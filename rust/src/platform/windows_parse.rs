//! Pure parsing/selection helpers for Windows process data.

use crate::platform::RunningProcess;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WinProcessInfo {
    pub pid: u32,
    pub parent_pid: u32,
    pub name: String,
    pub path: Option<String>,
    pub command_line: Option<String>,
}

pub const POWERSHELL_UTF8_PRELUDE: &str =
    "[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false); $OutputEncoding = [Console]::OutputEncoding; ";

pub fn wrap_powershell_script(script: &str) -> String {
    format!("{POWERSHELL_UTF8_PRELUDE}{script}")
}

pub fn decode_powershell_stdout(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    String::from_utf8_lossy(bytes).trim().to_string()
}

fn field<'a>(object: &'a serde_json::Map<String, serde_json::Value>, key: &str) -> Option<&'a serde_json::Value> {
    object
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(key))
        .map(|(_, value)| value)
}

fn string_field(value: Option<&serde_json::Value>) -> Option<String> {
    match value {
        Some(serde_json::Value::String(text)) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        _ => None,
    }
}

fn u32_field(value: Option<&serde_json::Value>) -> Option<u32> {
    value
        .and_then(|value| value.as_u64())
        .and_then(|value| u32::try_from(value).ok())
}

pub fn parse_cim_processes(json: &str) -> Result<Vec<WinProcessInfo>, String> {
    if json.trim().is_empty() {
        return Ok(Vec::new());
    }
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|err| format!("invalid process JSON: {err}"))?;
    let items: Vec<&serde_json::Value> = match &value {
        serde_json::Value::Array(items) => items.iter().collect(),
        serde_json::Value::Object(_) => vec![&value],
        serde_json::Value::Null => Vec::new(),
        _ => return Err("process JSON must be an object or array".to_string()),
    };
    let mut processes = Vec::new();
    for item in items {
        let Some(object) = item.as_object() else {
            continue;
        };
        let Some(pid) = u32_field(field(object, "ProcessId")) else {
            continue;
        };
        let Some(name) = string_field(field(object, "Name")) else {
            continue;
        };
        let parent_pid = u32_field(field(object, "ParentProcessId")).unwrap_or(0);
        let path = string_field(field(object, "ExecutablePath"));
        let command_line = string_field(field(object, "CommandLine"));
        processes.push(WinProcessInfo {
            pid,
            parent_pid,
            name,
            path,
            command_line,
        });
    }
    Ok(processes)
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

pub fn split_windows_command_line(command_line: &str) -> Vec<String> {
    let chars: Vec<char> = command_line.chars().collect();
    let mut args = Vec::new();
    let mut current = String::new();
    let mut has_token = false;
    let mut in_quotes = false;
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if ch == '\\' {
            let mut count = 0;
            while index < chars.len() && chars[index] == '\\' {
                count += 1;
                index += 1;
            }
            if index < chars.len() && chars[index] == '"' {
                current.extend(std::iter::repeat('\\').take(count / 2));
                if count % 2 == 1 {
                    current.push('"');
                } else {
                    in_quotes = !in_quotes;
                }
                index += 1;
            } else {
                current.extend(std::iter::repeat('\\').take(count));
            }
            has_token = true;
            continue;
        }
        if ch == '"' {
            in_quotes = !in_quotes;
            has_token = true;
            index += 1;
            continue;
        }
        if ch.is_whitespace() && !in_quotes {
            if has_token {
                args.push(std::mem::take(&mut current));
                has_token = false;
            }
            index += 1;
            continue;
        }
        current.push(ch);
        has_token = true;
        index += 1;
    }
    if has_token {
        args.push(current);
    }
    args
}

pub fn extract_appdata_arg(command_line: &str) -> Option<String> {
    let args = split_windows_command_line(command_line);
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        let lowered = arg.to_ascii_lowercase();
        if lowered == "-appdata" || lowered == "--appdata" {
            return args.get(index + 1).cloned();
        }
        for flag in ["-appdata=", "--appdata="] {
            if lowered.starts_with(flag) {
                return Some(arg[flag.len()..].to_string());
            }
        }
        index += 1;
    }
    None
}

pub fn select_throne_processes(
    processes: &[WinProcessInfo],
    data_dir: &Path,
) -> (Vec<u32>, Vec<u32>) {
    let target = normalize_win_path(&data_dir.to_string_lossy());
    let mut gui_pids: Vec<u32> = Vec::new();
    for process in processes {
        if !process.name.eq_ignore_ascii_case("Throne.exe") {
            continue;
        }
        let Some(command_line) = &process.command_line else {
            continue;
        };
        let Some(appdata) = extract_appdata_arg(command_line) else {
            continue;
        };
        if normalize_win_path(&appdata) == target {
            gui_pids.push(process.pid);
        }
    }
    gui_pids.sort_unstable();
    gui_pids.dedup();
    let gui_set: std::collections::HashSet<u32> = gui_pids.iter().copied().collect();
    let mut core_pids: Vec<u32> = processes
        .iter()
        .filter(|process| {
            process.name.eq_ignore_ascii_case("ThroneCore.exe")
                && gui_set.contains(&process.parent_pid)
        })
        .map(|process| process.pid)
        .collect();
    core_pids.sort_unstable();
    core_pids.dedup();
    (gui_pids, core_pids)
}

fn is_tier_arg(value: &str) -> bool {
    let bytes = value.as_bytes();
    value.len() == 2
        && (bytes[0] == b'C' || bytes[0] == b'T')
        && (b'0'..=b'7').contains(&bytes[1])
}

pub fn is_extra_core_command_line(command_line: &str) -> bool {
    let args = split_windows_command_line(command_line);
    let Some(first) = args.get(1) else {
        return false;
    };
    first.eq_ignore_ascii_case("extra-core") || is_tier_arg(first)
}

pub fn select_llg_extra_core_processes(
    processes: &[WinProcessInfo],
    self_exe: &Path,
) -> Vec<u32> {
    let target = normalize_win_path(&self_exe.to_string_lossy());
    let mut pids: Vec<u32> = processes
        .iter()
        .filter(|process| process.name.eq_ignore_ascii_case("llg.exe"))
        .filter(|process| {
            if let Some(command_line) = &process.command_line {
                let args = split_windows_command_line(command_line);
                let executable = args.first().map(|arg| normalize_win_path(arg));
                if executable.as_deref() == Some(target.as_str())
                    && is_extra_core_command_line(command_line)
                {
                    return true;
                }
            }
            process
                .path
                .as_deref()
                .map(|path| normalize_win_path(path) == target)
                .unwrap_or(false)
                && process
                    .command_line
                    .as_deref()
                    .map(is_extra_core_command_line)
                    .unwrap_or(false)
        })
        .map(|process| process.pid)
        .collect();
    pids.sort_unstable();
    pids.dedup();
    pids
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
        if normalized.starts_with(&root_prefix) || normalized == root {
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

pub fn firewall_allow_rules_script() -> &'static str {
    r#"$ErrorActionPreference = 'Stop'
$raw = [string]$env:LLG_FIREWALL_RULES
foreach ($line in ($raw -split "`n")) {
    $line = $line.Trim()
    if ([string]::IsNullOrWhiteSpace($line)) { continue }
    $sep = $line.IndexOf('|')
    if ($sep -lt 1) { throw "Invalid firewall rule entry: $line" }
    $name = $line.Substring(0, $sep)
    $exe = $line.Substring($sep + 1)
    if (-not (Test-Path -LiteralPath $exe)) { throw "Firewall target executable not found: $exe" }
    $existing = @(Get-NetFirewallRule -DisplayName $name -ErrorAction SilentlyContinue)
    $upToDate = $false
    if ($existing.Count -eq 1) {
        $rule = $existing[0]
        if ($rule.Enabled -eq 'True' -and $rule.Direction -eq 'Inbound' -and $rule.Action -eq 'Allow') {
            $app = $rule | Get-NetFirewallApplicationFilter -ErrorAction SilentlyContinue
            if ($app -and $app.Program -and ([string]$app.Program).Equals($exe, [System.StringComparison]::OrdinalIgnoreCase)) {
                $upToDate = $true
            }
        }
    }
    if (-not $upToDate) {
        $existing | Remove-NetFirewallRule -Confirm:$false -ErrorAction SilentlyContinue
        New-NetFirewallRule -DisplayName $name -Direction Inbound -Action Allow -Program $exe -Profile Any -Enabled True -Confirm:$false -ErrorAction Stop | Out-Null
    }
}
"#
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::RunningProcess;
    use std::path::Path;

    #[test]
    fn parse_cim_processes_single_and_array() {
        let single = r#"{"ProcessId":42,"ParentProcessId":1,"Name":"firefox.exe","ExecutablePath":"C:\\Program Files\\Firefox\\firefox.exe","CommandLine":"\"C:\\Program Files\\Firefox\\firefox.exe\""}"#;
        let one = parse_cim_processes(single).unwrap();
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].pid, 42);
        assert_eq!(one[0].parent_pid, 1);
        assert_eq!(one[0].name, "firefox.exe");
        assert_eq!(
            one[0].path.as_deref(),
            Some("C:\\Program Files\\Firefox\\firefox.exe")
        );

        let array = r#"[
            {"ProcessId":7,"ParentProcessId":1,"Name":"Throne.exe","ExecutablePath":null,"CommandLine":"Throne.exe -appdata \"C:\\Users\\u\\AppData\\Local\\LLG\\throne\""},
            {"ProcessId":8,"ParentProcessId":7,"Name":"thronecore.exe","ExecutablePath":"C:\\LLG\\ThroneCore.exe","CommandLine":null}
        ]"#;
        let many = parse_cim_processes(array).unwrap();
        assert_eq!(many.len(), 2);
        assert_eq!(many[0].path, None);
        assert_eq!(many[1].name, "thronecore.exe");
        assert!(parse_cim_processes("not json").is_err());
        assert!(parse_cim_processes("").unwrap().is_empty());
    }

    #[test]
    fn select_throne_processes_scopes_to_data_dir_and_children() {
        let data_dir = Path::new(r"C:\Users\u\AppData\Local\LLG\throne");
        let processes = vec![
            WinProcessInfo {
                pid: 101,
                parent_pid: 1,
                name: "Throne.exe".to_string(),
                path: None,
                command_line: Some(
                    "\"C:\\LLG\\Throne.exe\" -appdata \"c:/users/U/appdata/local/llg/throne\""
                        .to_string(),
                ),
            },
            WinProcessInfo {
                pid: 102,
                parent_pid: 101,
                name: "ThroneCore.exe".to_string(),
                path: None,
                command_line: None,
            },
            WinProcessInfo {
                pid: 103,
                parent_pid: 1,
                name: "Throne.exe".to_string(),
                path: None,
                command_line: Some(
                    "Throne.exe -appdata C:\\Users\\u\\AppData\\Local\\LLG-two\\throne"
                        .to_string(),
                ),
            },
            WinProcessInfo {
                pid: 104,
                parent_pid: 103,
                name: "ThroneCore.exe".to_string(),
                path: None,
                command_line: None,
            },
            WinProcessInfo {
                pid: 105,
                parent_pid: 1,
                name: "ThroneCore.exe".to_string(),
                path: None,
                command_line: None,
            },
            WinProcessInfo {
                pid: 106,
                parent_pid: 101,
                name: "notepad.exe".to_string(),
                path: None,
                command_line: None,
            },
        ];
        assert_eq!(
            select_throne_processes(&processes, data_dir),
            (vec![101], vec![102])
        );
    }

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
                name: "alpha.exe".to_string(),
                path: Some(r"C:\Program Files\Alpha\alpha.exe".to_string()),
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
            WinProcessInfo {
                pid: 7,
                parent_pid: 0,
                name: "ALPHA.EXE".to_string(),
                path: Some(r"c:/program files/alpha/ALPHA.EXE".to_string()),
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
    fn path_normalization_and_app_name() {
        assert_eq!(
            normalize_win_path(r#""C:\Users\U\AppData\Local\LLG\throne\""#),
            r"c:\users\u\appdata\local\llg\throne"
        );
        assert_eq!(
            normalize_win_path("C:/Users/u/LLG/Throne"),
            r"c:\users\u\llg\throne"
        );
        assert_eq!(
            app_name_from_path(Path::new(r"C:\Program Files\Firefox\firefox.exe")),
            Some("firefox.exe".to_string())
        );
        assert_eq!(app_name_from_path(Path::new("C:\\")), None);
    }
    #[test]
    fn select_throne_rejects_sibling_dirs_and_non_appdata_mentions() {
        let data_dir = Path::new(r"C:\Users\u\AppData\Local\LLG\throne");
        let processes = vec![
            WinProcessInfo {
                pid: 1,
                parent_pid: 1,
                name: "Throne.exe".to_string(),
                path: None,
                command_line: Some(
                    r#""C:\LLG\Throne.exe" -appdata "C:\Users\u\AppData\Local\LLG\throne2""#
                        .to_string(),
                ),
            },
            WinProcessInfo {
                pid: 2,
                parent_pid: 1,
                name: "Throne.exe".to_string(),
                path: None,
                command_line: Some(
                    r#""C:\LLG\Throne.exe" -appdata "C:\Users\u\AppData\Local\LLG\throne-old""#
                        .to_string(),
                ),
            },
            WinProcessInfo {
                pid: 3,
                parent_pid: 1,
                name: "Throne.exe".to_string(),
                path: None,
                command_line: Some(
                    r#""C:\LLG\Throne.exe" --import "C:\Users\u\AppData\Local\LLG\throne""#
                        .to_string(),
                ),
            },
            WinProcessInfo {
                pid: 4,
                parent_pid: 1,
                name: "Throne.exe".to_string(),
                path: None,
                command_line: Some(
                    r#""C:\LLG\Throne.exe" -appdata "c:/users/U/appdata/local/llg/throne""#
                        .to_string(),
                ),
            },
        ];
        assert_eq!(select_throne_processes(&processes, data_dir), (vec![4], vec![]));
    }

    #[test]
    fn parse_cim_processes_mixed_case_and_non_ascii() {
        let json = r#"[{"processid":7,"parentprocessid":1,"name":"Throne.exe","commandLine":"Throne.exe -appdata \"C:\\Users\\Élodie\\AppData\\Local\\LLG\\throne\""}]"#;
        let parsed = parse_cim_processes(json).unwrap();
        assert_eq!(parsed.len(), 1);
        assert!(parsed[0].command_line.as_deref().unwrap().contains("Élodie"));
        let bytes = b"\xEF\xBB\xBF{\"ProcessId\":1,\"Name\":\"a.exe\"}";
        let decoded = decode_powershell_stdout(bytes);
        assert!(decoded.starts_with('{'));
    }

    #[test]
    fn command_line_parsing_handles_quotes_and_appdata_forms() {
        assert_eq!(
            split_windows_command_line(r#""C:\Program Files\Throne.exe" -appdata "C:\Users\A B\LLG\throne""#),
            vec![
                r"C:\Program Files\Throne.exe",
                "-appdata",
                r"C:\Users\A B\LLG\throne",
            ]
        );
        assert_eq!(
            extract_appdata_arg(r#"Throne.exe -appdata=C:\LLG\throne"#).as_deref(),
            Some(r"C:\LLG\throne")
        );
        assert_eq!(
            extract_appdata_arg(r#"Throne.exe --appdata "C:\A B\throne""#).as_deref(),
            Some(r"C:\A B\throne")
        );
        assert_eq!(extract_appdata_arg("Throne.exe --import x"), None);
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

    #[test]
    fn selects_only_llg_extra_core_processes_for_matching_exe() {
        let self_exe = Path::new(r"C:\Users\u\AppData\Local\LLG\llg.exe");
        let processes = vec![
            WinProcessInfo {
                pid: 10,
                parent_pid: 1,
                name: "llg.exe".to_string(),
                path: Some(r"C:\Users\u\AppData\Local\LLG\llg.exe".to_string()),
                command_line: Some(
                    r#""C:\Users\u\AppData\Local\LLG\llg.exe" C3 T5"#.to_string(),
                ),
            },
            WinProcessInfo {
                pid: 11,
                parent_pid: 1,
                name: "llg.exe".to_string(),
                path: Some(r"C:\Users\u\AppData\Local\LLG\llg.exe".to_string()),
                command_line: Some(
                    r#""C:\Users\u\AppData\Local\LLG\llg.exe""#.to_string(),
                ),
            },
            WinProcessInfo {
                pid: 12,
                parent_pid: 1,
                name: "llg.exe".to_string(),
                path: Some(r"C:\Users\u\AppData\Local\LLG2\llg.exe".to_string()),
                command_line: Some(
                    r#""C:\Users\u\AppData\Local\LLG2\llg.exe" C3 T5"#.to_string(),
                ),
            },
            WinProcessInfo {
                pid: 13,
                parent_pid: 1,
                name: "llg.exe".to_string(),
                path: None,
                command_line: Some(
                    r#""C:\Users\u\AppData\Local\LLG\llg.exe" extra-core C0 T1"#.to_string(),
                ),
            },
            WinProcessInfo {
                pid: 14,
                parent_pid: 1,
                name: "llg-windows-x86_64.exe".to_string(),
                path: Some(r"C:\Users\u\AppData\Local\LLG\llg.exe".to_string()),
                command_line: Some(
                    r#""C:\Users\u\AppData\Local\LLG\llg-windows-x86_64.exe" C3 T5"#.to_string(),
                ),
            },
        ];
        assert_eq!(select_llg_extra_core_processes(&processes, self_exe), vec![10, 13]);
        assert!(is_extra_core_command_line(r#""C:\x\llg.exe" T5"#));
        assert!(!is_extra_core_command_line(r#""C:\x\llg.exe" --help"#));
    }

    #[test]
    fn firewall_script_is_program_scoped_batched_and_idempotent() {
        let script = firewall_allow_rules_script();
        assert!(script.contains("$env:LLG_FIREWALL_RULES"));
        assert!(script.contains("Get-NetFirewallRule -DisplayName $name"));
        assert!(script.contains("Get-NetFirewallApplicationFilter"));
        assert!(script.contains("Remove-NetFirewallRule"));
        assert!(script.contains("New-NetFirewallRule"));
        assert!(script.contains("-Direction Inbound"));
        assert!(script.contains("-Action Allow"));
        assert!(script.contains("-Program $exe"));
        assert!(script.contains("-Profile Any"));
        assert!(script.contains("-Confirm:$false"));
        assert!(!script.contains("netsh"));
        assert!(!script.contains("advfirewall set"));
    }

}
