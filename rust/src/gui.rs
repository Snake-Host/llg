//! Cross-platform egui thin panel.

use crate::assets::Layout;
use crate::deps;
use crate::platform;
use crate::manifest::{self, Manifest};
use crate::ops;
use crate::throne_db::{self, AppMatchKind, RoutedApp, TierSelection};
use crate::wgconfig::WgConfig;
use eframe::egui;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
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

#[derive(Clone, Debug)]
pub enum Action {
    InstallMissing,
    UpdateDependencies,
    StartThrone,
    StopThrone,
    ImportConfig(PathBuf),
    ResetToDefaults,
    AddApp {
        name: String,
        kind: AppMatchKind,
        value: String,
    },
    RemoveApp {
        rule_order: i64,
    },
    SetTier(TierSelection),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiEvent {
    Install(deps::InstallEvent),
    Finished(ActionOutcome),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActionOutcome {
    DepsInstalled,
    DepsUpdated(Vec<String>),
    ThroneStarted,
    ThroneStopped,
    ConfigImported,
    ResetDone,
    AppAdded,
    AppRemoved,
    TierSet,
}

fn run_action_inner(
    action: Action,
    layout: &Layout,
    manifest: &Manifest,
    throne_running: bool,
    emit: &mut dyn FnMut(UiEvent),
) -> Result<(ActionOutcome, Option<Manifest>), String> {
    match action {
        Action::InstallMissing => {
            ops::ensure_deps_installed(layout, manifest, &mut |event| {
                emit(UiEvent::Install(event))
            })?;
            Ok((ActionOutcome::DepsInstalled, None))
        }
        Action::UpdateDependencies => {
            let remote = Manifest::fetch(manifest::REMOTE_MANIFEST_URL).map_err(|err| {
                format!("Could not check for updates: {err}. Installed components are unchanged.")
            })?;
            let changed = ops::update_dependencies(layout, &remote, &mut |event| {
                emit(UiEvent::Install(event))
            })?;
            Ok((ActionOutcome::DepsUpdated(changed), Some(remote)))
        }
        Action::StartThrone => {
            ops::start_throne(layout, manifest)?;
            Ok((ActionOutcome::ThroneStarted, None))
        }
        Action::StopThrone => {
            ops::stop_throne(layout)?;
            Ok((ActionOutcome::ThroneStopped, None))
        }
        Action::ImportConfig(path) => {
            ops::import_wireguard_config_with_running(layout, &path, throne_running)?;
            Ok((ActionOutcome::ConfigImported, None))
        }
        Action::ResetToDefaults => {
            ops::reset_to_defaults_with_running(layout, throne_running)?;
            Ok((ActionOutcome::ResetDone, None))
        }
        Action::AddApp { name, kind, value } => {
            ops::add_routed_app_with_running(layout, &name, kind, &value, throne_running)?;
            Ok((ActionOutcome::AppAdded, None))
        }
        Action::RemoveApp { rule_order } => {
            ops::remove_routed_app_with_running(layout, rule_order, throne_running)?;
            Ok((ActionOutcome::AppRemoved, None))
        }
        Action::SetTier(selection) => {
            ops::set_tier_selection_with_running(layout, selection, throne_running)?;
            Ok((ActionOutcome::TierSet, None))
        }
    }
}

#[allow(dead_code)]
pub fn run_action(
    action: Action,
    layout: &Layout,
    manifest: &Manifest,
    emit: &mut dyn FnMut(UiEvent),
) -> Result<ActionOutcome, String> {
    run_action_with_running(action, layout, manifest, platform::throne_running_for_layout(layout), emit)
}

fn run_action_with_running(
    action: Action,
    layout: &Layout,
    manifest: &Manifest,
    throne_running: bool,
    emit: &mut dyn FnMut(UiEvent),
) -> Result<ActionOutcome, String> {
    run_action_inner(action, layout, manifest, throne_running, emit)
        .map(|(outcome, _)| outcome)
}

#[derive(Clone)]
struct DepRow {
    name: String,
    installed: Option<String>,
    target: String,
    ready: bool,
}

struct WorkerMessage {
    event: UiEvent,
    manifest: Option<Manifest>,
}

struct LlgApp {
    layout: Layout,
    manifest: Manifest,
    deps: Vec<DepRow>,
    config: Option<WgConfig>,
    db_configured: bool,
    throne_running: bool,
    tunnel_present: bool,
    vps_addr: Option<String>,
    prereq_notes: Vec<String>,
    suggested_config: Option<PathBuf>,
    routed_apps: Vec<RoutedApp>,
    tier_selection: TierSelection,
    add_dialog_open: bool,
    process_list: Vec<platform::RunningProcess>,
    process_search: String,
    selected_process: Option<usize>,
    browsed_path: Option<PathBuf>,
    match_kind: AppMatchKind,
    busy: bool,
    message: Option<String>,
    error: Option<String>,
    progress: Option<String>,
    pending_reset_confirmation: bool,
    last_throne_check: Option<Instant>,
    state_rx: Option<mpsc::Receiver<(bool, bool)>>,
    worker_rx: Option<mpsc::Receiver<WorkerMessage>>,
}

impl LlgApp {
    fn new(layout: Layout, manifest: Manifest) -> Self {
        let legacy = platform::legacy_throne_db_path(&layout);
        let sidecar = crate::sidecar_wg_config().ok().filter(|path| path.is_file());
        let running = platform::throne_running_for_layout(&layout) || platform::any_throne_running();
        Self::new_with_sources(layout, manifest, legacy.as_deref(), sidecar, running)
    }

    fn new_with_sources(
        layout: Layout,
        manifest: Manifest,
        legacy_db: Option<&Path>,
        sidecar: Option<PathBuf>,
        throne_running: bool,
    ) -> Self {
        let mut migration_error = None;
        if !throne_running {
            if let Some(legacy_db) = legacy_db {
                if !platform::portable_throne_db_path(&layout).is_file() {
                    match platform::migrate_legacy_db(&layout, Some(legacy_db)) {
                        Ok(true) => {
                            let saved = layout.wireguard_conf();
                            if saved.is_file() {
                                match crate::wgconfig::parse_wg_config(&saved) {
                                    Ok(wg) => {
                                        let vps_addr = wg.resolve_vps_addr();
                                        if let Err(err) =
                                            throne_db::apply_config(&layout, &wg, &vps_addr)
                                        {
                                            migration_error = Some(format!(
                                                "Migrated the old Throne database, but could not repair it from the saved WireGuard config: {err}"
                                            ));
                                        }
                                    }
                                    Err(err) => {
                                        migration_error = Some(format!(
                                            "Migrated the old Throne database, but the saved WireGuard config is invalid: {err}"
                                        ));
                                    }
                                }
                            }
                        }
                        Ok(false) => {}
                        Err(err) => {
                            migration_error = Some(format!(
                                "Could not migrate the old Throne database: {err}"
                            ));
                        }
                    }
                }
            }
        }
        let suggested_config = if layout.wireguard_conf().is_file() {
            None
        } else {
            sidecar.filter(|path| path.is_file())
        };
        let mut app = Self {
            layout,
            manifest,
            deps: Vec::new(),
            config: None,
            db_configured: false,
            throne_running: false,
            tunnel_present: false,
            vps_addr: None,
            prereq_notes: Vec::new(),
            suggested_config,
            routed_apps: Vec::new(),
            tier_selection: TierSelection { client: 0, server: 1 },
            add_dialog_open: false,
            process_list: Vec::new(),
            process_search: String::new(),
            selected_process: None,
            browsed_path: None,
            match_kind: AppMatchKind::ProgramName,
            busy: false,
            message: None,
            error: migration_error,
            progress: None,
            pending_reset_confirmation: false,
            last_throne_check: None,
            state_rx: None,
            worker_rx: None,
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
            });
        }
        self.deps = rows;
        self.config = ops::config_summary(&self.layout);
        self.vps_addr = self.config.as_ref().map(|wg| wg.resolve_vps_addr());
        if self.config.is_some() {
            self.suggested_config = None;
        }
        self.db_configured =
            throne_db::is_configured(&platform::portable_throne_db_path(&self.layout));
        self.throne_running = platform::throne_running_for_layout(&self.layout);
        self.tunnel_present = platform::tunnel_present_for_layout(&self.layout);
        self.prereq_notes = platform::prerequisite_guidance();
        self.routed_apps = ops::list_routed_apps(&self.layout).unwrap_or_default();
        self.tier_selection = ops::get_tier_selection(&self.layout)
            .ok()
            .flatten()
            .unwrap_or(TierSelection { client: 0, server: 1 });
    }

    fn can_edit_routing(&self) -> bool {
        !self.busy && !self.throne_running && !self.tunnel_present && self.db_configured
    }

    fn apply_throne_state(&mut self, running: bool, tunnel: bool) {
        if running != self.throne_running || tunnel != self.tunnel_present {
            self.throne_running = running;
            self.tunnel_present = tunnel;
            if !running && !tunnel {
                self.refresh();
            }
        }
    }

    fn poll_throne_state(&mut self, ctx: &egui::Context) {
        if self.state_rx.is_none() {
            if self.busy {
                return;
            }
            let now = Instant::now();
            if !should_poll_throne(self.last_throne_check, now) {
                return;
            }
            self.last_throne_check = Some(now);
            let (tx, rx) = mpsc::channel::<(bool, bool)>();
            let layout = self.layout.clone();
            let ctx = ctx.clone();
            thread::spawn(move || {
                let running = platform::throne_running_for_layout(&layout);
                let tunnel = platform::tunnel_present_for_layout(&layout);
                let _ = tx.send((running, tunnel));
                ctx.request_repaint();
            });
            self.state_rx = Some(rx);
        }
        let received = match self.state_rx.as_ref() {
            Some(rx) => match rx.try_recv() {
                Ok(state) => Some(Ok(state)),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => Some(Err(())),
            },
            None => None,
        };
        match received {
            Some(Ok((running, tunnel))) => {
                self.state_rx = None;
                self.apply_throne_state(running, tunnel);
            }
            Some(Err(())) => {
                self.state_rx = None;
            }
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

    fn candidate_already_routed(&self, kind: AppMatchKind, value: &str) -> bool {
        self.routed_apps
            .iter()
            .any(|app| app.kind == kind && app.values.iter().any(|item| item == value))
    }

    fn deps_ready(&self) -> bool {
        !self.deps.is_empty() && self.deps.iter().all(|dep| dep.ready)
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
        let layout = self.layout.clone();
        let manifest = self.manifest.clone();
        let ctx = ctx.clone();
        let needs_running_check = matches!(
            &action,
            Action::ImportConfig(_)
                | Action::ResetToDefaults
                | Action::AddApp { .. }
                | Action::RemoveApp { .. }
                | Action::SetTier(_)
        );
        thread::spawn(move || {
            let emit_tx = tx.clone();
            let mut emit = |event: UiEvent| {
                let _ = emit_tx.send(WorkerMessage {
                    event,
                    manifest: None,
                });
            };
            let running = if needs_running_check {
                platform::throne_running_for_layout(&layout)
            } else {
                false
            };
            match run_action_inner(action, &layout, &manifest, running, &mut emit) {
                Ok((outcome, new_manifest)) => {
                    let _ = tx.send(WorkerMessage {
                        event: UiEvent::Finished(outcome),
                        manifest: new_manifest,
                    });
                }
                Err(err) => {
                    let _ = tx.send(WorkerMessage {
                        event: UiEvent::Failed(err),
                        manifest: None,
                    });
                }
            }
            ctx.request_repaint();
        });
        self.worker_rx = Some(rx);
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
            match message.event {
                UiEvent::Install(event) => {
                    self.progress = Some(describe_install_event(&event));
                    if matches!(event, deps::InstallEvent::Done { .. }) {
                        self.refresh();
                    }
                }
                UiEvent::Finished(outcome) => {
                    self.busy = false;
                    self.worker_rx = None;
                    self.progress = None;
                    if let Some(manifest) = message.manifest {
                        self.manifest = manifest;
                    }
                    let state_only = matches!(
                        &outcome,
                        ActionOutcome::ThroneStarted | ActionOutcome::ThroneStopped
                    );
                    let refreshed_for_tier = matches!(&outcome, ActionOutcome::TierSet);
                    if refreshed_for_tier {
                        self.refresh();
                    }
                    if matches!(&outcome, ActionOutcome::ThroneStarted) {
                        self.throne_running = true;
                        self.tunnel_present = true;
                        self.last_throne_check = None;
                    } else if matches!(&outcome, ActionOutcome::ThroneStopped) {
                        self.throne_running = false;
                        self.tunnel_present = false;
                        self.last_throne_check = None;
                    }
                    self.message = Some(match outcome {
                        ActionOutcome::DepsInstalled => "Dependencies installed.".to_string(),
                        ActionOutcome::DepsUpdated(changed) if changed.is_empty() => {
                            "Everything is up to date.".to_string()
                        }
                        ActionOutcome::DepsUpdated(changed) => {
                            format!("Updated: {}.", changed.join(", "))
                        }
                        ActionOutcome::ThroneStarted => "Throne started.".to_string(),
                        ActionOutcome::ThroneStopped => "Throne stopped.".to_string(),
                        ActionOutcome::ConfigImported => {
                            "WireGuard config imported.".to_string()
                        }
                        ActionOutcome::ResetDone => {
                            "Defaults restored. Your WireGuard config was kept.".to_string()
                        }
                        ActionOutcome::AppAdded => "Application added.".to_string(),
                        ActionOutcome::AppRemoved => "Application removed.".to_string(),
                        ActionOutcome::TierSet => format!(
                            "Tier set to C{}-S{}. Start Throne will auto-start it.",
                            self.tier_selection.client, self.tier_selection.server
                        ),
                    });
                    if !state_only && !refreshed_for_tier {
                        self.refresh();
                    }
                }
                UiEvent::Failed(err) => {
                    self.busy = false;
                    self.worker_rx = None;
                    self.progress = None;
                    self.error = Some(err);
                    self.refresh();
                }
            }
        }
        if disconnected && self.busy {
            self.busy = false;
            self.worker_rx = None;
            self.progress = None;
            self.error = Some("Background operation stopped unexpectedly.".to_string());
        } else if disconnected {
            self.worker_rx = None;
        }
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
    const LABELS: [&str; 8] = ["1:0", "1:1", "1:5", "1:10", "1:20", "1:50", "1:100", "1:200"];
    LABELS.get(index as usize).copied().unwrap_or("1:0")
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
    match_kind: AppMatchKind,
) -> Option<(String, String)> {
    if let Some(index) = selected_process {
        let process = processes.get(index)?;
        let value = match match_kind {
            AppMatchKind::ProgramName => process.name.clone(),
            AppMatchKind::ExactPath => process.path.clone(),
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
            AppMatchKind::ProgramName => name.clone(),
            AppMatchKind::ExactPath => canonical.to_string_lossy().to_string(),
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

const THRONE_POLL_INTERVAL: Duration = Duration::from_millis(750);

fn start_throne_enabled(busy: bool, deps_ready: bool, throne_running: bool) -> bool {
    !busy && deps_ready && !throne_running
}

fn stop_throne_enabled(busy: bool, throne_running: bool, tunnel_present: bool) -> bool {
    !busy && (throne_running || tunnel_present)
}

fn should_poll_throne(last: Option<Instant>, now: Instant) -> bool {
    last.map(|checked| now.duration_since(checked) >= THRONE_POLL_INTERVAL)
        .unwrap_or(true)
}

fn remap_process_selection(
    processes: &[platform::RunningProcess],
    previous: Option<&platform::RunningProcess>,
) -> Option<usize> {
    previous.and_then(|target| processes.iter().position(|process| process == target))
}

fn db_state_hint(db_configured: bool, has_config: bool) -> Option<&'static str> {
    if db_configured {
        None
    } else if has_config {
        Some("Throne database needs Reset to defaults.")
    } else {
        Some("Import a WireGuard config first.")
    }
}

impl eframe::App for LlgApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_worker();
        self.poll_throne_state(&ctx);
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("LossLessGaming");
            ui.label("Route selected games through your WireGuard + UDPspeeder tunnel.");
            ui.add_space(8.0);
            egui::ScrollArea::vertical().show(ui, |ui| {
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
                                ui.colored_label(
                                    egui::Color32::from_rgb(40, 160, 70),
                                    "ready",
                                );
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
                            self.start_worker(Action::InstallMissing, &ctx);
                        }
                        if ui
                            .add_enabled(!self.busy, egui::Button::new("Check for updates"))
                            .clicked()
                        {
                            self.start_worker(Action::UpdateDependencies, &ctx);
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
                            ui.label(format!(
                                "Found wireguard.conf at {}",
                                path.display()
                            ));
                            if ui
                                .add_enabled(
                                    !self.busy,
                                    egui::Button::new("Use this wireguard.conf"),
                                )
                                .clicked()
                            {
                                self.start_worker(Action::ImportConfig(path), &ctx);
                            }
                        }
                    }
                    if ui
                        .add_enabled(!self.busy, egui::Button::new("Import wireguard.conf..."))
                        .clicked()
                    {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("WireGuard", &["conf"])
                            .pick_file()
                        {
                            self.start_worker(Action::ImportConfig(path), &ctx);
                        }
                    }
                });
                ui.add_space(8.0);
                ui.group(|ui| {
                    ui.heading("Routing tier");
                    let can_edit = self.can_edit_routing();
                    let mut requested_tier: Option<TierSelection> = None;
                    ui.add_enabled_ui(can_edit, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Client (upload):");
                            egui::ComboBox::from_id_salt("client_tier")
                                .selected_text(format!("C{}", self.tier_selection.client))
                                .show_ui(ui, |ui| {
                                    for client in 0..=7u8 {
                                        if ui
                                            .selectable_label(
                                                self.tier_selection.client == client,
                                                format!("C{client}"),
                                            )
                                            .clicked()
                                            && client != self.tier_selection.client
                                        {
                                            requested_tier = Some(TierSelection {
                                                client,
                                                server: self.tier_selection.server,
                                            });
                                        }
                                    }
                                });
                            ui.label("Server (download):");
                            egui::ComboBox::from_id_salt("server_tier")
                                .selected_text(format!("T{}", self.tier_selection.server))
                                .show_ui(ui, |ui| {
                                    for server in 0..=7u8 {
                                        if ui
                                            .selectable_label(
                                                self.tier_selection.server == server,
                                                format!("T{server}"),
                                            )
                                            .clicked()
                                            && server != self.tier_selection.server
                                        {
                                            requested_tier = Some(TierSelection {
                                                client: self.tier_selection.client,
                                                server,
                                            });
                                        }
                                    }
                                });
                        });
                    });
                    ui.label(format!(
                        "Selected profile: C{}-S{} — upload C{} ({}), download S{} ({})",
                        self.tier_selection.client,
                        self.tier_selection.server,
                        self.tier_selection.client,
                        tier_fec_label(self.tier_selection.client),
                        self.tier_selection.server,
                        tier_fec_label(self.tier_selection.server),
                    ));
                    if let Some(hint) = db_state_hint(self.db_configured, self.config.is_some()) {
                        ui.label(hint);
                    } else if self.throne_running || self.tunnel_present {
                        ui.label("Stop Throne to change tiers and applications.");
                    }
                    if let Some(selection) = requested_tier {
                        self.start_worker(Action::SetTier(selection), &ctx);
                    }
                });
                ui.add_space(8.0);
                ui.group(|ui| {
                    ui.heading("Applications");
                    let can_edit = self.can_edit_routing();
                    let apps = self.routed_apps.clone();
                    if apps.is_empty() {
                        ui.label("No applications routed yet.");
                    }
                    for app in apps {
                        ui.horizontal(|ui| {
                            let kind_label = match app.kind {
                                AppMatchKind::ProgramName => "program name",
                                AppMatchKind::ExactPath => "path",
                            };
                            ui.label(format!("{} — {}: {}", app.name, kind_label, app.value));
                            if ui
                                .add_enabled(can_edit, egui::Button::new("Remove"))
                                .clicked()
                            {
                                self.start_worker(Action::RemoveApp { rule_order: app.rule_order }, &ctx);
                            }
                        });
                    }
                    if ui
                        .add_enabled(
                            !self.busy && can_edit && !self.add_dialog_open,
                            egui::Button::new("Add application..."),
                        )
                        .clicked()
                    {
                        self.add_dialog_open = true;
                        self.process_search.clear();
                        self.selected_process = None;
                        self.browsed_path = None;
                        self.match_kind = AppMatchKind::ProgramName;
                        self.refresh_process_list();
                    }
                    if let Some(hint) = db_state_hint(self.db_configured, self.config.is_some()) {
                        ui.label(hint);
                    } else if self.throne_running || self.tunnel_present {
                        ui.label("Stop Throne to change tiers and applications.");
                    }
                });
                ui.add_space(8.0);
                ui.group(|ui| {
                    ui.heading("Throne");
                    if self.throne_running {
                        ui.label("Throne is running.");
                    } else if self.tunnel_present {
                        ui.label("LLG tunnel service is still running.");
                    } else {
                        ui.label("Throne is not running.");
                    }
                    let ready = self.deps_ready();
                    if !ready {
                        ui.label("Install dependencies before starting Throne.");
                    }
                    let mut start_clicked = false;
                    let mut stop_clicked = false;
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                start_throne_enabled(self.busy, ready, self.throne_running),
                                egui::Button::new("Start Throne"),
                            )
                            .clicked()
                        {
                            start_clicked = true;
                        }
                        if ui
                            .add_enabled(
                                stop_throne_enabled(
                                    self.busy,
                                    self.throne_running,
                                    self.tunnel_present,
                                ),
                                egui::Button::new("Stop Throne"),
                            )
                            .clicked()
                        {
                            stop_clicked = true;
                        }
                    });
                    if start_clicked {
                        self.start_worker(Action::StartThrone, &ctx);
                    }
                    if stop_clicked {
                        self.start_worker(Action::StopThrone, &ctx);
                    }
                    for note in &self.prereq_notes {
                        ui.label(egui::RichText::new(note).small());
                    }
                });
                ui.add_space(8.0);
                if ui
                    .add_enabled(!self.busy, egui::Button::new("Reset to defaults"))
                    .clicked()
                {
                    self.pending_reset_confirmation = true;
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
        if self.pending_reset_confirmation {
            let mut open = true;
            egui::Window::new("Reset to defaults")
                .collapsible(false)
                .resizable(false)
                .open(&mut open)
                .show(&ctx, |ui| {
                    ui.label(
                        "This restores default Throne settings and routing. A backup is created first. Your WireGuard config is kept.",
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
        ctx.request_repaint_after(if self.busy {
            Duration::from_millis(100)
        } else {
            Duration::from_millis(300)
        });
    }
}

impl LlgApp {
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
                    ui.radio_value(&mut match_kind, AppMatchKind::ProgramName, "Program name");
                    ui.radio_value(&mut match_kind, AppMatchKind::ExactPath, "Exact path");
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
                            AppMatchKind::ProgramName => "program name",
                            AppMatchKind::ExactPath => "path",
                        };
                        ui.label(format!("Will route: {} — {}: {}", name, kind_label, value));
                        duplicate = self.candidate_already_routed(match_kind, value);
                        if duplicate {
                            ui.label("That application is already routed.");
                        } else if !can_edit {
                            ui.label("Close Throne or import a WireGuard config before adding applications.");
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
                    let add_enabled =
                        can_edit && !self.busy && preview.is_some() && !duplicate;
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

pub fn run(layout: Layout) -> Result<(), String> {
    let display = env::var("DISPLAY").ok();
    let wayland = env::var("WAYLAND_DISPLAY").ok();
    require_display(display.as_deref(), wayland.as_deref())?;
    let manifest = Manifest::embedded()?;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([720.0, 720.0]),
        ..Default::default()
    };
    eframe::run_native(
        "LossLessGaming",
        options,
        Box::new(move |_cc| Ok(Box::new(LlgApp::new(layout, manifest)))),
    )
    .map_err(|err| format!("failed to start the LLG window: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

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

    fn gui_test_layout(tmp: &tempfile::TempDir) -> Layout {
        Layout::new(tmp.path().join("home"))
    }

    fn copy_template_db(layout: &Layout) {
        let db = crate::platform::portable_throne_db_path(layout);
        fs::create_dir_all(db.parent().unwrap()).unwrap();
        let template =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../client/config/throne-template.db");
        fs::copy(template, &db).unwrap();
    }

    #[test]
    fn run_action_import_config_emits_finished() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = gui_test_layout(&tmp);
        copy_template_db(&layout);
        let conf = tmp.path().join("wireguard.conf");
        fs::write(
            &conf,
            "[Interface]\nPrivateKey = priv\nAddress = 10.0.0.2/32\n[Peer]\nPublicKey = pub\nEndpoint = 203.0.113.1:51820\n",
        )
        .unwrap();
        let manifest = crate::manifest::Manifest::embedded().unwrap();
        let mut events = Vec::new();
        let outcome =
            run_action_with_running(
                Action::ImportConfig(conf),
                &layout,
                &manifest,
                false,
                &mut |event| events.push(event),
            )
            .unwrap();
        assert_eq!(outcome, ActionOutcome::ConfigImported);
        let db = crate::platform::portable_throne_db_path(&layout);
        assert!(crate::throne_db::is_configured(&db));
    }

    #[test]
    fn app_refresh_caches_vps_addr() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = gui_test_layout(&tmp);
        fs::create_dir_all(layout.wireguard_conf().parent().unwrap()).unwrap();
        fs::write(
            layout.wireguard_conf(),
            "[Interface]\nPrivateKey = priv\nAddress = 10.0.0.2/32\n[Peer]\nPublicKey = pub\nEndpoint = 203.0.113.1:51820\n",
        )
        .unwrap();
        let manifest = crate::manifest::Manifest::embedded().unwrap();
        let app = LlgApp::new_with_sources(layout, manifest, None, None, false);
        assert_eq!(app.vps_addr.as_deref(), Some("203.0.113.1"));
    }

    #[test]
    fn new_app_migrates_legacy_db_and_discovers_sidecar_config() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = gui_test_layout(&tmp);
        let legacy_db = tmp.path().join("legacy/config/throne.db");
        fs::create_dir_all(legacy_db.parent().unwrap()).unwrap();
        let template =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../client/config/throne-template.db");
        fs::copy(template, &legacy_db).unwrap();
        let sidecar = tmp.path().join("wireguard.conf");
        fs::write(
            &sidecar,
            "[Interface]\nPrivateKey = priv\nAddress = 10.0.0.2/32\n[Peer]\nPublicKey = pub\nEndpoint = 203.0.113.1:51820\n",
        )
        .unwrap();
        let manifest = crate::manifest::Manifest::embedded().unwrap();
        let app = LlgApp::new_with_sources(
            layout.clone(),
            manifest,
            Some(&legacy_db),
            Some(sidecar.clone()),
            false,
        );
        assert!(crate::platform::portable_throne_db_path(&layout).is_file());
        assert_eq!(app.suggested_config.as_deref(), Some(sidecar.as_path()));
    }

    #[test]
    fn run_action_start_throne_fails_without_deps() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = gui_test_layout(&tmp);
        let manifest = crate::manifest::Manifest::embedded().unwrap();
        let err = run_action_with_running(Action::StartThrone, &layout, &manifest, false, &mut |_| {}).unwrap_err();
        let lower = err.to_lowercase();
        assert!(lower.contains("setup") || lower.contains("update"), "error was: {err}");
    }
    #[test]
    fn tier_fec_label_and_process_filter() {
        let expected = ["1:0", "1:1", "1:5", "1:10", "1:20", "1:50", "1:100", "1:200"];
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
    fn run_action_add_remove_app_and_set_tier() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = gui_test_layout(&tmp);
        copy_template_db(&layout);
        let manifest = crate::manifest::Manifest::embedded().unwrap();
        let outcome = run_action_with_running(
            Action::AddApp {
                name: "Dota 2".to_string(),
                kind: crate::throne_db::AppMatchKind::ProgramName,
                value: "dota2".to_string(),
            },
            &layout,
            &manifest,
            false,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(outcome, ActionOutcome::AppAdded);
        let apps = ops::list_routed_apps(&layout).unwrap();
        let added = apps.iter().find(|app| app.value == "dota2").unwrap();
        let rule_order = added.rule_order;
        let outcome = run_action_with_running(
            Action::RemoveApp { rule_order },
            &layout,
            &manifest,
            false,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(outcome, ActionOutcome::AppRemoved);
        assert!(!ops::list_routed_apps(&layout)
            .unwrap()
            .iter()
            .any(|app| app.value == "dota2"));

        let outcome = run_action_with_running(
            Action::SetTier(crate::throne_db::TierSelection { client: 3, server: 5 }),
            &layout,
            &manifest,
            false,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(outcome, ActionOutcome::TierSet);
        assert_eq!(
            ops::get_tier_selection(&layout).unwrap(),
            Some(crate::throne_db::TierSelection { client: 3, server: 5 })
        );
        let db = crate::platform::portable_throne_db_path(&layout);
        let conn = rusqlite::Connection::open(&db).unwrap();
        let remember_enable: String = conn
            .query_row("SELECT value FROM settings WHERE key = 'remember_enable'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(remember_enable, "true");
    }

    #[test]
    fn run_action_app_and_tier_refuse_when_throne_running() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = gui_test_layout(&tmp);
        copy_template_db(&layout);
        let manifest = crate::manifest::Manifest::embedded().unwrap();
        let err = run_action_with_running(
            Action::AddApp {
                name: "Dota 2".to_string(),
                kind: crate::throne_db::AppMatchKind::ProgramName,
                value: "dota2".to_string(),
            },
            &layout,
            &manifest,
            true,
            &mut |_| {},
        )
        .unwrap_err();
        assert_eq!(err, "Throne is running. Close it completely, then try again.");
        let err = run_action_with_running(
            Action::SetTier(crate::throne_db::TierSelection { client: 1, server: 2 }),
            &layout,
            &manifest,
            true,
            &mut |_| {},
        )
        .unwrap_err();
        assert_eq!(err, "Throne is running. Close it completely, then try again.");
        assert_eq!(ops::list_routed_apps(&layout).unwrap().len(), 2);
        assert_eq!(ops::get_tier_selection(&layout).unwrap(), None);
    }

    #[test]
    fn app_refresh_caches_apps_and_tier() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = gui_test_layout(&tmp);
        copy_template_db(&layout);
        ops::add_routed_app_with_running(
            &layout,
            "Dota 2",
            crate::throne_db::AppMatchKind::ProgramName,
            "dota2",
            false,
        )
        .unwrap();
        ops::set_tier_selection_with_running(
            &layout,
            crate::throne_db::TierSelection { client: 3, server: 5 },
            false,
        )
        .unwrap();
        let manifest = crate::manifest::Manifest::embedded().unwrap();
        let app = LlgApp::new_with_sources(layout, manifest, None, None, false);
        assert_eq!(app.routed_apps.len(), 3);
        assert!(app.routed_apps.iter().any(|app| app.value == "dota2"));
        assert_eq!(
            app.tier_selection,
            crate::throne_db::TierSelection { client: 3, server: 5 }
        );
    }

    #[test]
    fn candidate_duplicate_check_uses_exact_values() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = gui_test_layout(&tmp);
        copy_template_db(&layout);
        ops::add_routed_app_with_running(
            &layout,
            "Game",
            crate::throne_db::AppMatchKind::ExactPath,
            "/opt/My Games, Inc/game",
            false,
        )
        .unwrap();
        let manifest = crate::manifest::Manifest::embedded().unwrap();
        let app = LlgApp::new_with_sources(layout, manifest, None, None, false);
        let kind = crate::throne_db::AppMatchKind::ExactPath;
        assert!(app.candidate_already_routed(kind, "/opt/My Games, Inc/game"));
        assert!(!app.candidate_already_routed(kind, "/opt/My Games"));
        assert!(!app.candidate_already_routed(kind, "/opt/Inc/game"));
    }

    #[test]
    fn should_poll_throne_throttles_checks() {
        let now = std::time::Instant::now();
        assert!(should_poll_throne(None, now));
        assert!(!should_poll_throne(
            Some(now),
            now + Duration::from_millis(300)
        ));
        assert!(should_poll_throne(
            Some(now),
            now + Duration::from_millis(800)
        ));
    }

    #[test]
    fn remap_process_selection_matches_identity() {
        let proc_a = platform::RunningProcess {
            name: "a".to_string(),
            path: "/usr/bin/a".to_string(),
        };
        let proc_b = platform::RunningProcess {
            name: "b".to_string(),
            path: "/usr/bin/b".to_string(),
        };
        let proc_c = platform::RunningProcess {
            name: "c".to_string(),
            path: "/usr/bin/c".to_string(),
        };
        let new_list = vec![proc_c.clone(), proc_b.clone(), proc_a];
        assert_eq!(remap_process_selection(&new_list, Some(&proc_b)), Some(1));
        let gone = platform::RunningProcess {
            name: "gone".to_string(),
            path: "/usr/bin/gone".to_string(),
        };
        assert_eq!(remap_process_selection(&new_list, Some(&gone)), None);
        assert_eq!(remap_process_selection(&new_list, None), None);
    }

    #[test]
    fn db_state_hint_matches_config_and_db() {
        assert_eq!(
            db_state_hint(false, false),
            Some("Import a WireGuard config first.")
        );
        assert_eq!(
            db_state_hint(false, true),
            Some("Throne database needs Reset to defaults.")
        );
        assert_eq!(db_state_hint(true, false), None);
        assert_eq!(db_state_hint(true, true), None);
    }

    #[test]
    fn run_action_stop_throne_errors_when_not_running() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = gui_test_layout(&tmp);
        let manifest = crate::manifest::Manifest::embedded().unwrap();
        let err = run_action_with_running(Action::StopThrone, &layout, &manifest, false, &mut |_| {})
            .unwrap_err();
        assert!(err.contains("not running"), "error was: {err}");
    }

    #[test]
    fn throne_button_gating_accounts_for_orphan_tunnel() {
        assert!(!stop_throne_enabled(false, false, false));
        assert!(stop_throne_enabled(false, true, false));
        assert!(stop_throne_enabled(false, false, true));
        assert!(!stop_throne_enabled(true, true, true));
        assert!(start_throne_enabled(false, true, false));
        assert!(!start_throne_enabled(false, true, true));
        assert!(!start_throne_enabled(false, false, false));
    }


    #[test]
    fn new_app_migrates_and_repairs_legacy_db_with_saved_config() {
        let tmp = tempfile::TempDir::new().unwrap();
        let layout = gui_test_layout(&tmp);
        fs::create_dir_all(layout.wireguard_conf().parent().unwrap()).unwrap();
        fs::write(
            layout.wireguard_conf(),
            "[Interface]\nPrivateKey = priv\nAddress = 10.0.0.2/32\n[Peer]\nPublicKey = pub\nEndpoint = 203.0.113.1:51820\n",
        )
        .unwrap();
        let legacy_db = tmp.path().join("legacy/config/throne.db");
        fs::create_dir_all(legacy_db.parent().unwrap()).unwrap();
        let template =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../client/config/throne-template.db");
        fs::copy(template, &legacy_db).unwrap();
        {
            let conn = rusqlite::Connection::open(&legacy_db).unwrap();
            conn.execute(
                "INSERT INTO route_rules (route_profile_id, rule_order, name, process_name_json, outbound_id) VALUES (5, 99, 'LegacyCustom', '[\"javaw.exe\"]', 64)",
                [],
            )
            .unwrap();
        }
        let manifest = crate::manifest::Manifest::embedded().unwrap();
        let app = LlgApp::new_with_sources(
            layout.clone(),
            manifest,
            Some(&legacy_db),
            None,
            false,
        );
        assert!(app.error.is_none(), "error was: {:?}", app.error);
        assert!(app.db_configured);
        let apps = ops::list_routed_apps(&layout).unwrap();
        assert!(apps.iter().any(|app| app.name == "LegacyCustom"));
        assert!(layout.wireguard_conf().is_file());
    }

}
