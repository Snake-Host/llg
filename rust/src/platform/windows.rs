//! Windows platform facade over native Win32 modules.

use super::TunnelStatus;
use crate::assets::Layout;
use super::RunningProcess;
use std::path::{Path, PathBuf};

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

pub fn prerequisite_guidance(_layout: &Layout) -> Vec<String> {
    Vec::new()
}

pub fn app_name_from_path(path: &Path) -> Option<String> {
    super::windows_parse::app_name_from_path(path)
}
