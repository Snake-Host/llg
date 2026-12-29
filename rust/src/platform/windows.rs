//! Windows platform facade over native Win32 modules.

use super::TunnelStatus;
use crate::assets::Layout;
use super::RunningProcess;
use std::path::{Path, PathBuf};

pub fn system_info() -> super::SystemInfo {
    use super::windows_parse::{format_windows_build, format_windows_distro, format_windows_kernel};
    use std::ffi::c_void;
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegGetValueW, HKEY_LOCAL_MACHINE, REG_DWORD, REG_SZ, REG_VALUE_TYPE, RRF_RT_REG_DWORD,
        RRF_RT_REG_SZ,
    };

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn reg_string(name: &str) -> Option<String> {
        let subkey = wide(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
        let value_name = wide(name);
        let mut buffer = vec![0u16; 1024];
        let mut size = (buffer.len() * 2) as u32;
        let mut value_type = REG_VALUE_TYPE(0);
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(subkey.as_ptr()),
                PCWSTR(value_name.as_ptr()),
                RRF_RT_REG_SZ,
                Some(&mut value_type),
                Some(buffer.as_mut_ptr() as *mut c_void),
                Some(&mut size),
            )
        };
        if status.0 != 0 || value_type != REG_SZ || size < 2 {
            return None;
        }
        let len = ((size as usize) / 2).min(buffer.len());
        let end = buffer[..len]
            .iter()
            .position(|character| *character == 0)
            .unwrap_or(len);
        if end == 0 {
            None
        } else {
            Some(String::from_utf16_lossy(&buffer[..end]))
        }
    }

    fn reg_dword(name: &str) -> Option<u32> {
        let subkey = wide(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
        let value_name = wide(name);
        let mut value = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        let mut value_type = REG_VALUE_TYPE(0);
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(subkey.as_ptr()),
                PCWSTR(value_name.as_ptr()),
                RRF_RT_REG_DWORD,
                Some(&mut value_type),
                Some(&mut value as *mut u32 as *mut c_void),
                Some(&mut size),
            )
        };
        if status.0 == 0 && value_type == REG_DWORD && size >= 4 {
            Some(value)
        } else {
            None
        }
    }

    let product_name = reg_string("ProductName").unwrap_or_default();
    let edition_id = reg_string("EditionID").unwrap_or_default();
    let version = reg_string("DisplayVersion")
        .or_else(|| reg_string("ReleaseId"))
        .unwrap_or_else(|| "unknown".to_string());
    let current_build = reg_string("CurrentBuildNumber")
        .or_else(|| reg_string("CurrentBuild"))
        .unwrap_or_default();
    let build_number = current_build
        .trim()
        .parse::<u32>()
        .ok()
        .or_else(|| reg_dword("CurrentBuild"))
        .unwrap_or(0);
    let ubr = reg_dword("UBR");
    let major = reg_dword("CurrentMajorVersionNumber").unwrap_or(10);
    let minor = reg_dword("CurrentMinorVersionNumber").unwrap_or(0);
    let build_str = if current_build.trim().is_empty() {
        if build_number == 0 {
            String::new()
        } else {
            build_number.to_string()
        }
    } else {
        current_build.trim().to_string()
    };
    super::SystemInfo {
        os: "windows".to_string(),
        distro: format_windows_distro(&product_name, &edition_id, build_number),
        version,
        build: format_windows_build(&build_str, ubr),
        kernel_version: format_windows_kernel(major, minor, &build_str, ubr),
        arch: std::env::consts::ARCH.to_string(),
    }
}

pub fn configure_wireguard_manager_ui(layout: &Layout) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_SET_VALUE,
        REG_DWORD,
    };

    let (subkey, value_name, start_value) =
        super::windows_parse::wireguard_manager_registry_target();
    let wide = |value: &str| -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    };
    let subkey_w = wide(subkey);
    let value_w = wide(value_name);
    let mut key = HKEY::default();
    let open = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey_w.as_ptr()),
            None,
            KEY_SET_VALUE,
            &mut key,
        )
    };
    if open.0 == 2 {
        crate::logging::log_component_line(
            layout,
            "wireguard",
            "WireGuardManager registry key not found; management UI is not registered",
        );
        return Ok(());
    }
    if open.0 != 0 {
        let message = format!(
            "failed to open HKLM\\{subkey} (win32 error {}): cannot disable WireGuard management UI",
            open.0
        );
        crate::logging::log_component_line(layout, "wireguard", &message);
        return Err(message);
    }
    let data = start_value.to_le_bytes();
    let update = unsafe {
        RegSetValueExW(
            key,
            PCWSTR(value_w.as_ptr()),
            None,
            REG_DWORD,
            Some(&data),
        )
    };
    let _ = unsafe { RegCloseKey(key) };
    if update.0 != 0 {
        let message = format!(
            "failed to set HKLM\\{subkey}\\{value_name}={start_value} (win32 error {})",
            update.0
        );
        crate::logging::log_component_line(layout, "wireguard", &message);
        return Err(message);
    }
    crate::logging::log_component_line(
        layout,
        "wireguard",
        &format!(
            "set HKLM\\{subkey}\\{value_name}={start_value} (WireGuard management UI disabled)"
        ),
    );
    Ok(())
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

pub fn running_processes() -> Result<Vec<RunningProcess>, String> {
    super::windows_process::running_processes()
}

pub fn open_path(path: &Path) -> Result<(), String> {
    super::windows_process::open_path(path)
}

pub fn open_url(url: &str) -> Result<(), String> {
    super::windows_process::open_url(url)
}

pub fn lan_ipv4() -> Result<String, String> {
    super::windows_network::lan_ipv4()
}

pub fn ensure_tunnel_route(layout: &Layout) -> Result<(), String> {
    super::windows_network::ensure_tunnel_route(layout)
}

pub fn ensure_firewall_allows(rules: &[(String, PathBuf)]) -> Result<(), String> {
    super::windows_firewall::ensure_rules(rules)
}

pub fn wireguard_firewall_executable() -> Option<PathBuf> {
    let path = PathBuf::from(r"C:\Program Files\WireGuard\wireguard.exe");
    path.is_file().then_some(path)
}

pub fn prepare_tunnel(layout: &Layout) -> Result<(), String> {
    super::windows_service::prepare(layout)
}

pub fn stop_tunnel(layout: &Layout) -> Result<(), String> {
    super::windows_service::stop(layout)
}

pub fn tunnel_status(layout: &Layout) -> Result<TunnelStatus, String> {
    super::windows_service::status(layout)
}

pub fn install_desktop_integration() -> Result<(), String> {
    Ok(())
}

pub fn ensure_runtime_permissions(_layout: &Layout) -> Result<(), String> {
    Ok(())
}

pub fn prerequisite_guidance(_layout: &Layout) -> Vec<String> {
    Vec::new()
}

pub fn app_name_from_path(path: &Path) -> Option<String> {
    super::windows_parse::app_name_from_path(path)
}
