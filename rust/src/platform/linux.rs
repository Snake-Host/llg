//! Linux-specific portable Throne paths, migration, and launch helpers.

use super::{ProcessIdentity, RunningProcess};
use crate::assets::Layout;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub fn resolve_data_dir(layout: &Layout, throne_data_env: Option<&str>) -> PathBuf {
    if let Some(value) = throne_data_env {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    default_portable_data_dir(layout)
}

pub fn default_portable_data_dir(layout: &Layout) -> PathBuf {
    layout.home.join("throne")
}

pub fn portable_data_dir(layout: &Layout) -> PathBuf {
    let env_value = env::var("THRONE_DATA_DIR").ok();
    resolve_data_dir(layout, env_value.as_deref())
}

pub fn legacy_data_dir_from(
    throne_data_env: Option<&str>,
    xdg_config_home: Option<&str>,
    home: Option<&str>,
) -> Option<PathBuf> {
    if let Some(value) = throne_data_env {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    if let Some(value) = xdg_config_home {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed).join("Throne"));
        }
    }
    if let Some(value) = home {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed).join(".config").join("Throne"));
        }
    }
    None
}

pub fn legacy_throne_db_path(_layout: &Layout) -> Option<PathBuf> {
    let throne_data_env = env::var("THRONE_DATA_DIR").ok();
    let xdg_config_home = env::var("XDG_CONFIG_HOME").ok();
    let home = env::var("HOME").ok();
    let dir = legacy_data_dir_from(
        throne_data_env.as_deref(),
        xdg_config_home.as_deref(),
        home.as_deref(),
    )?;
    let db = dir.join("config").join("throne.db");
    if db.is_file() {
        Some(db)
    } else {
        None
    }
}

pub fn portable_throne_db_path(layout: &Layout) -> PathBuf {
    portable_data_dir(layout).join("config").join("throne.db")
}

pub fn migrate_legacy_db(layout: &Layout, legacy_db: Option<&Path>) -> Result<bool, String> {
    let portable = portable_throne_db_path(layout);
    if portable.is_file() {
        return Ok(false);
    }
    let Some(legacy) = legacy_db else {
        return Ok(false);
    };
    if !legacy.is_file() {
        return Ok(false);
    }
    super::migrate_sqlite_files(legacy, &portable)?;
    Ok(true)
}

fn cmdline_uses_data_dir(cmdline: &[u8], data_dir: &Path) -> bool {
    let target = data_dir.to_string_lossy();
    cmdline
        .split(|byte| *byte == 0)
        .filter_map(|part| std::str::from_utf8(part).ok())
        .any(|arg| arg == target)
}

pub fn throne_running_for_data_dir(data_dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir("/proc") else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_text = name.to_string_lossy();
        if !name_text.chars().all(|ch| ch.is_ascii_digit()) {
            continue;
        }
        let comm = fs::read_to_string(entry.path().join("comm")).unwrap_or_default();
        let comm = comm.trim();
        if comm == "Throne" || comm == "ThroneCore" {
            let cmdline = fs::read(entry.path().join("cmdline")).unwrap_or_default();
            if cmdline_uses_data_dir(&cmdline, data_dir) {
                return true;
            }
        }
    }
    false
}

fn parse_uid_from_status(text: &str) -> Option<u32> {
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("Uid:") {
            return rest.split_whitespace().next()?.parse().ok();
        }
    }
    None
}

fn parse_ppid_from_status(text: &str) -> Option<u32> {
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("PPid:") {
            return rest.trim().parse().ok();
        }
    }
    None
}

fn current_uid() -> u32 {
    fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|text| parse_uid_from_status(&text))
        .unwrap_or(u32::MAX)
}

fn collect_throne_processes_from(
    proc_root: &Path,
    data_dir: &Path,
    self_uid: u32,
) -> (Vec<u32>, Vec<u32>) {
    let Ok(entries) = fs::read_dir(proc_root) else {
        return (Vec::new(), Vec::new());
    };
    let mut gui_pids = Vec::new();
    let mut core_candidates = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let pid_text = name.to_string_lossy();
        if pid_text.is_empty() || !pid_text.chars().all(|ch| ch.is_ascii_digit()) {
            continue;
        }
        let Ok(pid) = pid_text.parse::<u32>() else {
            continue;
        };
        let pid_dir = entry.path();
        let comm = fs::read_to_string(pid_dir.join("comm")).unwrap_or_default();
        let comm = comm.trim();
        if comm != "Throne" && comm != "ThroneCore" {
            continue;
        }
        let status = fs::read_to_string(pid_dir.join("status")).unwrap_or_default();
        if parse_uid_from_status(&status) != Some(self_uid) {
            continue;
        }
        let ppid = parse_ppid_from_status(&status).unwrap_or(0);
        if comm == "ThroneCore" {
            core_candidates.push((pid, ppid));
        } else {
            let cmdline = fs::read(pid_dir.join("cmdline")).unwrap_or_default();
            if cmdline_uses_data_dir(&cmdline, data_dir) {
                gui_pids.push(pid);
            }
        }
    }
    gui_pids.sort_unstable();
    gui_pids.dedup();
    let gui_set: std::collections::HashSet<u32> = gui_pids.iter().copied().collect();
    let mut core_pids: Vec<u32> = core_candidates
        .into_iter()
        .filter(|(_, ppid)| gui_set.contains(ppid))
        .map(|(pid, _)| pid)
        .collect();
    core_pids.sort_unstable();
    core_pids.dedup();
    (gui_pids, core_pids)
}

fn pid_is_running(pid: u32) -> bool {
    let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return false;
    };
    let Some(index) = stat.rfind(')') else {
        return false;
    };
    let state = stat[index + 1..].trim_start().chars().next().unwrap_or('Z');
    !matches!(state, 'Z' | 'X')
}

fn wait_for_exit(pids: &[u32], timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if pids.iter().all(|pid| !pid_is_running(*pid)) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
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
        Err(format!("failed to signal Throne process {pid}: {err}"))
    }
}

pub fn stop_throne_for_layout(layout: &Layout) -> Result<(), String> {
    let data_dir = portable_data_dir(layout);
    let (gui_pids, core_pids) =
        collect_throne_processes_from(Path::new("/proc"), &data_dir, current_uid());
    if gui_pids.is_empty() && core_pids.is_empty() {
        return Err("Throne is not running.".to_string());
    }
    let mut all_pids = gui_pids.clone();
    all_pids.extend(core_pids.iter().copied());
    all_pids.sort_unstable();
    all_pids.dedup();
    if gui_pids.is_empty() {
        for pid in &core_pids {
            send_signal(*pid, libc::SIGTERM)?;
        }
    } else {
        for pid in &gui_pids {
            send_signal(*pid, libc::SIGTERM)?;
        }
    }
    if wait_for_exit(&all_pids, Duration::from_secs(5)) {
        return Ok(());
    }
    for pid in &core_pids {
        if pid_is_running(*pid) {
            let _ = send_signal(*pid, libc::SIGTERM);
        }
    }
    if wait_for_exit(&all_pids, Duration::from_secs(2)) {
        return Ok(());
    }
    for pid in &all_pids {
        if pid_is_running(*pid) {
            let _ = send_signal(*pid, libc::SIGKILL);
        }
    }
    if wait_for_exit(&all_pids, Duration::from_secs(2)) {
        return Ok(());
    }
    Err("Could not stop Throne. Close it manually and try again.".to_string())
}

pub fn any_throne_running() -> bool {
    let Ok(entries) = fs::read_dir("/proc") else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_text = name.to_string_lossy();
        if !name_text.chars().all(|ch| ch.is_ascii_digit()) {
            continue;
        }
        let comm = fs::read_to_string(entry.path().join("comm")).unwrap_or_default();
        let comm = comm.trim();
        if comm == "Throne" || comm == "ThroneCore" {
            return true;
        }
    }
    false
}

pub fn throne_running_checked(layout: &Layout) -> Result<bool, String> {
    Ok(throne_running_for_data_dir(&portable_data_dir(layout)))
}

pub fn throne_running_for_status(layout: &Layout) -> Result<bool, String> {
    throne_running_checked(layout)
}

pub fn throne_running_for_layout(layout: &Layout) -> bool {
    throne_running_for_data_dir(&portable_data_dir(layout))
}

/// Build the Throne invocation. The GUI build of Throne 1.4.7 uses
/// `-appdata <dir>` to keep its config/DB under LLG's stable portable data
/// directory instead of `~/.config/Throne` (headless uses `--data-dir`).
pub fn throne_command(layout: &Layout, throne_exe: &Path) -> Command {
    let mut cmd = Command::new(throne_exe);
    if let Some(dir) = throne_exe.parent() {
        cmd.current_dir(dir);
    }
    cmd.arg("-appdata").arg(portable_data_dir(layout));
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
}

pub fn launch_throne(layout: &Layout, throne_exe: &Path) -> Result<(), String> {
    throne_command(layout, throne_exe)
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("failed to start Throne ({}): {}", throne_exe.display(), err))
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

fn prereq_guidance_from(tun_exists: bool, has_cap: bool) -> Vec<String> {
    let mut messages = Vec::new();
    if !tun_exists {
        messages.push(
            "TUN device (/dev/net/tun) was not found. Enable TUN support or load the tun module on your system."
                .to_string(),
        );
    }
    if !has_cap {
        messages.push(
            "TUN/WireGuard mode may need network permissions (CAP_NET_ADMIN). LLG does not elevate itself; if Throne cannot open the tunnel, grant the required permission for your distro."
                .to_string(),
        );
    }
    messages
}

pub fn prerequisite_guidance() -> Vec<String> {
    let tun_exists = Path::new("/dev/net/tun").exists();
    let has_cap = fs::read_to_string("/proc/self/status")
        .map(|text| cap_net_admin_from_status(&text))
        .unwrap_or(false);
    prereq_guidance_from(tun_exists, has_cap)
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

pub fn app_name_from_path(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?.trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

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
        if path.is_empty() || name.is_empty() {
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

fn read_process_identity(pid: u32) -> Option<ProcessIdentity> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (name, start_time, state) = parse_proc_stat(&stat)?;
    if state == 'Z' || state == 'X' {
        return None;
    }
    Some(ProcessIdentity {
        pid,
        name,
        start_time,
    })
}

pub fn process_identity(pid: u32) -> Option<ProcessIdentity> {
    read_process_identity(pid)
}

pub fn process_alive(identity: &ProcessIdentity) -> bool {
    match read_process_identity(identity.pid) {
        Some(current) => {
            current.start_time == identity.start_time
                && current.name.eq_ignore_ascii_case(&identity.name)
        }
        None => false,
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

pub fn ensure_tunnel_route() -> Result<(), String> {
    Ok(())
}

pub fn running_processes() -> Result<Vec<RunningProcess>, String> {
    Ok(collect_processes_from(Path::new("/proc")))
}

#[allow(dead_code)]
pub fn tunnel_present_checked(_layout: &Layout) -> Result<bool, String> {
    Ok(false)
}

pub fn tunnel_present_for_layout(_layout: &Layout) -> bool {
    false
}

pub fn ensure_firewall_allows(_rules: &[(String, PathBuf)]) -> Result<(), String> {
    Ok(())
}

pub fn prepare_tunnel(_layout: &Layout) -> Result<(), String> {
    Ok(())
}

pub fn stop_tunnel(_layout: &Layout) -> Result<(), String> {
    Ok(())
}

#[allow(dead_code)]
pub fn tunnel_status(_layout: &Layout) -> Result<crate::platform::TunnelStatus, String> {
    Ok(crate::platform::TunnelStatus::default())
}

pub fn wireguard_firewall_executable() -> Option<PathBuf> {
    None
}

pub fn prepare_throne_start(_layout: &Layout) -> Result<(), String> {
    Ok(())
}

pub fn lan_ipv4() -> Result<String, String> {
    Err("LAN IPv4 detection is not used on Linux".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::Layout;
    use crate::platform::RunningProcess;
    use std::fs;
    use std::path::{Path, PathBuf};
    use tempfile::TempDir;

    fn layout_for(tmp: &TempDir) -> Layout {
        Layout::new(tmp.path().join("home"))
    }

    #[test]
    fn resolve_data_dir_prefers_env_override() {
        let tmp = TempDir::new().unwrap();
        let layout = layout_for(&tmp);
        assert_eq!(
            resolve_data_dir(&layout, Some("/tmp/x")),
            PathBuf::from("/tmp/x")
        );
        assert_eq!(
            resolve_data_dir(&layout, Some("   ")),
            layout.home.join("throne")
        );
        assert_eq!(resolve_data_dir(&layout, None), layout.home.join("throne"));
    }

    #[test]
    fn legacy_data_dir_precedence() {
        assert_eq!(
            legacy_data_dir_from(Some("/custom"), Some("/xdg"), Some("/home/u")),
            Some(PathBuf::from("/custom"))
        );
        assert_eq!(
            legacy_data_dir_from(None, Some("/xdg"), Some("/home/u")),
            Some(PathBuf::from("/xdg/Throne"))
        );
        assert_eq!(
            legacy_data_dir_from(None, None, Some("/home/u")),
            Some(PathBuf::from("/home/u/.config/Throne"))
        );
        assert_eq!(legacy_data_dir_from(None, None, None), None);
    }

    #[test]
    fn migrate_copies_once_and_preserves_existing() {
        let tmp = TempDir::new().unwrap();
        let layout = layout_for(&tmp);
        let legacy = tmp.path().join("legacy/config/throne.db");
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        fs::write(&legacy, b"legacy").unwrap();

        assert!(migrate_legacy_db(&layout, Some(&legacy)).unwrap());
        let portable = portable_throne_db_path(&layout);
        assert_eq!(fs::read(&portable).unwrap(), b"legacy");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&portable).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        fs::write(&legacy, b"changed").unwrap();
        assert!(!migrate_legacy_db(&layout, Some(&legacy)).unwrap());
        assert_eq!(fs::read(&portable).unwrap(), b"legacy");
    }

    #[test]
    fn migrate_ignores_missing_legacy() {
        let tmp = TempDir::new().unwrap();
        let layout = layout_for(&tmp);
        assert!(!migrate_legacy_db(&layout, None).unwrap());
        let missing = tmp.path().join("does-not-exist.db");
        assert!(!migrate_legacy_db(&layout, Some(&missing)).unwrap());
        assert!(!portable_throne_db_path(&layout).exists());
    }

    #[test]
    fn cmdline_matches_only_same_data_dir() {
        let dir = PathBuf::from("/tmp/llg-home/throne");
        let other = b"/opt/Throne/Throne\0-appdata\0";
        assert!(!cmdline_uses_data_dir(other, &dir));
        let ours = b"/tmp/llg-home/deps/throne/1.4.7/Throne\0--data-dir\0/tmp/llg-home/throne\0";
        assert!(cmdline_uses_data_dir(ours, &dir));
    }

    #[test]
    fn prerequisite_guidance_mentions_tun_and_permissions() {
        assert!(cap_net_admin_from_status("CapEff:\t0000000000001000\n"));
        assert!(!cap_net_admin_from_status("CapEff:\t0000000000000000\n"));
        let missing_tun = prereq_guidance_from(false, true);
        assert!(missing_tun.iter().any(|m| m.contains("/dev/net/tun")));
        let no_cap = prereq_guidance_from(true, false);
        assert!(no_cap
            .iter()
            .any(|m| m.contains("CAP_NET_ADMIN") || m.to_lowercase().contains("permission")));
        assert!(no_cap.iter().all(|m| !m.contains("sudo")));
        assert!(prereq_guidance_from(true, true).is_empty());
    }

    #[test]
    fn throne_command_uses_portable_data() {
        let tmp = TempDir::new().unwrap();
        let layout = layout_for(&tmp);
        let exe = tmp.path().join("deps/throne/1.4.7/Throne");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, b"bin").unwrap();
        let cmd = throne_command(&layout, &exe);
        assert_eq!(cmd.get_program(), exe.as_os_str());
        assert_eq!(
            cmd.get_current_dir(),
            Some(exe.parent().unwrap())
        );
        let args: Vec<String> = cmd
            .get_args()
            .map(|arg| arg.to_string_lossy().to_string())
            .collect();
        assert_eq!(
            args,
            vec![
                "-appdata".to_string(),
                portable_data_dir(&layout).to_string_lossy().to_string()
            ]
        );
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
    fn collect_processes_handles_all_filtered() {
        let tmp = TempDir::new().unwrap();
        make_proc_entry(tmp.path(), "1", Some("systemd"), Some("/lib/systemd/systemd"));
        make_proc_entry(tmp.path(), "2", Some("helper"), Some("/usr/libexec/helper"));
        make_proc_entry(tmp.path(), "3", Some("missing"), None);
        assert!(collect_processes_from(tmp.path()).is_empty());
    }

    fn make_stub_proc(
        proc_root: &Path,
        pid: &str,
        comm: &str,
        args: &[&str],
        uid: u32,
        ppid: u32,
    ) {
        let dir = proc_root.join(pid);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("comm"), format!("{comm}\n")).unwrap();
        let mut cmdline = Vec::new();
        for arg in args {
            cmdline.extend_from_slice(arg.as_bytes());
            cmdline.push(0);
        }
        fs::write(dir.join("cmdline"), cmdline).unwrap();
        fs::write(
            dir.join("status"),
            format!("Name:\t{comm}\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\nPPid:\t{ppid}\n"),
        )
        .unwrap();
    }

    #[test]
    fn collect_throne_processes_matches_data_dir_and_children() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        let data_dir = Path::new("/tmp/llg-home/throne");
        make_stub_proc(root, "101", "Throne", &["/path/Throne", "-appdata", "/tmp/llg-home/throne"], 1000, 1);
        make_stub_proc(root, "102", "ThroneCore", &["/path/ThroneCore"], 1000, 101);
        make_stub_proc(root, "103", "Throne", &["/path/Throne", "-appdata", "/tmp/other/throne"], 1000, 1);
        make_stub_proc(root, "104", "Throne", &["/path/Throne", "-appdata", "/tmp/llg-home/throne"], 2000, 1);
        make_stub_proc(root, "105", "ThroneCore", &["/path/ThroneCore"], 1000, 103);
        make_stub_proc(root, "106", "ThroneCore", &["/path/ThroneCore"], 1000, 1);
        make_stub_proc(root, "107", "Throne", &["/path/Throne", "-appdata", "/tmp/llg-home/throne"], 1000, 1);
        assert_eq!(
            collect_throne_processes_from(root, data_dir, 1000),
            (vec![101, 107], vec![102])
        );
    }

    #[test]
    fn stop_throne_for_layout_stops_matching_process() {
        use std::process::{Command, Stdio};
        let tmp = TempDir::new().unwrap();
        let layout = layout_for(&tmp);
        let fake = tmp.path().join("Throne");
        fs::copy("/bin/bash", &fake).unwrap();
        let data_dir = portable_data_dir(&layout);
        let mut child = (0..20)
            .find_map(|attempt| {
                match Command::new(&fake)
                    .arg("-c")
                    .arg("read line")
                    .arg(&data_dir)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                {
                    Ok(child) => Some(child),
                    Err(err) if err.raw_os_error() == Some(26) && attempt < 19 => {
                        std::thread::sleep(std::time::Duration::from_millis(20));
                        None
                    }
                    Err(err) => panic!("spawn fake Throne: {err}"),
                }
            })
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(250));
        stop_throne_for_layout(&layout).unwrap();
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        assert!(!status.success() || status.code().is_none());
        assert!(stop_throne_for_layout(&layout)
            .unwrap_err()
            .contains("not running"));
    }

    #[test]
    fn migrate_copies_sidecars_and_propagates_install_errors() {
        let tmp = TempDir::new().unwrap();
        let layout = layout_for(&tmp);
        let legacy = tmp.path().join("legacy/config/throne.db");
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        fs::write(&legacy, b"legacy-main").unwrap();
        fs::write(PathBuf::from(format!("{}-wal", legacy.display())), b"legacy-wal").unwrap();
        fs::write(PathBuf::from(format!("{}-shm", legacy.display())), b"legacy-shm").unwrap();
        assert!(migrate_legacy_db(&layout, Some(&legacy)).unwrap());
        let portable = portable_throne_db_path(&layout);
        assert_eq!(fs::read(&portable).unwrap(), b"legacy-main");
        assert_eq!(
            fs::read(PathBuf::from(format!("{}-wal", portable.display()))).unwrap(),
            b"legacy-wal"
        );
        assert_eq!(
            fs::read(PathBuf::from(format!("{}-shm", portable.display()))).unwrap(),
            b"legacy-shm"
        );

        let tmp2 = TempDir::new().unwrap();
        let layout2 = layout_for(&tmp2);
        let legacy2 = tmp2.path().join("legacy/config/throne.db");
        fs::create_dir_all(legacy2.parent().unwrap()).unwrap();
        fs::write(&legacy2, b"legacy-main").unwrap();
        fs::write(PathBuf::from(format!("{}-wal", legacy2.display())), b"legacy-wal").unwrap();
        let portable2 = portable_throne_db_path(&layout2);
        fs::create_dir_all(portable2.parent().unwrap()).unwrap();
        fs::create_dir(PathBuf::from(format!("{}-wal", portable2.display()))).unwrap();
        let err = migrate_legacy_db(&layout2, Some(&legacy2)).unwrap_err();
        assert!(err.contains("sidecar") || err.contains("replace"), "error was: {err}");
        assert!(!portable2.exists());
    }

    #[test]
    fn platform_lifecycle_stubs_are_inert() {
        let tmp = TempDir::new().unwrap();
        let layout = layout_for(&tmp);
        assert!(!tunnel_present_for_layout(&layout));
        assert!(prepare_throne_start(&layout).is_ok());
        assert!(lan_ipv4().is_err());
    }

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
                if let Some(id) = super::process_identity(pid) {
                    Some(id)
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    None
                }
            })
            .expect("process identity");
        assert!(super::process_alive(&identity));
        let mut tampered = identity.clone();
        tampered.start_time = tampered.start_time.wrapping_add(1);
        assert!(!super::process_alive(&tampered));
        assert!(super::terminate_process(&tampered).is_err());
        assert!(super::process_alive(&identity));

        super::terminate_process(&identity).unwrap();
        let _ = child.wait();
        assert!(!super::process_alive(&identity));
    }

    #[test]
    fn linux_tunnel_stubs_are_inert() {
        let tmp = TempDir::new().unwrap();
        let layout = layout_for(&tmp);
        assert_eq!(crate::platform::TunnelStatus::default(), crate::platform::TunnelStatus { installed: false, running: false, manual_startup: false });
        assert!(super::prepare_tunnel(&layout).is_ok());
        assert!(super::stop_tunnel(&layout).is_ok());
        assert_eq!(super::tunnel_status(&layout).unwrap(), crate::platform::TunnelStatus::default());
        assert!(super::ensure_firewall_allows(&[]).is_ok());
    }

}
