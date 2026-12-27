//! Linux egui thin panel.

use crate::assets::Layout;
use eframe::egui;
use std::env;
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

struct LlgApp {
    layout: Layout,
}

impl LlgApp {
    fn new(layout: Layout) -> Self {
        Self { layout }
    }
}

impl eframe::App for LlgApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("LossLessGaming");
            ui.label("Route selected games through your WireGuard + UDPspeeder tunnel.");
            ui.add_space(12.0);

            ui.group(|ui| {
                ui.heading("Dependencies");
                ui.label("Throne, UDPspeeder, and sing-box will be installed here.");
            });
            ui.add_space(8.0);
            ui.group(|ui| {
                ui.heading("WireGuard");
                ui.label("Import a wireguard.conf to configure the tunnel.");
            });
            ui.add_space(8.0);
            ui.group(|ui| {
                ui.heading("Throne");
                ui.label("Start Throne to choose a tier and connect.");
            });
            ui.add_space(12.0);
            ui.label(format!("LLG home: {}", self.layout.home.display()));
        });
        ui.ctx().request_repaint_after(Duration::from_millis(200));
    }
}

pub fn run(layout: Layout) -> Result<(), String> {
    let display = env::var("DISPLAY").ok();
    let wayland = env::var("WAYLAND_DISPLAY").ok();
    require_display(display.as_deref(), wayland.as_deref())?;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([720.0, 560.0]),
        ..Default::default()
    };
    eframe::run_native(
        "LossLessGaming",
        options,
        Box::new(move |_cc| Ok(Box::new(LlgApp::new(layout)))),
    )
    .map_err(|err| format!("failed to start the LLG window: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
