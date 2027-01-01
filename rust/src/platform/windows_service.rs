use crate::assets::Layout;
use crate::wgconfig::parse_wg_config;
use crate::platform::TunnelStatus;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::System::Services::{
    ChangeServiceConfigW, CloseServiceHandle, OpenSCManagerW, OpenServiceW,
    QueryServiceConfigW, QueryServiceStatusEx, StartServiceW, ENUM_SERVICE_TYPE,
    QUERY_SERVICE_CONFIGW, SC_HANDLE, SC_MANAGER_CONNECT, SC_STATUS_PROCESS_INFO,
    SERVICE_CHANGE_CONFIG, SERVICE_DEMAND_START, SERVICE_ERROR, SERVICE_NO_CHANGE,
    SERVICE_QUERY_CONFIG, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START,
    SERVICE_STATUS_PROCESS,
};

const SERVICE_NAME: &str = "WireGuardTunnel$llg-wg";
const WIREGUARD_EXE: &str = r"C:\Program Files\WireGuard\wireguard.exe";
const CREATE_NO_WINDOW: u32 = 0x08000000;

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wireguard_exe() -> Result<std::path::PathBuf, String> {
    let path = std::path::PathBuf::from(WIREGUARD_EXE);
    if !path.is_file() {
        return Err(format!(
            "WireGuard for Windows is not installed ({WIREGUARD_EXE} missing). Run LLG setup or Check dependency updates."
        ));
    }
    Ok(path)
}

unsafe fn open_service(access: u32) -> Result<Option<SC_HANDLE>, String> {
    let scm = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT)
        .map_err(|err| format!("failed to open Service Control Manager: {err}"))?;
    let name = wide(SERVICE_NAME);
    let service = OpenServiceW(scm, PCWSTR(name.as_ptr()), access);
    let _ = CloseServiceHandle(scm);
    match service {
        Ok(handle) => Ok(Some(handle)),
        Err(err) if err.code().0 == 0x80070424u32 as i32 => Ok(None),
        Err(err) => Err(format!("failed to open {SERVICE_NAME}: {err}")),
    }
}

unsafe fn service_config(service: SC_HANDLE) -> Result<(Option<String>, bool), String> {
    let mut needed = 0u32;
    let _ = QueryServiceConfigW(service, None, 0, &mut needed);
    if needed == 0 {
        return Ok((None, false));
    }
    let mut buffer = vec![0u64; ((needed as usize) + 7) / 8];
    QueryServiceConfigW(
        service,
        Some(buffer.as_mut_ptr() as *mut QUERY_SERVICE_CONFIGW),
        needed,
        &mut needed,
    )
    .map_err(|err| format!("failed to query {SERVICE_NAME} config: {err}"))?;
    let config = &*(buffer.as_ptr() as *const QUERY_SERVICE_CONFIGW);
    let path = if config.lpBinaryPathName.0.is_null() {
        None
    } else {
        let mut len = 0usize;
        while *config.lpBinaryPathName.0.add(len) != 0 {
            len += 1;
        }
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(
            config.lpBinaryPathName.0,
            len,
        )))
    };
    let manual = config.dwStartType == SERVICE_DEMAND_START;
    Ok((path, manual))
}

unsafe fn service_running(service: SC_HANDLE) -> Result<bool, String> {
    let mut status = SERVICE_STATUS_PROCESS::default();
    let mut needed = 0u32;
    let slice = std::slice::from_raw_parts_mut(
        &mut status as *mut SERVICE_STATUS_PROCESS as *mut u8,
        std::mem::size_of::<SERVICE_STATUS_PROCESS>(),
    );
    QueryServiceStatusEx(service, SC_STATUS_PROCESS_INFO, Some(slice), &mut needed)
        .map_err(|err| format!("failed to query {SERVICE_NAME} status: {err}"))?;
    Ok(status.dwCurrentState == SERVICE_RUNNING)
}

pub fn status(layout: &Layout) -> Result<TunnelStatus, String> {
    unsafe {
        let Some(service) = open_service(SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG)? else {
            return Ok(TunnelStatus::default());
        };
        let (registered, manual) = service_config(service)?;
        let owned = registered
            .as_deref()
            .map(|path| {
                super::windows_parse::service_command_matches_config(path, &layout.kernel_wg_conf())
            })
            .unwrap_or(false);
        if !owned {
            let _ = CloseServiceHandle(service);
            return Ok(TunnelStatus::default());
        }
        let running = service_running(service)?;
        let _ = CloseServiceHandle(service);
        Ok(TunnelStatus {
            installed: true,
            running,
            manual_startup: manual,
        })
    }
}

fn set_manual_startup() -> Result<(), String> {
    unsafe {
        let Some(service) = open_service(SERVICE_CHANGE_CONFIG)? else {
            return Err(format!("{SERVICE_NAME} is not installed"));
        };
        let result = ChangeServiceConfigW(
            service,
            ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE),
            SERVICE_DEMAND_START,
            SERVICE_ERROR(SERVICE_NO_CHANGE),
            PCWSTR::null(),
            PCWSTR::null(),
            None,
            PCWSTR::null(),
            PCWSTR::null(),
            PCWSTR::null(),
            PCWSTR::null(),
        )
        .map_err(|err| format!("failed to set {SERVICE_NAME} startup to Manual: {err}"));
        let _ = CloseServiceHandle(service);
        result
    }
}

fn run_wireguard(layout: &Layout, args: &[&str]) -> Result<(), String> {
    let exe = match wireguard_exe() {
        Ok(exe) => exe,
        Err(err) => {
            crate::logging::log_component_line(layout, "wireguard", &err);
            return Err(err);
        }
    };
    crate::logging::log_component_line(
        layout,
        "wireguard",
        &format!("running wireguard.exe {}", args.join(" ")),
    );
    let mut cmd = Command::new(&exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let output = cmd
        .output()
        .map_err(|err| format!("failed to run wireguard.exe: {err}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    for line in stdout.lines().filter(|line| !line.trim().is_empty()) {
        crate::logging::log_component_line(
            layout,
            "wireguard",
            &format!("wireguard stdout: {}", line.trim()),
        );
    }
    for line in stderr.lines().filter(|line| !line.trim().is_empty()) {
        crate::logging::log_component_line(
            layout,
            "wireguard",
            &format!("wireguard stderr: {}", line.trim()),
        );
    }
    if !output.status.success() {
        let message = if stderr.is_empty() { stdout } else { stderr };
        crate::logging::log_component_line(
            layout,
            "wireguard",
            &format!("wireguard.exe failed ({}): {message}", output.status),
        );
        return Err(message);
    }
    crate::logging::log_component_line(
        layout,
        "wireguard",
        &format!("wireguard.exe completed ({})", output.status),
    );
    Ok(())
}

fn wait_for_installed(expect_installed: bool, timeout: Duration) -> Result<bool, String> {
    let deadline = Instant::now() + timeout;
    loop {
        let status = status_internal()?;
        if status.installed == expect_installed {
            return Ok(true);
        }
        if Instant::now() >= deadline {
            return Ok(false);
        }
        thread::sleep(Duration::from_millis(200));
    }
}

fn status_internal() -> Result<TunnelStatus, String> {
    unsafe {
        let Some(service) = open_service(SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG)? else {
            return Ok(TunnelStatus::default());
        };
        let running = service_running(service)?;
        let (_, manual) = service_config(service)?;
        let _ = CloseServiceHandle(service);
        Ok(TunnelStatus {
            installed: true,
            running,
            manual_startup: manual,
        })
    }
}

fn wait_for_running(timeout: Duration) -> Result<bool, String> {
    let deadline = Instant::now() + timeout;
    loop {
        if status_internal()?.running {
            return Ok(true);
        }
        if Instant::now() >= deadline {
            return Ok(false);
        }
        thread::sleep(Duration::from_millis(200));
    }
}

pub fn prepare(layout: &Layout) -> Result<(), String> {
    crate::logging::log_component_line(layout, "wireguard", "preparing llg-wg tunnel");
    super::configure_wireguard_manager_ui(layout)?;
    let source = layout.wireguard_conf();
    if !source.is_file() {
        return Err(format!(
            "WireGuard config not found: {}. Import a WireGuard config first.",
            source.display()
        ));
    }
    let wg = parse_wg_config(&source)?;
    let peer = super::windows_network::lan_ipv4()?;
    let conf_path = layout.kernel_wg_conf();
    let kernel_text = wg.render_kernel_config(&peer)?;
    let config_changed = crate::assets::write_if_changed(&conf_path, kernel_text.as_bytes(), true)?;

    let existing = unsafe {
        match open_service(SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG)? {
            Some(service) => {
                let (registered, _) = service_config(service)?;
                let running = service_running(service)?;
                let _ = CloseServiceHandle(service);
                Some((registered, running))
            }
            None => None,
        }
    };
    if let Some((registered, _)) = &existing {
        let owned = registered
            .as_deref()
            .map(|path| super::windows_parse::service_command_matches_config(path, &conf_path))
            .unwrap_or(false);
        if !owned {
            crate::logging::log_component_line(
                layout,
                "wireguard",
                "llg-wg tunnel service belongs to a different LLG_HOME",
            );
            return Err(format!(
                "llg-wg tunnel service belongs to a different LLG_HOME ({}). Stop that LLG instance first.",
                registered.as_deref().unwrap_or("unknown config")
            ));
        }
    }

    let needs_fresh_install = existing.is_none() || config_changed;
    if needs_fresh_install {
        if existing.is_some() {
            run_wireguard(layout, &["/uninstalltunnelservice", "llg-wg"])?;
            if !wait_for_installed(false, Duration::from_secs(10))? {
                crate::logging::log_component_line(
                    layout,
                    "wireguard",
                    "llg-wg tunnel service did not uninstall",
                );
                return Err("llg-wg tunnel service did not uninstall".to_string());
            }
        }
        let conf_text = conf_path.to_string_lossy().to_string();
        run_wireguard(layout, &["/installtunnelservice", &conf_text])?;
        if !wait_for_installed(true, Duration::from_secs(15))? {
            crate::logging::log_component_line(
                layout,
                "wireguard",
                "wireguard.exe did not create the llg-wg tunnel service",
            );
            return Err("wireguard.exe did not create the llg-wg tunnel service".to_string());
        }
        crate::logging::log_component_line(
            layout,
            "wireguard",
            "installed llg-wg tunnel service",
        );
    }

    // `wireguard.exe /installtunnelservice` and SCM transitions can leave the
    // service in StartPending briefly; give it time to reach Running before
    // requesting an explicit start.
    crate::logging::log_component_line(layout, "wireguard", "starting llg-wg tunnel service");
    if !wait_for_running(Duration::from_secs(2))? {
        unsafe {
            let Some(service) = open_service(SERVICE_START | SERVICE_QUERY_STATUS)? else {
                return Err("llg-wg tunnel service was not found".to_string());
            };
            let result = StartServiceW(service, None);
            let _ = CloseServiceHandle(service);
            if let Err(err) = result {
                let already_running = err.code().0 == 0x80070420u32 as i32;
                if !already_running {
                    return Err(format!("failed to start llg-wg tunnel service: {err}"));
                }
            }
        }
    }
    if !wait_for_running(Duration::from_secs(15))? {
        crate::logging::log_component_line(
            layout,
            "wireguard",
            "llg-wg tunnel service did not reach Running state",
        );
        return Err("llg-wg tunnel service did not reach Running state".to_string());
    }
    crate::logging::log_component_line(layout, "wireguard", "llg-wg tunnel service is running");
    set_manual_startup()?;
    crate::logging::log_component_line(
        layout,
        "wireguard",
        "set llg-wg tunnel service startup to Manual",
    );
    super::windows_network::ensure_tunnel_route(layout)?;
    crate::logging::log_component_line(layout, "wireguard", "llg-wg tunnel ready");
    Ok(())
}

pub fn stop(layout: &Layout) -> Result<(), String> {
    let (registered, _) = unsafe {
        let Some(service) = open_service(SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG)? else {
            return Ok(());
        };
        let (registered, manual) = service_config(service)?;
        let _ = CloseServiceHandle(service);
        (registered, manual)
    };
    let owned = registered
        .as_deref()
        .map(|path| super::windows_parse::service_command_matches_config(path, &layout.kernel_wg_conf()))
        .unwrap_or(false);
    if !owned {
        crate::logging::log_component_line(
            layout,
            "wireguard",
            "llg-wg tunnel service belongs to a different LLG_HOME; leaving it running",
        );
        return Err(format!(
            "llg-wg tunnel service belongs to a different LLG_HOME ({}); leaving it running.",
            registered.as_deref().unwrap_or("unknown config")
        ));
    }
    crate::logging::log_component_line(layout, "wireguard", "stopping llg-wg tunnel service");
    run_wireguard(layout, &["/uninstalltunnelservice", "llg-wg"])?;
    if !wait_for_installed(false, Duration::from_secs(10))? {
        // A service that was still starting can take a moment before the
        // uninstall request is honored; retry once within a bounded wait.
        let _ = run_wireguard(layout, &["/uninstalltunnelservice", "llg-wg"]);
        if !wait_for_installed(false, Duration::from_secs(10))? {
            crate::logging::log_component_line(
                layout,
                "wireguard",
                "llg-wg tunnel service did not stop/uninstall",
            );
            return Err("llg-wg tunnel service did not stop/uninstall".to_string());
        }
    }
    crate::logging::log_component_line(layout, "wireguard", "llg-wg tunnel service stopped");
    Ok(())
}
