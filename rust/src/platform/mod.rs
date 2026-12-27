//! Platform-specific paths, processes, and tunnel lifecycle.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningProcess {
    pub name: String,
    pub path: String,
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;
