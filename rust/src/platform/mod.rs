//! Platform-specific paths, processes, and tunnel lifecycle.

#[allow(dead_code)]
mod windows_parse;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningProcess {
    pub name: String,
    pub path: String,
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use windows::*;
