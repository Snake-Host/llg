//! Linux platform implementation: processes, permissions guidance, and lifecycle stubs.

use super::{ProcessIdentity, RunningProcess, TunnelStatus};
use crate::assets::Layout;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub fn process_identity(pid: u32) -> Option<ProcessIdentity> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    parse_proc_stat(&stat).and_then(|(name, start_time, state)| {
        if state == 'Z' || state == 'X' {
            None
        } else {
            Some(ProcessIdentity {
                pid,
                name,
                start_time,
            })
        }
    })
}

fn parse_proc_stat(stat: &str) -> Option<(String, u64, char)> {
    let open = stat.find('(')?;
    let close = stat.rfind(')')?;
    if close <= open {
        return None;
    }
    let name = stat[open + 1..close].to_string();
    let rest = stat.get(close + 1..)?.trim();
    let fields: Vec<&str> = rest.split_whitespace().collect();
    if fields.len() <= 19 {
        return None;
    }
    let state = fields.first()?.chars().next()?;
    let start_time = fields[19].parse::<u64>().ok()?;
    Some((name, start_time, state))
}

pub fn process_alive(identity: &ProcessIdentity) -> bool {
    match process_identity(identity.pid) {
        Some(current) => {
            current.start_time == identity.start_time
                && current.name.eq_ignore_ascii_case(&identity.name)
        }
        None => false,
    }
}

fn send_signal(pid: u32, signal: i32) -> Result<(), String> {
    let rc = unsafe { libc::kill(pid as libc::pid_t, signal) };
    if rc == 0 {
        return Ok(());
    }
    let err = std::io::Error::last_os_error();
    if err.raw_os_error() == Some(libc::ESRCH) {
        Ok(())
    } else {
        Err(format!("failed to signal process {pid}: {err}"))
    }
}

fn wait_for_exit(pids: &[u32], timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if pids.iter().all(|pid| process_identity(*pid).is_none()) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

pub fn terminate_process(identity: &ProcessIdentity) -> Result<(), String> {
    if !process_alive(identity) {
        return Err(format!(
            "process {} ({}) is not running or does not match its recorded identity",
            identity.pid, identity.name
        ));
    }
    send_signal(identity.pid, libc::SIGTERM)?;
    if wait_for_exit(&[identity.pid], Duration::from_secs(2)) {
        return Ok(());
    }
    if process_alive(identity) {
        send_signal(identity.pid, libc::SIGKILL)?;
    }
    if wait_for_exit(&[identity.pid], Duration::from_secs(2)) {
        Ok(())
    } else {
        Err(format!(
            "failed to terminate process {} ({})",
            identity.pid, identity.name
        ))
    }
}

pub fn open_path(path: &Path) -> Result<(), String> {
    let mut cmd = Command::new("xdg-open");
    cmd.arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd.spawn()
        .map(|_| ())
        .map_err(|err| format!("failed to open {}: {err}", path.display()))
}

pub fn app_name_from_path(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?.trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

const SYSTEM_HELPER_PREFIXES: [&str; 7] = [
    "/usr/lib/",
    "/usr/lib64/",
    "/usr/libexec/",
    "/usr/sbin/",
    "/sbin/",
    "/lib/",
    "/lib64/",
];

pub fn collect_processes_from(proc_root: &Path) -> Vec<RunningProcess> {
    let Ok(entries) = fs::read_dir(proc_root) else {
        return Vec::new();
    };
    let mut seen = std::collections::HashSet::new();
    let mut processes = Vec::new();
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let pid_text = file_name.to_string_lossy();
        if pid_text.is_empty() || !pid_text.chars().all(|ch| ch.is_ascii_digit()) {
            continue;
        }
        let pid_dir = entry.path();
        let comm = fs::read_to_string(pid_dir.join("comm")).unwrap_or_default();
        let name = comm.trim().to_string();
        if name.is_empty() {
            continue;
        }
        let Ok(exe) = fs::read_link(pid_dir.join("exe")) else {
            continue;
        };
        let path = exe.to_string_lossy().to_string();
        if path.is_empty() {
            continue;
        }
        if SYSTEM_HELPER_PREFIXES
            .iter()
            .any(|prefix| path.starts_with(prefix))
        {
            continue;
        }
        if seen.insert((name.clone(), path.clone())) {
            processes.push(RunningProcess { name, path });
        }
    }
    processes.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.path.cmp(&b.path))
    });
    processes
}

pub fn running_processes() -> Result<Vec<RunningProcess>, String> {
    Ok(collect_processes_from(Path::new("/proc")))
}

fn cap_net_admin_from_status(text: &str) -> bool {
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("CapEff:") {
            return u64::from_str_radix(rest.trim(), 16)
                .map(|value| value & (1 << 12) != 0)
                .unwrap_or(false);
        }
    }
    false
}

fn prereq_guidance_from(tun_exists: bool, has_cap: bool, sing_box_hint: &str) -> Vec<String> {
    let mut messages = Vec::new();
    if !tun_exists {
        messages.push(
            "TUN device (/dev/net/tun) was not found. Enable TUN support or load the tun module on your system."
                .to_string(),
        );
    }
    if !has_cap {
        messages.push(format!(
            "TUN/WireGuard mode may need network permissions (CAP_NET_ADMIN). LLG does not elevate itself; if sing-box cannot open the tunnel, grant the permission for {} (for example with `sudo setcap cap_net_admin+ep <path>`) or run as root.",
            if sing_box_hint.is_empty() {
                "the installed sing-box binary"
            } else {
                sing_box_hint
            }
        ));
    }
    messages
}

fn sing_box_path_hint(layout: &Layout) -> String {
    let version = crate::deps::installed_version(layout, "sing-box").or_else(|| {
        crate::manifest::Manifest::embedded()
            .ok()
            .and_then(|manifest| manifest.components.get("sing-box").map(|c| c.version.clone()))
    });
    match version {
        Some(version) => {
            let path = crate::deps::component_dir(layout, "sing-box", &version).join("sing-box");
            path.to_string_lossy().to_string()
        }
        None => "the installed sing-box binary".to_string(),
    }
}

pub fn prerequisite_guidance(layout: &Layout) -> Vec<String> {
    let tun_exists = Path::new("/dev/net/tun").exists();
    let has_cap = fs::read_to_string("/proc/self/status")
        .map(|text| cap_net_admin_from_status(&text))
        .unwrap_or(false);
    let hint = sing_box_path_hint(layout);
    prereq_guidance_from(tun_exists, has_cap, &hint)
}

pub fn ensure_firewall_allows(_rules: &[(String, PathBuf)]) -> Result<(), String> {
    Ok(())
}

pub fn wireguard_firewall_executable() -> Option<PathBuf> {
    None
}

pub fn prepare_tunnel(_layout: &Layout) -> Result<(), String> {
    Ok(())
}

pub fn stop_tunnel(_layout: &Layout) -> Result<(), String> {
    Ok(())
}

#[allow(dead_code)]
pub fn tunnel_status(_layout: &Layout) -> Result<TunnelStatus, String> {
    Ok(TunnelStatus::default())
}

pub fn lan_ipv4() -> Result<String, String> {
    Err("LAN IPv4 detection is not used on Linux".to_string())
}

pub fn ensure_tunnel_route() -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::RunningProcess;
    use std::fs;
    use std::path::{Path, PathBuf};
    use tempfile::TempDir;

    #[test]
    fn process_identity_and_terminate_rejects_dead_or_mismatched() {
        use std::process::{Command, Stdio};
        let mut child = Command::new("/bin/sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        let identity = (0..100)
            .find_map(|_| {
                if let Some(id) = process_identity(pid) {
                    Some(id)
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    None
                }
            })
            .expect("process identity");
        assert!(process_alive(&identity));
        let mut tampered = identity.clone();
        tampered.start_time = tampered.start_time.wrapping_add(1);
        assert!(!process_alive(&tampered));
        assert!(terminate_process(&tampered).is_err());
        assert!(process_alive(&identity));
        terminate_process(&identity).unwrap();
        let _ = child.wait();
        assert!(!process_alive(&identity));
    }

    #[test]
    fn prerequisite_guidance_mentions_tun_and_permissions() {
        assert!(cap_net_admin_from_status("CapEff:\t0000000000001000\n"));
        assert!(!cap_net_admin_from_status("CapEff:\t0000000000000000\n"));
        let missing_tun = prereq_guidance_from(false, true, "");
        assert!(missing_tun.iter().any(|m| m.contains("/dev/net/tun")));
        let no_cap = prereq_guidance_from(true, false, "/opt/sing-box");
        assert!(no_cap
            .iter()
            .any(|m| m.contains("CAP_NET_ADMIN") && m.contains("/opt/sing-box")));
        assert!(no_cap.iter().all(|m| !m.contains("sudo llg")));
        assert!(prereq_guidance_from(true, true, "").is_empty());
    }

    #[test]
    fn capability_hint_uses_current_versioned_sing_box_path() {
        let tmp = TempDir::new().unwrap();
        let layout = Layout::new(tmp.path().join("home"));
        let expected = crate::deps::component_dir(&layout, "sing-box", "1.14.11").join("sing-box");
        assert_eq!(sing_box_path_hint(&layout), expected.to_string_lossy());
        let deps_dir = crate::deps::deps_root(&layout);
        fs::create_dir_all(&deps_dir).unwrap();
        fs::write(
            deps_dir.join("installed.json"),
            r#"{"schema":1,"components":{"sing-box":"1.14.11"}}"#,
        )
        .unwrap();
        assert_eq!(sing_box_path_hint(&layout), expected.to_string_lossy());
    }

    #[test]
    fn app_name_from_path_handles_paths() {
        assert_eq!(
            app_name_from_path(Path::new("/usr/bin/firefox")),
            Some("firefox".to_string())
        );
        assert_eq!(
            app_name_from_path(Path::new("/home/u/My Game/game.exe")),
            Some("game.exe".to_string())
        );
        assert_eq!(app_name_from_path(Path::new("/")), None);
    }

    fn make_proc_entry(
        proc_root: &Path,
        pid: &str,
        comm: Option<&str>,
        exe_target: Option<&str>,
    ) {
        let dir = proc_root.join(pid);
        fs::create_dir_all(&dir).unwrap();
        if let Some(comm) = comm {
            fs::write(dir.join("comm"), comm).unwrap();
        }
        if let Some(target) = exe_target {
            std::os::unix::fs::symlink(target, dir.join("exe")).unwrap();
        }
    }

    #[test]
    fn collect_processes_filters_dedupes_and_sorts() {
        let tmp = TempDir::new().unwrap();
        make_proc_entry(tmp.path(), "101", Some("firefox\n"), Some("/usr/bin/firefox"));
        make_proc_entry(tmp.path(), "102", Some("firefox"), Some("/usr/bin/firefox"));
        make_proc_entry(tmp.path(), "103", Some("helper"), Some("/usr/lib/x/helper"));
        make_proc_entry(tmp.path(), "104", Some("game"), Some("/home/u/Game/game.exe"));
        make_proc_entry(tmp.path(), "105", Some("z"), None);
        make_proc_entry(tmp.path(), "self", Some("firefox"), Some("/usr/bin/firefox"));
        let result = collect_processes_from(tmp.path());
        assert_eq!(
            result,
            vec![
                RunningProcess {
                    name: "firefox".to_string(),
                    path: "/usr/bin/firefox".to_string(),
                },
                RunningProcess {
                    name: "game".to_string(),
                    path: "/home/u/Game/game.exe".to_string(),
                },
            ]
        );
    }

    #[test]
    fn tunnel_stubs_are_inert() {
        let tmp = TempDir::new().unwrap();
        let layout = Layout::new(tmp.path().join("home"));
        assert_eq!(TunnelStatus::default(), TunnelStatus { installed: false, running: false, manual_startup: false });
        assert!(prepare_tunnel(&layout).is_ok());
        assert!(stop_tunnel(&layout).is_ok());
        assert_eq!(tunnel_status(&layout).unwrap(), TunnelStatus::default());
        assert!(ensure_firewall_allows(&[]).is_ok());
    }
}
