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
        let normalized = normalize_win_path(command_line);
        if normalized.contains(&target) {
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
        let key = (process.name.clone(), path.clone());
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
}
