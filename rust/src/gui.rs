//! Cross-platform egui thin panel.

use crate::assets::Layout;
use crate::benchmark::{self, BenchmarkOptions, BenchmarkReport, Direction, Metric};
use crate::deps;
use crate::diagnostics;
use crate::engine::{Engine, EngineStatus, StageTiming};
use crate::logging;
use crate::manifest::{self, Manifest};
use crate::ops;
use crate::platform;
use crate::presets;
use crate::settings::{self, AppliedConfig, AppMatch, RoutedApp, Settings, Tier};
use crate::traffic::{TrafficSnapshot, TrafficStatus};
use crate::update;
use crate::wgconfig::WgConfig;
use eframe::egui;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

#[cfg(target_os = "windows")]
pub fn require_display(_display: Option<&str>, _wayland: Option<&str>) -> Result<(), String> {
    Ok(())
}

#[cfg(not(target_os = "windows"))]
pub fn require_display(display: Option<&str>, wayland: Option<&str>) -> Result<(), String> {
    let has_display = display.map(|value| !value.trim().is_empty()).unwrap_or(false);
    let has_wayland = wayland.map(|value| !value.trim().is_empty()).unwrap_or(false);
    if has_display || has_wayland {
        Ok(())
    } else {
        Err(
            "No graphical session detected. Use `llg setup` then `llg run` in a terminal, or run the LLG app from your desktop."
                .to_string(),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Config,
    Applications,
    Traffic,
    Benchmarks,
    About,
}

fn tab_items() -> [(Tab, &'static str); 5] {
    [
        (Tab::Config, "Config"),
        (Tab::Applications, "Applications"),
        (Tab::Traffic, "Traffic"),
        (Tab::Benchmarks, "Benchmarks"),
        (Tab::About, "About"),
    ]
}

fn app_display_name() -> String {
    format!("LossLessGaming v{}", crate::VERSION)
}

fn about_lines() -> Vec<String> {
    vec![
        format!("LossLessGaming (LLG) v{}", crate::VERSION),
        format!("Platform: {} / {}", env::consts::OS, env::consts::ARCH),
        "Routes selected games and apps through your WireGuard + UDPspeeder tunnel."
            .to_string(),
        "License: AGPL-3.0-or-later or commercial license.".to_string(),
        "Runtime components: sing-box, UDPspeeder (speederv2), and WireGuard for Windows."
            .to_string(),
        "Third-party notices and license texts are included in the release archive.".to_string(),
    ]
}

fn about_links() -> [(&'static str, &'static str); 2] {
    [
        ("Project", "https://github.com/Snake-Host/llg"),
        ("Releases", "https://github.com/Snake-Host/llg/releases"),
    ]
}

#[derive(Clone, Debug)]
pub enum Action {
    InstallMissing,
    UpdateDependencies,
    InstallLlgUpdate(update::UpdateInfo),
    StartEngine,
    StopEngine,
    RestartEngine,
    RevertConfig,
    ImportConfig(PathBuf),
    ResetToDefaults,
    AddApp {
        name: String,
        kind: AppMatch,
        value: String,
    },
    AddPreset {
        id: String,
    },
    RemoveApp {
        index: usize,
    },
    SetTier(Tier),
    ExportDiagnostics(Option<PathBuf>),
    RunBenchmark {
        duration_secs: u32,
        udp_rate_mbps: f64,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum UiEvent {
    Install(deps::InstallEvent),
    BenchmarkProgress(String),
    Finished(ActionOutcome),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum ActionOutcome {
    DepsInstalled,
    DepsUpdated {
        changed: Vec<String>,
        skipped: Vec<String>,
    },
    LlgUpdated,
    EngineStarted(Vec<StageTiming>),
    EngineStopped,
    EngineRestarted(Vec<StageTiming>),
    ConfigReverted,
    ConfigImported,
    ResetDone,
    AppAdded,
    PresetAdded {
        name: String,
        added: usize,
        skipped: usize,
    },
    AppRemoved,
    TierSet(Tier),
    DiagnosticsExported(PathBuf),
    BenchmarkDone(Box<BenchmarkReport>),
}

fn deps_ready_from_rows(rows: &[DepRow]) -> bool {
    !rows.is_empty() && rows.iter().filter(|dep| dep.required).all(|dep| dep.ready)
}

fn ensure_not_running(engine: &Engine) -> Result<(), String> {
    if engine.is_running() {
        Err("LLG is running. Stop LLG before changing settings.".to_string())
    } else {
        Ok(())
    }
}

fn revert_settings_to_applied(layout: &Layout, applied: &AppliedConfig) -> Result<(), String> {
    let mut current = settings::load_settings(layout)?;
    applied.apply_to(&mut current);
    settings::save_settings(layout, &current)
}

fn config_drifted(
    running: bool,
    applied: Option<&AppliedConfig>,
    current: &Settings,
) -> bool {
    running && applied.map(|applied| !applied.matches(current)).unwrap_or(false)
}

fn validate_benchmark_start(
    running: bool,
    has_config: bool,
    iperf3_ready: bool,
    options: &BenchmarkOptions,
) -> Result<(), String> {
    options.validate()?;
    if !running {
        return Err("LLG is not running. Start LLG to benchmark through the tunnel.".to_string());
    }
    if !has_config {
        return Err("Import a WireGuard config before running a benchmark.".to_string());
    }
    if !iperf3_ready {
        return Err("iperf3 is not installed. Set up benchmark support first.".to_string());
    }
    Ok(())
}

fn benchmark_run_enabled(
    busy: bool,
    running: bool,
    has_config: bool,
    iperf3_ready: bool,
    drifted: bool,
) -> bool {
    !busy && running && has_config && iperf3_ready && !drifted
}

fn effective_benchmark_tier(
    running: bool,
    applied: Option<&AppliedConfig>,
    settings: &Settings,
) -> Tier {
    if running {
        applied.map(|config| config.tier).unwrap_or(settings.tier)
    } else {
        settings.tier
    }
}

fn format_benchmark_mbps(value: f64) -> String {
    if value >= 10.0 {
        format!("{value:.1}")
    } else {
        format!("{value:.2}")
    }
}

fn benchmark_cap_summary(tier: &Tier, udp_ceiling_mbps: f64) -> String {
    let tcp_upload = benchmark::payload_cap_mbps(tier, Direction::Upload);
    let tcp_download = benchmark::payload_cap_mbps(tier, Direction::Download);
    let udp_upload = benchmark::udp_rate_mbps(None, udp_ceiling_mbps, tier, Direction::Upload);
    let udp_download = benchmark::udp_rate_mbps(None, udp_ceiling_mbps, tier, Direction::Download);
    format!(
        "TCP caps: {} Mbps upload / {} Mbps download; UDP max: {} Mbps upload / {} Mbps download.",
        format_benchmark_mbps(tcp_upload),
        format_benchmark_mbps(tcp_download),
        format_benchmark_mbps(udp_upload),
        format_benchmark_mbps(udp_download),
    )
}

fn format_benchmark_cell(metric: Metric, result: &Result<f64, String>) -> String {
    match result {
        Ok(value) => match metric {
            Metric::UploadTcp | Metric::DownloadTcp => {
                format!("{} Mbps*", format_benchmark_mbps(*value))
            }
            Metric::UploadLoss | Metric::DownloadLoss => format!("{value:.2}%"),
            Metric::UploadJitter | Metric::DownloadJitter => format!("{value:.1} ms"),
        },
        Err(_) => "—".to_string(),
    }
}

fn format_benchmark_udp_pair(report: &BenchmarkReport, upload: bool) -> String {
    let (loss_metric, jitter_metric) = if upload {
        (Metric::UploadLoss, Metric::UploadJitter)
    } else {
        (Metric::DownloadLoss, Metric::DownloadJitter)
    };
    match (
        report.metrics.get(&loss_metric),
        report.metrics.get(&jitter_metric),
    ) {
        (Some(Ok(loss)), Some(Ok(jitter))) => format!("{loss:.2}% / {jitter:.1} ms"),
        _ => "—".to_string(),
    }
}

fn benchmark_ladder_cells(report: &BenchmarkReport) -> (String, String, String, String, String) {
    let upload_tcp = report
        .metrics
        .get(&Metric::UploadTcp)
        .map(|result| format_benchmark_cell(Metric::UploadTcp, result))
        .unwrap_or_else(|| "—".to_string());
    let download_tcp = report
        .metrics
        .get(&Metric::DownloadTcp)
        .map(|result| format_benchmark_cell(Metric::DownloadTcp, result))
        .unwrap_or_else(|| "—".to_string());
    (
        format!("C{}-S{}", report.tier.client, report.tier.server),
        upload_tcp,
        download_tcp,
        format_benchmark_udp_pair(report, true),
        format_benchmark_udp_pair(report, false),
    )
}

fn benchmark_report_message(report: &BenchmarkReport) -> String {
    format!(
        "Benchmark complete for C{}-S{}.",
        report.tier.client, report.tier.server
    )
}

fn upsert_benchmark_report(history: &mut Vec<BenchmarkReport>, report: BenchmarkReport) {
    if let Some(existing) = history.iter_mut().find(|row| row.tier == report.tier) {
        *existing = report;
    } else {
        history.push(report);
    }
    history.sort_by_key(|row| (row.tier.client, row.tier.server));
}

pub(crate) fn run_action_inner(
    action: Action,
    layout: &Layout,
    manifest: &Manifest,
    engine: &Arc<Engine>,
    emit: &mut dyn FnMut(UiEvent),
) -> Result<ActionOutcome, String> {
    run_action_inner_with_cancel(
        action,
        layout,
        manifest,
        engine,
        &AtomicBool::new(false),
        emit,
    )
}

fn run_action_inner_with_cancel(
    action: Action,
    layout: &Layout,
    manifest: &Manifest,
    engine: &Arc<Engine>,
    cancel: &AtomicBool,
    emit: &mut dyn FnMut(UiEvent),
) -> Result<ActionOutcome, String> {
    match action {
        Action::InstallMissing => {
            ops::ensure_deps_installed(layout, manifest, &mut |event| {
                emit(UiEvent::Install(event))
            })?;
            Ok(ActionOutcome::DepsInstalled)
        }
        Action::UpdateDependencies => {
            let remote = Manifest::fetch(manifest::REMOTE_MANIFEST_URL).map_err(|err| {
                format!("Could not check for dependency updates: {err}. Installed components are unchanged.")
            })?;
            let (compatible, skipped) =
                manifest::compatible_remote_manifest_with_skipped(manifest, &remote);
            for item in &skipped {
                logging::log_component_line(
                    layout,
                    "llg",
                    &format!("ignored dependency update: {item}"),
                );
            }
            if compatible.components.is_empty() {
                return Ok(ActionOutcome::DepsUpdated {
                    changed: Vec::new(),
                    skipped,
                });
            }
            let changed = ops::update_dependencies(layout, &compatible, &mut |event| {
                emit(UiEvent::Install(event))
            })?;
            Ok(ActionOutcome::DepsUpdated { changed, skipped })
        }
        Action::InstallLlgUpdate(info) => {
            let current_exe = env::current_exe()
                .map_err(|err| format!("cannot locate current executable: {err}"))?;
            let prepared = update::prepare_update(&info, &current_exe)?;
            let was_running = engine.is_running();
            if was_running {
                if let Err(err) = engine.stop() {
                    update::discard_prepared(&prepared);
                    return Err(err);
                }
            }
            match update::install_prepared(prepared, &current_exe) {
                Ok(()) => Ok(ActionOutcome::LlgUpdated),
                Err(err) => {
                    if was_running {
                        if let Err(restart_err) = engine.start(manifest) {
                            return Err(format!(
                                "{err} (also failed to restart LLG: {restart_err})"
                            ));
                        }
                    }
                    Err(err)
                }
            }
        }
        Action::StartEngine => {
            if engine.is_running() {
                return Err("LLG is already running.".to_string());
            }
            let report = engine.start(manifest)?;
            Ok(ActionOutcome::EngineStarted(report.stages))
        }
        Action::StopEngine => {
            engine.stop()?;
            Ok(ActionOutcome::EngineStopped)
        }
        Action::RestartEngine => {
            let report = engine.restart(manifest)?;
            Ok(ActionOutcome::EngineRestarted(report.stages))
        }
        Action::RevertConfig => {
            let applied = engine
                .applied_config()
                .ok_or_else(|| "LLG is not running.".to_string())?;
            revert_settings_to_applied(layout, &applied)?;
            Ok(ActionOutcome::ConfigReverted)
        }
        Action::ImportConfig(path) => {
            ensure_not_running(engine)?;
            ops::import_wireguard_config(layout, &path)?;
            Ok(ActionOutcome::ConfigImported)
        }
        Action::ResetToDefaults => {
            ops::reset_settings(layout)?;
            Ok(ActionOutcome::ResetDone)
        }
        Action::AddApp { name, kind, value } => {
            let mut current = settings::load_settings(layout)?;
            let name = name.trim().to_string();
            let value = value.trim().to_string();
            if name.is_empty() || value.is_empty() {
                return Err("application name and match value cannot be empty".to_string());
            }
            if current
                .apps
                .iter()
                .any(|app| app.match_kind == kind && app.value == value)
            {
                return Err("That application is already routed.".to_string());
            }
            current.apps.push(RoutedApp {
                name,
                match_kind: kind,
                value,
            });
            settings::save_settings(layout, &current)?;
            Ok(ActionOutcome::AppAdded)
        }
        Action::AddPreset { id } => {
            let preset = presets::builtin_catalog()
                .find(&id)
                .ok_or_else(|| format!("unknown preset '{id}'"))?;
            let mut current = settings::load_settings(layout)?;
            let result = presets::merge_preset(&mut current, preset);
            if result.added > 0 {
                settings::save_settings(layout, &current)?;
            }
            Ok(ActionOutcome::PresetAdded {
                name: preset.name.clone(),
                added: result.added,
                skipped: result.skipped,
            })
        }
        Action::RemoveApp { index } => {
            let mut current = settings::load_settings(layout)?;
            if index >= current.apps.len() {
                return Err("application is no longer in the list".to_string());
            }
            current.apps.remove(index);
            settings::save_settings(layout, &current)?;
            Ok(ActionOutcome::AppRemoved)
        }
        Action::SetTier(tier) => {
            tier.validate()?;
            let mut current = settings::load_settings(layout)?;
            current.tier = tier;
            settings::save_settings(layout, &current)?;
            Ok(ActionOutcome::TierSet(tier))
        }
        Action::ExportDiagnostics(destination) => {
            let current = settings::load_settings(layout)?;
            let path =
                diagnostics::export_diagnostics(layout, manifest, &current, destination.as_deref())?;
            Ok(ActionOutcome::DiagnosticsExported(path))
        }
        Action::RunBenchmark {
            duration_secs,
            udp_rate_mbps,
        } => {
            let options = BenchmarkOptions {
                duration_secs,
                udp_rate_mbps,
            };
            let iperf3_ready = manifest
                .components
                .get("iperf3")
                .map(|component| deps::is_ready(layout, "iperf3", component))
                .unwrap_or(false);
            validate_benchmark_start(
                engine.is_running(),
                ops::config_summary(layout).is_some(),
                iperf3_ready,
                &options,
            )?;
            let tier = engine
                .applied_config()
                .map(|applied| applied.tier)
                .or_else(|| settings::load_settings(layout).ok().map(|settings| settings.tier))
                .ok_or_else(|| "Could not read the active routing tier.".to_string())?;
            let report = benchmark::run_comparison(
                layout,
                manifest,
                tier,
                &options,
                cancel,
                &mut |progress| emit(UiEvent::BenchmarkProgress(progress)),
            )?;
            Ok(ActionOutcome::BenchmarkDone(Box::new(report)))
        }
    }
}

#[derive(Clone)]
struct DepRow {
    name: String,
    installed: Option<String>,
    target: String,
    ready: bool,
    required: bool,
}

enum WorkerMessage {
    Progress(String),
    Finished(ActionOutcome),
    Failed(String),
}

struct LlgApp {
    layout: Layout,
    manifest: Manifest,
    engine: Arc<Engine>,
    deps: Vec<DepRow>,
    config: Option<WgConfig>,
    settings: Settings,
    engine_status: EngineStatus,
    applied_config: Option<AppliedConfig>,
    vps_addr: Option<String>,
    prereq_notes: Vec<String>,
    suggested_config: Option<PathBuf>,
    add_dialog_open: bool,
    preset_dialog_open: bool,
    process_list: Vec<platform::RunningProcess>,
    process_search: String,
    selected_process: Option<usize>,
    browsed_path: Option<PathBuf>,
    match_kind: AppMatch,
    busy: bool,
    message: Option<String>,
    error: Option<String>,
    progress: Option<String>,
    pending_reset_confirmation: bool,
    last_state_check: Option<Instant>,
    state_rx: Option<mpsc::Receiver<EngineStatus>>,
    worker_rx: Option<mpsc::Receiver<WorkerMessage>>,
    worker_cancel: Option<Arc<AtomicBool>>,
    benchmark_thread: Option<thread::JoinHandle<()>>,
    active_tab: Tab,
    benchmark_duration_secs: u32,
    benchmark_udp_rate: String,
    benchmark_history: Vec<BenchmarkReport>,
    traffic: Option<TrafficSnapshot>,
    last_traffic_check: Option<Instant>,
    available_update: Option<update::UpdateInfo>,
    update_prompt_dismissed: bool,
    update_check_started: bool,
    update_check_rx: Option<mpsc::Receiver<Result<Option<update::UpdateInfo>, String>>>,
    manual_update_check: bool,
    close_after_update: bool,
    about_status: Option<String>,
}

impl LlgApp {
    fn new(layout: Layout, manifest: Manifest, engine: Arc<Engine>) -> Self {
        if let Ok(current_exe) = env::current_exe() {
            update::cleanup_update_artifacts(&current_exe);
        }
        let sidecar = crate::sidecar_wg_config().ok().filter(|path| path.is_file());
        let suggested_config = if layout.wireguard_conf().is_file() {
            None
        } else {
            sidecar.filter(|path| path.is_file())
        };
        let mut app = Self {
            layout,
            manifest,
            engine,
            deps: Vec::new(),
            config: None,
            settings: settings::default_settings(),
            engine_status: EngineStatus {
                running: false,
                supervisor_alive: true,
                children_alive: 0,
                tunnel_present: false,
            },
            applied_config: None,
            vps_addr: None,
            prereq_notes: Vec::new(),
            suggested_config,
            add_dialog_open: false,
            preset_dialog_open: false,
            process_list: Vec::new(),
            process_search: String::new(),
            selected_process: None,
            browsed_path: None,
            match_kind: AppMatch::ProgramName,
            busy: false,
            message: None,
            error: None,
            progress: None,
            pending_reset_confirmation: false,
            last_state_check: None,
            state_rx: None,
            worker_rx: None,
            worker_cancel: None,
            benchmark_thread: None,
            active_tab: Tab::Config,
            benchmark_duration_secs: benchmark::DEFAULT_DURATION_SECS,
            benchmark_udp_rate: format!("{:.0}", benchmark::DEFAULT_UDP_RATE_MBPS),
            benchmark_history: Vec::new(),
            traffic: None,
            last_traffic_check: None,
            available_update: None,
            update_prompt_dismissed: false,
            update_check_started: false,
            update_check_rx: None,
            manual_update_check: false,
            close_after_update: false,
            about_status: None,
        };
        app.refresh();
        app
    }

    fn refresh(&mut self) {
        let mut rows = Vec::new();
        for (name, component) in &self.manifest.components {
            rows.push(DepRow {
                name: name.clone(),
                installed: deps::installed_version(&self.layout, name),
                target: component.version.clone(),
                ready: deps::is_ready(&self.layout, name, component),
                required: component.required,
            });
        }
        self.deps = rows;
        self.config = ops::config_summary(&self.layout);
        self.vps_addr = self.config.as_ref().map(|wg| wg.resolve_vps_addr());
        if self.config.is_some() {
            self.suggested_config = None;
        }
        match settings::load_settings(&self.layout) {
            Ok(settings) => self.settings = settings,
            Err(err) => self.error = Some(err),
        }
        let was_running = self.engine_status.running;
        self.engine_status = self.engine.status();
        self.applied_config = if self.engine_status.running {
            self.engine.applied_config()
        } else {
            None
        };
        if was_running != self.engine_status.running {
            self.traffic = None;
            self.last_traffic_check = None;
        }
        self.prereq_notes = platform::prerequisite_guidance(&self.layout);
    }

    fn can_edit_routing(&self) -> bool {
        !self.busy
    }

    fn apply_engine_status(&mut self, status: EngineStatus) {
        let was_running = self.engine_status.running;
        let is_running = status.running;
        self.engine_status = status;
        self.applied_config = if self.engine_status.running {
            self.engine.applied_config()
        } else {
            None
        };
        if was_running != is_running {
            self.traffic = None;
            self.last_traffic_check = None;
        }
        if was_running && !is_running {
            self.refresh();
        }
    }

    fn poll_traffic(&mut self) {
        if !self.engine_status.running {
            self.traffic = None;
            self.last_traffic_check = None;
            return;
        }
        let now = Instant::now();
        if !should_poll_traffic(self.last_traffic_check, now) {
            return;
        }
        self.last_traffic_check = Some(now);
        self.traffic = self.engine.traffic_snapshot();
    }

    fn poll_engine_state(&mut self, ctx: &egui::Context) {
        if self.state_rx.is_none() {
            if self.busy {
                return;
            }
            let now = Instant::now();
            if !should_poll_engine(self.last_state_check, now) {
                return;
            }
            self.last_state_check = Some(now);
            let (tx, rx) = mpsc::channel::<EngineStatus>();
            let engine = self.engine.clone();
            let ctx = ctx.clone();
            thread::spawn(move || {
                let _ = tx.send(engine.status());
                ctx.request_repaint();
            });
            self.state_rx = Some(rx);
        }
        let received = match self.state_rx.as_ref() {
            Some(rx) => match rx.try_recv() {
                Ok(status) => Some(Ok(status)),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => Some(Err(())),
            },
            None => None,
        };
        match received {
            Some(Ok(status)) => {
                self.state_rx = None;
                self.apply_engine_status(status);
            }
            Some(Err(())) => self.state_rx = None,
            None => {}
        }
    }

    fn refresh_process_list(&mut self) {
        match platform::running_processes() {
            Ok(processes) => self.process_list = processes,
            Err(err) => {
                self.process_list.clear();
                self.error = Some(format!("Could not list running processes: {err}"));
            }
        }
    }

    fn candidate_already_routed(&self, kind: AppMatch, value: &str) -> bool {
        self.settings
            .apps
            .iter()
            .any(|app| app.match_kind == kind && app.value == value)
    }

    fn deps_ready(&self) -> bool {
        deps_ready_from_rows(&self.deps)
    }

    fn start_worker(&mut self, action: Action, ctx: &egui::Context) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.message = None;
        self.error = None;
        self.progress = None;
        let (tx, rx) = mpsc::channel::<WorkerMessage>();
        let cancel = Arc::new(AtomicBool::new(false));
        self.worker_cancel = Some(cancel.clone());
        let is_benchmark = matches!(&action, Action::RunBenchmark { .. });
        let layout = self.layout.clone();
        let manifest = self.manifest.clone();
        let engine = self.engine.clone();
        let ctx_worker = ctx.clone();
        let handle = thread::spawn(move || {
            let progress_tx = tx.clone();
            let progress_ctx = ctx_worker.clone();
            let mut emit = move |event: UiEvent| {
                let progress = match event {
                    UiEvent::Install(install) => Some(describe_install_event(&install)),
                    UiEvent::BenchmarkProgress(message) => Some(message),
                    _ => None,
                };
                if let Some(message) = progress {
                    let _ = progress_tx.send(WorkerMessage::Progress(message));
                    progress_ctx.request_repaint();
                }
            };
            match run_action_inner_with_cancel(
                action,
                &layout,
                &manifest,
                &engine,
                &cancel,
                &mut emit,
            ) {
                Ok(outcome) => {
                    let _ = tx.send(WorkerMessage::Finished(outcome));
                }
                Err(err) => {
                    let _ = tx.send(WorkerMessage::Failed(err));
                }
            }
            ctx_worker.request_repaint();
        });
        if is_benchmark {
            self.benchmark_thread = Some(handle);
        }
        self.worker_rx = Some(rx);
    }

    fn reap_benchmark_worker(&mut self) {
        if let Some(handle) = self.benchmark_thread.take() {
            let _ = handle.join();
        }
    }

    fn poll_worker(&mut self) {
        let (messages, disconnected) = match self.worker_rx.as_ref() {
            Some(rx) => {
                let mut messages = Vec::new();
                let mut disconnected = false;
                loop {
                    match rx.try_recv() {
                        Ok(message) => messages.push(message),
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            disconnected = true;
                            break;
                        }
                    }
                }
                (messages, disconnected)
            }
            None => (Vec::new(), false),
        };
        for message in messages {
            match message {
                WorkerMessage::Progress(progress) => self.progress = Some(progress),
                WorkerMessage::Finished(outcome) => self.finish_outcome(outcome),
                WorkerMessage::Failed(err) => {
                    self.busy = false;
                    self.worker_rx = None;
                    self.worker_cancel = None;
                    self.progress = None;
                    self.reap_benchmark_worker();
                    self.error = Some(err);
                    self.refresh();
                }
            }
        }
        if disconnected && self.busy {
            self.busy = false;
            self.worker_rx = None;
            self.worker_cancel = None;
            self.progress = None;
            self.reap_benchmark_worker();
            self.error = Some("Background operation stopped unexpectedly.".to_string());
        } else if disconnected {
            self.worker_rx = None;
            self.worker_cancel = None;
            self.reap_benchmark_worker();
        }
    }

    fn start_update_check(&mut self, ctx: &egui::Context, manual: bool) {
        if self.update_check_rx.is_some() {
            self.manual_update_check |= manual;
            return;
        }
        self.manual_update_check = manual;
        if manual {
            self.about_status = None;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let result = update::check_for_update(crate::VERSION);
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        self.update_check_rx = Some(rx);
    }

    fn poll_update_check(&mut self) {
        let received = match self.update_check_rx.as_ref() {
            Some(rx) => match rx.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("update check stopped unexpectedly".to_string()))
                }
            },
            None => None,
        };
        let Some(result) = received else {
            return;
        };
        self.update_check_rx = None;
        let manual = self.manual_update_check;
        self.manual_update_check = false;
        match result {
            Ok(Some(info)) => {
                self.available_update = Some(info);
                self.update_prompt_dismissed = false;
                if manual {
                    self.about_status = None;
                }
            }
            Ok(None) => {
                if manual {
                    self.about_status = Some("LLG is up to date.".to_string());
                }
            }
            Err(err) => {
                if manual {
                    self.error = Some(format!("Could not check for LLG updates: {err}"));
                } else {
                    let safe = logging::redact_text(
                        &format!("LLG update check failed: {err}"),
                        &[],
                        &self.layout,
                    );
                    tracing::warn!(error = %safe, "LLG update check failed");
                }
            }
        }
    }

    fn finish_outcome(&mut self, outcome: ActionOutcome) {
        self.busy = false;
        self.worker_rx = None;
        self.worker_cancel = None;
        self.progress = None;
        self.reap_benchmark_worker();
        if matches!(outcome, ActionOutcome::LlgUpdated) {
            self.close_after_update = true;
        }
        if let ActionOutcome::BenchmarkDone(report) = &outcome {
            upsert_benchmark_report(&mut self.benchmark_history, (**report).clone());
        }
        self.message = Some(match outcome {
            ActionOutcome::DepsInstalled => "Dependencies installed.".to_string(),
            ActionOutcome::DepsUpdated { changed, skipped }
                if changed.is_empty() && !skipped.is_empty() =>
            {
                format!(
                    "No compatible dependency updates available (ignored: {}).",
                    skipped.join(", ")
                )
            }
            ActionOutcome::DepsUpdated { changed, .. } if changed.is_empty() => {
                "Everything is up to date.".to_string()
            }
            ActionOutcome::DepsUpdated { changed, .. } => {
                format!("Updated: {}.", changed.join(", "))
            }
            ActionOutcome::LlgUpdated => "LLG updated. Restarting...".to_string(),
            ActionOutcome::EngineStarted(stages) => format!(
                "LLG started in {} ms.",
                stages.iter().map(|s| s.duration_ms).sum::<u64>()
            ),
            ActionOutcome::EngineStopped => "LLG stopped.".to_string(),
            ActionOutcome::EngineRestarted(stages) => format!(
                "LLG restarted in {} ms.",
                stages.iter().map(|s| s.duration_ms).sum::<u64>()
            ),
            ActionOutcome::ConfigReverted => {
                "Changes reverted to the running configuration.".to_string()
            }
            ActionOutcome::ConfigImported => "WireGuard config imported.".to_string(),
            ActionOutcome::ResetDone => {
                "Defaults restored. Your WireGuard config was kept.".to_string()
            }
            ActionOutcome::AppAdded => "Application added.".to_string(),
            ActionOutcome::PresetAdded { name, added, skipped } => {
                preset_added_message(&name, added, skipped)
            }
            ActionOutcome::AppRemoved => "Application removed.".to_string(),
            ActionOutcome::TierSet(tier) => format!(
                "Tier set to C{}-S{}. Start LLG will use it.",
                tier.client, tier.server
            ),
            ActionOutcome::DiagnosticsExported(path) => {
                format!("Diagnostics exported to {}", path.display())
            }
            ActionOutcome::BenchmarkDone(report) => benchmark_report_message(&report),
        });
        self.refresh();
    }
}

fn describe_install_event(event: &deps::InstallEvent) -> String {
    match event {
        deps::InstallEvent::Started { component } => format!("Installing {component}..."),
        deps::InstallEvent::Downloading {
            component,
            downloaded,
            total,
        } => match total {
            Some(total) if *total > 0 => format!(
                "{component}: {}%",
                downloaded.saturating_mul(100) / total
            ),
            _ => format!("{component}: downloading..."),
        },
        deps::InstallEvent::Verifying { component } => {
            format!("{component}: verifying checksum...")
        }
        deps::InstallEvent::Installing { component } => {
            format!("{component}: installing...")
        }
        deps::InstallEvent::Extracting { component } => {
            format!("{component}: extracting...")
        }
        deps::InstallEvent::Done { component } => format!("{component}: ready"),
    }
}

fn tier_fec_label(index: u8) -> &'static str {
    const LABELS: [&str; 8] = ["1:0", "1:1", "1:4", "1:9", "1:19", "1:49", "1:99", "1:199"];
    LABELS.get(index as usize).copied().unwrap_or("1:0")
}

fn server_tier_label(server: u8) -> String {
    format!("S{server}")
}

fn filter_processes<'a>(
    processes: &'a [platform::RunningProcess],
    query: &str,
) -> Vec<&'a platform::RunningProcess> {
    let query = query.trim().to_ascii_lowercase();
    processes
        .iter()
        .filter(|process| {
            query.is_empty()
                || process.name.to_ascii_lowercase().contains(&query)
                || process.path.to_ascii_lowercase().contains(&query)
        })
        .collect()
}

fn build_add_candidate(
    processes: &[platform::RunningProcess],
    selected_process: Option<usize>,
    browsed_path: Option<&Path>,
    match_kind: AppMatch,
) -> Option<(String, String)> {
    if let Some(index) = selected_process {
        let process = processes.get(index)?;
        let value = match match_kind {
            AppMatch::ProgramName => process.name.clone(),
            AppMatch::ExactPath => process.path.clone(),
        };
        if process.name.trim().is_empty() || value.trim().is_empty() {
            None
        } else {
            Some((process.name.clone(), value))
        }
    } else if let Some(path) = browsed_path {
        let name = platform::app_name_from_path(path)?;
        let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        #[cfg(target_os = "windows")]
        let canonical = PathBuf::from(platform::strip_windows_verbatim_prefix(
            &canonical.to_string_lossy(),
        ));
        let value = match match_kind {
            AppMatch::ProgramName => name.clone(),
            AppMatch::ExactPath => canonical.to_string_lossy().to_string(),
        };
        if value.trim().is_empty() {
            None
        } else {
            Some((name, value))
        }
    } else {
        None
    }
}

const ENGINE_POLL_INTERVAL: Duration = Duration::from_millis(750);
const TRAFFIC_POLL_INTERVAL: Duration = Duration::from_secs(1);

fn start_engine_enabled(busy: bool, deps_ready: bool, running: bool) -> bool {
    !busy && deps_ready && !running
}

fn stop_engine_enabled(busy: bool, running: bool) -> bool {
    !busy && running
}

fn import_config_enabled(busy: bool, running: bool) -> bool {
    !busy && !running
}

fn restart_engine_enabled(busy: bool, deps_ready: bool, running: bool, drifted: bool) -> bool {
    !busy && deps_ready && running && drifted
}

fn revert_changes_enabled(busy: bool, running: bool, drifted: bool) -> bool {
    !busy && running && drifted
}

fn should_poll_engine(last: Option<Instant>, now: Instant) -> bool {
    last.map(|checked| now.duration_since(checked) >= ENGINE_POLL_INTERVAL)
        .unwrap_or(true)
}

fn should_poll_traffic(last: Option<Instant>, now: Instant) -> bool {
    last.map(|checked| now.duration_since(checked) >= TRAFFIC_POLL_INTERVAL)
        .unwrap_or(true)
}

fn format_rate(bytes_per_second: f64) -> String {
    if !bytes_per_second.is_finite() || bytes_per_second < 0.0 {
        return "0 bit/s".to_string();
    }
    let bits_per_second = bytes_per_second * 8.0;
    if bits_per_second < 1000.0 {
        format!("{} bit/s", bits_per_second as u64)
    } else if bits_per_second < 1_000_000.0 {
        format!("{:.1} kbit/s", bits_per_second / 1000.0)
    } else {
        format!("{:.2} Mbit/s", bits_per_second / 1_000_000.0)
    }
}

fn format_optional_rate(rate: Option<f64>) -> String {
    match rate {
        Some(value) => format_rate(value),
        None => "—".to_string(),
    }
}

fn remap_process_selection(
    processes: &[platform::RunningProcess],
    previous: Option<&platform::RunningProcess>,
) -> Option<usize> {
    previous.and_then(|target| processes.iter().position(|process| process == target))
}

fn preset_added_message(name: &str, added: usize, skipped: usize) -> String {
    let noun = if added == 1 { "component" } else { "components" };
    format!("Added {added} {noun} for {name} ({skipped} already routed).")
}

fn preset_status_text(merge: presets::PresetMerge) -> String {
    if merge.added == 0 {
        "All components already routed.".to_string()
    } else {
        format!("{} new, {} already routed", merge.added, merge.skipped)
    }
}

fn preset_add_enabled(can_edit: bool, busy: bool, merge: presets::PresetMerge) -> bool {
    can_edit && !busy && merge.added > 0
}

fn config_hint(has_config: bool) -> Option<&'static str> {
    if has_config {
        None
    } else {
        Some("Import a WireGuard config first.")
    }
}

fn should_show_update_prompt(available: Option<&update::UpdateInfo>, dismissed: bool) -> bool {
    available.is_some() && !dismissed
}

impl Drop for LlgApp {
    fn drop(&mut self) {
        if let Some(cancel) = &self.worker_cancel {
            cancel.store(true, Ordering::Relaxed);
        }
        self.reap_benchmark_worker();
        let _ = self.engine.stop();
    }
}

impl eframe::App for LlgApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_worker();
        self.poll_update_check();
        if !self.update_check_started {
            self.update_check_started = true;
            self.start_update_check(&ctx, false);
        }
        self.poll_engine_state(&ctx);
        self.poll_traffic();
        self.show_engine_footer(ui, &ctx);
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading(app_display_name());
            ui.label("Route selected games through your WireGuard + UDPspeeder tunnel.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                for (tab, label) in tab_items() {
                    ui.selectable_value(&mut self.active_tab, tab, label);
                }
            });
            ui.add_space(8.0);
            egui::ScrollArea::vertical().show(ui, |ui| {
                match self.active_tab {
                    Tab::Config => self.show_config_tab(ui, &ctx),
                    Tab::Applications => self.show_applications_tab(ui, &ctx),
                    Tab::Traffic => self.show_traffic_tab(ui),
                    Tab::Benchmarks => self.show_benchmarks_tab(ui, &ctx),
                    Tab::About => self.show_about_tab(ui, &ctx),
                }
                if let Some(message) = &self.message {
                    ui.label(message);
                }
                if let Some(error) = &self.error {
                    ui.colored_label(egui::Color32::from_rgb(190, 50, 50), error);
                }
                if self.busy {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Working...");
                    });
                }
            });
        });
        if self.add_dialog_open {
            self.show_add_dialog(&ctx);
        }
        if self.preset_dialog_open {
            self.show_preset_dialog(&ctx);
        }
        if self.pending_reset_confirmation {
            let mut open = true;
            egui::Window::new("Reset to defaults")
                .collapsible(false)
                .resizable(false)
                .open(&mut open)
                .show(&ctx, |ui| {
                    ui.label(
                        "This restores the default app list and tier. A settings backup is created first. Your WireGuard config is kept.",
                    );
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            self.pending_reset_confirmation = false;
                        }
                        if ui
                            .add_enabled(!self.busy, egui::Button::new("Reset"))
                            .clicked()
                        {
                            self.pending_reset_confirmation = false;
                            self.start_worker(Action::ResetToDefaults, &ctx);
                        }
                    });
                });
            if !open {
                self.pending_reset_confirmation = false;
            }
        }
        if should_show_update_prompt(
            self.available_update.as_ref(),
            self.update_prompt_dismissed,
        ) {
            if let Some(info) = self.available_update.clone() {
                let busy = self.busy;
                let mut open = true;
                let mut update_now = false;
                let mut later = false;
                let mut open_release = false;
                egui::Window::new("Update available")
                    .collapsible(false)
                    .resizable(false)
                    .open(&mut open)
                    .show(&ctx, |ui| {
                        ui.label(format!(
                            "LLG v{} is available (you have v{}).",
                            info.version,
                            crate::VERSION
                        ));
                        ui.label(
                            "Only the LLG app is replaced. Your WireGuard config, settings, logs, and dependencies are kept.",
                        );
                        ui.horizontal(|ui| {
                            ui.label("Release:");
                            if ui.link(&info.release_url).clicked() {
                                open_release = true;
                            }
                        });
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(!busy, egui::Button::new("Update now"))
                                .clicked()
                            {
                                update_now = true;
                            }
                            if ui.button("Later").clicked() {
                                later = true;
                            }
                        });
                    });
                if open_release {
                    if let Err(err) = platform::open_url(&info.release_url) {
                        self.error = Some(err);
                    }
                }
                if later || !open {
                    self.update_prompt_dismissed = true;
                }
                if update_now {
                    self.update_prompt_dismissed = true;
                    self.start_worker(Action::InstallLlgUpdate(info), &ctx);
                }
            }
        }
        if self.close_after_update {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint_after(if self.busy {
            Duration::from_millis(100)
        } else {
            Duration::from_millis(300)
        });
    }
}

impl LlgApp {
    fn show_engine_footer(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let ready = self.deps_ready();
        let running = self.engine_status.running;
        let drifted = config_drifted(running, self.applied_config.as_ref(), &self.settings);
        let mut start_clicked = false;
        let mut stop_clicked = false;
        let mut restart_clicked = false;
        let mut revert_clicked = false;
        egui::Panel::bottom("engine_footer").show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        start_engine_enabled(self.busy, ready, running),
                        egui::Button::new("Start LLG"),
                    )
                    .clicked()
                {
                    start_clicked = true;
                }
                if ui
                    .add_enabled(
                        stop_engine_enabled(self.busy, running),
                        egui::Button::new("Stop LLG"),
                    )
                    .clicked()
                {
                    stop_clicked = true;
                }
                if ui
                    .add_enabled(
                        restart_engine_enabled(self.busy, ready, running, drifted),
                        egui::Button::new("Restart LLG"),
                    )
                    .clicked()
                {
                    restart_clicked = true;
                }
                if ui
                    .add_enabled(
                        revert_changes_enabled(self.busy, running, drifted),
                        egui::Button::new("Revert changes"),
                    )
                    .clicked()
                {
                    revert_clicked = true;
                }
            });
            ui.add_space(6.0);
        });
        if start_clicked {
            self.start_worker(Action::StartEngine, ctx);
        }
        if stop_clicked {
            self.start_worker(Action::StopEngine, ctx);
        }
        if restart_clicked {
            self.start_worker(Action::RestartEngine, ctx);
        }
        if revert_clicked {
            self.start_worker(Action::RevertConfig, ctx);
        }
    }

    fn show_config_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.group(|ui| {
            ui.heading("Dependencies");
            for dep in &self.deps {
                ui.horizontal(|ui| {
                    ui.monospace(&dep.name);
                    let installed_label = dep.installed.as_deref().unwrap_or(if dep.ready {
                        "detected"
                    } else {
                        "none"
                    });
                    ui.label(format!(
                        "installed {installed_label} / target {}",
                        dep.target
                    ));
                    if dep.ready {
                        ui.colored_label(egui::Color32::from_rgb(40, 160, 70), "ready");
                    } else {
                        ui.colored_label(
                            egui::Color32::from_rgb(190, 120, 20),
                            "needs setup",
                        );
                    }
                });
            }
            ui.horizontal(|ui| {
                if !self.deps_ready()
                    && ui
                        .add_enabled(!self.busy, egui::Button::new("Set up LLG"))
                        .clicked()
                {
                    self.start_worker(Action::InstallMissing, ctx);
                }
                if ui
                    .add_enabled(!self.busy, egui::Button::new("Check dependency updates"))
                    .clicked()
                {
                    self.start_worker(Action::UpdateDependencies, ctx);
                }
            });
            if let Some(progress) = &self.progress {
                ui.label(progress);
            }
        });
        ui.add_space(8.0);
        ui.group(|ui| {
            ui.heading("WireGuard");
            match &self.config {
                Some(wg) => {
                    ui.label(format!("Address: {}", wg.address.join(", ")));
                    ui.label(format!(
                        "Endpoint: {}:{}",
                        wg.endpoint_host, wg.endpoint_port
                    ));
                    if let Some(vps) = &self.vps_addr {
                        ui.label(format!("VPS: {vps}"));
                    }
                }
                None => {
                    ui.label("No WireGuard config imported yet.");
                }
            }
            if self.config.is_none() {
                if let Some(path) = self.suggested_config.clone() {
                    ui.label(format!("Found wireguard.conf at {}", path.display()));
                    if ui
                        .add_enabled(
                            !self.busy && !self.engine_status.running,
                            egui::Button::new("Use this wireguard.conf"),
                        )
                        .clicked()
                    {
                        self.start_worker(Action::ImportConfig(path), ctx);
                    }
                }
            }
            if ui
                .add_enabled(
                    import_config_enabled(self.busy, self.engine_status.running),
                    egui::Button::new("Import wireguard.conf..."),
                )
                .clicked()
            {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("WireGuard", &["conf"])
                    .pick_file()
                {
                    self.start_worker(Action::ImportConfig(path), ctx);
                }
            }
        });
        ui.add_space(8.0);
        ui.group(|ui| {
            ui.heading("Routing tier");
            let can_edit = self.can_edit_routing();
            let mut requested_tier: Option<Tier> = None;
            ui.add_enabled_ui(can_edit, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Client (upload):");
                    egui::ComboBox::from_id_salt("client_tier")
                        .selected_text(format!("C{}", self.settings.tier.client))
                        .show_ui(ui, |ui| {
                            for client in 0..=7u8 {
                                if ui
                                    .selectable_label(
                                        self.settings.tier.client == client,
                                        format!("C{client}"),
                                    )
                                    .clicked()
                                    && client != self.settings.tier.client
                                {
                                    requested_tier = Some(Tier {
                                        client,
                                        server: self.settings.tier.server,
                                    });
                                }
                            }
                        });
                    ui.label("Server (download):");
                    egui::ComboBox::from_id_salt("server_tier")
                        .selected_text(server_tier_label(self.settings.tier.server))
                        .show_ui(ui, |ui| {
                            for server in 0..=7u8 {
                                if ui
                                    .selectable_label(
                                        self.settings.tier.server == server,
                                        server_tier_label(server),
                                    )
                                    .clicked()
                                    && server != self.settings.tier.server
                                {
                                    requested_tier = Some(Tier {
                                        client: self.settings.tier.client,
                                        server,
                                    });
                                }
                            }
                        });
                });
            });
            ui.label(format!(
                "Selected profile: C{}-S{} — upload C{} ({}), download S{} ({})",
                self.settings.tier.client,
                self.settings.tier.server,
                self.settings.tier.client,
                tier_fec_label(self.settings.tier.client),
                self.settings.tier.server,
                tier_fec_label(self.settings.tier.server),
            ));
            if let Some(hint) = config_hint(self.config.is_some()) {
                ui.label(hint);
            } else if self.engine_status.running {
                ui.label("Changes apply after restarting LLG.");
            }
            if let Some(selection) = requested_tier {
                self.start_worker(Action::SetTier(selection), ctx);
            }
        });
        ui.add_space(8.0);
        ui.group(|ui| {
            ui.heading("LLG");
            if self.engine_status.running {
                ui.label("LLG is running.");
            } else {
                ui.label("LLG is not running.");
            }
            let ready = self.deps_ready();
            if !ready {
                ui.label("Install dependencies before starting LLG.");
            }
            for note in &self.prereq_notes {
                ui.label(egui::RichText::new(note).small());
            }
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!self.busy, egui::Button::new("Reset to defaults"))
                .clicked()
            {
                self.pending_reset_confirmation = true;
            }
            if ui
                .add_enabled(!self.busy, egui::Button::new("Export diagnostics..."))
                .clicked()
            {
                let default_name = "llg-diagnostics.zip";
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name(default_name)
                    .save_file()
                {
                    self.start_worker(Action::ExportDiagnostics(Some(path)), ctx);
                }
            }
            if ui
                .add_enabled(!self.busy, egui::Button::new("Export diagnostics here"))
                .clicked()
            {
                self.start_worker(Action::ExportDiagnostics(None), ctx);
            }
            if ui
                .add_enabled(!self.busy, egui::Button::new("Open logs"))
                .clicked()
            {
                if let Err(err) = platform::open_path(&logging::log_dir(&self.layout)) {
                    self.error = Some(err);
                }
            }
        });
    }

    fn show_applications_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.group(|ui| {
            ui.heading("Applications");
            let can_edit = self.can_edit_routing();
            let apps = self.settings.apps.clone();
            if apps.is_empty() {
                ui.label("No applications routed yet.");
            }
            for (index, app) in apps.iter().enumerate() {
                ui.horizontal(|ui| {
                    let kind_label = match app.match_kind {
                        AppMatch::ProgramName => "program name",
                        AppMatch::ExactPath => "path",
                    };
                    ui.label(format!("{} — {}: {}", app.name, kind_label, app.value));
                    if ui
                        .add_enabled(can_edit, egui::Button::new("Remove"))
                        .clicked()
                    {
                        self.start_worker(Action::RemoveApp { index }, ctx);
                    }
                });
            }
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        !self.busy
                            && can_edit
                            && !self.add_dialog_open
                            && !self.preset_dialog_open,
                        egui::Button::new("Add application..."),
                    )
                    .clicked()
                {
                    self.add_dialog_open = true;
                    self.process_search.clear();
                    self.selected_process = None;
                    self.browsed_path = None;
                    self.match_kind = AppMatch::ProgramName;
                    self.refresh_process_list();
                }
                if ui
                    .add_enabled(
                        !self.busy
                            && can_edit
                            && !self.add_dialog_open
                            && !self.preset_dialog_open,
                        egui::Button::new("Add preset..."),
                    )
                    .clicked()
                {
                    self.preset_dialog_open = true;
                }
            });
            if let Some(hint) = config_hint(self.config.is_some()) {
                ui.label(hint);
            } else if self.engine_status.running {
                ui.label("Changes apply after restarting LLG.");
            }
        });
    }

    fn show_traffic_tab(&mut self, ui: &mut egui::Ui) {
        ui.group(|ui| {
            ui.heading("Traffic");
            if !self.engine_status.running {
                ui.label("Start LLG to see live traffic.");
            } else if let Some(snapshot) = &self.traffic {
                match snapshot.status {
                    TrafficStatus::Measuring => {
                        ui.label("Measuring traffic...");
                    }
                    TrafficStatus::Unavailable => {
                        ui.label("Traffic measurement unavailable. LLG is still running.");
                    }
                    TrafficStatus::Live => {
                        egui::Grid::new("traffic_grid")
                            .num_columns(5)
                            .striped(true)
                            .show(ui, |ui| {
                                ui.label("Application");
                                ui.label("Up before");
                                ui.label("Up after*");
                                ui.label("Down before");
                                ui.label("Down after*");
                                ui.end_row();
                                for row in &snapshot.apps {
                                    ui.label(&row.name);
                                    ui.label(format_rate(row.rates.upload_before));
                                    ui.label(format_optional_rate(row.rates.upload_after));
                                    ui.label(format_rate(row.rates.download_before));
                                    ui.label(format_optional_rate(row.rates.download_after));
                                    ui.end_row();
                                }
                                ui.label("Other routed");
                                ui.label(format_rate(snapshot.other.upload_before));
                                ui.label(format_optional_rate(snapshot.other.upload_after));
                                ui.label(format_rate(snapshot.other.download_before));
                                ui.label(format_optional_rate(snapshot.other.download_after));
                                ui.end_row();
                                ui.label("LLG total");
                                ui.label(format_rate(snapshot.total.upload_before));
                                ui.label(format_rate(snapshot.total.upload_after));
                                ui.label(format_rate(snapshot.total.download_before));
                                ui.label(format_rate(snapshot.total.download_after));
                                ui.end_row();
                            });
                    }
                }
            } else {
                ui.label("Traffic measurement unavailable.");
            }
            ui.add_space(8.0);
            ui.label("* After FEC per app is estimated from the measured LLG tunnel ratio.");
            ui.label("App rows count app payload; LLG total includes tunnel overhead.");
        });
    }

    fn show_benchmarks_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let has_config = self.config.is_some();
        let running = self.engine_status.running;
        let drifted = config_drifted(running, self.applied_config.as_ref(), &self.settings);
        let iperf3_ready = self
            .deps
            .iter()
            .find(|dep| dep.name == "iperf3")
            .map(|dep| dep.ready)
            .unwrap_or(false);
        let mut clear_results = false;
        ui.group(|ui| {
            ui.heading("Benchmarks");
            ui.label("Measure the active LLG tunnel tier using authenticated iperf3.");
            if !iperf3_ready {
                ui.label("Benchmark support needs iperf3. Install it to enable the benchmark.");
                if ui
                    .add_enabled(!self.busy, egui::Button::new("Set up benchmark support"))
                    .clicked()
                {
                    self.start_worker(Action::InstallMissing, ctx);
                }
            }
            if !has_config {
                ui.label("Import a WireGuard config in Config before running a benchmark.");
            } else if let Some(vps) = &self.vps_addr {
                let tunnel_target = self
                    .config
                    .as_ref()
                    .and_then(|wg| benchmark::server_wireguard_addr(wg).ok())
                    .map(|host| format!("{host}:{}", benchmark::BENCHMARK_PORT))
                    .unwrap_or_else(|| "WireGuard address".to_string());
                ui.label(format!(
                    "VPS: {vps} (WireGuard-only target {tunnel_target}, authenticated clients)"
                ));
            }
            let tier = effective_benchmark_tier(
                running,
                self.applied_config.as_ref(),
                &self.settings,
            );
            ui.label(format!("Active tier: C{}-S{}", tier.client, tier.server));
            if drifted {
                ui.label("Restart LLG to apply the selected tier before benchmarking.");
            }
            ui.add_enabled_ui(!self.busy, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Test duration:");
                    egui::ComboBox::from_id_salt("benchmark_duration")
                        .selected_text(format!("{} s", self.benchmark_duration_secs))
                        .show_ui(ui, |ui| {
                            for duration in [3, 5, 10] {
                                ui.selectable_value(
                                    &mut self.benchmark_duration_secs,
                                    duration,
                                    format!("{duration} s"),
                                );
                            }
                        });
                });
                ui.horizontal(|ui| {
                    ui.label("UDP max rate (Mbps):");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.benchmark_udp_rate)
                            .desired_width(60.0),
                    );
                });
            });
            let parsed_rate = self
                .benchmark_udp_rate
                .trim()
                .parse::<f64>()
                .ok();
            let summary_rate = parsed_rate
                .filter(|rate| rate.is_finite() && *rate >= 0.0)
                .unwrap_or(benchmark::DEFAULT_UDP_RATE_MBPS);
            ui.label(benchmark_cap_summary(&tier, summary_rate));
            ui.label("UDP tests use 95% of the measured TCP throughput for each direction, up to this ceiling and the tier/server cap.");
            ui.label("Baseline: set C0-S0, restart LLG, and run; then raise tiers, restart LLG, and rerun to build the ladder.");
            ui.label("The VPS caps each client at 100 Mbps per direction including FEC; tests target 95% for headroom.");
            if !running {
                ui.label("Start LLG to benchmark through the tunnel.");
            }
            let run_enabled =
                benchmark_run_enabled(self.busy, running, has_config, iperf3_ready, drifted);
            if ui
                .add_enabled(run_enabled, egui::Button::new("Run benchmark"))
                .clicked()
            {
                match parsed_rate {
                    Some(rate) => {
                        let options = BenchmarkOptions {
                            duration_secs: self.benchmark_duration_secs,
                            udp_rate_mbps: rate,
                        };
                        if let Err(err) = options.validate() {
                            self.error = Some(err);
                        } else {
                            self.start_worker(
                                Action::RunBenchmark {
                                    duration_secs: options.duration_secs,
                                    udp_rate_mbps: options.udp_rate_mbps,
                                },
                                ctx,
                            );
                        }
                    }
                    None => {
                        self.error =
                            Some("UDP max rate must be between 1 and 100 Mbps.".to_string());
                    }
                }
            }
            if self.busy {
                if let Some(progress) = &self.progress {
                    ui.label(progress);
                }
                if self.worker_cancel.is_some() && ui.button("Cancel").clicked() {
                    if let Some(cancel) = &self.worker_cancel {
                        cancel.store(true, Ordering::Relaxed);
                    }
                }
            }
            ui.label("iperf3 is reachable only through your WireGuard tunnel; loss and jitter are measured after FEC as the game sees them, and throughput includes FEC/tunnel overhead.");
            ui.label("Results are kept in memory only, keyed by tier, and are cleared by Clear results or app restart.");
        });
        if !self.benchmark_history.is_empty() {
            let history = self.benchmark_history.clone();
            ui.add_space(8.0);
            ui.group(|ui| {
                ui.heading("Tier ladder");
                egui::Grid::new("benchmark_ladder")
                    .num_columns(5)
                    .striped(true)
                    .show(ui, |ui| {
                        ui.label("Tier");
                        ui.label("Upload TCP");
                        ui.label("Download TCP");
                        ui.label("Upload UDP (loss / jitter)");
                        ui.label("Download UDP (loss / jitter)");
                        ui.end_row();
                        for report in &history {
                            let cells = benchmark_ladder_cells(report);
                            ui.label(cells.0);
                            ui.label(cells.1);
                            ui.label(cells.2);
                            ui.label(cells.3);
                            ui.label(cells.4);
                            ui.end_row();
                        }
                    });
                if ui
                    .add_enabled(!self.busy, egui::Button::new("Clear results"))
                    .clicked()
                {
                    clear_results = true;
                }
                for report in &history {
                    for (metric, result) in &report.metrics {
                        if let Err(err) = result {
                            ui.colored_label(
                                egui::Color32::from_rgb(190, 50, 50),
                                format!(
                                    "C{}-S{} {}: {err}",
                                    report.tier.client, report.tier.server, metric.label()
                                ),
                            );
                        }
                    }
                    ui.label(format!(
                        "C{}-S{} effective UDP rates: {} Mbps upload / {} Mbps download.",
                        report.tier.client,
                        report.tier.server,
                        format_benchmark_mbps(report.effective_udp_upload_mbps),
                        format_benchmark_mbps(report.effective_udp_download_mbps),
                    ));
                }
            });
        }
        if clear_results {
            self.benchmark_history.clear();
        }
    }

    fn show_about_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let mut open_url: Option<&'static str> = None;
        let mut check_updates = false;
        let about_status = self.about_status.clone();
        let can_check = !self.busy;
        ui.group(|ui| {
            ui.heading("About");
            for line in about_lines() {
                ui.label(line);
            }
            for (label, url) in about_links() {
                ui.horizontal(|ui| {
                    ui.label(format!("{label}:"));
                    if ui.link(url).clicked() {
                        open_url = Some(url);
                    }
                });
            }
            if ui
                .add_enabled(can_check, egui::Button::new("Check for LLG updates"))
                .clicked()
            {
                check_updates = true;
            }
            if let Some(status) = &about_status {
                ui.label(status);
            }
        });
        if let Some(url) = open_url {
            if let Err(err) = platform::open_url(url) {
                self.error = Some(err);
            }
        }
        if check_updates {
            self.start_update_check(ctx, true);
        }
    }

    fn show_preset_dialog(&mut self, ctx: &egui::Context) {
        let can_edit = self.can_edit_routing();
        let available = presets::builtin_catalog().available_for(env::consts::OS);
        let current_apps = self.settings.apps.clone();
        let mut open = true;
        let mut add_id: Option<String> = None;
        let mut close_clicked = false;
        egui::Window::new("Add preset")
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                if available.is_empty() {
                    ui.label("No built-in presets are available for this platform.");
                }
                for preset in &available {
                    ui.group(|ui| {
                        ui.heading(&preset.name);
                        for app in &preset.apps {
                            let kind_label = match app.match_kind {
                                AppMatch::ProgramName => "program name",
                                AppMatch::ExactPath => "path",
                            };
                            ui.label(format!("{} — {}: {}", app.name, kind_label, app.value));
                        }
                        let merge = presets::preview_preset(preset, &current_apps);
                        ui.label(preset_status_text(merge));
                        if ui
                            .add_enabled(
                                preset_add_enabled(can_edit, self.busy, merge),
                                egui::Button::new("Add"),
                            )
                            .clicked()
                        {
                            add_id = Some(preset.id.clone());
                        }
                    });
                }
                ui.separator();
                if ui.button("Close").clicked() {
                    close_clicked = true;
                }
            });
        if let Some(id) = add_id {
            self.start_worker(Action::AddPreset { id }, ctx);
            self.preset_dialog_open = false;
        } else if close_clicked || !open {
            self.preset_dialog_open = false;
        }
    }

    fn show_add_dialog(&mut self, ctx: &egui::Context) {
        let can_edit = self.can_edit_routing();
        let processes_snapshot = self.process_list.clone();
        let search = self.process_search.clone();
        let visible: Vec<(usize, platform::RunningProcess)> = {
            let refs = filter_processes(&processes_snapshot, &search);
            let mut out = Vec::new();
            for item in refs {
                if let Some(index) = processes_snapshot.iter().position(|process| process == item) {
                    out.push((index, item.clone()));
                }
            }
            out
        };
        let mut open = true;
        let mut search_edit = search;
        let mut selected_process = self.selected_process;
        let mut browsed_path = self.browsed_path.clone();
        let mut match_kind = self.match_kind;
        let mut refresh_clicked = false;
        let mut browse_clicked = false;
        let mut add_clicked = false;
        let mut cancel_clicked = false;
        egui::Window::new("Add application")
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Search:");
                    ui.text_edit_singleline(&mut search_edit);
                    if ui.button("Refresh").clicked() {
                        refresh_clicked = true;
                    }
                });
                if ui.button("Browse for executable...").clicked() {
                    browse_clicked = true;
                }
                if let Some(path) = &browsed_path {
                    ui.label(format!("Selected executable: {}", path.display()));
                }
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(220.0)
                    .show(ui, |ui| {
                        if visible.is_empty() {
                            ui.label("No running applications matched.");
                        }
                        for (index, process) in &visible {
                            let label_text = format!("{} — {}", process.name, process.path);
                            if ui
                                .selectable_label(selected_process == Some(*index), label_text)
                                .clicked()
                            {
                                selected_process = Some(*index);
                                browsed_path = None;
                            }
                        }
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label("Match by:");
                    ui.radio_value(&mut match_kind, AppMatch::ProgramName, "Program name");
                    ui.radio_value(&mut match_kind, AppMatch::ExactPath, "Exact path");
                });
                let preview = build_add_candidate(
                    &processes_snapshot,
                    selected_process,
                    browsed_path.as_deref(),
                    match_kind,
                );
                let mut duplicate = false;
                match &preview {
                    Some((name, value)) => {
                        let kind_label = match match_kind {
                            AppMatch::ProgramName => "program name",
                            AppMatch::ExactPath => "path",
                        };
                        ui.label(format!("Will route: {} — {}: {}", name, kind_label, value));
                        duplicate = self.candidate_already_routed(match_kind, value);
                        if duplicate {
                            ui.label("That application is already routed.");
                        } else if !can_edit {
                            ui.label("Wait for the current operation to finish.");
                        }
                    }
                    None => {
                        ui.label("Choose a running application or browse for an executable.");
                    }
                }
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        cancel_clicked = true;
                    }
                    let add_enabled = can_edit && !self.busy && preview.is_some() && !duplicate;
                    if ui
                        .add_enabled(add_enabled, egui::Button::new("Add"))
                        .clicked()
                    {
                        add_clicked = true;
                    }
                });
            });
        if cancel_clicked {
            open = false;
        }
        self.process_search = search_edit;
        self.selected_process = selected_process;
        self.browsed_path = browsed_path;
        self.match_kind = match_kind;
        if refresh_clicked {
            let previous = self
                .selected_process
                .and_then(|index| self.process_list.get(index).cloned());
            self.refresh_process_list();
            self.selected_process = remap_process_selection(&self.process_list, previous.as_ref());
        }
        if browse_clicked {
            if let Some(path) = rfd::FileDialog::new().pick_file() {
                self.browsed_path = Some(path);
                self.selected_process = None;
            }
        }
        if add_clicked {
            let candidate = build_add_candidate(
                &self.process_list,
                self.selected_process,
                self.browsed_path.as_deref(),
                self.match_kind,
            );
            if let Some((name, value)) = candidate {
                if self.can_edit_routing()
                    && !self.candidate_already_routed(self.match_kind, &value)
                {
                    self.start_worker(
                        Action::AddApp {
                            name,
                            kind: self.match_kind,
                            value,
                        },
                        ctx,
                    );
                    self.add_dialog_open = false;
                    open = false;
                }
            }
        }
        if !open {
            self.add_dialog_open = false;
        }
    }
}

fn load_app_icon() -> Result<egui::IconData, String> {
    eframe::icon_data::from_png_bytes(include_bytes!("../assets/llg-icon.png"))
        .map_err(|err| format!("invalid embedded LLG icon: {err}"))
}

pub fn run(layout: Layout) -> Result<(), String> {
    let display = env::var("DISPLAY").ok();
    let wayland = env::var("WAYLAND_DISPLAY").ok();
    require_display(display.as_deref(), wayland.as_deref())?;
    let manifest = Manifest::embedded()?;
    let engine = Arc::new(Engine::new(layout.clone())?);
    if let Err(err) = platform::install_desktop_integration() {
        let safe = logging::redact_text(&err, &[], &layout);
        tracing::warn!(error = %safe, "failed to install desktop integration");
    }
    let icon = load_app_icon()?;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([720.0, 720.0])
            .with_app_id("llg")
            .with_icon(icon),
        ..Default::default()
    };
    let cleanup_layout = layout.clone();
    let title = app_display_name();
    let result = eframe::run_native(
        &title,
        options,
        Box::new(move |_cc| Ok(Box::new(LlgApp::new(layout, manifest, engine)))),
    )
    .map_err(|err| format!("failed to start the LLG window: {err}"));
    let _ = crate::engine::stop_external(&cleanup_layout);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Manifest;
    use crate::settings::{load_settings, AppMatch, Tier};
    use std::sync::Arc;

    #[test]
    fn embedded_llg_icon_uses_crosshair_artwork() {
        let icon = load_app_icon().unwrap();
        assert_eq!((icon.width, icon.height), (512, 512));
        let pixel = |x: usize, y: usize| {
            let offset = (y * icon.width as usize + x) * 4;
            &icon.rgba[offset..offset + 4]
        };
        assert_eq!(pixel(256, 256), &[255, 255, 255, 255]);
        assert_eq!(pixel(256, 200), &[0, 0, 0, 255]);
        assert_eq!(pixel(300, 256), &[0, 0, 0, 255]);
        assert_eq!(pixel(0, 0), &[0, 0, 0, 0]);
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn require_display_guides_to_cli_when_headless() {
        for err in [
            require_display(None, None).unwrap_err(),
            require_display(Some(""), Some(" ")).unwrap_err(),
        ] {
            assert!(err.contains("`llg setup`"), "error was: {err}");
            assert!(err.contains("`llg run`"), "error was: {err}");
        }
        assert!(require_display(Some(":0"), None).is_ok());
        assert!(require_display(None, Some("wayland-0")).is_ok());
    }

    fn layout(tmp: &tempfile::TempDir) -> Layout {
        let layout = Layout::new(tmp.path().join("home"));
        fs::create_dir_all(&layout.config_dir).unwrap();
        fs::write(
            layout.wireguard_conf(),
            "[Interface]\nPrivateKey = priv\nAddress = 10.0.0.2/32\n[Peer]\nPublicKey = pub\nEndpoint = 203.0.113.1:51820\n",
        )
        .unwrap();
        layout
    }

    #[test]
    fn tier_fec_label_and_process_filter() {
        let expected = ["1:0", "1:1", "1:4", "1:9", "1:19", "1:49", "1:99", "1:199"];
        for (index, label) in expected.iter().enumerate() {
            assert_eq!(tier_fec_label(index as u8), *label);
        }
        let processes = vec![
            platform::RunningProcess {
                name: "Firefox".to_string(),
                path: "/usr/bin/firefox".to_string(),
            },
            platform::RunningProcess {
                name: "cs2".to_string(),
                path: "/home/u/.steam/cs2".to_string(),
            },
        ];
        assert_eq!(filter_processes(&processes, "fire").len(), 1);
        assert_eq!(filter_processes(&processes, "STEAM").len(), 1);
        assert_eq!(filter_processes(&processes, "").len(), 2);
        assert!(filter_processes(&processes, "missing").is_empty());
    }

    #[test]
    fn process_selection_and_candidate_building() {
        let processes = vec![
            platform::RunningProcess {
                name: "firefox.exe".to_string(),
                path: r"C:\Program Files\Firefox\firefox.exe".to_string(),
            },
            platform::RunningProcess {
                name: "cs2.exe".to_string(),
                path: r"C:\Games\CS2\cs2.exe".to_string(),
            },
        ];
        let previous = processes[1].clone();
        let remapped = vec![processes[1].clone(), processes[0].clone()];
        assert_eq!(remap_process_selection(&remapped, Some(&previous)), Some(0));
        assert_eq!(
            build_add_candidate(&processes, Some(0), None, AppMatch::ProgramName),
            Some(("firefox.exe".to_string(), "firefox.exe".to_string()))
        );
        assert_eq!(
            build_add_candidate(&processes, Some(1), None, AppMatch::ExactPath),
            Some((r"cs2.exe".to_string(), r"C:\Games\CS2\cs2.exe".to_string()))
        );
    }

    #[test]
    fn should_poll_engine_throttles_checks() {
        let now = Instant::now();
        assert!(should_poll_engine(None, now));
        assert!(!should_poll_engine(
            Some(now),
            now + Duration::from_millis(300)
        ));
        assert!(should_poll_engine(
            Some(now),
            now + Duration::from_millis(800)
        ));
    }

    #[test]
    fn formats_traffic_rates_and_missing_values() {
        assert_eq!(format_rate(0.0), "0 bit/s");
        assert_eq!(format_rate(-5.0), "0 bit/s");
        assert_eq!(format_rate(124.0), "992 bit/s");
        assert_eq!(format_rate(125.0), "1.0 kbit/s");
        assert_eq!(format_rate(1000.0), "8.0 kbit/s");
        assert_eq!(format_rate(15_625.0), "125.0 kbit/s");
        assert_eq!(format_rate(125_000.0), "1.00 Mbit/s");
        assert_eq!(format_rate(1_250_000.0), "10.00 Mbit/s");
        assert_eq!(format_optional_rate(None), "—");
        assert_eq!(format_optional_rate(Some(0.0)), "0 bit/s");
    }

    #[test]
    fn traffic_poll_is_throttled_to_one_second() {
        let now = Instant::now();
        assert!(should_poll_traffic(None, now));
        assert!(!should_poll_traffic(Some(now), now + Duration::from_millis(500)));
        assert!(should_poll_traffic(Some(now), now + Duration::from_millis(1000)));
    }

    #[test]
    fn settings_actions_add_remove_tier_and_reset() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = layout(&tmp);
        let engine = Arc::new(Engine::new(layout.clone()).unwrap());
        let manifest = Manifest::embedded().unwrap();
        run_action_inner(
            Action::AddApp {
                name: "Dota 2".to_string(),
                kind: AppMatch::ProgramName,
                value: "dota2".to_string(),
            },
            &layout,
            &manifest,
            &engine,
            &mut |_| {},
        )
        .unwrap();
        run_action_inner(
            Action::SetTier(Tier { client: 3, server: 5 }),
            &layout,
            &manifest,
            &engine,
            &mut |_| {},
        )
        .unwrap();
        let settings = load_settings(&layout).unwrap();
        assert_eq!(settings.tier, Tier { client: 3, server: 5 });
        assert!(settings.apps.iter().any(|app| app.value == "dota2"));
        let index = settings.apps.iter().position(|app| app.value == "dota2").unwrap();
        run_action_inner(
            Action::RemoveApp { index },
            &layout,
            &manifest,
            &engine,
            &mut |_| {},
        )
        .unwrap();
        assert!(!load_settings(&layout).unwrap().apps.iter().any(|app| app.value == "dota2"));
        run_action_inner(
            Action::ResetToDefaults,
            &layout,
            &manifest,
            &engine,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(load_settings(&layout).unwrap(), settings::default_settings());
        assert!(layout.wireguard_conf().is_file());
    }

    #[test]
    fn add_preset_action_merges_components_and_is_idempotent() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = layout(&tmp);
        let engine = Arc::new(Engine::new(layout.clone()).unwrap());
        let manifest = Manifest::embedded().unwrap();
        let first = run_action_inner(
            Action::AddPreset {
                id: "escape-from-tarkov".to_string(),
            },
            &layout,
            &manifest,
            &engine,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(
            first,
            ActionOutcome::PresetAdded {
                name: "Escape from Tarkov".to_string(),
                added: 6,
                skipped: 0,
            }
        );
        let saved = load_settings(&layout).unwrap();
        let default_apps = settings::default_settings().apps;
        assert_eq!(&saved.apps[..default_apps.len()], &default_apps[..]);
        assert_eq!(saved.apps.len(), default_apps.len() + 6);
        assert_eq!(saved.apps[default_apps.len()].value, "BEService.exe");
        assert_eq!(saved.apps.last().unwrap().value, "powershell.exe");

        let second = run_action_inner(
            Action::AddPreset {
                id: "escape-from-tarkov".to_string(),
            },
            &layout,
            &manifest,
            &engine,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(
            second,
            ActionOutcome::PresetAdded {
                name: "Escape from Tarkov".to_string(),
                added: 0,
                skipped: 6,
            }
        );
        assert_eq!(load_settings(&layout).unwrap().apps, saved.apps);

        let err = run_action_inner(
            Action::AddPreset {
                id: "missing".to_string(),
            },
            &layout,
            &manifest,
            &engine,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(err.contains("unknown preset"), "error was: {err}");
        assert_eq!(load_settings(&layout).unwrap().apps, saved.apps);
    }

    #[test]
    fn preset_added_message_reports_counts_and_pluralizes() {
        assert_eq!(
            preset_added_message("Escape from Tarkov", 1, 5),
            "Added 1 component for Escape from Tarkov (5 already routed)."
        );
        assert_eq!(
            preset_added_message("Escape from Tarkov", 4, 2),
            "Added 4 components for Escape from Tarkov (2 already routed)."
        );
        assert_eq!(
            preset_added_message("Escape from Tarkov", 0, 6),
            "Added 0 components for Escape from Tarkov (6 already routed)."
        );
    }

    #[test]
    fn preset_dialog_helpers_report_status_and_gate_add() {
        assert_eq!(
            preset_status_text(presets::PresetMerge {
                added: 0,
                skipped: 6
            }),
            "All components already routed."
        );
        assert_eq!(
            preset_status_text(presets::PresetMerge {
                added: 4,
                skipped: 2
            }),
            "4 new, 2 already routed"
        );
        assert!(!preset_add_enabled(
            true,
            false,
            presets::PresetMerge {
                added: 0,
                skipped: 6
            }
        ));
        assert!(preset_add_enabled(
            true,
            false,
            presets::PresetMerge {
                added: 1,
                skipped: 5
            }
        ));
        assert!(!preset_add_enabled(
            false,
            false,
            presets::PresetMerge {
                added: 1,
                skipped: 5
            }
        ));
        assert!(!preset_add_enabled(
            true,
            true,
            presets::PresetMerge {
                added: 1,
                skipped: 5
            }
        ));
    }

    #[test]
    fn import_config_disabled_while_running_or_busy() {
        assert!(import_config_enabled(false, false));
        assert!(!import_config_enabled(true, false));
        assert!(!import_config_enabled(false, true));
        assert!(!import_config_enabled(true, true));
    }

    #[test]
    fn start_stop_gating_helpers() {
        assert!(start_engine_enabled(false, true, false));
        assert!(!start_engine_enabled(false, true, true));
        assert!(!start_engine_enabled(false, false, false));
        assert!(!start_engine_enabled(true, true, false));
        assert!(!stop_engine_enabled(false, false));
        assert!(stop_engine_enabled(false, true));
        assert!(!stop_engine_enabled(true, true));
    }

    #[test]
    fn diagnostics_export_action_creates_zip() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = layout(&tmp);
        let engine = Arc::new(Engine::new(layout.clone()).unwrap());
        let manifest = Manifest::embedded().unwrap();
        let destination = tmp.path().join("diag.zip");
        run_action_inner(
            Action::ExportDiagnostics(Some(destination.clone())),
            &layout,
            &manifest,
            &engine,
            &mut |_| {},
        )
        .unwrap();
        assert!(destination.is_file());
    }

    #[test]
    fn benchmark_tab_is_between_traffic_and_about() {
        let tabs = tab_items();
        assert_eq!(tabs.len(), 5);
        let names: Vec<&str> = tabs.iter().map(|(_, label)| *label).collect();
        assert_eq!(names, vec!["Config", "Applications", "Traffic", "Benchmarks", "About"]);
        assert_eq!(tabs[3].0, Tab::Benchmarks);
    }

    #[test]
    fn benchmark_run_enabled_requires_all_ready_state() {
        assert!(benchmark_run_enabled(false, true, true, true, false));
        assert!(!benchmark_run_enabled(true, true, true, true, false));
        assert!(!benchmark_run_enabled(false, false, true, true, false));
        assert!(!benchmark_run_enabled(false, true, false, true, false));
        assert!(!benchmark_run_enabled(false, true, true, false, false));
        assert!(!benchmark_run_enabled(false, true, true, true, true));
    }

    #[test]
    fn benchmark_cap_summary_matches_tier_formula() {
        let default = Tier { client: 0, server: 1 };
        assert_eq!(
            benchmark_cap_summary(&default, 100.0),
            "TCP caps: 95.0 Mbps upload / 47.5 Mbps download; UDP max: 95.0 Mbps upload / 47.5 Mbps download."
        );
        let heavy = Tier { client: 3, server: 3 };
        assert_eq!(
            benchmark_cap_summary(&heavy, 100.0),
            "TCP caps: 9.50 Mbps upload / 9.50 Mbps download; UDP max: 9.50 Mbps upload / 9.50 Mbps download."
        );
        assert_eq!(
            benchmark_cap_summary(&default, 10.0),
            "TCP caps: 95.0 Mbps upload / 47.5 Mbps download; UDP max: 10.0 Mbps upload / 10.0 Mbps download."
        );
    }

    #[test]
    fn benchmark_ladder_cells_format_values_and_errors() {
        use crate::benchmark::{BenchmarkReport, Metric};
        use std::collections::BTreeMap;
        let mut metrics = BTreeMap::new();
        metrics.insert(Metric::UploadTcp, Ok(47.5));
        metrics.insert(Metric::DownloadTcp, Err("timeout".to_string()));
        metrics.insert(Metric::UploadLoss, Ok(2.25));
        metrics.insert(Metric::UploadJitter, Ok(1.5));
        metrics.insert(Metric::DownloadLoss, Ok(0.0));
        metrics.insert(Metric::DownloadJitter, Ok(0.5));
        let report = BenchmarkReport {
            tier: Tier { client: 0, server: 1 },
            effective_udp_upload_mbps: 10.0,
            effective_udp_download_mbps: 10.0,
            metrics,
        };
        let cells = benchmark_ladder_cells(&report);
        assert_eq!(cells.0, "C0-S1");
        assert_eq!(cells.1, "47.5 Mbps*");
        assert_eq!(cells.2, "—");
        assert_eq!(cells.3, "2.25% / 1.5 ms");
        assert_eq!(cells.4, "0.00% / 0.5 ms");
        assert_eq!(benchmark_report_message(&report), "Benchmark complete for C0-S1.");
    }

    #[test]
    fn benchmark_history_replaces_same_tier_and_sorts_ladder() {
        use crate::benchmark::BenchmarkReport;
        use std::collections::BTreeMap;
        let make = |client, server, upload| BenchmarkReport {
            tier: Tier { client, server },
            effective_udp_upload_mbps: 10.0,
            effective_udp_download_mbps: 10.0,
            metrics: BTreeMap::from([(
                crate::benchmark::Metric::UploadTcp,
                Ok(upload),
            )]),
        };
        let mut history = Vec::new();
        upsert_benchmark_report(&mut history, make(1, 1, 40.0));
        upsert_benchmark_report(&mut history, make(0, 0, 50.0));
        upsert_benchmark_report(&mut history, make(1, 1, 45.0));
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].tier, Tier { client: 0, server: 0 });
        assert_eq!(history[1].tier, Tier { client: 1, server: 1 });
        assert_eq!(history[1].metrics[&crate::benchmark::Metric::UploadTcp], Ok(45.0));
    }

    #[test]
    fn benchmark_tab_uses_applied_tier_while_running() {
        let settings = Settings {
            schema: 1,
            tier: Tier { client: 7, server: 7 },
            apps: vec![],
        };
        let applied = AppliedConfig {
            tier: Tier { client: 0, server: 1 },
            apps: vec![],
        };
        assert_eq!(
            effective_benchmark_tier(true, Some(&applied), &settings),
            Tier { client: 0, server: 1 }
        );
        assert_eq!(
            effective_benchmark_tier(false, Some(&applied), &settings),
            Tier { client: 7, server: 7 }
        );
        assert_eq!(
            effective_benchmark_tier(true, None, &settings),
            Tier { client: 7, server: 7 }
        );
    }

    #[test]
    fn drop_cancels_and_joins_benchmark_worker() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = layout(&tmp);
        let engine = Arc::new(Engine::new(layout.clone()).unwrap());
        let mut app = LlgApp::new(layout, Manifest::embedded().unwrap(), engine);
        let cancel = Arc::new(AtomicBool::new(false));
        let joined = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let worker_joined = joined.clone();
        let handle = thread::spawn(move || {
            while !worker_cancel.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(10));
            }
            worker_joined.store(true, Ordering::Relaxed);
        });
        app.worker_cancel = Some(cancel);
        app.benchmark_thread = Some(handle);
        drop(app);
        assert!(joined.load(Ordering::Relaxed));
    }

    #[test]
    fn benchmark_start_validation_and_action_refusal() {
        let options = crate::benchmark::BenchmarkOptions { duration_secs: 5, udp_rate_mbps: 10.0 };
        assert!(validate_benchmark_start(false, true, true, &options).unwrap_err().to_lowercase().contains("running"));
        assert!(validate_benchmark_start(true, false, true, &options).unwrap_err().to_lowercase().contains("config"));
        assert!(validate_benchmark_start(true, true, false, &options).unwrap_err().to_lowercase().contains("iperf3"));
        assert!(validate_benchmark_start(true, true, true, &options).is_ok());

        let tmp = tempfile::TempDir::new().unwrap();
        let layout = layout(&tmp);
        let engine = Arc::new(Engine::new(layout.clone()).unwrap());
        let manifest = Manifest::embedded().unwrap();
        let err = run_action_inner(
            Action::RunBenchmark { duration_secs: 5, udp_rate_mbps: 10.0 },
            &layout,
            &manifest,
            &engine,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(err.to_lowercase().contains("running"), "error was: {err}");
    }

    #[test]
    fn optional_missing_dependency_does_not_block_ready_state() {
        let rows = vec![
            DepRow {
                name: "sing-box".to_string(),
                installed: Some("1.0".to_string()),
                target: "1.0".to_string(),
                ready: true,
                required: true,
            },
            DepRow {
                name: "iperf3".to_string(),
                installed: None,
                target: "3.22.2".to_string(),
                ready: false,
                required: false,
            },
        ];
        assert!(deps_ready_from_rows(&rows));
        let mut missing_required = rows.clone();
        missing_required[0].ready = false;
        assert!(!deps_ready_from_rows(&missing_required));
    }

    #[test]
    fn app_refresh_loads_settings_and_config() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = layout(&tmp);
        let mut current = settings::default_settings();
        current.tier = Tier { client: 3, server: 5 };
        settings::save_settings(&layout, &current).unwrap();
        let engine = Arc::new(Engine::new(layout.clone()).unwrap());
        let app = LlgApp::new(layout, Manifest::embedded().unwrap(), engine);
        assert_eq!(app.settings.tier, Tier { client: 3, server: 5 });
        assert!(app.config.is_some());
        assert!(app.deps_ready() == false);
        assert_eq!(app.active_tab, Tab::Config);
        assert!(app.traffic.is_none());
    }

    #[test]
    fn config_drift_detects_tier_and_apps_and_clears_on_revert() {
        let settings = settings::default_settings();
        let applied = AppliedConfig::from_settings(&settings);
        assert!(!config_drifted(false, Some(&applied), &settings));
        assert!(!config_drifted(true, None, &settings));
        assert!(!config_drifted(true, Some(&applied), &settings));

        let mut tier_changed = settings.clone();
        tier_changed.tier = Tier { client: 2, server: 2 };
        assert!(config_drifted(true, Some(&applied), &tier_changed));
        let mut reverted = tier_changed.clone();
        applied.apply_to(&mut reverted);
        assert!(!config_drifted(true, Some(&applied), &reverted));

        let mut apps_changed = settings.clone();
        apps_changed.apps.pop();
        assert!(config_drifted(true, Some(&applied), &apps_changed));
        let mut order_changed = settings.clone();
        order_changed.apps.reverse();
        assert!(config_drifted(true, Some(&applied), &order_changed));
    }

    #[test]
    fn restart_revert_gating_helpers() {
        assert!(restart_engine_enabled(false, true, true, true));
        assert!(!restart_engine_enabled(true, true, true, true));
        assert!(!restart_engine_enabled(false, false, true, true));
        assert!(!restart_engine_enabled(false, true, false, true));
        assert!(!restart_engine_enabled(false, true, true, false));
        assert!(revert_changes_enabled(false, true, true));
        assert!(!revert_changes_enabled(true, true, true));
        assert!(!revert_changes_enabled(false, false, true));
        assert!(!revert_changes_enabled(false, true, false));
    }

    #[test]
    fn revert_settings_restores_applied_tier_and_apps() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = layout(&tmp);
        let applied = AppliedConfig {
            tier: Tier { client: 2, server: 4 },
            apps: vec![RoutedApp {
                name: "CS2".to_string(),
                match_kind: AppMatch::ProgramName,
                value: "cs2".to_string(),
            }],
        };
        let mut changed = settings::default_settings();
        changed.tier = Tier { client: 7, server: 7 };
        changed.apps.clear();
        settings::save_settings(&layout, &changed).unwrap();
        let wg_before = fs::read(layout.wireguard_conf()).unwrap();

        revert_settings_to_applied(&layout, &applied).unwrap();
        let loaded = settings::load_settings(&layout).unwrap();
        assert_eq!(loaded.tier, applied.tier);
        assert_eq!(loaded.apps, applied.apps);
        assert_eq!(fs::read(layout.wireguard_conf()).unwrap(), wg_before);
    }

    #[test]
    fn engine_status_refresh_clears_stale_applied_config() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = layout(&tmp);
        let engine = Arc::new(Engine::new(layout.clone()).unwrap());
        let mut app = LlgApp::new(layout, Manifest::embedded().unwrap(), engine);
        let settings = settings::default_settings();
        app.settings = settings.clone();
        app.applied_config = Some(AppliedConfig::from_settings(&settings));
        app.engine_status.running = true;
        app.apply_engine_status(EngineStatus {
            running: true,
            supervisor_alive: true,
            children_alive: 0,
            tunnel_present: true,
        });
        assert!(app.applied_config.is_none());
        assert!(!config_drifted(
            app.engine_status.running,
            app.applied_config.as_ref(),
            &app.settings
        ));
    }

    #[test]
    fn gui_version_title_and_about_lines_include_compile_time_version() {
        let version = crate::VERSION;
        assert_eq!(app_display_name(), format!("LossLessGaming v{version}"));
        let lines = about_lines();
        assert!(lines.iter().any(|line| line.contains(&format!("v{version}"))));
        assert!(lines.iter().any(|line| line.contains(env::consts::OS)));
        assert!(lines.iter().any(|line| line.contains(env::consts::ARCH)));
        assert!(lines.iter().any(|line| line.contains("AGPL-3.0-or-later")));
        let links = about_links();
        assert!(links.iter().any(|(label, url)| {
            *label == "Project" && *url == "https://github.com/Snake-Host/llg"
        }));
        assert!(links.iter().any(|(label, url)| {
            *label == "Releases" && *url == "https://github.com/Snake-Host/llg/releases"
        }));
    }

    #[test]
    fn restart_and_revert_actions_require_running_engine() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = layout(&tmp);
        let engine = Arc::new(Engine::new(layout.clone()).unwrap());
        let manifest = Manifest::embedded().unwrap();
        for action in [Action::RestartEngine, Action::RevertConfig] {
            let err = run_action_inner(action, &layout, &manifest, &engine, &mut |_| {}).unwrap_err();
            assert!(err.contains("not running"), "error was: {err}");
        }
    }

    #[test]
    fn update_prompt_only_shows_when_available_and_not_dismissed() {
        let info = update::UpdateInfo {
            version: "0.2.4".to_string(),
            tag: "v0.2.4".to_string(),
            release_url: "https://example.invalid".to_string(),
            asset_name: "llg-0.2.4-linux-x86_64".to_string(),
            asset_url: "https://example.invalid/llg".to_string(),
            checksums_url: "https://example.invalid/SHA256SUMS".to_string(),
        };
        assert!(!should_show_update_prompt(None, false));
        assert!(should_show_update_prompt(Some(&info), false));
        assert!(!should_show_update_prompt(Some(&info), true));
    }

    #[test]
    fn server_tier_labels_use_s_prefix() {
        assert_eq!(server_tier_label(0), "S0");
        assert_eq!(server_tier_label(7), "S7");
    }
}
