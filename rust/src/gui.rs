//! Linux egui thin panel.

use crate::assets::Layout;
use crate::deps;
use crate::linux;
use crate::manifest::{self, Manifest};
use crate::ops;
use crate::throne_db;
use crate::wgconfig::WgConfig;
use eframe::egui;
use std::env;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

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
    ImportConfig(PathBuf),
    ResetToDefaults,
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
    ConfigImported,
    ResetDone,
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
        Action::ImportConfig(path) => {
            ops::import_wireguard_config_with_running(layout, &path, throne_running)?;
            Ok((ActionOutcome::ConfigImported, None))
        }
        Action::ResetToDefaults => {
            ops::reset_to_defaults_with_running(layout, throne_running)?;
            Ok((ActionOutcome::ResetDone, None))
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
    run_action_with_running(action, layout, manifest, linux::throne_running_for_layout(layout), emit)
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
    vps_addr: Option<String>,
    prereq_notes: Vec<String>,
    suggested_config: Option<PathBuf>,
    busy: bool,
    message: Option<String>,
    error: Option<String>,
    progress: Option<String>,
    pending_reset_confirmation: bool,
    worker_rx: Option<mpsc::Receiver<WorkerMessage>>,
}

impl LlgApp {
    fn new(layout: Layout, manifest: Manifest) -> Self {
        let legacy = linux::legacy_throne_db_path();
        let sidecar = crate::sidecar_wg_config().ok().filter(|path| path.is_file());
        let running = linux::throne_running_for_layout(&layout) || linux::any_throne_running();
        Self::new_with_sources(layout, manifest, legacy.as_deref(), sidecar, running)
    }

    fn new_with_sources(
        layout: Layout,
        manifest: Manifest,
        legacy_db: Option<&Path>,
        sidecar: Option<PathBuf>,
        throne_running: bool,
    ) -> Self {
        if !throne_running {
            let _ = linux::migrate_legacy_db(&layout, legacy_db);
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
            vps_addr: None,
            prereq_notes: Vec::new(),
            suggested_config,
            busy: false,
            message: None,
            error: None,
            progress: None,
            pending_reset_confirmation: false,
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
            throne_db::is_configured(&linux::portable_throne_db_path(&self.layout));
        self.throne_running = linux::throne_running_for_layout(&self.layout);
        self.prereq_notes = linux::prerequisite_guidance();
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
        thread::spawn(move || {
            let emit_tx = tx.clone();
            let mut emit = |event: UiEvent| {
                let _ = emit_tx.send(WorkerMessage {
                    event,
                    manifest: None,
                });
            };
            let running = linux::throne_running_for_layout(&layout);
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
                    self.message = Some(match outcome {
                        ActionOutcome::DepsInstalled => "Dependencies installed.".to_string(),
                        ActionOutcome::DepsUpdated(changed) if changed.is_empty() => {
                            "Everything is up to date.".to_string()
                        }
                        ActionOutcome::DepsUpdated(changed) => {
                            format!("Updated: {}.", changed.join(", "))
                        }
                        ActionOutcome::ThroneStarted => "Throne started.".to_string(),
                        ActionOutcome::ConfigImported => {
                            "WireGuard config imported.".to_string()
                        }
                        ActionOutcome::ResetDone => {
                            "Defaults restored. Your WireGuard config was kept.".to_string()
                        }
                    });
                    self.refresh();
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
        deps::InstallEvent::Extracting { component } => {
            format!("{component}: extracting...")
        }
        deps::InstallEvent::Done { component } => format!("{component}: ready"),
    }
}

impl eframe::App for LlgApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.poll_worker();
        let ctx = ui.ctx().clone();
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
                            ui.label(format!(
                                "installed {} / target {}",
                                dep.installed.as_deref().unwrap_or("none"),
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
                    ui.heading("Throne");
                    ui.label(if self.throne_running {
                        "Throne is running."
                    } else {
                        "Throne is not running."
                    });
                    let ready = self.deps_ready();
                    if !ready {
                        ui.label("Install dependencies before starting Throne.");
                    }
                    if ui
                        .add_enabled(!self.busy && ready, egui::Button::new("Start Throne"))
                        .clicked()
                    {
                        self.start_worker(Action::StartThrone, &ctx);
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
        let db = crate::linux::portable_throne_db_path(layout);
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
        let db = crate::linux::portable_throne_db_path(&layout);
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
        assert!(crate::linux::portable_throne_db_path(&layout).is_file());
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
}
