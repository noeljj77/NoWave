use crate::config::Config;
use crate::soloist::{Cmd, Event, Proc};
use egui::{Color32, RichText};
use std::sync::mpsc::Receiver;
use tokio::sync::mpsc::UnboundedSender;

const DOWNLOADS_URL: &str =
    "https://developer.spotify.com/documentation/soloist/reference/downloads-and-updates";

const GREY: Color32 = Color32::from_rgb(140, 140, 150);
const AMBER: Color32 = Color32::from_rgb(232, 170, 60);
const BLUE: Color32 = Color32::from_rgb(90, 150, 255);
const RED: Color32 = Color32::from_rgb(235, 90, 90);

pub struct App {
    events: Receiver<Event>,
    cmd: UnboundedSender<Cmd>,
    device_name: String,
    config_warning: Option<String>,
    proc: Proc,
    socket: bool,
    logged_in: Option<bool>,
}

impl App {
    pub fn new(
        events: Receiver<Event>,
        cmd: UnboundedSender<Cmd>,
        cfg: &Config,
        config_warning: Option<String>,
    ) -> Self {
        Self {
            events,
            cmd,
            device_name: cfg.soloist.device_name.clone(),
            config_warning,
            proc: Proc::NotRunning,
            socket: false,
            logged_in: None,
        }
    }

    fn apply(&mut self, event: Event) {
        match event {
            Event::Proc(p) => self.proc = p,
            Event::Socket(up) => {
                self.socket = up;
                if !up {
                    self.logged_in = None;
                }
            }
            Event::Auth { logged_in } => self.logged_in = Some(logged_in),
        }
    }

    fn status(&self) -> (Color32, String) {
        match &self.proc {
            Proc::NotRunning => (GREY, "Not running".into()),
            Proc::Starting => (AMBER, "Starting Soloist…".into()),
            Proc::Stopping => (AMBER, "Stopping Soloist…".into()),
            Proc::BuildExpired => (
                RED,
                "Build expired: this Soloist build is older than 90 days. \
                 Download a new build and replace soloist.exe."
                    .into(),
            ),
            Proc::Failed(msg) => (RED, msg.clone()),
            Proc::Running { pid, external } => {
                let suffix = if *external {
                    format!(" (using the Soloist already running, PID {pid})")
                } else {
                    String::new()
                };
                match (self.socket, self.logged_in) {
                    (true, Some(true)) => (BLUE, format!("Ready{suffix}")),
                    (true, Some(false)) => (
                        AMBER,
                        format!(
                            "Not paired: open Spotify on your phone and select {}{suffix}",
                            self.device_name
                        ),
                    ),
                    _ if *external => (
                        RED,
                        format!("Soloist is already running outside NoWave (PID {pid}); connecting to it…"),
                    ),
                    _ => (AMBER, "Connecting to Soloist…".into()),
                }
            }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        while let Ok(event) = self.events.try_recv() {
            self.apply(event);
        }

        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("NoWave");
            ui.label(RichText::new("A lightweight player for Spotify").weak());
            ui.add_space(16.0);

            let (color, text) = self.status();
            ui.horizontal_wrapped(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                ui.painter().circle_filled(rect.center(), 5.0, color);
                ui.label(text);
            });
            if self.proc == Proc::BuildExpired {
                ui.hyperlink_to("Download a new Soloist build", DOWNLOADS_URL);
            }
            if let Some(w) = &self.config_warning {
                ui.colored_label(AMBER, w);
            }

            ui.add_space(16.0);
            let busy = matches!(self.proc, Proc::Starting | Proc::Stopping);
            let running = matches!(self.proc, Proc::Running { .. });
            ui.horizontal(|ui| {
                if ui.add_enabled(!busy && !running, egui::Button::new("Start Soloist")).clicked() {
                    let _ = self.cmd.send(Cmd::Start);
                }
                let stop_label = match self.proc {
                    Proc::Running { external: true, .. } => "Disconnect",
                    _ => "Stop Soloist",
                };
                if ui.add_enabled(!busy && running, egui::Button::new(stop_label)).clicked() {
                    let _ = self.cmd.send(Cmd::Stop);
                }
            });
        });
    }
}
