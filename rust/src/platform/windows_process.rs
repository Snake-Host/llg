use super::{ProcessIdentity, RunningProcess};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, TerminateProcess,
    WaitForSingleObject, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};

fn handle_wide_string(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    unsafe {
        let mut len = 0usize;
        while *ptr.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
    }
}

fn filetime_to_u64(time: FILETIME) -> u64 {
    ((time.dwHighDateTime as u64) << 32) | time.dwLowDateTime as u64
}

fn process_image_name(handle: HANDLE) -> Option<String> {
    let mut buffer = vec![0u16; 32768];
    let mut len = buffer.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buffer.as_mut_ptr()),
            &mut len,
        )
        .ok()?;
    }
    if len == 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buffer[..len as usize]))
}

fn file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(path)
        .to_string()
}

fn identity_for_handle(pid: u32, handle: HANDLE) -> Option<ProcessIdentity> {
    let path = process_image_name(handle)?;
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe {
        GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user).ok()?;
    }
    Some(ProcessIdentity {
        pid,
        name: file_name(&path),
        start_time: filetime_to_u64(creation),
    })
}

pub fn process_identity(pid: u32) -> Option<ProcessIdentity> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let identity = identity_for_handle(pid, handle);
        let _ = CloseHandle(handle);
        identity
    }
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

pub fn terminate_process(identity: &ProcessIdentity) -> Result<(), String> {
    unsafe {
        let handle = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE,
            false,
            identity.pid,
        )
        .map_err(|err| format!("failed to open process {}: {err}", identity.pid))?;
        let current = identity_for_handle(identity.pid, handle);
        if current.as_ref() != Some(identity) {
            let _ = CloseHandle(handle);
            return Err(format!(
                "process {} ({}) does not match its recorded identity",
                identity.pid, identity.name
            ));
        }
        let result = TerminateProcess(handle, 1)
            .map_err(|err| format!("failed to terminate process {}: {err}", identity.pid));
        if result.is_ok() {
            let wait = WaitForSingleObject(handle, 5000);
            if wait != WAIT_OBJECT_0 {
                let _ = CloseHandle(handle);
                return Err(format!("timed out waiting for process {} to exit", identity.pid));
            }
        }
        let _ = CloseHandle(handle);
        result
    }
}

pub fn running_processes() -> Result<Vec<RunningProcess>, String> {
    let snapshot = unsafe {
        CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
            .map_err(|err| format!("failed to enumerate Windows processes: {err}"))?
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut processes = Vec::new();
    let first = unsafe { Process32FirstW(snapshot, &mut entry) };
    if first.is_ok() {
        loop {
            let name = OsString::from_wide(&entry.szExeFile)
                .to_string_lossy()
                .trim_end_matches('\0')
                .to_string();
            if !name.is_empty() {
                if let Some(path) = process_identity(entry.th32ProcessID)
                    .and_then(|_| unsafe {
                        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, entry.th32ProcessID)
                            .ok()
                            .and_then(|handle| {
                                let path = process_image_name(handle);
                                let _ = CloseHandle(handle);
                                path
                            })
                    })
                {
                    processes.push(super::windows_parse::WinProcessInfo {
                        pid: entry.th32ProcessID,
                        parent_pid: entry.th32ParentProcessID,
                        name,
                        path: Some(path),
                        command_line: None,
                    });
                }
            }
            if unsafe { Process32NextW(snapshot, &mut entry) }.is_err() {
                break;
            }
        }
    }
    unsafe {
        let _ = CloseHandle(snapshot);
    }
    let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
    Ok(super::windows_parse::collect_running_processes(
        &processes,
        Path::new(&system_root),
    ))
}

fn shell_open(target: &str) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide = |value: &str| -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    };
    let operation = wide("open");
    let target_wide = wide(target);
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(operation.as_ptr()),
            PCWSTR(target_wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if result.0 as isize <= 32 {
        return Err(format!("failed to open {target}"));
    }
    Ok(())
}

pub fn open_path(path: &Path) -> Result<(), String> {
    shell_open(&path.to_string_lossy())
}

pub fn open_url(url: &str) -> Result<(), String> {
    shell_open(url)
}
