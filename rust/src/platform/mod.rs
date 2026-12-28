//! Platform-specific paths, processes, diagnostics, and tunnel lifecycle.

use serde::{Deserialize, Serialize};

#[allow(dead_code)]
mod windows_parse;
#[allow(unused_imports)]
pub(crate) use windows_parse::{strip_windows_verbatim_prefix, validate_lan_ipv4};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningProcess {
    pub name: String,
    pub path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TunnelStatus {
    pub installed: bool,
    pub running: bool,
    pub manual_startup: bool,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct SystemInfo {
    pub os: String,
    pub distro: String,
    pub version: String,
    pub build: String,
    pub kernel_version: String,
    pub arch: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub name: String,
    pub start_time: u64,
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
mod windows_firewall;
#[cfg(target_os = "windows")]
mod windows_network;
#[cfg(target_os = "windows")]
mod windows_process;
#[cfg(target_os = "windows")]
mod windows_service;
#[cfg(target_os = "windows")]
pub use windows::*;
