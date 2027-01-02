mod assets;
mod benchmark;
mod deps;
mod diagnostics;
mod engine;
mod gui;
mod logging;
mod manifest;
mod ops;
mod platform;
mod presets;
mod settings;
mod singbox_config;
mod tiers;
mod traffic;
mod update;
mod wgconfig;

use assets::Layout;
use std::env;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use crate::engine::Engine;
use crate::logging::LogLevel;
use wgconfig::parse_wg_config;

pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");

fn format_version() -> String {
    format!("llg {} ({})", VERSION, env::consts::OS)
}

fn main() {
    #[cfg(target_os = "windows")]
    hide_own_console_if_standalone();
    let raw_args: Vec<String> = env::args().skip(1).collect();
    if let Some(result) = update::maybe_run_update_helper(&raw_args) {
        let code = match result {
            Ok(()) => 0,
            Err(err) => {
                eprintln!("llg: {err}");
                1
            }
        };
        std::process::exit(code);
    }
    let code = match run_cli() {
        Ok(()) => 0,
        Err(err) => {
            eprintln!("llg: {err}");
            1
        }
    };
    std::process::exit(code);
}

#[cfg(target_os = "windows")]
fn hide_own_console_if_standalone() {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetConsoleWindow() -> *mut c_void;
        fn GetConsoleProcessList(process_list: *mut u32, process_count: u32) -> u32;
        fn FreeConsole() -> i32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn ShowWindow(hwnd: *mut c_void, cmd_show: i32) -> i32;
    }

    unsafe {
        let hwnd = GetConsoleWindow();
        if hwnd.is_null() {
            return;
        }
        let mut pids = [0u32; 2];
        let count = GetConsoleProcessList(pids.as_mut_ptr(), pids.len() as u32);
        // Hide only a console created just for LLG; keep a terminal the user
        // launched llg from visible.
        if count == 1 {
            ShowWindow(hwnd, 0);
            FreeConsole();
        }
    }
}

#[cfg(target_os = "windows")]
fn quote_cmd_arg(arg: &str) -> String {
    if arg.is_empty() || arg.chars().any(|ch| ch.is_whitespace() || ch == '"') {
        format!("\"{}\"", arg.replace('"', "\\\""))
    } else {
        arg.to_string()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliCommand {
    Help,
    Version,
    Gui,
    Setup(Option<PathBuf>),
    Run,
    Stop,
    Status,
    DiagnosticsExport(Option<PathBuf>),
}

pub fn parse_cli_command(args: &[String]) -> Result<CliCommand, String> {
    match args {
        [] => Ok(CliCommand::Gui),
        [one] if matches!(one.as_str(), "-h" | "--help" | "help") => Ok(CliCommand::Help),
        [one] if matches!(one.as_str(), "-V" | "--version" | "version") => Ok(CliCommand::Version),
        [first, rest @ ..] if first == "setup" => {
            let path = parse_setup_args(rest)?;
            Ok(CliCommand::Setup(path.map(PathBuf::from)))
        }
        [one] if one == "run" => Ok(CliCommand::Run),
        [one] if one == "stop" => Ok(CliCommand::Stop),
        [one] if one == "status" => Ok(CliCommand::Status),
        [first, second] if first == "diagnostics" && second == "export" => {
            Ok(CliCommand::DiagnosticsExport(None))
        }
        [first, second, path] if first == "diagnostics" && second == "export" => {
            Ok(CliCommand::DiagnosticsExport(Some(PathBuf::from(path))))
        }
        [first, ..] => Err(format!(
            "unknown command '{first}'. Run 'llg --help' for usage."
        )),
    }
}

fn run_cli() -> Result<(), String> {
    let args: Vec<String> = env::args().skip(1).collect();
    let command = parse_cli_command(&args)?;
    match &command {
        CliCommand::Help => {
            print_help();
            return Ok(());
        }
        CliCommand::Version => {
            println!("{}", format_version());
            return Ok(());
        }
        _ => {}
    }

    let layout = Layout::new(assets::default_home());
    if command == CliCommand::Status {
        return print_status(&layout);
    }
    let log_level = env::var("LLG_LOG")
        .ok()
        .and_then(|value| LogLevel::parse(&value))
        .unwrap_or(LogLevel::Info);
    let _log_guard = logging::init_logging(&layout, log_level)?;

    match command {
        CliCommand::Gui => {
            #[cfg(target_os = "windows")]
            {
                if !win::is_admin() {
                    win::elevate_self("")?;
                    return Ok(());
                }
            }
            assets::ensure_dirs(&layout)?;
            gui::run(layout)
        }
        CliCommand::Setup(wg_config) => {
            #[cfg(target_os = "windows")]
            {
                if !win::is_admin() {
                    let mut params = String::from("setup");
                    for arg in &args[1..] {
                        params.push(' ');
                        params.push_str(&quote_cmd_arg(arg));
                    }
                    win::elevate_self(&params)?;
                    return Ok(());
                }
            }
            setup_cli(&layout, wg_config.as_deref())
        }
        CliCommand::Run => {
            #[cfg(target_os = "windows")]
            {
                if !win::is_admin() {
                    win::elevate_self("run")?;
                    return Ok(());
                }
            }
            run_engine_cli(&layout)
        }
        CliCommand::Stop => {
            #[cfg(target_os = "windows")]
            {
                if !win::is_admin() {
                    win::elevate_self("stop")?;
                    return Ok(());
                }
            }
            crate::engine::stop_external(&layout)?;
            println!("LLG stopped.");
            Ok(())
        }
        CliCommand::Status => print_status(&layout),
        CliCommand::DiagnosticsExport(destination) => {
            let manifest = manifest::Manifest::embedded()?;
            let current = settings::load_settings(&layout)?;
            let path = crate::diagnostics::export_diagnostics(
                &layout,
                &manifest,
                &current,
                destination.as_deref(),
            )?;
            println!("Diagnostics exported: {}", path.display());
            Ok(())
        }
        CliCommand::Help | CliCommand::Version => Ok(()),
    }
}

fn help_text() -> String {
    format!(
        "LossLessGaming (LLG) client v{VERSION}

Usage:
  llg                            Open the LLG app (Windows requests Administrator via UAC)
  llg setup [--wg-config PATH]   Install dependencies and import a WireGuard config
  llg run                        Start LLG in the foreground (Ctrl+C stops it)
  llg stop                       Stop the running LLG components and tunnel
  llg status                     Show dependency, config, settings, and running state
  llg diagnostics export [PATH]  Write a redacted diagnostics zip
  llg --help | --version

With no arguments, llg opens the LLG GUI. Linux needs a graphical session for the GUI.
Windows checks for Administrator and self-elevates via UAC for GUI/run/setup/stop.
LLG downloads singleton runtime dependencies (sing-box, speederv2, and WireGuard for
Windows) into LLG_HOME/deps.

Environment:
  LLG_HOME          Override LLG's data directory.
  LLG_LOG           Log level: error, warn, info, debug, trace."
    )
}

fn print_help() {
    println!("{}", help_text());
}

fn parse_setup_args(args: &[String]) -> Result<Option<String>, String> {
    match args {
        [] => Ok(None),
        [flag, path] if flag == "--wg-config" => Ok(Some(path.clone())),
        [path] if !path.starts_with('-') => Ok(Some(path.clone())),
        _ => Err("usage: llg setup [--wg-config PATH]".to_string()),
    }
}

fn sidecar_wg_config() -> Result<PathBuf, String> {
    let exe = env::current_exe().map_err(|err| format!("cannot locate current executable: {err}"))?;
    let dir = exe
        .parent()
        .ok_or_else(|| "cannot determine executable directory".to_string())?;
    Ok(dir.join("wireguard.conf"))
}

fn print_install_event(event: deps::InstallEvent, last_pct: &mut Option<u64>) {
    match event {
        deps::InstallEvent::Started { component } => {
            println!("Installing {component}...");
            *last_pct = None;
        }
        deps::InstallEvent::Downloading {
            component,
            downloaded,
            total,
        } => {
            if let Some(total) = total.filter(|total| *total > 0) {
                let pct = (downloaded.saturating_mul(100) / total).min(100);
                let bucket = pct / 10 * 10;
                if *last_pct != Some(bucket) || downloaded == total {
                    println!("  {component}: {pct}%");
                    *last_pct = Some(bucket);
                }
            }
        }
        deps::InstallEvent::Verifying { component } => {
            println!("  {component}: verifying checksum...");
        }
        deps::InstallEvent::Installing { component } => {
            println!("  {component}: installing...");
        }
        deps::InstallEvent::Extracting { component } => {
            println!("  {component}: extracting...");
        }
        deps::InstallEvent::Done { component } => {
            println!("  {component}: ready");
        }
    }
}

fn setup_cli(layout: &Layout, wg_arg: Option<&std::path::Path>) -> Result<(), String> {
    let source = match wg_arg {
        Some(path) => path.to_path_buf(),
        None => sidecar_wg_config()?,
    };
    if !source.is_file() {
        return Err(format!(
            "WireGuard config not found: {}. Place wireguard.conf in the same directory as the binary, or pass --wg-config PATH.",
            source.display()
        ));
    }
    parse_wg_config(&source)?;
    let manifest = manifest::Manifest::embedded()?;
    let mut last_pct = None;
    ops::ensure_deps_installed(layout, &manifest, &mut |event| {
        print_install_event(event, &mut last_pct);
    })?;
    let outcome = ops::import_wireguard_config(layout, &source)?;
    if !settings::settings_path(layout).is_file() {
        settings::save_settings(layout, &settings::default_settings())?;
    }
    println!();
    println!("LLG {} setup complete.", env::consts::OS);
    println!("WireGuard config: {}", layout.wireguard_conf().display());
    println!("Address(es): {}", outcome.wg.address.join(", "));
    println!(
        "Endpoint: {}:{} -> VPS address {}",
        outcome.wg.endpoint_host, outcome.wg.endpoint_port, outcome.vps_addr
    );
    println!("MTU: {}  Keepalive: {}s", outcome.wg.mtu, outcome.wg.keepalive);
    println!("Settings: {}", settings::settings_path(layout).display());
    println!("Dependencies: {}", deps::deps_root(layout).display());
    println!("Logs: {}", logging::log_dir(layout).display());
    for note in platform::prerequisite_guidance(layout) {
        println!("Note: {note}");
    }
    println!();
    println!("Next steps:");
    println!("  1. Run `llg` to open the LLG app and click Start LLG, or run `llg run`.");
    println!("  2. Use `llg stop` or Ctrl+C to stop; `llg diagnostics export` writes a redacted report.");
    Ok(())
}

fn run_engine_cli(layout: &Layout) -> Result<(), String> {
    let manifest = manifest::Manifest::embedded()?;
    if !settings::settings_path(layout).is_file() {
        settings::save_settings(layout, &settings::default_settings())?;
    }
    let engine = Arc::new(Engine::new(layout.clone())?);
    let report = engine.start(&manifest)?;
    for stage in &report.stages {
        println!("  {}: {} ms ({})", stage.stage, stage.duration_ms, if stage.ok { "ok" } else { "failed" });
    }
    println!(
        "LLG running C{}-S{} with {} routed app(s). Press Ctrl+C to stop.",
        report.tier.client, report.tier.server, report.apps
    );
    let stop_flag = Arc::new(AtomicBool::new(false));
    let flag = stop_flag.clone();
    ctrlc::set_handler(move || {
        flag.store(true, Ordering::SeqCst);
    })
    .map_err(|err| format!("failed to install Ctrl+C handler: {err}"))?;
    loop {
        if stop_flag.load(Ordering::SeqCst) {
            engine.stop()?;
            println!("LLG stopped.");
            return Ok(());
        }
        match engine.health() {
            Ok(true) => thread::sleep(Duration::from_millis(250)),
            Ok(false) => {
                engine.stop()?;
                println!("LLG stopped.");
                return Ok(());
            }
            Err(err) => {
                let _ = engine.stop();
                return Err(err);
            }
        }
    }
}

fn print_status(layout: &Layout) -> Result<(), String> {
    println!("LLG {} ({})", VERSION, env::consts::OS);
    println!("Home: {}", layout.home.display());
    println!("Dependencies: {}", deps::deps_root(layout).display());
    match manifest::Manifest::embedded() {
        Ok(manifest) => {
            for (name, component) in &manifest.components {
                let installed = deps::installed_version(layout, name);
                let ready = deps::is_ready(layout, name, component);
                println!(
                    "  {name}: installed={} manifest={} ({})",
                    installed.as_deref().unwrap_or(if ready { "detected" } else { "none" }),
                    component.version,
                    if ready { "ready" } else { "needs setup" }
                );
            }
        }
        Err(err) => println!("  manifest unavailable: {err}"),
    }
    let config_path = layout.wireguard_conf();
    println!(
        "WireGuard config: {} ({})",
        config_path.display(),
        if config_path.is_file() { "present" } else { "missing" }
    );
    if let Some(wg) = ops::config_summary(layout) {
        println!("WireGuard address: {}", wg.address.join(", "));
        println!(
            "WireGuard endpoint: {}:{} (VPS {})",
            wg.endpoint_host,
            wg.endpoint_port,
            wg.resolve_vps_addr()
        );
        println!("WireGuard MTU: {}  keepalive: {}", wg.mtu, wg.keepalive);
    }
    match settings::load_settings(layout) {
        Ok(current) => {
            println!("Settings: {}", settings::settings_path(layout).display());
            println!("Tier: C{} / S{}", current.tier.client, current.tier.server);
            println!("Routed applications: {}", current.apps.len());
            for app in &current.apps {
                let kind = match app.match_kind {
                    settings::AppMatch::ProgramName => "program name",
                    settings::AppMatch::ExactPath => "path",
                };
                println!("  - {} ({}): {}", app.name, kind, app.value);
            }
        }
        Err(err) => println!("Settings: error ({err})"),
    }
    match crate::engine::status_external(layout) {
        Ok(status) => {
            println!("LLG running: {}", if status.running { "yes" } else { "no" });
            println!("Supervisor alive: {}", if status.supervisor_alive { "yes" } else { "no" });
            println!("Component processes alive: {}", status.children_alive);
            println!("Tunnel service llg-wg: {}", if status.tunnel_present { "present" } else { "absent" });
        }
        Err(err) => println!("LLG running: unknown ({err})"),
    }
    println!("Logs: {}", logging::log_dir(layout).display());
    for note in platform::prerequisite_guidance(layout) {
        println!("Note: {note}");
    }
    Ok(())
}

#[cfg(target_os = "windows")]
pub(crate) mod win {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;

    #[link(name = "shell32")]
    extern "system" {
        fn IsUserAnAdmin() -> i32;
        fn ShellExecuteW(
            hwnd: *mut c_void,
            lp_operation: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show_cmd: i32,
        ) -> *mut c_void;
    }

    pub fn is_admin() -> bool {
        unsafe { IsUserAnAdmin() != 0 }
    }

    fn to_wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn elevate_self(arguments: &str) -> Result<(), String> {
        let exe =
            env::current_exe().map_err(|err| format!("cannot locate current executable: {err}"))?;
        let exe_wide = to_wide(&exe.to_string_lossy());
        let verb = to_wide("runas");
        let params = to_wide(arguments);
        let directory = exe.parent().map(|path| to_wide(&path.to_string_lossy()));
        let directory_ptr = directory
            .as_ref()
            .map(|value| value.as_ptr())
            .unwrap_or(std::ptr::null());
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                exe_wide.as_ptr(),
                params.as_ptr(),
                directory_ptr,
                1,
            )
        };
        let code = result as isize;
        if code <= 32 {
            return Err(format!(
                "failed to request administrator privileges (ShellExecuteW error {code})."
            ));
        }
        Ok(())
    }

    #[repr(C)]
    struct JobBasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    struct JobExtendedLimitInformation {
        basic_limit_information: JobBasicLimitInformation,
        io_info: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateJobObjectW(lp_job_attributes: *mut c_void, lp_name: *const u16) -> *mut c_void;
        fn SetInformationJobObject(
            job: *mut c_void,
            info_class: u32,
            lp_info: *mut c_void,
            cb_info: u32,
        ) -> i32;
        fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
        fn CloseHandle(h_object: *mut c_void) -> i32;
    }

    pub struct Job(*mut c_void);
    unsafe impl Send for Job {}

    impl Job {
        pub fn new_kill_on_close() -> Option<Job> {
            unsafe {
                let handle = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
                if handle.is_null() {
                    return None;
                }
                let mut info: JobExtendedLimitInformation = std::mem::zeroed();
                info.basic_limit_information.limit_flags = 0x2000;
                let ok = SetInformationJobObject(
                    handle,
                    9,
                    &mut info as *mut JobExtendedLimitInformation as *mut c_void,
                    std::mem::size_of::<JobExtendedLimitInformation>() as u32,
                );
                if ok == 0 {
                    CloseHandle(handle);
                    return None;
                }
                Some(Job(handle))
            }
        }

        pub fn assign(&self, child: &std::process::Child) -> bool {
            unsafe { AssignProcessToJobObject(self.0, child.as_raw_handle() as *mut c_void) != 0 }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_manifest_detaches_console_for_gui_launches() {
        let manifest = include_str!("../windows/llg.manifest");
        assert!(manifest.contains("consoleAllocationPolicy"), "{manifest}");
        assert!(manifest.contains(">detached</consoleAllocationPolicy>"), "{manifest}");
        assert!(
            manifest.contains("http://schemas.microsoft.com/SMI/2024/WindowsSettings"),
            "{manifest}"
        );
    }

    #[test]
    fn formats_ipv6_remote_with_brackets() {
        assert_eq!(tiers::remote_addr("2001:db8::1", 33820), "[2001:db8::1]:33820");
        assert_eq!(tiers::remote_addr("203.0.113.10", 33820), "203.0.113.10:33820");
        assert_eq!(tiers::remote_addr("[2001:db8::1]", 33820), "[2001:db8::1]:33820");
    }

    #[test]
    fn version_and_help_text_include_compile_time_version() {
        assert_eq!(
            format_version(),
            format!("llg {} ({})", env!("CARGO_PKG_VERSION"), env::consts::OS)
        );
        let help = help_text();
        assert!(
            help.starts_with(&format!(
                "LossLessGaming (LLG) client v{}",
                env!("CARGO_PKG_VERSION")
            )),
            "{help}"
        );
    }
}

#[cfg(test)]
mod cli_overhaul_tests {
    use super::*;

    #[test]
    fn parse_cli_command_accepts_new_commands_and_rejects_unknown() {
        assert_eq!(parse_cli_command(&[]).unwrap(), CliCommand::Gui);
        assert_eq!(
            parse_cli_command(&["diagnostics".to_string(), "export".to_string()]).unwrap(),
            CliCommand::DiagnosticsExport(None)
        );
        assert_eq!(
            parse_cli_command(&[
                "diagnostics".to_string(),
                "export".to_string(),
                "out.zip".to_string()
            ])
            .unwrap(),
            CliCommand::DiagnosticsExport(Some(PathBuf::from("out.zip")))
        );
        assert!(parse_cli_command(&["legacy-client".to_string(), "C3".to_string()]).is_err());
        assert!(parse_cli_command(&["C3".to_string(), "T5".to_string()]).is_err());
        assert_eq!(
            parse_cli_command(&["setup".to_string(), "--wg-config".to_string(), "x.conf".to_string()])
                .unwrap(),
            CliCommand::Setup(Some(PathBuf::from("x.conf")))
        );
        assert_eq!(parse_cli_command(&["stop".to_string()]).unwrap(), CliCommand::Stop);
    }
}
