//! Linux platform implementation: processes, permissions guidance, and lifecycle stubs.

use super::{ProcessIdentity, RunningProcess, SystemInfo, TunnelStatus};
use crate::assets::Layout;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn unquote_os_release(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        trimmed[1..trimmed.len() - 1]
            .replace("\\\"", "\"")
            .replace("\\\\", "\\")
    } else {
        trimmed.to_string()
    }
}

pub fn parse_os_release(text: &str) -> BTreeMap<String, String> {
    let mut values = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty() {
            continue;
        }
        values.insert(key.to_string(), unquote_os_release(value));
    }
    values
}

pub fn system_info_from_parts(os_release: &str, uname_release: &str) -> SystemInfo {
    let fields = parse_os_release(os_release);
    let pick = |keys: &[&str]| -> Option<String> {
        keys.iter().find_map(|key| {
            fields
                .get(*key)
                .map(|value| value.trim())
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        })
    };
    let kernel_version = if uname_release.trim().is_empty() {
        "unknown".to_string()
    } else {
        uname_release.trim().to_string()
    };
    SystemInfo {
        os: "linux".to_string(),
        distro: pick(&["PRETTY_NAME", "NAME"]).unwrap_or_else(|| "Linux".to_string()),
        version: pick(&["VERSION_ID", "VERSION"]).unwrap_or_else(|| "unknown".to_string()),
        build: pick(&["BUILD_ID"]).unwrap_or_else(|| "unknown".to_string()),
        kernel_version,
        arch: std::env::consts::ARCH.to_string(),
    }
}

fn uname_release() -> String {
    let mut uts = std::mem::MaybeUninit::<libc::utsname>::uninit();
    let result = unsafe { libc::uname(uts.as_mut_ptr()) };
    if result != 0 {
        return String::new();
    }
    let uts = unsafe { uts.assume_init() };
    let release = unsafe { std::ffi::CStr::from_ptr(uts.release.as_ptr()) };
    release.to_string_lossy().to_string()
}

pub fn system_info() -> SystemInfo {
    let os_release = fs::read_to_string("/etc/os-release").unwrap_or_default();
    system_info_from_parts(&os_release, &uname_release())
}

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

pub fn open_url(url: &str) -> Result<(), String> {
    let mut cmd = Command::new("xdg-open");
    cmd.arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd.spawn()
        .map(|_| ())
        .map_err(|err| format!("failed to open {url}: {err}"))
}

pub fn app_name_from_path(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?.trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

const SYSTEM_HELPER_PREFIXES: [&str; 5] = [
    "/usr/libexec/",
    "/usr/sbin/",
    "/sbin/",
    "/lib/",
    "/lib64/",
];

fn is_system_helper_path(path: &Path) -> bool {
    let text = path.to_string_lossy();
    if SYSTEM_HELPER_PREFIXES
        .iter()
        .any(|prefix| text.starts_with(prefix))
    {
        return true;
    }
    for prefix in ["/usr/lib/", "/usr/lib64/"] {
        if let Some(rest) = text.strip_prefix(prefix) {
            // Debian and other distros keep applications in
            // /usr/lib/<app>/<app> (for example Firefox ESR/Thunderbird),
            // while helper binaries live directly in /usr/lib or in
            // unrelated helper directories.
            let Some((dir, file)) = rest.rsplit_once('/') else {
                return true;
            };
            let parent = dir.rsplit('/').next().unwrap_or(dir);
            return parent != file;
        }
    }
    false
}

pub fn collect_processes_from(proc_root: &Path) -> Vec<RunningProcess> {
    let Ok(entries) = fs::read_dir(proc_root) else {
        return Vec::new();
    };
    let mut by_path: BTreeMap<String, Vec<(u32, String)>> = BTreeMap::new();
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let pid_text = file_name.to_string_lossy();
        let Ok(pid) = pid_text.parse::<u32>() else {
            continue;
        };
        let pid_dir = entry.path();
        let comm = fs::read_to_string(pid_dir.join("comm")).unwrap_or_default();
        let name = comm.trim().to_string();
        if name.is_empty() {
            continue;
        }
        let Ok(exe) = fs::read_link(pid_dir.join("exe")) else {
            continue;
        };
        if exe.as_os_str().is_empty() || is_system_helper_path(&exe) {
            continue;
        }
        by_path
            .entry(exe.to_string_lossy().to_string())
            .or_default()
            .push((pid, name));
    }
    let mut processes = Vec::new();
    for (path, mut candidates) in by_path {
        let basename = Path::new(&path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        candidates.sort_by_key(|(pid, _)| *pid);
        let chosen = candidates
            .iter()
            .find(|(_, name)| name.eq_ignore_ascii_case(basename))
            .or_else(|| candidates.first())
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| basename.to_string());
        if !chosen.trim().is_empty() {
            processes.push(RunningProcess {
                name: chosen,
                path,
            });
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
        let hint = if sing_box_hint.is_empty() {
            "the installed sing-box binary"
        } else {
            sing_box_hint
        };
        messages.push(format!(
            "TUN/WireGuard mode needs network permission (CAP_NET_ADMIN) on {hint}. LLG requests privilege escalation (pkexec, graphical sudo prompt, or terminal sudo) to apply missing permissions when you start LLG or install/update dependencies; if that is unavailable, run `sudo setcap cap_net_admin=ep {hint}`."
        ));
    }
    messages
}

fn singbox_resolved_path(layout: &Layout) -> Option<PathBuf> {
    let version = crate::deps::installed_version(layout, "sing-box").or_else(|| {
        crate::manifest::Manifest::embedded()
            .ok()
            .and_then(|manifest| manifest.components.get("sing-box").map(|c| c.version.clone()))
    })?;
    Some(crate::deps::component_dir(layout, "sing-box", &version).join("sing-box"))
}

fn sing_box_path_hint(layout: &Layout) -> String {
    singbox_resolved_path(layout)
        .map(|path| path.to_string_lossy().to_string())
        .unwrap_or_else(|| "the installed sing-box binary".to_string())
}

fn xattr_has_cap_net_admin(data: &[u8]) -> bool {
    if data.len() < 4 {
        return false;
    }
    let magic = u32::from_le_bytes(data[0..4].try_into().unwrap());
    let revision = magic & 0xFF00_0000;
    let required_len = match revision {
        0x0100_0000 => 12,
        0x0200_0000 => 20,
        0x0300_0000 => 24,
        _ => return false,
    };
    if data.len() < required_len || magic & 0x0000_0001 == 0 {
        return false;
    }
    let permitted_low = u32::from_le_bytes(data[4..8].try_into().unwrap());
    permitted_low & (1 << 12) != 0
}

fn file_has_cap_net_admin(path: &Path) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let Ok(cpath) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    let name = CString::new("security.capability").unwrap();
    let mut buffer = [0u8; 64];
    let len = unsafe {
        libc::getxattr(
            cpath.as_ptr(),
            name.as_ptr(),
            buffer.as_mut_ptr() as *mut libc::c_void,
            buffer.len(),
        )
    };
    if len <= 0 {
        return false;
    }
    xattr_has_cap_net_admin(&buffer[..len as usize])
}

fn self_has_cap_net_admin() -> bool {
    if unsafe { libc::geteuid() } == 0 {
        return true;
    }
    fs::read_to_string("/proc/self/status")
        .map(|text| cap_net_admin_from_status(&text))
        .unwrap_or(false)
}

fn executable_file(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path)
            .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

fn find_program(name: &str) -> Option<PathBuf> {
    for dir in ["/usr/bin", "/usr/sbin", "/bin", "/sbin"] {
        let candidate = Path::new(dir).join(name);
        if executable_file(&candidate) {
            return Some(candidate);
        }
    }
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(name);
        if executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn pkexec_setcap_args(setcap: &Path, target: &Path) -> Vec<std::ffi::OsString> {
    vec![
        setcap.as_os_str().to_os_string(),
        std::ffi::OsString::from("cap_net_admin=ep"),
        target.as_os_str().to_os_string(),
    ]
}

fn sudo_setcap_args(setcap: &Path, target: &Path) -> Vec<std::ffi::OsString> {
    vec![
        std::ffi::OsString::from("-S"),
        std::ffi::OsString::from("-p"),
        std::ffi::OsString::from(""),
        setcap.as_os_str().to_os_string(),
        std::ffi::OsString::from("cap_net_admin=ep"),
        target.as_os_str().to_os_string(),
    ]
}

fn terminal_launch_args(prefix: &[&str], sudo: &Path, setcap: &Path, target: &Path) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = prefix
        .iter()
        .map(|arg| std::ffi::OsString::from(*arg))
        .collect();
    args.push(sudo.as_os_str().to_os_string());
    args.push(setcap.as_os_str().to_os_string());
    args.push(std::ffi::OsString::from("cap_net_admin=ep"));
    args.push(target.as_os_str().to_os_string());
    args
}

fn stdio_is_terminal() -> bool {
    unsafe {
        libc::isatty(libc::STDIN_FILENO) == 1 && libc::isatty(libc::STDOUT_FILENO) == 1
    }
}

fn graphical_session() -> bool {
    let present = |name: &str| {
        std::env::var_os(name)
            .map(|value| !value.is_empty())
            .unwrap_or(false)
    };
    present("DISPLAY") || present("WAYLAND_DISPLAY")
}

fn verify_capability_after(target: &Path, manual: &str, how: &str) -> Result<(), String> {
    if file_has_cap_net_admin(target) {
        Ok(())
    } else {
        Err(format!(
            "{how} completed, but {} still lacks CAP_NET_ADMIN. Run `{manual}` manually, then retry.",
            target.display()
        ))
    }
}

fn run_pkexec_cap_net_admin(
    pkexec: &Path,
    setcap: &Path,
    target: &Path,
    manual: &str,
) -> Result<(), String> {
    let output = Command::new(pkexec)
        .args(pkexec_setcap_args(setcap, target))
        .stdin(Stdio::null())
        .output()
        .map_err(|err| {
            format!(
                "failed to start privilege escalation (pkexec) to grant CAP_NET_ADMIN to {}: {err}. Run `{manual}` manually, then retry.",
                target.display()
            )
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if !stderr.is_empty() {
            stderr
        } else if !stdout.is_empty() {
            stdout
        } else {
            format!("exit status {}", output.status)
        };
        return Err(format!(
            "privilege escalation to grant CAP_NET_ADMIN to {} was cancelled or failed ({detail}). Run `{manual}` manually, then retry.",
            target.display()
        ));
    }
    verify_capability_after(target, manual, "privilege escalation")
}

fn askpass_password() -> Option<Result<String, String>> {
    for (program, args) in [
        ("zenity", vec!["--password", "--title=LLG administrator permission"]),
        ("kdialog", vec!["--password", "LLG administrator permission"]),
    ] {
        let Some(path) = find_program(program) else {
            continue;
        };
        let output = match Command::new(&path).args(&args).output() {
            Ok(output) => output,
            Err(_) => continue,
        };
        if !output.status.success() {
            return Some(Err(format!(
                "privilege escalation was cancelled ({program}). Click Start LLG again to retry."
            )));
        }
        let password = String::from_utf8_lossy(&output.stdout)
            .trim_end_matches(['\r', '\n'])
            .to_string();
        if password.is_empty() {
            return Some(Err(
                "privilege escalation was cancelled (empty password). Click Start LLG again to retry."
                    .to_string(),
            ));
        }
        return Some(Ok(password));
    }
    None
}

fn run_sudo_with_password(
    sudo: &Path,
    setcap: &Path,
    target: &Path,
    password: &str,
    manual: &str,
) -> Result<(), String> {
    use std::io::Write;
    let mut child = Command::new(sudo)
        .args(sudo_setcap_args(setcap, target))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| {
            format!(
                "failed to start sudo to grant CAP_NET_ADMIN to {}: {err}. Run `{manual}` manually, then retry.",
                target.display()
            )
        })?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(password.as_bytes());
        let _ = stdin.write_all(b"\n");
    }
    let output = child.wait_with_output().map_err(|err| {
        format!(
            "failed waiting for sudo to grant CAP_NET_ADMIN to {}: {err}. Run `{manual}` manually, then retry.",
            target.display()
        )
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let detail = if stderr.is_empty() {
            format!("exit status {}", output.status)
        } else {
            stderr
        };
        return Err(format!(
            "sudo could not grant CAP_NET_ADMIN to {} ({detail}). Run `{manual}` manually, then retry.",
            target.display()
        ));
    }
    verify_capability_after(target, manual, "sudo setcap")
}

fn run_terminal_sudo(
    terminal: &Path,
    args: &[std::ffi::OsString],
    target: &Path,
    manual: &str,
) -> Result<(), String> {
    let status = Command::new(terminal)
        .args(args)
        .status()
        .map_err(|err| {
            format!(
                "failed to start terminal privilege prompt ({}) for {}: {err}. Run `{manual}` manually, then retry.",
                terminal.display(),
                target.display()
            )
        })?;
    if !status.success() {
        return Err(format!(
            "terminal privilege prompt for {} was cancelled or failed ({status}). Run `{manual}` manually, then retry.",
            target.display()
        ));
    }
    verify_capability_after(target, manual, "terminal sudo")
}

fn request_cap_net_admin(target: &Path) -> Result<(), String> {
    let manual = format!(
        "sudo setcap cap_net_admin=ep {}",
        shell_quote(&target.to_string_lossy())
    );
    let Some(setcap) = find_program("setcap") else {
        return Err(format!(
            "{} is missing CAP_NET_ADMIN, but the setcap utility was not found. Install libcap and run `{manual}` manually, then retry.",
            target.display()
        ));
    };
    if let Some(pkexec) = find_program("pkexec") {
        return run_pkexec_cap_net_admin(&pkexec, &setcap, target, &manual);
    }

    if let Some(sudo) = find_program("sudo") {
        if stdio_is_terminal() {
            let status = Command::new(&sudo)
                .args([
                    std::ffi::OsString::from(setcap.as_os_str()),
                    std::ffi::OsString::from("cap_net_admin=ep"),
                    target.as_os_str().to_os_string(),
                ])
                .status()
                .map_err(|err| {
                    format!(
                        "failed to start sudo to grant CAP_NET_ADMIN to {}: {err}. Run `{manual}` manually, then retry.",
                        target.display()
                    )
                })?;
            if !status.success() {
                return Err(format!(
                    "sudo could not grant CAP_NET_ADMIN to {} ({status}). Run `{manual}` manually, then retry.",
                    target.display()
                ));
            }
            return verify_capability_after(target, &manual, "sudo setcap");
        }

        if graphical_session() {
            if let Some(password) = askpass_password() {
                let password = password?;
                return run_sudo_with_password(&sudo, &setcap, target, &password, &manual);
            }

            let terminals: &[(&str, &[&str])] = &[
                ("konsole", &["-e"]),
                ("gnome-terminal", &["--wait", "--"]),
                ("kgx", &["--wait", "-e"]),
                ("ptyxis", &["--standalone", "--"]),
                ("xfce4-terminal", &["--disable-server", "-x"]),
                ("xterm", &["-e"]),
                ("alacritty", &["-e"]),
                ("x-terminal-emulator", &["-e"]),
                ("xdg-terminal-exec", &["--"]),
            ];
            for (name, prefix) in terminals {
                let Some(terminal) = find_program(name) else {
                    continue;
                };
                let args = terminal_launch_args(prefix, &sudo, &setcap, target);
                return run_terminal_sudo(&terminal, &args, target, &manual);
            }
        }
    }

    Err(format!(
        "{} is missing CAP_NET_ADMIN, and no privilege escalation method is available (pkexec or sudo terminal/graphical prompt). Run `{manual}` manually, then retry.",
        target.display()
    ))
}

const APP_ICONS: &[(u32, &[u8])] = &[
    (16, include_bytes!("../../assets/icons/llg-16.png")),
    (24, include_bytes!("../../assets/icons/llg-24.png")),
    (32, include_bytes!("../../assets/icons/llg-32.png")),
    (48, include_bytes!("../../assets/icons/llg-48.png")),
    (64, include_bytes!("../../assets/icons/llg-64.png")),
    (128, include_bytes!("../../assets/icons/llg-128.png")),
    (256, include_bytes!("../../assets/icons/llg-256.png")),
    (512, include_bytes!("../../assets/llg-icon.png")),
];

fn desktop_exec_quote(path: &Path) -> String {
    let value = path.to_string_lossy();
    let escaped = value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('`', "\\`")
        .replace('$', "\\$");
    format!("\"{escaped}\"")
}

fn desktop_entry_text(executable: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nVersion=1.0\nName=LossLessGaming\nComment=Route selected games through WireGuard + UDPspeeder\nExec={}\nIcon=llg\nTerminal=false\nCategories=Network;Utility;\nStartupNotify=true\nStartupWMClass=llg\n",
        desktop_exec_quote(executable)
    )
}

fn install_desktop_integration_in(data_home: &Path, executable: &Path) -> Result<bool, String> {
    let mut changed = false;
    for (size, bytes) in APP_ICONS {
        let path = data_home
            .join("icons")
            .join("hicolor")
            .join(format!("{size}x{size}"))
            .join("apps")
            .join("llg.png");
        changed |= crate::assets::write_if_changed(&path, bytes, false)?;
    }
    let desktop_path = data_home.join("applications").join("llg.desktop");
    let desktop = desktop_entry_text(executable);
    changed |= crate::assets::write_if_changed(&desktop_path, desktop.as_bytes(), false)?;
    Ok(changed)
}

fn xdg_data_home() -> Result<PathBuf, String> {
    if let Some(raw) = std::env::var_os("XDG_DATA_HOME") {
        let path = PathBuf::from(raw);
        if !path.as_os_str().is_empty() && path.is_absolute() {
            return Ok(path);
        }
    }
    let home = std::env::var_os("HOME")
        .ok_or_else(|| "HOME is not set; cannot determine user data directory".to_string())?;
    Ok(PathBuf::from(home).join(".local").join("share"))
}

pub fn install_desktop_integration() -> Result<(), String> {
    let data_home = xdg_data_home()?;
    let executable = std::env::current_exe()
        .map_err(|err| format!("cannot locate current executable: {err}"))?;
    install_desktop_integration_in(&data_home, &executable)?;
    Ok(())
}

pub fn ensure_runtime_permissions(layout: &Layout) -> Result<(), String> {
    if !Path::new("/dev/net/tun").exists() {
        return Err(
            "TUN device (/dev/net/tun) was not found. Enable TUN support or load the tun module on your system."
                .to_string(),
        );
    }
    if self_has_cap_net_admin() {
        return Ok(());
    }
    let Some(target) = singbox_resolved_path(layout).filter(|path| path.is_file()) else {
        return Ok(());
    };
    if file_has_cap_net_admin(&target) {
        return Ok(());
    }
    request_cap_net_admin(&target)
}

pub fn prerequisite_guidance(layout: &Layout) -> Vec<String> {
    let tun_exists = Path::new("/dev/net/tun").exists();
    let path = singbox_resolved_path(layout);
    let has_cap = self_has_cap_net_admin()
        || path
            .as_deref()
            .map(file_has_cap_net_admin)
            .unwrap_or(false);
    let hint = path
        .map(|path| path.to_string_lossy().to_string())
        .unwrap_or_else(|| "the installed sing-box binary".to_string());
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

pub fn ensure_tunnel_route(_layout: &Layout) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::RunningProcess;
    use std::fs;
    use std::path::Path;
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
        assert!(no_cap
            .iter()
            .any(|m| m.contains("privilege escalation") && m.contains("CAP_NET_ADMIN")));
        assert!(prereq_guidance_from(true, true, "").is_empty());
    }

    #[test]
    fn pkexec_setcap_command_uses_net_admin_on_exact_binary() {
        let args = pkexec_setcap_args(
            Path::new("/usr/bin/setcap"),
            Path::new("/home/u/.local/share/llg/deps/sing-box/1.14.11/sing-box"),
        );
        assert_eq!(args.len(), 3);
        assert_eq!(args[0], std::ffi::OsString::from("/usr/bin/setcap"));
        assert_eq!(args[1], std::ffi::OsString::from("cap_net_admin=ep"));
        assert_eq!(
            args[2],
            std::ffi::OsString::from("/home/u/.local/share/llg/deps/sing-box/1.14.11/sing-box")
        );
        assert_eq!(shell_quote("/tmp/a b'c"), "'/tmp/a b'\\''c'");
    }

    #[test]
    fn sudo_and_terminal_setcap_arguments_target_exact_binary() {
        let setcap = Path::new("/usr/bin/setcap");
        let target = Path::new("/home/u/.local/share/llg/deps/sing-box/1.14.11/sing-box");
        let sudo = Path::new("/usr/bin/sudo");
        let args = sudo_setcap_args(setcap, target);
        assert_eq!(
            args,
            vec![
                std::ffi::OsString::from("-S"),
                std::ffi::OsString::from("-p"),
                std::ffi::OsString::from(""),
                std::ffi::OsString::from("/usr/bin/setcap"),
                std::ffi::OsString::from("cap_net_admin=ep"),
                std::ffi::OsString::from("/home/u/.local/share/llg/deps/sing-box/1.14.11/sing-box"),
            ]
        );
        let terminal_args = terminal_launch_args(&["--wait", "--"], sudo, setcap, target);
        assert_eq!(terminal_args[0], std::ffi::OsString::from("--wait"));
        assert_eq!(terminal_args[1], std::ffi::OsString::from("--"));
        assert_eq!(terminal_args[2], std::ffi::OsString::from("/usr/bin/sudo"));
        assert_eq!(terminal_args[4], std::ffi::OsString::from("cap_net_admin=ep"));
    }

    #[test]
    fn desktop_integration_installs_entry_and_icons() {
        let tmp = TempDir::new().unwrap();
        let data_home = tmp.path().join("share");
        let executable = Path::new("/home/u/My Apps/llg-linux-x86_64");
        assert!(install_desktop_integration_in(&data_home, executable).unwrap());
        assert!(!install_desktop_integration_in(&data_home, executable).unwrap());
        let desktop =
            fs::read_to_string(data_home.join("applications/llg.desktop")).unwrap();
        assert!(desktop.contains("Name=LossLessGaming"), "{desktop}");
        assert!(desktop.contains("Icon=llg"), "{desktop}");
        assert!(desktop.contains("StartupWMClass=llg"), "{desktop}");
        assert!(
            desktop.contains("Exec=\"/home/u/My Apps/llg-linux-x86_64\""),
            "{desktop}"
        );
        for size in [16, 24, 32, 48, 64, 128, 256, 512] {
            let path = data_home.join(format!(
                "icons/hicolor/{size}x{size}/apps/llg.png"
            ));
            let bytes = fs::read(&path).unwrap();
            assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"), "{}", path.display());
        }
    }

    #[test]
    fn parse_os_release_handles_quotes_and_fallbacks() {
        let text = "NAME=\"CachyOS Linux\"\nPRETTY_NAME=\"CachyOS\"\nID=cachyos\nVERSION_ID=\"1\"\nBUILD_ID=rolling\n";
        let parsed = parse_os_release(text);
        assert_eq!(parsed.get("PRETTY_NAME").map(String::as_str), Some("CachyOS"));
        assert_eq!(parsed.get("ID").map(String::as_str), Some("cachyos"));
        let info = system_info_from_parts(text, "7.4.0-2-cachyos");
        assert_eq!(info.os, "linux");
        assert_eq!(info.arch, std::env::consts::ARCH);
        assert_eq!(info.distro, "CachyOS");
        assert_eq!(info.version, "1");
        assert_eq!(info.build, "rolling");
        assert_eq!(info.kernel_version, "7.4.0-2-cachyos");

        let fallback = system_info_from_parts("", "");
        assert_eq!(fallback.distro, "Linux");
        assert_eq!(fallback.version, "unknown");
        assert_eq!(fallback.build, "unknown");
        assert_eq!(fallback.kernel_version, "unknown");

        let name_only = system_info_from_parts("NAME=\"Test Distro\"\nVERSION=\"42\"\n", "6.1.0");
        assert_eq!(name_only.distro, "Test Distro");
        assert_eq!(name_only.version, "42");
    }

    #[test]
    fn file_capability_xattr_parser_recognizes_cap_net_admin() {
        let mut v2 = vec![0u8; 20];
        v2[0..4].copy_from_slice(&(0x0200_0001u32).to_le_bytes());
        v2[4..8].copy_from_slice(&(1u32 << 12).to_le_bytes());
        assert!(xattr_has_cap_net_admin(&v2));

        let mut no_effective = v2.clone();
        no_effective[0..4].copy_from_slice(&0x0200_0000u32.to_le_bytes());
        assert!(!xattr_has_cap_net_admin(&no_effective));

        let mut wrong_cap = v2.clone();
        wrong_cap[4..8].copy_from_slice(&(1u32 << 10).to_le_bytes());
        assert!(!xattr_has_cap_net_admin(&wrong_cap));

        let mut rev1 = vec![0u8; 12];
        rev1[0..4].copy_from_slice(&(0x0100_0001u32).to_le_bytes());
        rev1[4..8].copy_from_slice(&(1u32 << 12).to_le_bytes());
        assert!(xattr_has_cap_net_admin(&rev1));
        assert!(!xattr_has_cap_net_admin(&rev1[..8]));
        assert!(!xattr_has_cap_net_admin(&[]));
        assert!(!file_has_cap_net_admin(Path::new("/nonexistent/sing-box")));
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
    fn collect_processes_keeps_apps_under_usr_lib_and_dedupes_by_exe() {
        let tmp = TempDir::new().unwrap();
        make_proc_entry(tmp.path(), "90", Some("Web Content"), Some("/usr/lib/firefox/firefox"));
        make_proc_entry(tmp.path(), "91", Some("forkserver"), Some("/usr/lib/firefox/firefox"));
        make_proc_entry(tmp.path(), "92", Some("firefox"), Some("/usr/lib/firefox/firefox"));
        make_proc_entry(tmp.path(), "93", Some("crashhelper"), Some("/usr/lib/firefox/crashhelper"));
        make_proc_entry(tmp.path(), "94", Some("firefox-esr"), Some("/usr/lib/firefox-esr/firefox-esr"));
        make_proc_entry(tmp.path(), "95", Some("helper"), Some("/usr/lib/x/helper"));
        let result = collect_processes_from(tmp.path());
        assert_eq!(
            result,
            vec![
                RunningProcess {
                    name: "firefox".to_string(),
                    path: "/usr/lib/firefox/firefox".to_string(),
                },
                RunningProcess {
                    name: "firefox-esr".to_string(),
                    path: "/usr/lib/firefox-esr/firefox-esr".to_string(),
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
