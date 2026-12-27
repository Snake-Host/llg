//! Windows platform implementation: paths, process control, tunnel lifecycle.

use super::windows_parse::{
    app_name_from_path as parse_app_name_from_path, firewall_allow_rules_script,
    parse_cim_processes, select_llg_extra_core_processes,
    select_throne_processes, WinProcessInfo,
};
use super::RunningProcess;
use crate::assets::{self, Layout};
use crate::wgconfig::parse_wg_config;
use std::env;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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

pub fn portable_throne_db_path(layout: &Layout) -> PathBuf {
    portable_data_dir(layout).join("config").join("throne.db")
}

fn legacy_default_home() -> PathBuf {
    if let Ok(value) = env::var("LOCALAPPDATA") {
        if !value.trim().is_empty() {
            return PathBuf::from(value).join("LLG");
        }
    }
    if let Ok(value) = env::var("USERPROFILE") {
        if !value.trim().is_empty() {
            return PathBuf::from(value).join("AppData").join("Local").join("LLG");
        }
    }
    PathBuf::from(".llg")
}

pub fn legacy_throne_db_path(layout: &Layout) -> Option<PathBuf> {
    let relative = Path::new("client")
        .join("windows")
        .join("Throne")
        .join("config")
        .join("throne.db");
    let mut candidates = vec![layout.home.join(&relative)];
    if !cfg!(test) {
        let fallback = legacy_default_home().join(&relative);
        if fallback != layout.home.join(&relative) {
            candidates.push(fallback);
        }
    }
    candidates.into_iter().find(|path| path.is_file())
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

fn query_processes(script: &str) -> Result<Vec<WinProcessInfo>, String> {
    let output = crate::win::run_powershell(script)?;
    parse_cim_processes(&output)
}

fn query_throne_processes() -> Result<Vec<WinProcessInfo>, String> {
    query_processes(
        "Get-CimInstance Win32_Process -Filter \"Name='Throne.exe' OR Name='ThroneCore.exe' OR Name='llg.exe'\" | Select-Object ProcessId,ParentProcessId,Name,ExecutablePath,CommandLine | ConvertTo-Json -Compress",
    )
}

fn query_tunnel_present() -> Result<bool, String> {
    let script = "$s = Get-Service -Name 'WireGuardTunnel$llg-wg' -ErrorAction SilentlyContinue; if ($s) { 'yes' } else { 'no' }";
    let output = crate::win::run_powershell(script)?;
    let trimmed = output.trim();
    if trimmed.eq_ignore_ascii_case("yes") {
        Ok(true)
    } else if trimmed.eq_ignore_ascii_case("no") {
        Ok(false)
    } else {
        Err(format!(
            "unexpected llg-wg tunnel service status from PowerShell: '{trimmed}'"
        ))
    }
}

pub fn throne_running_checked(layout: &Layout) -> Result<bool, String> {
    let processes = query_throne_processes()?;
    let (gui_pids, core_pids) =
        select_throne_processes(&processes, &portable_data_dir(layout));
    Ok(!gui_pids.is_empty() || !core_pids.is_empty())
}

pub fn throne_running_for_layout(layout: &Layout) -> bool {
    // Fail conservatively so a failed process query cannot bypass Throne-closed guards.
    throne_running_checked(layout).unwrap_or(true)
}

pub fn any_throne_running() -> bool {
    crate::win::throne_running()
}

pub fn throne_running_for_status(layout: &Layout) -> Result<bool, String> {
    if throne_running_checked(layout)? {
        return Ok(true);
    }
    // A non-elevated status query cannot read CommandLine/ExecutablePath of
    // elevated Throne processes. Fall back to a process-name check for status.
    crate::win::throne_running_checked()
}

pub fn tunnel_present_checked(_layout: &Layout) -> Result<bool, String> {
    query_tunnel_present()
}

pub fn tunnel_present_for_layout(_layout: &Layout) -> bool {
    tunnel_present_checked(_layout).unwrap_or(true)
}

pub fn stop_throne_for_layout(layout: &Layout) -> Result<(), String> {
    let data_dir = portable_data_dir(layout);
    let processes = query_throne_processes()
        .map_err(|err| format!("failed to check Throne processes: {err}"))?;
    let (gui_pids, core_pids) = select_throne_processes(&processes, &data_dir);
    let extra_pids = select_llg_extra_core_processes(&processes, &layout.self_exe);
    let tunnel_present = query_tunnel_present()
        .map_err(|err| format!("failed to check llg-wg tunnel service: {err}"))?;
    if gui_pids.is_empty()
        && core_pids.is_empty()
        && extra_pids.is_empty()
        && !tunnel_present
    {
        return Err("Throne is not running.".to_string());
    }
    if !gui_pids.is_empty() || !core_pids.is_empty() || !extra_pids.is_empty() {
        if !gui_pids.is_empty() {
            let gui_list = gui_pids
                .iter()
                .map(|pid| pid.to_string())
                .collect::<Vec<_>>()
                .join(",");
            let script = format!(
                "$gui = @({gui_list}); \
foreach ($procId in $gui) {{ try {{ $p = Get-Process -Id $procId -ErrorAction Stop; if ($p.ProcessName -eq 'Throne' -and $p.MainWindowHandle -ne 0) {{ $null = $p.CloseMainWindow() }} }} catch {{}} }}; \
$deadline = (Get-Date).AddSeconds(4); \
while ((Get-Date) -lt $deadline) {{ $left = @($gui | Where-Object {{ Get-Process -Id $_ -ErrorAction SilentlyContinue }}); if ($left.Count -eq 0) {{ break }}; Start-Sleep -Milliseconds 200 }}"
            );
            crate::win::run_powershell(&script)
                .map_err(|err| format!("failed to close Throne: {err}"))?;
        }
        let remaining = query_throne_processes()
            .map_err(|err| format!("failed to re-check Throne processes: {err}"))?;
        let (left_gui, left_core) = select_throne_processes(&remaining, &data_dir);
        let mut left_pids = left_gui;
        left_pids.extend(left_core);
        left_pids.extend(select_llg_extra_core_processes(
            &remaining,
            &layout.self_exe,
        ));
        left_pids.sort_unstable();
        left_pids.dedup();
        if !left_pids.is_empty() {
            let pid_list = left_pids
                .iter()
                .map(|pid| pid.to_string())
                .collect::<Vec<_>>()
                .join(",");
            let script = format!(
                "$pids = @({pid_list}); \
foreach ($procId in $pids) {{ try {{ $p = Get-Process -Id $procId -ErrorAction Stop; if ($p.ProcessName -in @('Throne','ThroneCore','llg')) {{ Stop-Process -Id $procId -Force -ErrorAction Stop }} }} catch {{}} }}; \
Start-Sleep -Milliseconds 500"
            );
            crate::win::run_powershell(&script)
                .map_err(|err| format!("failed to stop Throne: {err}"))?;
        }
        let after = query_throne_processes()
            .map_err(|err| format!("failed to verify Throne stopped: {err}"))?;
        let (still_gui, still_core) = select_throne_processes(&after, &data_dir);
        let still_extra = select_llg_extra_core_processes(&after, &layout.self_exe);
        if !still_gui.is_empty() || !still_core.is_empty() || !still_extra.is_empty() {
            return Err("Could not stop Throne. Close it manually and try again.".to_string());
        }
    }
    if query_tunnel_present()
        .map_err(|err| format!("failed to check llg-wg tunnel service: {err}"))?
    {
        let script = r#"$wg = 'C:\Program Files\WireGuard\wireguard.exe'
if (-not (Test-Path -LiteralPath $wg)) { throw "WireGuard for Windows is not installed ($wg missing)." }
& $wg /uninstalltunnelservice 'llg-wg' | Out-Null
$deadline = (Get-Date).AddSeconds(10)
while ((Get-Date) -lt $deadline -and (Get-Service -Name 'WireGuardTunnel$llg-wg' -ErrorAction SilentlyContinue)) { Start-Sleep -Milliseconds 300 }
if (Get-Service -Name 'WireGuardTunnel$llg-wg' -ErrorAction SilentlyContinue) { throw 'llg-wg tunnel service did not stop.' }"#;
        crate::win::run_powershell(script)
            .map_err(|err| format!("failed to stop llg-wg tunnel service: {err}"))?;
    }
    Ok(())
}

pub fn ensure_firewall_allows(rules: &[(String, PathBuf)]) -> Result<(), String> {
    if rules.is_empty() {
        return Ok(());
    }
    let mut payload = String::new();
    for (rule_name, exe_path) in rules {
        if !payload.is_empty() {
            payload.push('\n');
        }
        payload.push_str(rule_name);
        payload.push('|');
        payload.push_str(&exe_path.to_string_lossy());
    }
    crate::win::run_powershell_with_env(
        firewall_allow_rules_script(),
        &[("LLG_FIREWALL_RULES", payload.as_str())],
    )
    .map(|_| ())
    .map_err(|err| format!("failed to configure Windows Firewall rules: {err}"))
}

pub fn wireguard_firewall_executable() -> Option<PathBuf> {
    let path = PathBuf::from(r"C:\Program Files\WireGuard\wireguard.exe");
    path.is_file().then_some(path)
}

pub fn prepare_throne_start(layout: &Layout) -> Result<(), String> {
    let source = layout.wireguard_conf();
    if !source.is_file() {
        return Err(format!(
            "WireGuard config not found: {}. Import a WireGuard config first.",
            source.display()
        ));
    }
    let wg = parse_wg_config(&source)?;
    let peer = lan_ipv4()?;
    let conf_path = layout.kernel_wg_conf();
    let kernel_text = wg.render_kernel_config(&peer)?;
    assets::write_if_changed(&conf_path, kernel_text.as_bytes(), true)?;
    crate::win::ensure_tunnel(&conf_path)?;
    Ok(())
}

pub fn launch_throne(layout: &Layout, throne_exe: &Path) -> Result<(), String> {
    let mut cmd = Command::new(throne_exe);
    if let Some(parent) = throne_exe.parent() {
        cmd.current_dir(parent);
    }
    cmd.arg("-appdata").arg(portable_data_dir(layout));
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd.spawn()
        .map(|_| ())
        .map_err(|err| format!("failed to start Throne ({}): {}", throne_exe.display(), err))
}

pub fn prerequisite_guidance() -> Vec<String> {
    Vec::new()
}

pub fn process_identity(pid: u32) -> Option<super::ProcessIdentity> {
    super::windows_process::process_identity(pid)
}

pub fn process_alive(identity: &super::ProcessIdentity) -> bool {
    super::windows_process::process_alive(identity)
}

pub fn terminate_process(identity: &super::ProcessIdentity) -> Result<(), String> {
    super::windows_process::terminate_process(identity)
}

pub fn open_path(path: &Path) -> Result<(), String> {
    super::windows_process::open_path(path)
}

pub fn ensure_tunnel_route() -> Result<(), String> {
    super::windows_network::ensure_tunnel_route()
}

pub fn lan_ipv4() -> Result<String, String> {
    super::windows_network::lan_ipv4()
}

pub fn running_processes() -> Result<Vec<RunningProcess>, String> {
    super::windows_process::running_processes()
}

pub fn app_name_from_path(path: &Path) -> Option<String> {
    parse_app_name_from_path(path)
}
