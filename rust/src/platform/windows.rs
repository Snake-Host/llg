//! Windows platform implementation: paths, process control, tunnel lifecycle.

use super::windows_parse::{
    app_name_from_path as parse_app_name_from_path, collect_running_processes,
    parse_cim_processes, select_throne_processes, WinProcessInfo,
};
use super::RunningProcess;
use crate::assets::{self, Layout};
use crate::wgconfig::parse_wg_config;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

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

pub fn legacy_throne_db_path() -> Option<PathBuf> {
    let legacy = assets::default_home()
        .join("client")
        .join("windows")
        .join("Throne")
        .join("config")
        .join("throne.db");
    if legacy.is_file() {
        Some(legacy)
    } else {
        None
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    PathBuf::from(value)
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
    let parent = portable
        .parent()
        .ok_or_else(|| format!("invalid Throne database path: {}", portable.display()))?;
    fs::create_dir_all(parent)
        .map_err(|err| format!("failed to create {}: {}", parent.display(), err))?;
    let pid = std::process::id();
    let tmp_main = parent.join(format!(".throne.db.migrate-{pid}"));
    let _ = fs::remove_file(&tmp_main);
    if let Err(err) = fs::copy(legacy, &tmp_main) {
        let _ = fs::remove_file(&tmp_main);
        return Err(format!(
            "failed to migrate Throne database {} to {}: {}",
            legacy.display(),
            portable.display(),
            err
        ));
    }
    let _ = assets::set_file_mode(&tmp_main, false, true);
    fs::rename(&tmp_main, &portable).map_err(|err| {
        let _ = fs::remove_file(&tmp_main);
        format!(
            "failed to install migrated Throne database {}: {}",
            portable.display(),
            err
        )
    })?;
    for suffix in ["-wal", "-shm"] {
        let src = with_suffix(legacy, suffix);
        if src.is_file() {
            let dst = with_suffix(&portable, suffix);
            let tmp_side = with_suffix(&portable, &format!("{suffix}.tmp-{pid}"));
            if fs::copy(&src, &tmp_side).is_ok() {
                let _ = fs::remove_file(&dst);
                let _ = fs::rename(&tmp_side, &dst);
            }
        }
    }
    Ok(true)
}

fn query_processes(script: &str) -> Result<Vec<WinProcessInfo>, String> {
    let output = crate::win::run_powershell(script)?;
    parse_cim_processes(&output)
}

fn query_throne_processes() -> Result<Vec<WinProcessInfo>, String> {
    query_processes(
        "Get-CimInstance Win32_Process -Filter \"Name='Throne.exe' OR Name='ThroneCore.exe'\" | Select-Object ProcessId,ParentProcessId,Name,ExecutablePath,CommandLine | ConvertTo-Json -Compress",
    )
}

pub fn throne_running_for_layout(layout: &Layout) -> bool {
    let Ok(processes) = query_throne_processes() else {
        return false;
    };
    let (gui_pids, core_pids) =
        select_throne_processes(&processes, &portable_data_dir(layout));
    !gui_pids.is_empty() || !core_pids.is_empty()
}

pub fn any_throne_running() -> bool {
    crate::win::throne_running()
}

pub fn tunnel_present_for_layout(_layout: &Layout) -> bool {
    let script = "$s = Get-Service -Name 'WireGuardTunnel$llg-wg' -ErrorAction SilentlyContinue; if ($s) { 'yes' } else { 'no' }";
    match crate::win::run_powershell(script) {
        Ok(output) => output.trim().eq_ignore_ascii_case("yes"),
        Err(_) => false,
    }
}

pub fn stop_throne_for_layout(layout: &Layout) -> Result<(), String> {
    let data_dir = portable_data_dir(layout);
    let processes = query_throne_processes().unwrap_or_default();
    let (gui_pids, core_pids) = select_throne_processes(&processes, &data_dir);
    let tunnel_present = tunnel_present_for_layout(layout);
    if gui_pids.is_empty() && core_pids.is_empty() && !tunnel_present {
        return Err("Throne is not running.".to_string());
    }
    let mut all_pids = gui_pids.clone();
    all_pids.extend(core_pids.iter().copied());
    all_pids.sort_unstable();
    all_pids.dedup();
    if !all_pids.is_empty() {
        let gui_list = gui_pids
            .iter()
            .map(|pid| pid.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let all_list = all_pids
            .iter()
            .map(|pid| pid.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let script = format!(
            "$gui = @({gui_list}); $all = @({all_list}); \
foreach ($procId in $gui) {{ try {{ $p = Get-Process -Id $procId -ErrorAction Stop; if ($p.MainWindowHandle -ne 0) {{ $null = $p.CloseMainWindow() }} }} catch {{}} }}; \
$deadline = (Get-Date).AddSeconds(4); \
while ((Get-Date) -lt $deadline) {{ $left = @($all | Where-Object {{ Get-Process -Id $_ -ErrorAction SilentlyContinue }}); if ($left.Count -eq 0) {{ break }}; Start-Sleep -Milliseconds 200 }}; \
foreach ($procId in $all) {{ try {{ Stop-Process -Id $procId -Force -ErrorAction Stop }} catch {{}} }}; \
Start-Sleep -Milliseconds 500"
        );
        crate::win::run_powershell(&script)
            .map_err(|err| format!("failed to close Throne: {err}"))?;
        let remaining = query_throne_processes().unwrap_or_default();
        let (left_gui, left_core) = select_throne_processes(&remaining, &data_dir);
        if !left_gui.is_empty() || !left_core.is_empty() {
            return Err("Could not stop Throne. Close it manually and try again.".to_string());
        }
    }
    if tunnel_present_for_layout(layout) {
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
    if peer.trim().is_empty() || peer == "127.0.0.1" {
        return Err(
            "Could not detect this PC's LAN IPv4 address for the local WireGuard peer."
                .to_string(),
        );
    }
    let conf_path = layout.kernel_wg_conf();
    let kernel_text = wg.render_kernel_config(&peer)?;
    assets::write_if_changed(&conf_path, kernel_text.as_bytes(), false)?;
    crate::win::ensure_tunnel(&conf_path)?;
    let script = "$svc = Get-Service -Name 'WireGuardTunnel$llg-wg' -ErrorAction SilentlyContinue; if (-not $svc) { throw 'WireGuard tunnel service llg-wg was not created.' }; Set-Service -Name 'WireGuardTunnel$llg-wg' -StartupType Manual -ErrorAction Stop";
    crate::win::run_powershell(script)
        .map_err(|err| format!("failed to configure llg-wg tunnel service: {err}"))?;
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

pub fn lan_ipv4() -> Result<String, String> {
    crate::win::lan_ipv4()
}

pub fn running_processes() -> Vec<RunningProcess> {
    let script = "Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,Name,ExecutablePath | ConvertTo-Json -Compress";
    let processes = query_processes(script).unwrap_or_default();
    let system_root = env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
    collect_running_processes(&processes, Path::new(&system_root))
}

pub fn app_name_from_path(path: &Path) -> Option<String> {
    parse_app_name_from_path(path)
}
