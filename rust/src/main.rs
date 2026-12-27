mod assets;
mod deps;
mod diagnostics;
mod engine;
mod gui;
mod logging;
mod manifest;
mod ops;
mod platform;
mod settings;
mod singbox_config;
mod throne_db;
mod tiers;
mod wgconfig;

use assets::Layout;
use std::env;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;
use wgconfig::parse_wg_config;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() {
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

fn run_cli() -> Result<(), String> {
    let args: Vec<String> = env::args().skip(1).collect();
    if let Some(first) = args.first() {
        match first.as_str() {
            "-h" | "--help" | "help" => {
                print_help();
                return Ok(());
            }
            "-V" | "--version" | "version" => {
                println!("llg {} ({})", VERSION, env::consts::OS);
                return Ok(());
            }
            _ => {}
        }
    }

    let layout = Layout::new(assets::default_home());

    if is_extra_core_invocation(&args) {
        #[cfg(target_os = "windows")]
        hide_own_console_if_standalone();
        return extra_core(&layout, &args);
    }

    if args.is_empty() {
        #[cfg(target_os = "windows")]
        {
            hide_own_console_if_standalone();
            if !win::is_admin() {
                win::elevate_self("")?;
                return Ok(());
            }
        }
        assets::ensure_extracted(&layout)?;
        return gui::run(layout);
    }

    match args[0].as_str() {
        "setup" => {
            let wg_arg = parse_setup_args(&args[1..])?;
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
            setup_cli(&layout, wg_arg.as_deref())
        }
        "run" => {
            #[cfg(target_os = "windows")]
            {
                if !win::is_admin() {
                    win::elevate_self("run")?;
                    return Ok(());
                }
            }
            run_client(&layout)
        }
        "status" => print_status(&layout),
        "extra-core" => extra_core(&layout, &args[1..]),
        other => Err(format!(
            "unknown command '{other}'. Run 'llg --help' for usage."
        )),
    }
}

fn print_help() {
    println!(
        "LossLessGaming (LLG) client

Usage:
  llg                            Open the LLG app (Windows requests Administrator via UAC)
  llg setup [--wg-config PATH]   Install dependencies and apply WireGuard config
  llg run                        Ensure the tunnel and start Throne (auto-starts selected tier)
  llg status                     Show dependency, config, and Throne state (read-only)
  llg extra-core Cx Ty           Extra Core launcher (also: llg Cx Ty)
  llg --help | --version

With no arguments, llg opens the LLG GUI. Linux needs a graphical session (use
`llg setup` then `llg run` headless). Windows self-elevates via UAC; Extra Core
runs without elevation so Throne can start it.
Linux downloads portable Throne, speederv2, and sing-box into LLG_HOME/deps;
Windows additionally installs WireGuard for Windows automatically when missing.

Environment:
  LLG_HOME          Override LLG's data directory.
  UDPSPEEDER_VPS_ADDR  Override the VPS address used by the Extra Core.
  THRONE_DATA_DIR   Override Throne's portable data directory.
  XDG_CONFIG_HOME   Linux: base directory for legacy Throne config discovery."
    );
}

fn parse_setup_args(args: &[String]) -> Result<Option<String>, String> {
    match args {
        [] => Ok(None),
        [flag, path] if flag == "--wg-config" => Ok(Some(path.clone())),
        [path] if !path.starts_with('-') => Ok(Some(path.clone())),
        _ => Err("usage: llg setup [--wg-config PATH]".to_string()),
    }
}

fn is_tier_char(value: &str, prefix: char) -> bool {
    let bytes = value.as_bytes();
    value.len() == 2
        && value.starts_with(prefix)
        && (b'0'..=b'7').contains(&bytes[1])
}

fn is_extra_core_invocation(args: &[String]) -> bool {
    if args.is_empty() {
        return false;
    }
    if args[0] == "extra-core" {
        return true;
    }
    if args.len() == 1 && (is_tier_char(&args[0], 'C') || is_tier_char(&args[0], 'T')) {
        return true;
    }
    if args.len() == 2
        && (is_tier_char(&args[0], 'C') || is_tier_char(&args[0], 'T'))
        && is_tier_char(&args[1], 'T')
    {
        return true;
    }
    false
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

fn setup_cli(layout: &Layout, wg_arg: Option<&str>) -> Result<(), String> {
    let source = match wg_arg {
        Some(path) => PathBuf::from(path),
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
    let running = platform::throne_running_for_layout(layout);
    ops::ensure_throne_closed(running)?;
    ops::ensure_legacy_migration_allowed(layout, running)?;
    let mut last_pct = None;
    ops::ensure_deps_installed(layout, &manifest, &mut |event| {
        print_install_event(event, &mut last_pct);
    })?;
    let outcome = ops::import_wireguard_config(layout, &source).map_err(|err| {
        if err.contains("Reset to defaults") {
            format!("{err} Open the LLG app and use Reset to defaults.")
        } else {
            err
        }
    })?;
    let db = platform::portable_throne_db_path(layout);
    println!();
    println!("LLG {} setup complete.", env::consts::OS);
    println!("WireGuard config: {}", layout.wireguard_conf().display());
    println!("Address(es): {}", outcome.wg.address.join(", "));
    println!(
        "Endpoint: {}:{} -> VPS address {}",
        outcome.wg.endpoint_host, outcome.wg.endpoint_port, outcome.vps_addr
    );
    println!("MTU: {}  Keepalive: {}s", outcome.wg.mtu, outcome.wg.keepalive);
    println!("Throne database: {}", db.display());
    println!("Dependencies: {}", deps::deps_root(layout).display());
    println!();
    println!("Next steps:");
    println!("  1. Run `llg` to open the LLG app, then click Start Throne, or run `llg run`.");
    println!("  2. Throne opens on the selected tier and auto-starts it; click Stop Throne to stop.");
    Ok(())
}

fn run_client(layout: &Layout) -> Result<(), String> {
    let manifest = manifest::Manifest::embedded()?;
    ops::start_throne(layout, &manifest)?;
    println!("Throne started.");
    Ok(())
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
    let db = platform::portable_throne_db_path(layout);
    println!(
        "Throne database: {} ({})",
        db.display(),
        if ops::config_summary(layout).is_some() && throne_db::is_configured(&db) {
            "configured"
        } else if db.is_file() {
            "not configured"
        } else {
            "missing"
        }
    );
    match platform::throne_running_for_status(layout) {
        Ok(true) => println!("Throne running: yes"),
        Ok(false) => println!("Throne running: no"),
        Err(err) => println!("Throne running: unknown ({err})"),
    }
    #[cfg(target_os = "windows")]
    match platform::tunnel_present_checked(layout) {
        Ok(true) => println!("Tunnel service llg-wg: present"),
        Ok(false) => println!("Tunnel service llg-wg: absent"),
        Err(err) => println!("Tunnel service llg-wg: unknown ({err})"),
    }
    for note in platform::prerequisite_guidance() {
        println!("Note: {note}");
    }
    Ok(())
}

fn normalize_client_tier(value: &str) -> Option<String> {
    if is_tier_char(value, 'C') {
        Some(value.to_string())
    } else if is_tier_char(value, 'T') {
        Some(format!("C{}", &value[1..]))
    } else {
        None
    }
}

fn parse_tiers(args: &[String]) -> Result<(String, String), String> {
    let usage = || {
        "usage: llg extra-core <client-tier C0..C7> <server-tier T0..T7> (or llg Cx Ty)"
            .to_string()
    };
    match args {
        [one] => {
            let client = normalize_client_tier(one).ok_or_else(usage)?;
            let server = format!("T{}", &client[1..]);
            Ok((client, server))
        }
        [client_arg, server_arg] => {
            let client = normalize_client_tier(client_arg).ok_or_else(usage)?;
            if !is_tier_char(server_arg, 'T') {
                return Err(usage());
            }
            Ok((client, server_arg.clone()))
        }
        _ => Err(usage()),
    }
}

fn client_fec(tier: &str) -> Option<&'static str> {
    match tier {
        "C0" => Some("1:0"),
        "C1" => Some("1:1"),
        "C2" => Some("1:5"),
        "C3" => Some("1:10"),
        "C4" => Some("1:20"),
        "C5" => Some("1:50"),
        "C6" => Some("1:100"),
        "C7" => Some("1:200"),
        _ => None,
    }
}

fn server_port(tier: &str) -> Option<&'static str> {
    match tier {
        "T0" => Some("33820"),
        "T1" => Some("33821"),
        "T2" => Some("33822"),
        "T3" => Some("33823"),
        "T4" => Some("33824"),
        "T5" => Some("33825"),
        "T6" => Some("33826"),
        "T7" => Some("33827"),
        _ => None,
    }
}

fn vps_address(layout: &Layout) -> Result<String, String> {
    if let Ok(value) = env::var("UDPSPEEDER_VPS_ADDR") {
        if !value.trim().is_empty() {
            return Ok(value);
        }
    }
    let endpoint_path = layout.endpoint_json();
    if let Ok(text) = fs::read_to_string(&endpoint_path) {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
            if let Some(addr) = value.get("vps_addr").and_then(|entry| entry.as_str()) {
                if !addr.is_empty() {
                    return Ok(addr.to_string());
                }
            }
        }
    }
    Err(format!(
        "VPS address is not configured: run `llg setup --wg-config PATH` first or set UDPSPEEDER_VPS_ADDR (expected {})",
        endpoint_path.display()
    ))
}

fn speed_remote_arg(vps: &str, port: &str) -> String {
    let host = vps.trim();
    if host.starts_with('[') && host.ends_with(']') {
        format!("{host}:{port}")
    } else if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn extra_core(layout: &Layout, raw_args: &[String]) -> Result<(), String> {
    let args = if raw_args.first().map(String::as_str) == Some("extra-core") {
        &raw_args[1..]
    } else {
        raw_args
    };
    let (client_tier, server_tier) = parse_tiers(args)?;

    assets::ensure_extracted(layout)?;

    let (speed_path, sing_path) = {
        let missing = || "missing speederv2/sing-box; run `llg setup` or open the LLG app".to_string();
        let manifest = manifest::Manifest::embedded()?;
        let speed = deps::component_primary_exe(layout, &manifest, "speederv2")
            .ok_or_else(missing)?;
        let sing = deps::component_primary_exe(layout, &manifest, "sing-box")
            .ok_or_else(missing)?;
        (speed, sing)
    };
    let config_path = layout.dummy_socks_json();
    if !config_path.is_file() {
        return Err(format!("missing config: {}", config_path.display()));
    }

    let fec = client_fec(&client_tier).ok_or_else(|| "invalid client tier".to_string())?;
    let port = server_port(&server_tier).ok_or_else(|| "invalid server tier".to_string())?;
    let vps = vps_address(layout)?;
    let listen = if cfg!(windows) {
        "0.0.0.0:3333"
    } else {
        "127.0.0.1:3333"
    };

    let remote = speed_remote_arg(&vps, port);
    println!(
        "throne-udpspeeder: client={} fec={} server={} -> {}",
        client_tier, fec, server_tier, remote
    );
    let _ = std::io::stdout().flush();

    let mut speed_cmd = Command::new(&speed_path);
    speed_cmd
        .current_dir(&layout.platform_dir)
        .arg("-c")
        .arg("-l")
        .arg(listen)
        .arg("-r")
        .arg(&remote)
        .arg("--mode")
        .arg("1")
        .arg("-f")
        .arg(fec)
        .arg("--disable-obscure")
        .arg("--mtu")
        .arg("1480")
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());

    let mut sing_cmd = Command::new(&sing_path);
    sing_cmd
        .current_dir(&layout.platform_dir)
        .arg("run")
        .arg("-c")
        .arg(&config_path)
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());

    #[cfg(target_os = "windows")]
    let job = {
        win::hide_console(&mut speed_cmd);
        win::hide_console(&mut sing_cmd);
        win::Job::new_kill_on_close()
            .ok_or_else(|| "failed to create Windows Job object for Extra Core".to_string())?
    };

    #[cfg(target_os = "linux")]
    unsafe {
        use std::os::unix::process::CommandExt;
        speed_cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
        sing_cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }

    let mut speed = speed_cmd
        .spawn()
        .map_err(|err| format!("failed to start speederv2: {err}"))?;

    #[cfg(target_os = "windows")]
    if !job.assign(&speed) {
        let _ = speed.kill();
        let _ = speed.wait();
        return Err("failed to assign speederv2 to the Windows Job object".to_string());
    }

    let mut sing = match sing_cmd.spawn() {
        Ok(child) => child,
        Err(err) => {
            let _ = speed.kill();
            let _ = speed.wait();
            return Err(format!("failed to start sing-box: {err}"));
        }
    };

    #[cfg(target_os = "windows")]
    if !job.assign(&sing) {
        let _ = sing.kill();
        let _ = sing.wait();
        let _ = speed.kill();
        let _ = speed.wait();
        return Err("failed to assign sing-box to the Windows Job object".to_string());
    }

    let mut speed_exited = false;
    let mut sing_exited = false;
    loop {
        if !speed_exited {
            if speed
                .try_wait()
                .map_err(|err| format!("failed waiting for speederv2: {err}"))?
                .is_some()
            {
                speed_exited = true;
            }
        }
        if !sing_exited {
            if sing
                .try_wait()
                .map_err(|err| format!("failed waiting for sing-box: {err}"))?
                .is_some()
            {
                sing_exited = true;
            }
        }
        if speed_exited || sing_exited {
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }

    if !speed_exited {
        let _ = speed.kill();
        let _ = speed.wait();
    }
    if !sing_exited {
        let _ = sing.kill();
        let _ = sing.wait();
    }
    Ok(())
}

#[cfg(target_os = "windows")]
pub(crate) mod win {
    use super::*;
    use std::path::Path;
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x08000000;

    pub fn hide_console(cmd: &mut Command) {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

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

    pub(crate) fn run_powershell(script: &str) -> Result<String, String> {
        run_powershell_with_env(script, &[])
    }

    pub(crate) fn run_powershell_with_env(
        script: &str,
        envs: &[(&str, &str)],
    ) -> Result<String, String> {
        let wrapped = crate::platform::wrap_powershell_script(script);
        let mut cmd = Command::new("powershell.exe");
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &wrapped,
        ]);
        for (key, value) in envs {
            cmd.env(key, value);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hide_console(&mut cmd);
        let output = cmd
            .output()
            .map_err(|err| format!("failed to run powershell.exe: {err}"))?;
        let stdout = crate::platform::decode_powershell_stdout(&output.stdout);
        let stderr = crate::platform::decode_powershell_stdout(&output.stderr);
        if !output.status.success() {
            return Err(if !stderr.is_empty() { stderr } else { stdout });
        }
        Ok(stdout)
    }

    pub(crate) fn throne_running_checked() -> Result<bool, String> {
        let script = "$p = @(Get-Process -Name 'Throne','ThroneCore' -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty Name); if ($p.Count -gt 0 -and $p[0]) { $p[0] }; exit 0";
        run_powershell(script).map(|output| !output.trim().is_empty())
    }

    pub fn throne_running() -> bool {
        throne_running_checked().unwrap_or(true)
    }

    pub fn lan_ipv4() -> Result<String, String> {
        let script = r#"
$ErrorActionPreference = 'SilentlyContinue'
$tunnelPattern = 'WireGuard|sing-tun|Wintun|TAP-Windows|OpenVPN|utun|^llg-wg$|^throne-tun$|^wg\d*$'
$found = ''
try {
    $routes = Get-NetRoute -DestinationPrefix '0.0.0.0/0' -AddressFamily IPv4 -ErrorAction Stop | Sort-Object @{ Expression = { [int]$_.RouteMetric + [int]$_.InterfaceMetric } }
    foreach ($route in $routes) {
        $adapter = Get-NetAdapter -InterfaceIndex $route.ifIndex -ErrorAction SilentlyContinue
        if (-not $adapter) { continue }
        $desc = [string]$adapter.InterfaceDescription
        $alias = [string]$adapter.InterfaceAlias
        if ($desc -match $tunnelPattern -or $alias -match $tunnelPattern) { continue }
        $candidateIp = Get-NetIPAddress -InterfaceIndex $route.ifIndex -AddressFamily IPv4 -ErrorAction SilentlyContinue | Where-Object { $_.IPAddress -notlike '169.254.*' -and $_.IPAddress -ne '127.0.0.1' } | Select-Object -First 1 -ExpandProperty IPAddress
        if ($candidateIp) { $found = [string]$candidateIp; break }
    }
} catch {}
if (-not $found) {
    try {
        $hostIp = [System.Net.Dns]::GetHostAddresses([System.Net.Dns]::GetHostName()) | Where-Object { $_.AddressFamily -eq [System.Net.Sockets.AddressFamily]::InterNetwork -and $_.IPAddressToString -notlike '169.254.*' -and $_.IPAddressToString -ne '127.0.0.1' } | Select-Object -First 1 -ExpandProperty IPAddressToString
        if ($hostIp) { $found = [string]$hostIp }
    } catch {}
}
if (-not $found) { $found = '127.0.0.1' }
Write-Output $found
"#;
        let output = run_powershell(script)?;
        let ip = output.lines().last().unwrap_or("").trim().to_string();
        crate::platform::validate_lan_ipv4(&ip)
    }

    #[allow(dead_code)]
    pub struct TunnelInfo {
        pub adapter: String,
        pub address: String,
        pub interface_index: i32,
        pub route_metric: i32,
    }

    pub fn ensure_tunnel(conf_path: &Path) -> Result<TunnelInfo, String> {
        let script = r#"
$ErrorActionPreference = 'Stop'
$confPath = $env:LLG_CONF_PATH
$serviceName = 'WireGuardTunnel$llg-wg'
$adapterName = 'llg-wg'
$wgExe = 'C:\Program Files\WireGuard\wireguard.exe'
$routeMetric = 5000
try {
    if (-not (Test-Path -LiteralPath $confPath)) { throw "Kernel WireGuard config not found: $confPath. Run setup first." }
    if (-not (Test-Path -LiteralPath $wgExe)) { throw "WireGuard for Windows is not installed ($wgExe missing). Run Set up LLG / Check for updates in the LLG app (or llg setup) to install it." }
    $wmi = Get-CimInstance Win32_Service -Filter ("Name='" + $serviceName.Replace("'", "''") + "'") -ErrorAction SilentlyContinue
    if ($wmi) {
        $registered = ([string]$wmi.PathName).Replace('"', '').Replace('/', '\')
        $wanted = $confPath.Replace('/', '\')
        if ($registered.IndexOf($wanted, [System.StringComparison]::OrdinalIgnoreCase) -lt 0) {
            # Stale registration (for example a tunnel service installed earlier from another
            # bundle path). wireguard.exe stores the config path when the service is installed,
            # so the old service must be uninstalled and reinstalled with the current path.
            & $wgExe /uninstalltunnelservice 'llg-wg' 2>&1 | Out-Null
            $deadline = (Get-Date).AddSeconds(15)
            while ((Get-Date) -lt $deadline -and (Get-Service -Name $serviceName -ErrorAction SilentlyContinue)) { Start-Sleep -Milliseconds 400 }
            Start-Sleep -Milliseconds 500
            $wmi = $null
        }
    }
    $svc = Get-Service -Name $serviceName -ErrorAction SilentlyContinue
    if (-not $svc) {
        & $wgExe /installtunnelservice $confPath | Out-Null
        Start-Sleep -Milliseconds 800
        $svc = Get-Service -Name $serviceName -ErrorAction SilentlyContinue
        if (-not $svc) { throw "wireguard.exe /installtunnelservice did not create the tunnel service '$serviceName'." }
        $deadline = (Get-Date).AddSeconds(5)
        while ((Get-Date) -lt $deadline -and $svc.Status -ne 'Running') { Start-Sleep -Milliseconds 200; $svc.Refresh() }
        if ($svc.Status -ne 'Running') { throw "WireGuard tunnel service '$serviceName' did not start (status: $($svc.Status))." }
    } else {
        $needRestart = $false
        if ($wmi -and [int]$wmi.ProcessId -gt 0) {
            $proc = Get-Process -Id ([int]$wmi.ProcessId) -ErrorAction SilentlyContinue
            if ($proc -and (Get-Item -LiteralPath $confPath).LastWriteTime -gt $proc.StartTime.AddSeconds(1)) { $needRestart = $true }
        }
        if ($needRestart) {
            Restart-Service -Name $serviceName -Force -ErrorAction SilentlyContinue
            Start-Sleep -Milliseconds 800
        } elseif ($svc.Status -ne 'Running') {
            Start-Service -Name $serviceName
        }
    }
    $adapter = $null
    $deadline = (Get-Date).AddSeconds(20)
    while ((Get-Date) -lt $deadline) {
        $adapter = Get-NetAdapter -Name $adapterName -ErrorAction SilentlyContinue
        if ($adapter -and $adapter.Status -eq 'Up') { break }
        Start-Sleep -Milliseconds 500
    }
    if (-not $adapter) { throw "Kernel WireGuard adapter '$adapterName' did not come up." }
    $idx = [int]$adapter.ifIndex
    $ip = $null
    $deadline = (Get-Date).AddSeconds(10)
    while ((Get-Date) -lt $deadline) {
        $ip = Get-NetIPAddress -InterfaceIndex $idx -AddressFamily IPv4 -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($ip) { break }
        Start-Sleep -Milliseconds 400
    }
    if (-not $ip) { throw "Kernel WireGuard adapter '$adapterName' has no IPv4 address." }
    $route = Get-NetRoute -InterfaceIndex $idx -DestinationPrefix '0.0.0.0/0' -AddressFamily IPv4 -PolicyStore ActiveStore -ErrorAction SilentlyContinue
    if (-not $route) {
        New-NetRoute -DestinationPrefix '0.0.0.0/0' -InterfaceIndex $idx -NextHop '0.0.0.0' -RouteMetric $routeMetric -PolicyStore ActiveStore -ErrorAction Stop | Out-Null
    } elseif ([int]$route.RouteMetric -ne $routeMetric) {
        Set-NetRoute -InterfaceIndex $idx -DestinationPrefix '0.0.0.0/0' -RouteMetric $routeMetric -PolicyStore ActiveStore -ErrorAction SilentlyContinue
    }
    try {
        Set-Service -Name $serviceName -StartupType Manual -ErrorAction Stop
    } catch {
        & $wgExe /uninstalltunnelservice 'llg-wg' 2>&1 | Out-Null
        throw
    }
    Write-Output ("LLG_TUNNEL_OK|" + $adapterName + "|" + $ip.IPAddress + "|" + $idx + "|" + $routeMetric)
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
"#;
        let wrapped = crate::platform::wrap_powershell_script(script);
        let mut cmd = Command::new("powershell.exe");
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &wrapped,
        ]);
        cmd.env("LLG_CONF_PATH", conf_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hide_console(&mut cmd);
        let output = cmd
            .output()
            .map_err(|err| format!("failed to run powershell.exe: {err}"))?;
        let stdout = crate::platform::decode_powershell_stdout(&output.stdout);
        let stderr = crate::platform::decode_powershell_stdout(&output.stderr);
        if !output.status.success() {
            return Err(if stderr.is_empty() { stdout } else { stderr });
        }
        for line in stdout.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("LLG_TUNNEL_OK|") {
                let parts: Vec<&str> = rest.split('|').collect();
                if parts.len() >= 4 {
                    return Ok(TunnelInfo {
                        adapter: parts[0].to_string(),
                        address: parts[1].to_string(),
                        interface_index: parts[2].parse().unwrap_or(0),
                        route_metric: parts[3].parse().unwrap_or(5000),
                    });
                }
            }
        }
        Err(format!(
            "unexpected output from kernel WireGuard helper: {stdout}"
        ))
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
    fn formats_ipv6_remote_with_brackets() {
        assert_eq!(speed_remote_arg("2001:db8::1", "33820"), "[2001:db8::1]:33820");
        assert_eq!(speed_remote_arg("203.0.113.10", "33820"), "203.0.113.10:33820");
        assert_eq!(speed_remote_arg("[2001:db8::1]", "33820"), "[2001:db8::1]:33820");
    }
}
