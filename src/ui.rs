use crate::config::Config;
use crate::soloist::model::{Control, Options, Position, QueueItem, Repeat, Source, Status, Track};
use crate::soloist::{Cmd, Event, PlayerEvent, Proc};
use egui::{Color32, FontFamily, RichText, Slider, TextureHandle, TextureOptions};
use std::sync::mpsc::Receiver;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc::UnboundedSender;

const DOWNLOADS_URL: &str =
    "https://developer.spotify.com/documentation/soloist/reference/downloads-and-updates";
const ART_SIZE: f32 = 96.0;
/// Official white full logo (Spotify design guidelines: monochrome white on dark backgrounds,
/// at least 70 px wide, clear space of half the icon height, never on top of artwork).
const LOGO_PNG: &[u8] = include_bytes!("../assets/spotify-full-logo-white.png");
const LOGO_HEIGHT: f32 = 24.0;
const ICON_FONTS: [&str; 2] = [r"C:\Windows\Fonts\segmdl2.ttf", r"C:\Windows\Fonts\SegoeIcons.ttf"];

/// Media icons: a Segoe MDL2 Assets glyph and a text fallback.
#[derive(Clone, Copy)]
enum Icon {
    Play,
    Pause,
    Previous,
    Next,
    Shuffle,
    RepeatAll,
    RepeatOne,
    Volume,
}

impl Icon {
    fn glyph(self) -> (&'static str, &'static str) {
        match self {
            Icon::Play => ("\u{E768}", "Play"),
            Icon::Pause => ("\u{E769}", "Pause"),
            Icon::Previous => ("\u{E892}", "Prev"),
            Icon::Next => ("\u{E893}", "Next"),
            Icon::Shuffle => ("\u{E8B1}", "Shuffle"),
            Icon::RepeatAll => ("\u{E8EE}", "Repeat"),
            Icon::RepeatOne => ("\u{E8ED}", "Repeat 1"),
            Icon::Volume => ("\u{E767}", "Vol"),
        }
    }
}

/// Loads the Windows icon font into egui. Returns false if neither font file exists.
pub fn install_icon_font(ctx: &egui::Context) -> bool {
    let Some(bytes) = ICON_FONTS.iter().find_map(|p| std::fs::read(p).ok()) else {
        return false;
    };
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("icons".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
    fonts.families.insert(FontFamily::Name("icons".into()), vec!["icons".into()]);
    ctx.set_fonts(fonts);
    true
}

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
    player: Player,
    icons: bool,
    logo: Option<TextureHandle>,
}

/// Playback state mirrored from Soloist's events.
#[derive(Default)]
struct Player {
    status: Status,
    track: Option<Track>,
    position: Position,
    volume: f32,
    options: Options,
    actions: Vec<String>,
    art: Option<(String, TextureHandle)>,
    seek_drag: Option<f64>,
    volume_drag: Option<f32>,
    queue: Vec<QueueItem>,
}

impl Player {
    fn can(&self, action: &str) -> bool {
        self.actions.iter().any(|a| a == action)
    }

    fn playing(&self) -> bool {
        matches!(self.status, Status::Playing | Status::Buffering)
    }
}

impl App {
    pub fn new(
        events: Receiver<Event>,
        cmd: UnboundedSender<Cmd>,
        cfg: &Config,
        config_warning: Option<String>,
        icons: bool,
    ) -> Self {
        Self {
            events,
            cmd,
            device_name: cfg.soloist.device_name.clone(),
            config_warning,
            proc: Proc::NotRunning,
            socket: false,
            logged_in: None,
            player: Player::default(),
            icons,
            logo: None,
        }
    }

    fn icon(&self, icon: Icon, size: f32) -> RichText {
        let (glyph, word) = icon.glyph();
        if self.icons {
            RichText::new(glyph).family(FontFamily::Name("icons".into())).size(size)
        } else {
            RichText::new(word)
        }
    }

    fn logo(&mut self, ctx: &egui::Context) -> Option<TextureHandle> {
        if self.logo.is_none() {
            let rgba = image::load_from_memory(LOGO_PNG).ok()?.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            let img = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
            self.logo = Some(ctx.load_texture("spotify-logo", img, TextureOptions::LINEAR));
        }
        self.logo.clone()
    }

    fn control(&self, c: Control) {
        let _ = self.cmd.send(Cmd::Control(c));
    }

    fn apply(&mut self, event: Event, ctx: &egui::Context) {
        match event {
            Event::Proc(p) => self.proc = p,
            Event::Socket(up) => {
                self.socket = up;
                if !up {
                    self.logged_in = None;
                    self.player = Player::default();
                }
            }
            Event::Auth { logged_in } => self.logged_in = Some(logged_in),
            Event::Player(e) => self.apply_player(e, ctx),
        }
    }

    fn apply_player(&mut self, event: PlayerEvent, ctx: &egui::Context) {
        let p = &mut self.player;
        match event {
            PlayerEvent::Snapshot { status, track, position, volume, options, actions } => {
                p.status = status;
                p.track = track;
                p.position = position;
                p.volume = volume;
                p.options = options;
                p.actions = actions;
            }
            PlayerEvent::Track(t) => p.track = t,
            PlayerEvent::Status(s) => p.status = s,
            PlayerEvent::Position(pos) => p.position = pos,
            PlayerEvent::Volume(v) => p.volume = v,
            PlayerEvent::Options(o) => p.options = o,
            PlayerEvent::Queue(q) => p.queue = q,
            PlayerEvent::Art { url, image } => {
                if p.track.as_ref().and_then(|t| t.art_url.as_ref()) == Some(&url) {
                    let tex = ctx.load_texture("album-art", (*image).clone(), TextureOptions::LINEAR);
                    p.art = Some((url, tex));
                }
            }
        }
    }

    fn status(&self) -> (Color32, String) {
        match &self.proc {
            Proc::NotRunning => (GREY, "Not running".into()),
            Proc::Starting => (AMBER, "Starting Soloistâ€¦".into()),
            Proc::Stopping => (AMBER, "Stopping Soloistâ€¦".into()),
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
                        format!("Soloist is already running outside NoWave (PID {pid}); connecting to itâ€¦"),
                    ),
                    _ => (AMBER, "Connecting to Soloistâ€¦".into()),
                }
            }
        }
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("NoWave");
            ui.label(RichText::new("A lightweight player for Spotify").weak());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let busy = matches!(self.proc, Proc::Starting | Proc::Stopping);
                let running = matches!(self.proc, Proc::Running { .. });
                let stop_label = match self.proc {
                    Proc::Running { external: true, .. } => "Disconnect",
                    _ => "Stop Soloist",
                };
                if ui.add_enabled(!busy && running, egui::Button::new(stop_label)).clicked() {
                    let _ = self.cmd.send(Cmd::Stop);
                }
                if ui.add_enabled(!busy && !running, egui::Button::new("Start Soloist")).clicked() {
                    let _ = self.cmd.send(Cmd::Start);
                }
            });
        });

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
    }

    fn now_playing(&mut self, ui: &mut egui::Ui) {
        let Some(track) = self.player.track.clone() else {
            ui.label(RichText::new(format!(
                "Nothing playing. Start something in Spotify and pick {}.",
                self.device_name
            )).weak());
            return;
        };

        ui.horizontal(|ui| {
            match &self.player.art {
                Some((url, tex)) if track.art_url.as_ref() == Some(url) => {
                    ui.add(egui::Image::from_texture(tex).fit_to_exact_size(egui::vec2(ART_SIZE, ART_SIZE)).corner_radius(4));
                }
                _ => {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(ART_SIZE, ART_SIZE), egui::Sense::hover());
                    ui.painter().rect_filled(rect, 4, ui.visuals().faint_bg_color);
                }
            }
            let logo = self.logo(ui.ctx());
            let logo_size = logo.as_ref().map_or(egui::Vec2::ZERO, |t| {
                let s = t.resolution_vec2();
                egui::vec2(LOGO_HEIGHT * s.x / s.y, LOGO_HEIGHT)
            });
            let clear = LOGO_HEIGHT / 2.0;
            let info_width = (ui.available_width() - logo_size.x - 2.0 * clear).max(120.0);
            ui.vertical(|ui| {
                ui.set_max_width(info_width);
                ui.horizontal(|ui| {
                    if track.explicit {
                        ui.label(RichText::new(" E ").small().strong().background_color(GREY).color(Color32::BLACK))
                            .on_hover_text("Explicit");
                    }
                    ui.add(egui::Label::new(RichText::new(&track.title).strong().size(16.0)).truncate());
                });
                ui.add(egui::Label::new(&track.artists).truncate());
                ui.add(egui::Label::new(RichText::new(&track.album).weak()).truncate());
                if let Some(url) = track.web_url() {
                    ui.hyperlink_to(RichText::new("OPEN SPOTIFY").small(), url);
                }
            });
            if let Some(logo) = logo {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    ui.add_space(clear);
                    ui.add(egui::Image::from_texture(&logo).fit_to_exact_size(logo_size))
                        .on_hover_text("Content provided by Spotify");
                });
            }
        });

        ui.add_space(8.0);
        self.controls(ui);
        self.progress(ui, &track);
        self.volume(ui);
    }

    fn controls(&mut self, ui: &mut egui::Ui) {
        let p = &self.player;
        let mut send = None;
        ui.horizontal(|ui| {
            if ui.add_enabled(p.can("shuffle"), egui::Button::selectable(p.options.shuffle, self.icon(Icon::Shuffle, 14.0)))
                .on_hover_text(if p.options.shuffle { "Shuffle on" } else { "Shuffle off" })
                .clicked()
            {
                send = Some(Control::Shuffle(!p.options.shuffle));
            }
            if ui.add_enabled(p.can("skip_prev"), egui::Button::new(self.icon(Icon::Previous, 14.0))).on_hover_text("Previous").clicked() {
                send = Some(Control::Previous);
            }
            let (icon, tip, c, action) = if p.playing() {
                (Icon::Pause, "Pause", Control::Pause, "pause")
            } else {
                (Icon::Play, "Play", Control::Play, "play")
            };
            if ui.add_enabled(p.can(action), egui::Button::new(self.icon(icon, 20.0))).on_hover_text(tip).clicked() {
                send = Some(c);
            }
            if ui.add_enabled(p.can("skip_next"), egui::Button::new(self.icon(Icon::Next, 14.0))).on_hover_text("Next").clicked() {
                send = Some(Control::Next);
            }
            let repeat = p.options.repeat;
            let (icon, tip) = match repeat {
                Repeat::Off => (Icon::RepeatAll, "Repeat off"),
                Repeat::Context => (Icon::RepeatAll, "Repeat all"),
                Repeat::Track => (Icon::RepeatOne, "Repeat one"),
            };
            if ui.add_enabled(p.can("set_repeat"), egui::Button::selectable(repeat != Repeat::Off, self.icon(icon, 14.0)))
                .on_hover_text(tip)
                .clicked()
            {
                send = Some(Control::Repeat(repeat.next()));
            }
        });
        if let Some(c) = send {
            self.control(c);
        }
    }

    fn progress(&mut self, ui: &mut egui::Ui, track: &Track) {
        let duration = track.duration_ms.max(1.0);
        let pos = self.player.position.now_ms(track.duration_ms);
        let mut value = self.player.seek_drag.unwrap_or(pos);
        let can_seek = self.player.can("seek");

        let mut commit = None;
        ui.horizontal(|ui| {
            ui.label(RichText::new(fmt_time(value)).monospace());
            let label_w = 56.0;
            ui.spacing_mut().slider_width = (ui.available_width() - label_w).max(80.0);
            let resp = ui.add_enabled(can_seek, Slider::new(&mut value, 0.0..=duration).show_value(false));
            if resp.changed() {
                self.player.seek_drag = Some(value);
            }
            if self.player.seek_drag.is_some() && !resp.is_pointer_button_down_on() {
                commit = self.player.seek_drag.take();
            }
            ui.label(RichText::new(fmt_time(track.duration_ms)).monospace());
        });
        if let Some(ms) = commit {
            self.control(Control::Seek(ms as u64));
            // Move locally right away; Soloist's position_sync will confirm.
            self.player.position = Position { position_ms: ms, timestamp_ms: now_ms(), speed: self.player.position.speed };
        }

        // Tick once per displayed second while playing; idle otherwise.
        if self.player.playing() && self.player.position.speed > 0.0 {
            let to_next = 1000.0 - (pos % 1000.0);
            ui.ctx().request_repaint_after(Duration::from_millis(to_next.clamp(50.0, 1000.0) as u64));
        }
    }

    fn volume(&mut self, ui: &mut egui::Ui) {
        let mut value = self.player.volume_drag.unwrap_or(self.player.volume);
        let mut commit = None;
        ui.horizontal(|ui| {
            ui.label(self.icon(Icon::Volume, 14.0)).on_hover_text("Volume");
            ui.spacing_mut().slider_width = 160.0;
            let resp = ui.add(Slider::new(&mut value, 0.0..=100.0).show_value(false));
            if resp.changed() {
                self.player.volume_drag = Some(value);
            }
            if self.player.volume_drag.is_some() && !resp.is_pointer_button_down_on() {
                commit = self.player.volume_drag.take();
            }
            ui.label(RichText::new(format!("{:.0}", value)).monospace());
        });
        if let Some(v) = commit {
            self.player.volume = v;
            self.control(Control::Volume(v.round() as u8));
        }
    }
}

impl App {
    fn queue(&self, ui: &mut egui::Ui) {
        let queue = &self.player.queue;
        ui.horizontal(|ui| {
            ui.heading("Queue");
            if !queue.is_empty() {
                ui.label(RichText::new(format!("{} upcoming", queue.len())).weak());
            }
        });
        if queue.is_empty() {
            ui.label(RichText::new("The queue is empty.").weak());
            return;
        }
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let mut section = None;
            for (i, item) in queue.iter().enumerate() {
                if section != Some(item.source) {
                    section = Some(item.source);
                    ui.add_space(6.0);
                    let title = match item.source {
                        Source::Queue => "Next in queue",
                        Source::Autoplay => "Autoplay",
                        Source::Context | Source::Unknown => "Next up",
                    };
                    ui.label(RichText::new(title).strong());
                }
                queue_row(ui, i + 1, &item.track);
            }
        });
    }
}

fn queue_row(ui: &mut egui::Ui, n: usize, t: &Track) {
    ui.horizontal(|ui| {
        ui.add_sized([28.0, 18.0], egui::Label::new(RichText::new(n.to_string()).weak().monospace()));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(fmt_time(t.duration_ms)).weak().monospace());
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                if t.explicit {
                    ui.label(RichText::new(" E ").small().strong().background_color(GREY).color(Color32::BLACK))
                        .on_hover_text("Explicit");
                }
                let text = if t.artists.is_empty() {
                    RichText::new(&t.title)
                } else {
                    RichText::new(format!("{}  ·  {}", t.title, t.artists))
                };
                ui.add(egui::Label::new(text).truncate());
            });
        });
    });
}

fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_millis() as f64)
}

fn fmt_time(ms: f64) -> String {
    let s = (ms / 1000.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        while let Ok(event) = self.events.try_recv() {
            self.apply(event, &ctx);
        }

        let ready = self.socket && self.logged_in == Some(true);
        egui::Panel::top("header").show(ui, |ui| {
            ui.add_space(4.0);
            self.header(ui);
            ui.add_space(4.0);
        });
        if ready {
            egui::Panel::bottom("now-playing").resizable(false).show(ui, |ui| {
                ui.add_space(8.0);
                self.now_playing(ui);
                ui.add_space(4.0);
            });
        }
        egui::CentralPanel::default().show(ui, |ui| {
            if ready {
                self.queue(ui);
            }
        });
    }
}
