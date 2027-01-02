use crate::assets::{self, Layout};
use crate::deps;
use crate::logging;
use crate::manifest::Manifest;
use crate::ops;
use crate::platform::{self, ProcessIdentity};
use crate::settings::{self, Tier};
use crate::singbox_config::{self, RoutingPlatform};
use crate::tiers;
use crate::traffic::{allocate_traffic_config, TrafficMonitor, TrafficSnapshot};
use crate::wgconfig;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct StageTiming {
    pub stage: String,
    pub duration_ms: u64,
    pub ok: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartReport {
    pub stages: Vec<StageTiming>,
    pub tier: Tier,
    pub apps: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineStatus {
    pub running: bool,
    pub supervisor_alive: bool,
    pub children_alive: usize,
    pub tunnel_present: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RuntimeState {
    pub schema: u32,
    pub supervisor: ProcessIdentity,
    pub children: Vec<ProcessIdentity>,
    pub tunnel_service: Option<String>,
}

pub(crate) struct EngineComponents {
    pub sing_box: PathBuf,
    pub speederv2: PathBuf,
}

pub(crate) trait EngineBackend: Send + Sync {
    fn components(
        &self,
        layout: &Layout,
        manifest: &Manifest,
    ) -> Result<EngineComponents, String>;
    fn check_singbox(&self, exe: &Path, config: &Path) -> Result<(), String>;
    fn spawn_speederv2(
        &self,
        exe: &Path,
        args: &[String],
        cwd: &Path,
    ) -> Result<Child, String>;
    fn ensure_permissions(&self, layout: &Layout) -> Result<(), String>;
    fn prepare_tunnel(&self, layout: &Layout) -> Result<(), String>;
    fn ensure_firewall(&self, rules: &[(String, PathBuf)]) -> Result<(), String>;
    fn spawn_singbox(&self, exe: &Path, config: &Path) -> Result<Child, String>;
    fn stop_tunnel(&self, layout: &Layout) -> Result<(), String>;
}

struct SystemBackend;

fn configure_command(cmd: &mut Command) {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
}

impl EngineBackend for SystemBackend {
    fn components(&self, layout: &Layout, manifest: &Manifest) -> Result<EngineComponents, String> {
        for (name, component) in &manifest.components {
            if component.required && !deps::is_ready(layout, name, component) {
                return Err("Dependencies are not installed. Run `llg setup` or use the LLG app's setup/update button first.".to_string());
            }
        }
        let sing_box = deps::component_primary_exe(layout, manifest, "sing-box")
            .ok_or_else(|| "missing sing-box executable; run setup first".to_string())?;
        let speederv2 = deps::component_primary_exe(layout, manifest, "speederv2")
            .ok_or_else(|| "missing speederv2 executable; run setup first".to_string())?;
        Ok(EngineComponents { sing_box, speederv2 })
    }

    fn check_singbox(&self, exe: &Path, config: &Path) -> Result<(), String> {
        let mut cmd = Command::new(exe);
        cmd.arg("check").arg("-c").arg(config);
        configure_command(&mut cmd);
        let output = cmd
            .output()
            .map_err(|err| format!("failed to run sing-box check: {err}"))?;
        if output.status.success() {
            Ok(())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
            Err(format!(
                "sing-box config check failed: {}",
                if stderr.is_empty() { stdout } else { stderr }
            ))
        }
    }

    fn spawn_speederv2(&self, exe: &Path, args: &[String], cwd: &Path) -> Result<Child, String> {
        let mut cmd = Command::new(exe);
        cmd.args(args).current_dir(cwd);
        configure_command(&mut cmd);
        cmd.spawn()
            .map_err(|err| format!("failed to start speederv2: {err}"))
    }

    fn ensure_permissions(&self, layout: &Layout) -> Result<(), String> {
        platform::ensure_runtime_permissions(layout)
    }

    fn prepare_tunnel(&self, layout: &Layout) -> Result<(), String> {
        platform::prepare_tunnel(layout)
    }

    fn ensure_firewall(&self, rules: &[(String, PathBuf)]) -> Result<(), String> {
        platform::ensure_firewall_allows(rules)
    }

    fn spawn_singbox(&self, exe: &Path, config: &Path) -> Result<Child, String> {
        let mut cmd = Command::new(exe);
        cmd.arg("run").arg("-c").arg(config);
        configure_command(&mut cmd);
        cmd.spawn()
            .map_err(|err| format!("failed to start sing-box: {err}"))
    }

    fn stop_tunnel(&self, layout: &Layout) -> Result<(), String> {
        platform::stop_tunnel(layout)
    }
}

struct ManagedChild {
    component: &'static str,
    child: Child,
    identity: ProcessIdentity,
}

struct EngineInner {
    running: Option<Vec<ManagedChild>>,
    traffic: Option<Arc<TrafficMonitor>>,
    applied: Option<settings::AppliedConfig>,
}

pub struct Engine {
    layout: Layout,
    backend: Arc<dyn EngineBackend>,
    inner: Mutex<EngineInner>,
    runtime_path: PathBuf,
    lock_path: PathBuf,
    lock_pid: u32,
    #[cfg(target_os = "windows")]
    job: Mutex<Option<crate::win::Job>>,
}

pub(crate) fn runtime_path(layout: &Layout) -> PathBuf {
    layout.config_dir.join("llg-runtime.json")
}

fn lock_path(layout: &Layout) -> PathBuf {
    layout.config_dir.join("llg.lock")
}

fn current_identity() -> ProcessIdentity {
    platform::process_identity(std::process::id()).unwrap_or(ProcessIdentity {
        pid: std::process::id(),
        name: "llg".to_string(),
        start_time: 0,
    })
}

fn acquire_lock(layout: &Layout) -> Result<(PathBuf, u32), String> {
    fs::create_dir_all(&layout.config_dir)
        .map_err(|err| format!("failed to create {}: {}", layout.config_dir.display(), err))?;
    let path = lock_path(layout);
    let identity = current_identity();
    for attempt in 0..2 {
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                let text = serde_json::to_string(&identity)
                    .map_err(|err| format!("failed to serialize lock: {err}"))?;
                file.write_all(text.as_bytes())
                    .map_err(|err| format!("failed to write {}: {}", path.display(), err))?;
                return Ok((path, std::process::id()));
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                if let Ok(text) = fs::read_to_string(&path) {
                    if let Ok(existing) = serde_json::from_str::<ProcessIdentity>(&text) {
                        if platform::process_alive(&existing) {
                            return Err(format!("LLG is already running (pid {})", existing.pid));
                        }
                    }
                }
                let _ = fs::remove_file(&path);
                if attempt == 1 {
                    return Err(format!("failed to acquire lock {}", path.display()));
                }
            }
            Err(err) => return Err(format!("failed to create {}: {}", path.display(), err)),
        }
    }
    Err(format!("failed to acquire lock {}", path.display()))
}

fn capture_child(
    child: &mut Child,
    component: &'static str,
    layout: Layout,
    traffic: Option<Arc<TrafficMonitor>>,
) {
    if let Some(stdout) = child.stdout.take() {
        let layout = layout.clone();
        let traffic = traffic.clone();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().flatten() {
                if let Some(monitor) = &traffic {
                    monitor.observe_speederv2_line(&line);
                }
                logging::log_child_line(&layout, component, false, &line);
            }
        });
    }
    if let Some(stderr) = child.stderr.take() {
        thread::spawn(move || {
            for line in BufReader::new(stderr).lines().flatten() {
                if let Some(monitor) = &traffic {
                    monitor.observe_speederv2_line(&line);
                }
                logging::log_child_line(&layout, component, true, &line);
            }
        });
    }
}

fn new_child_identity(child: &Child) -> Result<ProcessIdentity, String> {
    platform::process_identity(child.id())
        .ok_or_else(|| format!("could not identify child process {}", child.id()))
}

fn stage<T>(
    name: &str,
    stages: &mut Vec<StageTiming>,
    f: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let started = Instant::now();
    let result = f();
    let duration_ms = started.elapsed().as_millis() as u64;
    let ok = result.is_ok();
    tracing::info!(stage = name, duration_ms, ok, "startup stage");
    stages.push(StageTiming {
        stage: name.to_string(),
        duration_ms,
        ok,
    });
    result
}

fn speed_startup_args(layout: &Layout, wg: &wgconfig::WgConfig, tier: Tier) -> Result<Vec<String>, String> {
    tier.validate()?;
    let fec = tiers::client_fec(tier.client).ok_or_else(|| "invalid client tier".to_string())?;
    let port = tiers::server_port(tier.server).ok_or_else(|| "invalid server tier".to_string())?;
    let vps = wg.resolve_vps_addr();
    let remote = tiers::remote_addr(&vps, port);
    let listen = if cfg!(windows) {
        "0.0.0.0:3333"
    } else {
        "127.0.0.1:3333"
    };
    let _ = layout;
    Ok(vec![
        "-c".to_string(),
        "-l".to_string(),
        listen.to_string(),
        "-r".to_string(),
        remote,
        "--mode".to_string(),
        "1".to_string(),
        "-f".to_string(),
        fec.to_string(),
        "--disable-obscure".to_string(),
        "--disable-checksum".to_string(),
        "--mtu".to_string(),
        "1480".to_string(),
        "--report".to_string(),
        "1".to_string(),
        "--disable-color".to_string(),
    ])
}

fn read_runtime_state(layout: &Layout) -> Result<Option<RuntimeState>, String> {
    let path = runtime_path(layout);
    if !path.is_file() {
        return Ok(None);
    }
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) => {
            let safe = logging::redact_text(
                &format!("failed to read {}: {}", path.display(), err),
                &[],
                layout,
            );
            tracing::warn!(error = %safe, "ignoring unreadable runtime state");
            return Ok(None);
        }
    };
    match serde_json::from_str::<RuntimeState>(&text) {
        Ok(state) => Ok(Some(state)),
        Err(err) => {
            let safe = logging::redact_text(
                &format!("invalid {}: {}", path.display(), err),
                &[],
                layout,
            );
            tracing::warn!(error = %safe, "ignoring invalid runtime state");
            Ok(None)
        }
    }
}

fn format_start_failure(base: String, log_dir: &Path, guidance: &[String]) -> String {
    let mut message = format!("{base} (logs: {})", log_dir.display());
    for note in guidance {
        message.push_str("\nNote: ");
        message.push_str(note);
    }
    message
}

fn write_runtime_state(layout: &Layout, state: &RuntimeState) -> Result<(), String> {
    let mut text = serde_json::to_string_pretty(state)
        .map_err(|err| format!("failed to serialize runtime state: {err}"))?;
    text.push('\n');
    assets::write_if_changed(&runtime_path(layout), text.as_bytes(), false)?;
    Ok(())
}

fn stop_children(children: &mut Vec<ManagedChild>, component: &str) {
    let Some(position) = children.iter().position(|child| child.component == component) else {
        return;
    };
    let mut managed = children.remove(position);
    if platform::process_alive(&managed.identity) {
        if let Err(err) = platform::terminate_process(&managed.identity) {
            tracing::warn!(component, error = %err, "identity termination failed; falling back to child handle");
            let _ = managed.child.kill();
        }
    }
    let _ = managed.child.wait();
}

impl Engine {
    pub fn new(layout: Layout) -> Result<Self, String> {
        Self::with_backend(layout, Arc::new(SystemBackend))
    }

    pub(crate) fn with_backend(
        layout: Layout,
        backend: Arc<dyn EngineBackend>,
    ) -> Result<Self, String> {
        let (path, lock_pid) = acquire_lock(&layout)?;
        let runtime = runtime_path(&layout);
        let engine = Self {
            layout,
            backend,
            inner: Mutex::new(EngineInner {
                running: None,
                traffic: None,
                applied: None,
            }),
            runtime_path: runtime,
            lock_path: path,
            lock_pid,
            #[cfg(target_os = "windows")]
            job: Mutex::new(None),
        };
        // Recover from a crashed supervisor: stop recorded children and any
        // orphaned llg-wg tunnel owned by this LLG_HOME even without runtime state.
        if let Err(err) = stop_external(&engine.layout) {
            let safe = logging::redact_text(&err, &[], &engine.layout);
            tracing::warn!(error = %safe, "startup orphan cleanup failed");
        }
        Ok(engine)
    }

    fn clear_job(&self) {
        #[cfg(target_os = "windows")]
        if let Ok(mut stored) = self.job.lock() {
            *stored = None;
        }
    }

    fn take_stale_children(&self, inner: &mut EngineInner) -> Option<Vec<ManagedChild>> {
        let stale = match inner.running.as_mut() {
            Some(children) => !children
                .iter_mut()
                .any(|child| matches!(child.child.try_wait(), Ok(None))),
            None => false,
        };
        if stale {
            if let Some(monitor) = inner.traffic.take() {
                monitor.stop();
            }
            inner.applied = None;
            inner.running.take()
        } else {
            None
        }
    }

    fn cleanup_stale_children(&self, mut children: Vec<ManagedChild>) {
        stop_children(&mut children, "sing-box");
        if let Err(err) = self.backend.stop_tunnel(&self.layout) {
            let safe = logging::redact_text(&err, &[], &self.layout);
            tracing::warn!(error = %safe, "failed to stop tunnel for stale engine state");
        }
        stop_children(&mut children, "speederv2");
        let _ = fs::remove_file(&self.runtime_path);
        self.clear_job();
    }

    pub fn start(&self, manifest: &Manifest) -> Result<StartReport, String> {
        let mut inner = self.inner.lock().map_err(|_| "engine lock poisoned".to_string())?;
        if let Some(stale) = self.take_stale_children(&mut inner) {
            self.cleanup_stale_children(stale);
        }
        if inner.running.is_some() {
            return Err("LLG is already running.".to_string());
        }
        let mut stages: Vec<StageTiming> = Vec::new();
        let mut speed: Option<(Child, ProcessIdentity)> = None;
        let mut sing: Option<(Child, ProcessIdentity)> = None;
        let mut started_children: Vec<ManagedChild> = Vec::new();
        let mut tunnel_attempted = false;
        #[cfg(target_os = "windows")]
        let job = crate::win::Job::new_kill_on_close()
            .ok_or_else(|| "failed to create Windows Job object for LLG components".to_string())?;

        let outcome: Result<StartReport, String> = (|| {
            let (settings, wg) = stage("load", &mut stages, || {
                let settings = settings::load_settings(&self.layout)?;
                settings::validate_settings(&settings)?;
                let wg_path = self.layout.wireguard_conf();
                if !wg_path.is_file() {
                    return Err(format!(
                        "WireGuard config not found: {}. Import a WireGuard config first.",
                        wg_path.display()
                    ));
                }
                let wg = wgconfig::parse_wg_config(&wg_path)?;
                logging::register_redaction_secrets(&[
                    wg.private_key.clone(),
                    wg.preshared_key.clone(),
                    wg.public_key.clone(),
                ]);
                Ok((settings, wg))
            })?;
            let (settings, wg) = (settings, wg);
            let components = self.backend.components(&self.layout, manifest)?;
            stage("permissions", &mut stages, || {
                self.backend.ensure_permissions(&self.layout)
            })?;
            let routing = if cfg!(windows) {
                RoutingPlatform::WindowsKernel
            } else {
                RoutingPlatform::LinuxEndpoint
            };
            let traffic_config = match allocate_traffic_config() {
                Ok(config) => Some(config),
                Err(err) => {
                    let safe = logging::redact_text(&err, &[], &self.layout);
                    tracing::warn!(error = %safe, "traffic measurement disabled");
                    None
                }
            };
            if let Some(config) = &traffic_config {
                logging::register_redaction_secrets(&[config.secret.clone()]);
            }
            let config_path = stage("config", &mut stages, || {
                singbox_config::write_singbox_config(
                    &self.layout,
                    routing,
                    &wg,
                    &settings.apps,
                    traffic_config.as_ref(),
                )
            })?;
            stage("sing-box check", &mut stages, || {
                self.backend.check_singbox(&components.sing_box, &config_path)
            })?;
            stage("firewall", &mut stages, || {
                let rules = ops::firewall_rules_for_manifest(&self.layout, manifest)?;
                self.backend.ensure_firewall(&rules)
            })?;
            let traffic_monitor: Option<Arc<TrafficMonitor>> = traffic_config
                .map(|config| Arc::new(TrafficMonitor::new(config, settings.apps.clone())));
            let args = speed_startup_args(&self.layout, &wg, settings.tier)?;
            #[allow(unused_mut)]
            let (mut child, identity) = stage("speederv2", &mut stages, || {
                let mut child = self.backend.spawn_speederv2(
                    &components.speederv2,
                    &args,
                    &self.layout.platform_dir,
                )?;
                capture_child(&mut child, "speederv2", self.layout.clone(), traffic_monitor.clone());
                logging::log_component_line(
                    &self.layout,
                    "speederv2",
                    &format!("started pid {}", child.id()),
                );
                match new_child_identity(&child) {
                    Ok(identity) => Ok((child, identity)),
                    Err(err) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        Err(err)
                    }
                }
            })?;
            #[cfg(target_os = "windows")]
            if !job.assign(&child) {
                let _ = child.kill();
                let _ = child.wait();
                return Err("failed to assign speederv2 to the Windows Job object".to_string());
            }
            speed = Some((child, identity));
            tunnel_attempted = true;
            stage("tunnel", &mut stages, || {
                self.backend.prepare_tunnel(&self.layout)?;
                Ok(())
            })?;
            #[allow(unused_mut)]
            let (mut child, identity) = stage("sing-box", &mut stages, || {
                let mut child = self
                    .backend
                    .spawn_singbox(&components.sing_box, &config_path)?;
                capture_child(&mut child, "sing-box", self.layout.clone(), None);
                logging::log_component_line(
                    &self.layout,
                    "sing-box",
                    &format!("started pid {}", child.id()),
                );
                match new_child_identity(&child) {
                    Ok(identity) => Ok((child, identity)),
                    Err(err) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        Err(err)
                    }
                }
            })?;
            #[cfg(target_os = "windows")]
            if !job.assign(&child) {
                let _ = child.kill();
                let _ = child.wait();
                return Err("failed to assign sing-box to the Windows Job object".to_string());
            }
            sing = Some((child, identity));

            thread::sleep(Duration::from_millis(300));
            if let Some((mut child, identity)) = speed.take() {
                if let Ok(Some(status)) = child.try_wait() {
                    return Err(format!("speederv2 exited during startup ({status})"));
                }
                started_children.push(ManagedChild {
                    component: "speederv2",
                    child,
                    identity,
                });
            }
            if let Some((mut child, identity)) = sing.take() {
                if let Ok(Some(status)) = child.try_wait() {
                    return Err(format!("sing-box exited during startup ({status})"));
                }
                started_children.push(ManagedChild {
                    component: "sing-box",
                    child,
                    identity,
                });
            }
            let runtime = RuntimeState {
                schema: 1,
                supervisor: current_identity(),
                children: started_children
                    .iter()
                    .map(|child| child.identity.clone())
                    .collect(),
                tunnel_service: if cfg!(windows) {
                    Some("WireGuardTunnel$llg-wg".to_string())
                } else {
                    None
                },
            };
            write_runtime_state(&self.layout, &runtime)?;
            if let Some(monitor) = &traffic_monitor {
                monitor.start();
            }
            inner.traffic = traffic_monitor;
            inner.applied = Some(settings::AppliedConfig::from_settings(&settings));
            inner.running = Some(std::mem::take(&mut started_children));
            #[cfg(target_os = "windows")]
            {
                if let Ok(mut stored) = self.job.lock() {
                    *stored = Some(job);
                }
            }
            Ok(StartReport {
                stages: stages.clone(),
                tier: settings.tier,
                apps: settings.apps.len(),
            })
        })();

        if let Err(err) = outcome {
            stop_children(&mut started_children, "sing-box");
            if let Some((mut child, identity)) = sing.take() {
                if platform::process_alive(&identity) {
                    let _ = platform::terminate_process(&identity);
                }
                let _ = child.kill();
                let _ = child.wait();
            }
            if tunnel_attempted {
                if let Err(tunnel_err) = self.backend.stop_tunnel(&self.layout) {
                    let safe = logging::redact_text(&tunnel_err, &[], &self.layout);
                    tracing::warn!(error = %safe, "failed to clean up tunnel after start failure");
                }
            }
            stop_children(&mut started_children, "speederv2");
            if let Some((mut child, identity)) = speed.take() {
                if platform::process_alive(&identity) {
                    let _ = platform::terminate_process(&identity);
                }
                let _ = child.kill();
                let _ = child.wait();
            }
            let _ = fs::remove_file(runtime_path(&self.layout));
            let safe = logging::redact_text(&err, &[], &self.layout);
            tracing::error!(error = %safe, "engine start failed");
            #[cfg(target_os = "linux")]
            let guidance = platform::prerequisite_guidance(&self.layout);
            #[cfg(not(target_os = "linux"))]
            let guidance: Vec<String> = Vec::new();
            for note in &guidance {
                let safe_note = logging::redact_text(note, &[], &self.layout);
                tracing::warn!(note = %safe_note, "startup guidance");
            }
            return Err(format_start_failure(
                safe,
                &logging::log_dir(&self.layout),
                &guidance,
            ));
        }
        outcome
    }

    pub fn stop(&self) -> Result<(), String> {
        let mut inner = self.inner.lock().map_err(|_| "engine lock poisoned".to_string())?;
        inner.applied = None;
        let children = inner.running.take();
        if let Some(monitor) = inner.traffic.take() {
            monitor.stop();
        }
        self.clear_job();
        let mut first_error: Option<String> = None;
        if let Some(mut children) = children {
            stop_children(&mut children, "sing-box");
            if let Err(err) = self.backend.stop_tunnel(&self.layout) {
                first_error = Some(err);
            }
            stop_children(&mut children, "speederv2");
        } else if let Err(err) = self.backend.stop_tunnel(&self.layout) {
            first_error = Some(err);
        }
        let _ = fs::remove_file(&self.runtime_path);
        match first_error {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }

    pub fn applied_config(&self) -> Option<settings::AppliedConfig> {
        let Ok(inner) = self.inner.lock() else {
            return None;
        };
        inner.applied.clone()
    }

    pub fn restart(&self, manifest: &Manifest) -> Result<StartReport, String> {
        if !self.is_running() {
            return Err("LLG is not running.".to_string());
        }
        self.stop()?;
        self.start(manifest)
    }

    pub fn is_running(&self) -> bool {
        let Ok(mut inner) = self.inner.lock() else {
            return false;
        };
        if let Some(stale) = self.take_stale_children(&mut inner) {
            drop(inner);
            self.cleanup_stale_children(stale);
            return false;
        }
        inner.running.is_some()
    }

    pub fn health(&self) -> Result<bool, String> {
        let exited = {
            let Ok(mut inner) = self.inner.lock() else {
                return Err("engine lock poisoned".to_string());
            };
            let Some(children) = inner.running.as_mut() else {
                return Ok(false);
            };
            let mut exited = None;
            for child in children.iter_mut() {
                match child.child.try_wait() {
                    Ok(Some(status)) => {
                        exited = Some((child.component, status.to_string()));
                        break;
                    }
                    Ok(None) => {}
                    Err(err) => {
                        exited = Some((child.component, format!("status error: {err}")));
                        break;
                    }
                }
            }
            exited
        };
        let Some((component, status)) = exited else {
            return Ok(true);
        };
        let runtime_present = self.runtime_path.is_file();
        let cleanup_error = self.stop().err();
        if let Some(err) = cleanup_error {
            let safe = logging::redact_text(&err, &[], &self.layout);
            tracing::warn!(error = %safe, "cleanup after child exit failed");
        }
        if runtime_present {
            tracing::error!(component, status = %status, "component exited unexpectedly");
            Err(format!(
                "{component} exited unexpectedly ({status}) (logs: {})",
                logging::log_dir(&self.layout).display()
            ))
        } else {
            Ok(false)
        }
    }

    pub fn status(&self) -> EngineStatus {
        let stale = {
            let Ok(mut inner) = self.inner.lock() else {
                return EngineStatus {
                    running: false,
                    supervisor_alive: true,
                    children_alive: 0,
                    tunnel_present: false,
                };
            };
            self.take_stale_children(&mut inner)
        };
        if let Some(stale) = stale {
            self.cleanup_stale_children(stale);
        }
        let children_alive = {
            let Ok(mut inner) = self.inner.lock() else {
                return EngineStatus {
                    running: false,
                    supervisor_alive: true,
                    children_alive: 0,
                    tunnel_present: false,
                };
            };
            inner
                .running
                .as_mut()
                .map(|children| {
                    children
                        .iter_mut()
                        .map(|child| matches!(child.child.try_wait(), Ok(None)))
                        .filter(|alive| *alive)
                        .count()
                })
                .unwrap_or(0)
        };
        let tunnel_present = platform::tunnel_status(&self.layout)
            .map(|status| status.installed || status.running)
            .unwrap_or(false);
        EngineStatus {
            running: children_alive > 0 || tunnel_present,
            supervisor_alive: true,
            children_alive,
            tunnel_present,
        }
    }

    pub(crate) fn traffic_snapshot(&self) -> Option<TrafficSnapshot> {
        let inner = self.inner.lock().ok()?;
        inner.traffic.as_ref()?.snapshot()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.stop();
        let _ = fs::remove_file(&self.lock_path);
        let _ = self.lock_pid;
    }
}

pub fn status_external(layout: &Layout) -> Result<EngineStatus, String> {
    let state = read_runtime_state(layout)?;
    let tunnel_present = platform::tunnel_status(layout)
        .map(|status| status.installed || status.running)
        .unwrap_or(false);
    if let Some(state) = state {
        let supervisor_alive = platform::process_alive(&state.supervisor);
        let children_alive = state
            .children
            .iter()
            .filter(|identity| platform::process_alive(identity))
            .count();
        Ok(EngineStatus {
            running: supervisor_alive || children_alive > 0 || tunnel_present,
            supervisor_alive,
            children_alive,
            tunnel_present,
        })
    } else {
        Ok(EngineStatus {
            running: tunnel_present,
            supervisor_alive: false,
            children_alive: 0,
            tunnel_present,
        })
    }
}

pub fn stop_external(layout: &Layout) -> Result<(), String> {
    let mut first_error: Option<String> = None;
    let state = read_runtime_state(layout)?;
    if state.is_some() {
        // Remove runtime state first so a foreground `llg run` supervisor recognizes
        // this as a requested external stop rather than a child crash.
        let _ = fs::remove_file(runtime_path(layout));
    }
    if let Some(state) = &state {
        for identity in &state.children {
            if platform::process_alive(identity) {
                if let Err(err) = platform::terminate_process(identity) {
                    if first_error.is_none() {
                        first_error = Some(err);
                    }
                }
            }
        }
    }
    if let Err(err) = platform::stop_tunnel(layout) {
        if first_error.is_none() {
            first_error = Some(err);
        }
    }
    if let Some(err) = first_error {
        if let Some(state) = &state {
            let _ = write_runtime_state(layout, state);
        }
        return Err(err);
    }
    let _ = fs::remove_file(runtime_path(layout));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Manifest;
    use crate::platform::ProcessIdentity;
    use crate::settings::{save_settings, Tier};
    use std::fs;
    use std::path::Path;
    use std::process::{Child, Command, Stdio};
    use std::sync::{Arc, Mutex};

    fn test_layout(tmp: &tempfile::TempDir) -> crate::assets::Layout {
        let layout = crate::assets::Layout::new(tmp.path().join("home"));
        fs::create_dir_all(&layout.config_dir).unwrap();
        fs::write(
            layout.wireguard_conf(),
            "[Interface]\nPrivateKey = privkey\nAddress = 10.77.0.2/32\n[Peer]\nPublicKey = pubkey\nEndpoint = 203.0.113.10:51820\n",
        )
        .unwrap();
        layout
    }

    fn fake_child(seconds: u32) -> Result<Child, String> {
        #[cfg(unix)]
        {
            Command::new("/bin/sleep")
                .arg(seconds.to_string())
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|err| format!("fake child: {err}"))
        }
        #[cfg(windows)]
        {
            Command::new("ping")
                .args(["-n", &seconds.to_string(), "127.0.0.1"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|err| format!("fake child: {err}"))
        }
    }

    struct FakeBackend {
        calls: Arc<Mutex<Vec<String>>>,
        fail_permissions: bool,
        fail_singbox: bool,
        exit_singbox_immediately: bool,
        fail_tunnel: bool,
    }

    impl FakeBackend {
        fn new(calls: Arc<Mutex<Vec<String>>>) -> Self {
            Self {
                calls,
                fail_permissions: false,
                fail_singbox: false,
                exit_singbox_immediately: false,
                fail_tunnel: false,
            }
        }
        fn failing(calls: Arc<Mutex<Vec<String>>>) -> Self {
            Self {
                calls,
                fail_permissions: false,
                fail_singbox: true,
                exit_singbox_immediately: false,
                fail_tunnel: false,
            }
        }
        fn exiting_singbox(calls: Arc<Mutex<Vec<String>>>) -> Self {
            Self {
                calls,
                fail_permissions: false,
                fail_singbox: false,
                exit_singbox_immediately: true,
                fail_tunnel: false,
            }
        }
        fn failing_permissions(calls: Arc<Mutex<Vec<String>>>) -> Self {
            Self {
                calls,
                fail_permissions: true,
                fail_singbox: false,
                exit_singbox_immediately: false,
                fail_tunnel: false,
            }
        }
        fn failing_tunnel(calls: Arc<Mutex<Vec<String>>>) -> Self {
            Self {
                calls,
                fail_permissions: false,
                fail_singbox: false,
                exit_singbox_immediately: false,
                fail_tunnel: true,
            }
        }
        fn record(&self, entry: impl Into<String>) {
            self.calls.lock().unwrap().push(entry.into());
        }
    }

    fn child_that_exits_after_spawn_delay() -> Result<Child, String> {
        let child = fake_child(30)?;
        let identity = platform::process_identity(child.id())
            .ok_or_else(|| "could not identify fake exiting child".to_string())?;
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(150));
            let _ = platform::terminate_process(&identity);
        });
        Ok(child)
    }

    impl EngineBackend for FakeBackend {
        fn components(
            &self,
            _layout: &crate::assets::Layout,
            _manifest: &Manifest,
        ) -> Result<EngineComponents, String> {
            Ok(EngineComponents {
                sing_box: std::path::PathBuf::from("fake-sing-box"),
                speederv2: std::path::PathBuf::from("fake-speederv2"),
            })
        }
        fn ensure_permissions(&self, _layout: &crate::assets::Layout) -> Result<(), String> {
            self.record("ensure_permissions");
            if self.fail_permissions {
                Err("fake permission escalation failure".to_string())
            } else {
                Ok(())
            }
        }
        fn check_singbox(&self, _exe: &Path, _config: &Path) -> Result<(), String> {
            self.record("check_singbox");
            Ok(())
        }
        fn spawn_speederv2(
            &self,
            _exe: &Path,
            args: &[String],
            _cwd: &Path,
        ) -> Result<Child, String> {
            let child = fake_child(30)?;
            self.record(format!("spawn_speederv2 {} pid={}", args.join(" "), child.id()));
            Ok(child)
        }
        fn prepare_tunnel(&self, _layout: &crate::assets::Layout) -> Result<(), String> {
            self.record("prepare_tunnel");
            if self.fail_tunnel {
                // Simulates a failure after the Windows service was partially installed.
                Err("fake tunnel preparation failure".to_string())
            } else {
                Ok(())
            }
        }
        fn ensure_firewall(&self, _rules: &[(String, std::path::PathBuf)]) -> Result<(), String> {
            self.record("firewall");
            Ok(())
        }
        fn spawn_singbox(&self, _exe: &Path, _config: &Path) -> Result<Child, String> {
            self.record("spawn_singbox");
            if self.fail_singbox {
                Err("fake sing-box start failure".to_string())
            } else if self.exit_singbox_immediately {
                child_that_exits_after_spawn_delay()
            } else {
                fake_child(30)
            }
        }
        fn stop_tunnel(&self, _layout: &crate::assets::Layout) -> Result<(), String> {
            self.record("stop_tunnel");
            Ok(())
        }
    }

    #[test]
    fn start_orders_components_and_records_timings() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        let mut settings = crate::settings::default_settings();
        settings.tier = Tier { client: 3, server: 5 };
        save_settings(&layout, &settings).unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let engine = Engine::with_backend(layout.clone(), Arc::new(FakeBackend::new(calls.clone())))
            .unwrap();
        let report = engine.start(&Manifest::embedded().unwrap()).unwrap();
        assert_eq!(
            engine.applied_config(),
            Some(crate::settings::AppliedConfig {
                tier: Tier { client: 3, server: 5 },
                apps: crate::settings::default_settings().apps,
            })
        );
        let recorded = calls.lock().unwrap().clone();
        let pos = |prefix: &str| recorded.iter().position(|c| c.starts_with(prefix)).unwrap();
        assert!(pos("ensure_permissions") < pos("check_singbox"));
        assert!(pos("check_singbox") < pos("firewall"));
        assert!(pos("firewall") < pos("spawn_speederv2"));
        assert!(pos("spawn_speederv2") < pos("prepare_tunnel"));
        assert!(pos("prepare_tunnel") < pos("spawn_singbox"));
        let speed_call = recorded.iter().find(|c| c.starts_with("spawn_speederv2")).unwrap();
        assert!(speed_call.contains("-f 1:10"), "{speed_call}");
        assert!(speed_call.contains("203.0.113.10:33825"), "{speed_call}");
        assert!(speed_call.contains("--report 1"), "{speed_call}");
        assert!(speed_call.contains("--disable-color"), "{speed_call}");
        assert!(speed_call.contains("--disable-checksum"), "{speed_call}");
        let generated: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(layout.platform_dir.join("sing-box.json")).unwrap(),
        )
        .unwrap();
        let controller = generated["experimental"]["clash_api"]["external_controller"]
            .as_str()
            .unwrap();
        assert!(controller.starts_with("127.0.0.1:"), "{controller}");
        assert_eq!(
            engine.traffic_snapshot().unwrap().status,
            crate::traffic::TrafficStatus::Measuring
        );
        assert!(layout.platform_dir.join("sing-box.json").is_file());
        assert_eq!(report.tier, Tier { client: 3, server: 5 });
        assert_eq!(report.apps, 2);
        for stage in ["load", "permissions", "sing-box check", "firewall", "speederv2", "tunnel", "sing-box"] {
            assert!(report.stages.iter().any(|s| s.stage == stage), "missing stage {stage}: {:?}", report.stages);
        }
        assert!(report.stages.iter().all(|s| s.ok));
        let runtime: RuntimeState =
            serde_json::from_str(&fs::read_to_string(runtime_path(&layout)).unwrap()).unwrap();
        assert_eq!(runtime.schema, 1);
        assert_eq!(runtime.children.len(), 2);
        assert!(engine.is_running());
        engine.stop().unwrap();
        assert!(engine.traffic_snapshot().is_none());
        assert!(engine.applied_config().is_none());
        assert!(!engine.is_running());
        assert!(!runtime_path(&layout).exists());
    }

    #[test]
    fn applied_config_tracks_restart_and_clears_on_stop_or_failed_restart() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let engine =
            Engine::with_backend(layout.clone(), Arc::new(FakeBackend::new(calls))).unwrap();
        assert!(engine.restart(&Manifest::embedded().unwrap()).is_err());

        let mut first = crate::settings::default_settings();
        first.tier = Tier { client: 2, server: 3 };
        save_settings(&layout, &first).unwrap();
        engine.start(&Manifest::embedded().unwrap()).unwrap();

        let mut second = first.clone();
        second.tier = Tier { client: 4, server: 6 };
        second.apps.push(crate::settings::RoutedApp {
            name: "Dota 2".to_string(),
            match_kind: crate::settings::AppMatch::ProgramName,
            value: "dota2".to_string(),
        });
        save_settings(&layout, &second).unwrap();
        assert_eq!(engine.applied_config().unwrap().tier, first.tier);

        let report = engine.restart(&Manifest::embedded().unwrap()).unwrap();
        assert_eq!(report.tier, second.tier);
        assert_eq!(report.apps, second.apps.len());
        assert_eq!(
            engine.applied_config(),
            Some(crate::settings::AppliedConfig::from_settings(&second))
        );

        let saved_wg = fs::read(layout.wireguard_conf()).unwrap();
        fs::remove_file(layout.wireguard_conf()).unwrap();
        assert!(engine.restart(&Manifest::embedded().unwrap()).is_err());
        assert!(!engine.is_running());
        assert!(engine.applied_config().is_none());

        fs::write(layout.wireguard_conf(), saved_wg).unwrap();
        let report = engine.start(&Manifest::embedded().unwrap()).unwrap();
        assert_eq!(report.tier, second.tier);
        assert!(engine.is_running());
        assert_eq!(
            engine.applied_config(),
            Some(crate::settings::AppliedConfig::from_settings(&second))
        );
        engine.stop().unwrap();
    }

    fn spawned_speed_pid(calls: &Arc<Mutex<Vec<String>>>) -> u32 {
        let recorded = calls.lock().unwrap().clone();
        let speed_call = recorded
            .iter()
            .find(|call| call.starts_with("spawn_speederv2"))
            .unwrap();
        speed_call
            .rsplit_once("pid=")
            .and_then(|(_, pid)| pid.parse().ok())
            .unwrap()
    }

    #[test]
    fn permission_escalation_failure_prevents_start() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let engine = Engine::with_backend(
            layout.clone(),
            Arc::new(FakeBackend::failing_permissions(calls.clone())),
        )
        .unwrap();
        let err = engine.start(&Manifest::embedded().unwrap()).unwrap_err();
        assert!(err.contains("fake permission escalation failure"), "{err}");
        let recorded = calls.lock().unwrap().clone();
        assert!(recorded.iter().any(|call| call == "ensure_permissions"), "{recorded:?}");
        assert!(!recorded.iter().any(|call| call.starts_with("spawn_speederv2")), "{recorded:?}");
        assert!(!recorded.iter().any(|call| call == "spawn_singbox"), "{recorded:?}");
        assert!(!engine.is_running());
        assert!(!runtime_path(&layout).exists());
    }

    #[test]
    fn tunnel_prepare_failure_still_stops_partially_prepared_tunnel() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let engine = Engine::with_backend(
            layout.clone(),
            Arc::new(FakeBackend::failing_tunnel(calls.clone())),
        )
        .unwrap();
        let err = engine.start(&Manifest::embedded().unwrap()).unwrap_err();
        assert!(err.contains("fake tunnel preparation failure"), "{err}");
        let pid = spawned_speed_pid(&calls);
        assert!(platform::process_identity(pid).is_none(), "speederv2 pid {pid} left running");
        let recorded = calls.lock().unwrap().clone();
        assert!(
            recorded.iter().any(|call| call == "stop_tunnel"),
            "tunnel cleanup not called: {recorded:?}"
        );
        assert!(!runtime_path(&layout).exists());
    }

    #[test]
    fn stop_without_children_still_stops_tunnel() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let engine = Engine::with_backend(layout, Arc::new(FakeBackend::new(calls.clone()))).unwrap();
        engine.stop().unwrap();
        let recorded = calls.lock().unwrap().clone();
        assert!(recorded.iter().any(|call| call == "stop_tunnel"), "{recorded:?}");
    }

    #[test]
    fn exited_children_are_reconciled_so_gui_can_restart() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let engine = Engine::with_backend(layout.clone(), Arc::new(FakeBackend::new(calls.clone()))).unwrap();
        engine.start(&Manifest::embedded().unwrap()).unwrap();
        let runtime: RuntimeState =
            serde_json::from_str(&fs::read_to_string(runtime_path(&layout)).unwrap()).unwrap();
        for identity in &runtime.children {
            platform::terminate_process(identity).unwrap();
        }
        assert!(!engine.is_running());
        assert!(engine.applied_config().is_none());
        let recorded = calls.lock().unwrap().clone();
        assert!(
            recorded.iter().any(|call| call == "stop_tunnel"),
            "stale child reconciliation did not stop tunnel: {recorded:?}"
        );
        let report = engine.start(&Manifest::embedded().unwrap()).unwrap();
        assert_eq!(report.tier, Tier { client: 0, server: 1 });
        engine.stop().unwrap();
    }

    #[test]
    fn health_reports_late_child_exit_as_error() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let engine = Engine::with_backend(layout.clone(), Arc::new(FakeBackend::new(calls.clone()))).unwrap();
        engine.start(&Manifest::embedded().unwrap()).unwrap();
        let runtime: RuntimeState =
            serde_json::from_str(&fs::read_to_string(runtime_path(&layout)).unwrap()).unwrap();
        platform::terminate_process(&runtime.children[0]).unwrap();
        let err = engine.health().unwrap_err();
        assert!(err.contains("exited unexpectedly"), "{err}");
        assert!(!runtime_path(&layout).exists());
        assert!(!engine.is_running());
    }

    #[test]
    fn stop_external_supervisor_health_is_normal_stop() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let engine = Engine::with_backend(layout.clone(), Arc::new(FakeBackend::new(calls.clone()))).unwrap();
        engine.start(&Manifest::embedded().unwrap()).unwrap();
        stop_external(&layout).unwrap();
        assert_eq!(engine.health().unwrap(), false);
        assert!(!engine.is_running());
    }

    #[test]
    fn corrupt_runtime_state_does_not_block_status_or_stop() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        fs::write(runtime_path(&layout), "{not valid json").unwrap();
        assert!(status_external(&layout).unwrap().children_alive == 0);
        stop_external(&layout).unwrap();
        assert!(!runtime_path(&layout).exists());
    }

    #[test]
    fn start_failure_appends_guidance_notes() {
        let message = format_start_failure(
            "boom".to_string(),
            Path::new("/tmp/logs"),
            &["grant CAP_NET_ADMIN to /opt/sing-box".to_string()],
        );
        assert!(message.contains("boom"), "{message}");
        assert!(message.contains("logs: /tmp/logs"), "{message}");
        assert!(message.contains("Note: grant CAP_NET_ADMIN to /opt/sing-box"), "{message}");
    }

    #[test]
    fn start_failure_rolls_back_started_components() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let engine =
            Engine::with_backend(layout.clone(), Arc::new(FakeBackend::failing(calls.clone())))
                .unwrap();
        let err = engine.start(&Manifest::embedded().unwrap()).unwrap_err();
        assert!(err.contains("fake sing-box start failure"), "{err}");
        assert!(err.contains("logs"), "{err}");
        let recorded = calls.lock().unwrap().clone();
        assert!(recorded.iter().any(|c| c == "stop_tunnel"));
        assert!(!runtime_path(&layout).exists());
        assert!(!engine.is_running());
        assert!(engine.traffic_snapshot().is_none());
        assert!(engine.applied_config().is_none());
    }

    #[test]
    fn startup_exit_of_singbox_stops_already_started_speederv2() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let engine = Engine::with_backend(
            layout.clone(),
            Arc::new(FakeBackend::exiting_singbox(calls.clone())),
        )
        .unwrap();
        let err = engine.start(&Manifest::embedded().unwrap()).unwrap_err();
        assert!(err.contains("sing-box exited during startup"), "{err}");
        let recorded = calls.lock().unwrap().clone();
        let speed_call = recorded
            .iter()
            .find(|call| call.starts_with("spawn_speederv2"))
            .unwrap();
        let pid: u32 = speed_call
            .rsplit_once("pid=")
            .and_then(|(_, pid)| pid.parse().ok())
            .unwrap();
        assert!(platform::process_identity(pid).is_none(), "speederv2 pid {pid} was left running");
        assert!(recorded.iter().any(|c| c == "stop_tunnel"));
        assert!(!runtime_path(&layout).exists());
        assert!(!engine.is_running());
    }

    #[test]
    fn missing_optional_iperf3_does_not_block_engine_components() {
        use crate::manifest::{ArchiveKind, Component};
        use sha2::{Digest, Sha256};
        use std::collections::BTreeMap;

        let tmp = tempfile::TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        let sha_hex = |bytes: &[u8]| -> String {
            let mut hasher = Sha256::new();
            hasher.update(bytes);
            hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()
        };
        let mut manifest = Manifest {
            schema: 1,
            components: BTreeMap::new(),
        };
        for (name, file, required) in [
            ("sing-box", "sing-box", true),
            ("speederv2", "speederv2", true),
            ("iperf3", "iperf3", false),
        ] {
            let bytes = format!("fake-{file}").into_bytes();
            let comp = Component {
                version: "1.0".to_string(),
                urls: vec![],
                sha256: sha_hex(&bytes),
                archive: ArchiveKind::Raw,
                paths: vec![file.to_string()],
                required,
            };
            if name != "iperf3" {
                let archive = tmp.path().join(format!("{name}.bin"));
                fs::write(&archive, &bytes).unwrap();
                deps::install_from_archive(&layout, name, &comp, &archive, &mut |_| {}).unwrap();
            }
            manifest.components.insert(name.to_string(), comp);
        }
        assert!(SystemBackend.components(&layout, &manifest).is_ok());

        manifest.components.get_mut("iperf3").unwrap().required = true;
        let err = SystemBackend.components(&layout, &manifest).err().unwrap();
        assert!(err.contains("Dependencies are not installed"), "{err}");
    }

    #[test]
    fn lock_blocks_second_engine_and_cleans_stale_lock() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let engine = Engine::with_backend(layout.clone(), Arc::new(FakeBackend::new(calls.clone())))
            .unwrap();
        let err = Engine::with_backend(layout.clone(), Arc::new(FakeBackend::new(calls)))
            .err()
            .unwrap();
        assert!(err.contains("already running"), "{err}");
        drop(engine);
        assert!(!layout.config_dir.join("llg.lock").exists());

        fs::write(
            layout.config_dir.join("llg.lock"),
            serde_json::to_string(&ProcessIdentity {
                pid: 999999,
                name: "llg".to_string(),
                start_time: 1,
            })
            .unwrap(),
        )
        .unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let engine = Engine::with_backend(layout.clone(), Arc::new(FakeBackend::new(calls)))
            .unwrap();
        assert!(layout.config_dir.join("llg.lock").exists());
        drop(engine);
    }

    #[test]
    fn external_stop_stops_recorded_children_and_removes_runtime() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = test_layout(&tmp);
        let mut child = fake_child(30).unwrap();
        let identity = platform::process_identity(child.id()).unwrap();
        let runtime = RuntimeState {
            schema: 1,
            supervisor: ProcessIdentity {
                pid: 999999,
                name: "llg".to_string(),
                start_time: 1,
            },
            children: vec![identity.clone()],
            tunnel_service: None,
        };
        fs::write(runtime_path(&layout), serde_json::to_string(&runtime).unwrap()).unwrap();
        let status = status_external(&layout).unwrap();
        assert!(status.running);
        assert_eq!(status.children_alive, 1);
        stop_external(&layout).unwrap();
        let _ = child.wait();
        assert!(!platform::process_alive(&identity));
        assert!(!runtime_path(&layout).exists());
        assert!(!status_external(&layout).unwrap().running);
    }
}
