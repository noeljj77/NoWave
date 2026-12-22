//! The header: tabs, status, notices and the menu.

use super::*;

pub(super) const DOWNLOADS_URL: &str =
    "https://developer.spotify.com/documentation/soloist/reference/downloads-and-updates";

pub(super) const SHORTCUTS: &str = "Space  Play or pause\n\
Ctrl+Right / Ctrl+Left  Next / previous\n\
Right / Left  Seek 5 s\n\
Ctrl+Up / Ctrl+Down  Volume\n\
Ctrl+F  Search\n\
Ctrl+1 \u{2026} Ctrl+5  Switch tabs\n\
Ctrl+M  Mini player\n\
Esc  Back";

/// How the status indicator draws: a filled dot, a ring, or an alert.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mark {
    Ready,
    Waiting,
    Attention,
    Alert,
}

/// A message shown in a strip under the header. Alerts are inverted (black on white).
pub(super) struct Notice {
    pub(super) alert: bool,
    pub(super) text: String,
    pub(super) link: Option<(&'static str, &'static str)>,
}

pub(super) fn status_mark(ui: &mut egui::Ui, mark: Mark, text: &str) -> Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        // Called inside a right-to-left row, so the label goes first to end up right of the dot.
        let color = if mark == Mark::Waiting { MUTED } else { TEXT };
        ui.label(RichText::new(text).small().color(color));
        let (rect, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
        let c = rect.center();
        match mark {
            Mark::Ready => {
                ui.painter().circle_filled(c, 4.0, TEXT);
            }
            Mark::Attention => {
                ui.painter().circle_stroke(c, 3.5, Stroke::new(1.5, TEXT));
            }
            Mark::Waiting => {
                ui.painter().circle_stroke(c, 3.5, Stroke::new(1.5, MUTED));
            }
            Mark::Alert => {
                ui.painter().circle_filled(c, 5.0, TEXT);
                ui.painter().text(c, Align2::CENTER_CENTER, "!", semibold(9.0), BG);
            }
        }
    })
    .response
    .interact(Sense::hover())
}

impl App {
    /// Short status for the header, and the full sentence for its tooltip.
    pub(super) fn status(&self) -> (Mark, &'static str, String) {
        match &self.proc {
            Proc::NotRunning => (Mark::Waiting, "Stopped", "Soloist isn't running. Start it from the menu.".into()),
            Proc::Starting => (Mark::Waiting, "Starting", "Starting Soloist…".into()),
            Proc::Stopping => (Mark::Waiting, "Stopping", "Stopping Soloist…".into()),
            Proc::BuildExpired => (Mark::Alert, "Build expired", "This Soloist build has expired.".into()),
            Proc::Failed(msg) => (Mark::Alert, "Error", msg.clone()),
            Proc::Running { pid, external } => {
                let external_note = if *external {
                    format!(" Using the Soloist that was already running (PID {pid}).")
                } else {
                    String::new()
                };
                match (self.socket, self.logged_in) {
                    (true, Some(true)) => {
                        (Mark::Ready, "Ready", format!("Connected to {}.{external_note}", self.device_name))
                    }
                    (true, Some(false)) => (Mark::Attention, "Not paired", format!("Not paired.{external_note}")),
                    _ => (Mark::Waiting, "Connecting", format!("Connecting to Soloist…{external_note}")),
                }
            }
        }
    }

    pub(super) fn notices(&self) -> Vec<Notice> {
        let mut out = Vec::new();
        match &self.proc {
            Proc::BuildExpired => out.push(Notice {
                alert: true,
                text: "This Soloist build is older than 90 days. Download a new build and replace soloist.exe.".into(),
                link: Some(("Download Soloist", DOWNLOADS_URL)),
            }),
            Proc::Failed(msg) => out.push(Notice { alert: true, text: msg.clone(), link: None }),
            Proc::Running { .. } if self.socket && self.logged_in == Some(false) => out.push(Notice {
                alert: false,
                text: format!(
                    "Not paired. Open Spotify on your phone, tap the devices icon and select {}.",
                    self.device_name
                ),
                link: None,
            }),
            _ => {}
        }
        if let Some(w) = &self.config_warning {
            out.push(Notice { alert: false, text: w.clone(), link: None });
        }
        if let Some(e) = &self.soloist_error {
            out.push(Notice { alert: false, text: format!("Soloist couldn't do that: {e}"), link: None });
        }
        // The other tabs show this themselves.
        if let Some(e) = self.web_error.as_ref().filter(|_| self.tab == Tab::Queue) {
            out.push(Notice { alert: true, text: e.clone(), link: None });
        }
        out
    }

    pub(super) fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.set_min_height(32.0);
            ui.label(RichText::new("NoWave").font(semibold(16.0)).color(TEXT))
                .on_hover_text("A lightweight player for Spotify");
            ui.add_space(10.0);
            for (tab, label) in TABS {
                if chip(ui, self.tab == tab, label).clicked() {
                    self.select_tab(tab);
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.menu(ui);
                if self.icon_button(ui, Icon::Mini, 14.0, true, "Mini player (Ctrl+M)").clicked() {
                    self.set_mini(ui.ctx(), true);
                }
                ui.add_space(4.0);
                let (mark, short, long) = self.status();
                status_mark(ui, mark, short).on_hover_text(long);
            });
        });
        for notice in self.notices() {
            ui.add_space(8.0);
            self.notice(ui, &notice);
        }
    }

    pub(super) fn select_tab(&mut self, tab: Tab) {
        // Choosing Playlists again goes back to the list.
        if tab == Tab::Playlists && self.tab == Tab::Playlists {
            self.open = None;
        }
        // An error belongs to the view that hit it; a new view tries again.
        if tab != self.tab {
            self.web_error = None;
        }
        self.tab = tab;
    }

    /// The ⋯ menu: playback, window, account and Soloist actions.
    pub(super) fn menu(&mut self, ui: &mut egui::Ui) {
        let label = self.icon(Icon::More, 16.0);
        let menu = ui.menu_button(label, |ui| {
            ui.set_min_width(220.0);
            if let Some((version, url)) = self.update.clone() {
                if ui.button(RichText::new(format!("Get NoWave {version}")).font(semibold(14.0)).color(TEXT)).clicked()
                {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                    ui.close();
                }
                ui.separator();
            }
            let here = ui
                .add_enabled(self.ready(), egui::Button::new(RichText::new("Play on this device").color(TEXT)))
                .on_hover_text(format!("Move what's playing on your other devices to {}", self.device_name));
            if here.clicked() {
                self.soloist_error = None;
                self.control(Control::Activate);
                ui.close();
            }
            if ui.button(RichText::new("Mini player").color(TEXT)).on_hover_text("Ctrl+M").clicked() {
                self.set_mini(ui.ctx(), true);
                ui.close();
            }
            let mut autostart = self.autostart;
            if ui.checkbox(&mut autostart, RichText::new("Start with Windows").color(TEXT)).changed() {
                match crate::autostart::set(autostart) {
                    Ok(()) => self.autostart = autostart,
                    Err(e) => self.soloist_error = Some(e),
                }
            }
            ui.label(RichText::new("Keyboard shortcuts").small().color(MUTED)).on_hover_text(SHORTCUTS);
            ui.separator();
            match &self.account {
                Account::LoggedIn { name, .. } => {
                    ui.label(RichText::new(format!("Logged in as {name}")).small().color(MUTED));
                    if ui.button(RichText::new("Log out").color(TEXT)).clicked() {
                        let _ = self.web.send(WebCmd::Logout);
                        ui.close();
                    }
                }
                Account::LoggedOut => {
                    if ui.button(RichText::new("Log in to Spotify").color(TEXT)).clicked() {
                        self.login();
                        ui.close();
                    }
                }
                Account::LoggingIn => {
                    ui.label(RichText::new("Finishing login in your browser…").small().color(MUTED));
                    if ui.button(RichText::new("Cancel login").color(TEXT)).clicked() {
                        let _ = self.web.send(WebCmd::CancelLogin);
                        ui.close();
                    }
                }
                Account::Connecting(_) => {
                    ui.label(RichText::new("Connecting to Spotify…").small().color(MUTED));
                    if ui.button(RichText::new("Log out").color(TEXT)).clicked() {
                        let _ = self.web.send(WebCmd::Logout);
                        ui.close();
                    }
                }
                Account::NotConfigured => {
                    ui.label(RichText::new("Add a Client ID to config.toml to log in.").small().color(MUTED));
                }
            }
            ui.separator();
            let busy = matches!(self.proc, Proc::Starting | Proc::Stopping);
            let running = matches!(self.proc, Proc::Running { .. });
            let stop_label = match self.proc {
                Proc::Running { external: true, .. } => "Disconnect from Soloist",
                _ => "Stop Soloist",
            };
            if running {
                if ui.add_enabled(!busy, egui::Button::new(RichText::new(stop_label).color(TEXT))).clicked() {
                    let _ = self.cmd.send(Cmd::Stop);
                    ui.close();
                }
            } else if ui.add_enabled(!busy, egui::Button::new(RichText::new("Start Soloist").color(TEXT))).clicked() {
                let _ = self.cmd.send(Cmd::Start);
                ui.close();
            }
        });
        if self.update.is_some() {
            // A dot on the menu button says an update is waiting inside.
            let r = menu.response.rect;
            ui.painter().circle_filled(pos2(r.right() - 5.0, r.top() + 5.0), 3.5, TEXT);
        }
        menu.response.on_hover_text(if self.update.is_some() { "Menu: an update is available" } else { "Menu" });
    }

    pub(super) fn login(&mut self) {
        self.web_error = None;
        let _ = self.web.send(WebCmd::Login);
    }
}
