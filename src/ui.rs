use crate::config::Config;
use crate::soloist::model::{Control, Options, Position, QueueItem, Repeat, Source, Status, Track};
use crate::soloist::{Cmd, Event, PlayerEvent, Proc};
use crate::webapi::{Account, Item, SearchResults, WebCmd, WebEvent};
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

/// NoWave's window icon.
pub fn app_icon() -> egui::IconData {
    let img = image::load_from_memory(include_bytes!("../assets/nowave.png")).expect("bundled icon").into_rgba8();
    egui::IconData { width: img.width(), height: img.height(), rgba: img.into_raw() }
}

/// egui fonts plus Windows fonts loaded on demand: the media icon font at startup, and a
/// script's font only when a title first needs it (CJK fonts are 13+ MB each).
pub struct Fonts {
    defs: egui::FontDefinitions,
    loaded: Vec<&'static str>,
    pub icons: bool,
}

impl Fonts {
    pub fn new(ctx: &egui::Context) -> Self {
        let mut fonts = Fonts { defs: egui::FontDefinitions::default(), loaded: Vec::new(), icons: false };
        if let Some(bytes) = ICON_FONTS.iter().find_map(|p| std::fs::read(p).ok()) {
            fonts.defs.font_data.insert("icons".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
            fonts.defs.families.insert(FontFamily::Name("icons".into()), vec!["icons".into()]);
            fonts.icons = true;
            ctx.set_fonts(fonts.defs.clone());
        }
        fonts
    }

    /// Loads fallback fonts for any script in `text` that egui's fonts lack.
    fn cover(&mut self, ctx: &egui::Context, text: &str) {
        let mut changed = false;
        for (file, index) in text.chars().filter_map(fallback_font) {
            if self.loaded.contains(&file) {
                continue;
            }
            self.loaded.push(file);
            let Ok(bytes) = std::fs::read(format!(r"C:\Windows\Fonts\{file}")) else { continue };
            let mut data = egui::FontData::from_owned(bytes);
            data.index = index;
            self.defs.font_data.insert(file.into(), std::sync::Arc::new(data));
            for family in [FontFamily::Proportional, FontFamily::Monospace] {
                self.defs.families.entry(family).or_default().push(file.into());
            }
            tracing::info!(file, "loaded fallback font");
            changed = true;
        }
        if changed {
            ctx.set_fonts(self.defs.clone());
        }
    }
}

/// The Windows font (file, collection index) for scripts egui's built-in fonts don't cover.
fn fallback_font(c: char) -> Option<(&'static str, u32)> {
    match c as u32 {
        0x0590..=0x06FF | 0x0750..=0x077F | 0xFB1D..=0xFEFF => Some(("segoeui.ttf", 0)), // Hebrew, Arabic
        0x0900..=0x0DFF => Some(("Nirmala.ttc", 0)), // Devanagari … Sinhala (incl. Malayalam, Tamil)
        0x0E00..=0x0E7F => Some(("LeelawUI.ttf", 0)), // Thai
        0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7AF => Some(("malgun.ttf", 0)), // Korean
        0x3000..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xFF00..=0xFFEF => Some(("YuGothR.ttc", 0)), // CJK
        _ => None,
    }
}

const GREY: Color32 = Color32::from_rgb(140, 140, 150);
const AMBER: Color32 = Color32::from_rgb(232, 170, 60);
const BLUE: Color32 = Color32::from_rgb(90, 150, 255);
const RED: Color32 = Color32::from_rgb(235, 90, 90);

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Queue,
    Search,
    Playlists,
    Liked,
}

pub struct App {
    events: Receiver<Event>,
    cmd: UnboundedSender<Cmd>,
    web: UnboundedSender<WebCmd>,
    account: Account,
    tab: Tab,
    query: String,
    results: Option<(String, SearchResults)>,
    searching: bool,
    web_error: Option<String>,
    soloist_error: Option<String>,
    /// None until loaded; cleared on logout.
    playlists: Option<Vec<Item>>,
    loading_playlists: bool,
    liked: Vec<Item>,
    /// Offset of the next Liked Songs page.
    liked_next: u32,
    /// None until the first page has loaded.
    liked_total: Option<u32>,
    loading_liked: bool,
    device_name: String,
    config_warning: Option<String>,
    proc: Proc,
    socket: bool,
    logged_in: Option<bool>,
    player: Player,
    fonts: Fonts,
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
        web: UnboundedSender<WebCmd>,
        cfg: &Config,
        config_warning: Option<String>,
        fonts: Fonts,
    ) -> Self {
        Self {
            events,
            cmd,
            web,
            account: Account::LoggedOut,
            tab: Tab::Queue,
            query: String::new(),
            results: None,
            searching: false,
            web_error: None,
            soloist_error: None,
            playlists: None,
            loading_playlists: false,
            liked: Vec::new(),
            liked_next: 0,
            liked_total: None,
            loading_liked: false,
            device_name: cfg.soloist.device_name.clone(),
            config_warning,
            proc: Proc::NotRunning,
            socket: false,
            logged_in: None,
            player: Player::default(),
            fonts,
            logo: None,
        }
    }

    fn icon(&self, icon: Icon, size: f32) -> RichText {
        let (glyph, word) = icon.glyph();
        if self.fonts.icons {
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
            Event::Player(e) => {
                match &e {
                    PlayerEvent::Track(Some(t)) | PlayerEvent::Snapshot { track: Some(t), .. } => {
                        self.fonts.cover(ctx, &format!("{} {} {}", t.title, t.artists, t.album));
                    }
                    PlayerEvent::Queue(q) => {
                        for i in q {
                            self.fonts.cover(ctx, &format!("{} {}", i.track.title, i.track.artists));
                        }
                    }
                    _ => {}
                }
                if matches!(e, PlayerEvent::Track(_) | PlayerEvent::Snapshot { .. }) {
                    self.soloist_error = None; // playback moved on; the last error is stale
                }
                self.apply_player(e, ctx)
            }
            Event::SoloistError(m) => self.soloist_error = Some(m),
            Event::Web(WebEvent::Account(a)) => {
                if !matches!(a, Account::LoggedIn { .. }) {
                    self.results = None;
                    self.playlists = None;
                    self.liked.clear();
                    self.liked_total = None;
                }
                self.account = a;
            }
            Event::Web(WebEvent::Playlists(items)) => {
                for i in &items {
                    self.fonts.cover(ctx, &format!("{} {}", i.name, i.detail));
                }
                self.loading_playlists = false;
                self.playlists = Some(items);
            }
            Event::Web(WebEvent::Liked { offset, next, items, total }) => {
                for i in &items {
                    self.fonts.cover(ctx, &format!("{} {}", i.name, i.detail));
                }
                self.loading_liked = false;
                if offset == 0 {
                    self.liked.clear();
                }
                self.liked.extend(items);
                self.liked_next = next;
                self.liked_total = Some(total);
            }
            Event::Web(WebEvent::Results { query, results }) => {
                for i in [&results.tracks, &results.albums, &results.artists, &results.playlists].into_iter().flatten() {
                    self.fonts.cover(ctx, &format!("{} {}", i.name, i.detail));
                }
                self.searching = false;
                self.web_error = None;
                self.results = Some((query, results));
            }
            Event::Web(WebEvent::Error(m)) => {
                self.searching = false;
                self.loading_playlists = false;
                self.loading_liked = false;
                self.web_error = Some(m);
            }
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
        if let Some(e) = &self.soloist_error {
            ui.colored_label(AMBER, format!("Soloist: {e}"));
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
    fn ready(&self) -> bool {
        self.socket && self.logged_in == Some(true)
    }

    /// The login row shared by the Web API tabs. Returns true when logged in.
    fn account_row(&mut self, ui: &mut egui::Ui) -> bool {
        ui.horizontal(|ui| match &self.account {
            Account::NotConfigured => {
                ui.colored_label(AMBER, "Add your Client ID to config.toml ([spotify] client_id) and restart NoWave to search.");
            }
            Account::LoggedOut => {
                if ui.button("Log in to Spotify").clicked() {
                    self.web_error = None;
                    let _ = self.web.send(WebCmd::Login);
                }
                ui.label(RichText::new("Opens your browser.").weak());
            }
            Account::LoggingIn => {
                ui.spinner();
                ui.label("Finish logging in in your browser…");
            }
            Account::LoggedIn { name, .. } => {
                ui.label(format!("Logged in as {name}"));
                if ui.small_button("Log out").clicked() {
                    let _ = self.web.send(WebCmd::Logout);
                }
            }
        });
        if let Some(e) = &self.web_error {
            ui.colored_label(RED, e);
        }
        matches!(self.account, Account::LoggedIn { .. })
    }

    fn playlists_tab(&mut self, ui: &mut egui::Ui) {
        if !self.account_row(ui) {
            return;
        }
        if self.playlists.is_none() && !self.loading_playlists && self.web_error.is_none() {
            self.loading_playlists = true;
            let _ = self.web.send(WebCmd::LoadPlaylists);
        }
        ui.horizontal(|ui| {
            match &self.playlists {
                Some(p) => ui.label(RichText::new(format!("{} playlists", p.len())).weak()),
                None if self.loading_playlists => ui.label(RichText::new("Loading your playlists…").weak()),
                None => ui.label(RichText::new("Playlists not loaded.").weak()),
            };
            if self.loading_playlists {
                ui.spinner();
            } else if ui.small_button("Refresh").clicked() {
                self.web_error = None;
                self.loading_playlists = true;
                let _ = self.web.send(WebCmd::LoadPlaylists);
            }
        });
        let Some(items) = &self.playlists else { return };
        let can_play = self.ready();
        let mut play = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for item in items {
                if self.result_row(ui, item, can_play) {
                    play = Some(item.uri.clone());
                }
            }
        });
        if let Some(uri) = play {
            self.play(uri);
        }
    }

    fn liked_tab(&mut self, ui: &mut egui::Ui) {
        if !self.account_row(ui) {
            return;
        }
        if self.liked_total.is_none() && !self.loading_liked && self.web_error.is_none() {
            self.loading_liked = true;
            let _ = self.web.send(WebCmd::LoadLiked(0));
        }
        let can_play = self.ready();
        let user_id = match &self.account {
            Account::LoggedIn { id, .. } => id.clone(),
            _ => String::new(),
        };
        let mut play = None;
        ui.horizontal(|ui| {
            if ui.add_enabled(can_play && !user_id.is_empty(), egui::Button::new("Play Liked Songs")).clicked() {
                play = Some(format!("spotify:user:{user_id}:collection"));
            }
            match self.liked_total {
                Some(total) => ui.label(RichText::new(format!("{total} songs")).weak()),
                None if self.loading_liked => ui.label(RichText::new("Loading Liked Songs…").weak()),
                None => ui.label(RichText::new("Liked Songs not loaded.").weak()),
            };
            if self.loading_liked {
                ui.spinner();
            } else if ui.small_button("Refresh").clicked() {
                self.web_error = None;
                self.loading_liked = true;
                let _ = self.web.send(WebCmd::LoadLiked(0));
            }
        });
        let mut more = false;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for item in &self.liked {
                if self.result_row(ui, item, can_play) {
                    play = Some(item.uri.clone());
                }
            }
            if self.liked_total.is_some_and(|t| self.liked_next < t) {
                ui.add_space(4.0);
                more = ui.add_enabled(!self.loading_liked, egui::Button::new("Load more")).clicked();
            }
        });
        if more {
            self.loading_liked = true;
            let _ = self.web.send(WebCmd::LoadLiked(self.liked_next));
        }
        if let Some(uri) = play {
            self.play(uri);
        }
    }

    fn play(&mut self, uri: String) {
        self.soloist_error = None;
        self.control(Control::PlayUri(uri));
    }

    fn search(&mut self, ui: &mut egui::Ui) {
        if !self.account_row(ui) {
            return;
        }

        ui.add_space(4.0);
        let mut submit = false;
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 80.0).max(120.0);
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text("Search tracks, albums, artists and playlists")
                    .desired_width(w),
            );
            submit |= edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            submit |= ui.add_enabled(!self.searching, egui::Button::new("Search")).clicked();
            if self.searching {
                ui.spinner();
            }
        });
        let query = self.query.trim().to_owned();
        if submit && !query.is_empty() && !self.searching {
            self.searching = true;
            let _ = self.web.send(WebCmd::Search(query));
        }

        let Some((q, results)) = &self.results else { return };
        let can_play = self.ready();
        let mut play = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            if [&results.tracks, &results.albums, &results.artists, &results.playlists].iter().all(|v| v.is_empty()) {
                ui.label(RichText::new(format!("No results for \"{q}\".")).weak());
            }
            for (title, items) in [
                ("Tracks", &results.tracks),
                ("Albums", &results.albums),
                ("Artists", &results.artists),
                ("Playlists", &results.playlists),
            ] {
                if items.is_empty() {
                    continue;
                }
                ui.add_space(6.0);
                ui.label(RichText::new(title).strong());
                for item in items {
                    if self.result_row(ui, item, can_play) {
                        play = Some(item.uri.clone());
                    }
                }
            }
        });
        if let Some(uri) = play {
            self.play(uri);
        }
    }

    /// Returns true when its play button was clicked.
    fn result_row(&self, ui: &mut egui::Ui, item: &Item, can_play: bool) -> bool {
        let mut clicked = false;
        ui.horizontal(|ui| {
            let tip = if can_play { "Play on this device" } else { "Soloist isn't ready" };
            clicked = ui.add_enabled(can_play, egui::Button::new(self.icon(Icon::Play, 12.0)).small())
                .on_hover_text(tip)
                .on_disabled_hover_text(tip)
                .clicked();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(ms) = item.duration_ms {
                    ui.label(RichText::new(fmt_time(ms)).weak().monospace());
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    if item.explicit {
                        ui.label(RichText::new(" E ").small().strong().background_color(GREY).color(Color32::BLACK))
                            .on_hover_text("Explicit");
                    }
                    let text = if item.detail.is_empty() {
                        RichText::new(&item.name)
                    } else {
                        RichText::new(format!("{}  ·  {}", item.name, item.detail))
                    };
                    ui.add(egui::Label::new(text).truncate());
                });
            });
        });
        clicked
    }

    fn queue(&self, ui: &mut egui::Ui) {
        let queue = &self.player.queue;
        if !queue.is_empty() {
            ui.label(RichText::new(format!("{} upcoming", queue.len())).weak());
        }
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
        // Close-to-tray: the window hides and only the tray's Quit exits.
        if ctx.input(|i| i.viewport().close_requested())
            && crate::tray::READY.load(std::sync::atomic::Ordering::Acquire)
            && !crate::tray::QUITTING.load(std::sync::atomic::Ordering::Acquire)
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            crate::tray::hide_main();
        }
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
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, Tab::Queue, "Queue");
                ui.selectable_value(&mut self.tab, Tab::Search, "Search");
                ui.selectable_value(&mut self.tab, Tab::Playlists, "Playlists");
                ui.selectable_value(&mut self.tab, Tab::Liked, "Liked Songs");
            });
            ui.separator();
            match self.tab {
                Tab::Queue if ready => self.queue(ui),
                Tab::Queue => {
                    ui.label(RichText::new("The queue appears once Soloist is ready.").weak());
                }
                Tab::Search => self.search(ui),
                Tab::Playlists => self.playlists_tab(ui),
                Tab::Liked => self.liked_tab(ui),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_fonts_by_script() {
        assert_eq!(fallback_font('a'), None);
        assert_eq!(fallback_font('ж'), None); // Cyrillic is in egui's own font
        assert_eq!(fallback_font('അ').map(|f| f.0), Some("Nirmala.ttc"));
        assert_eq!(fallback_font('ह').map(|f| f.0), Some("Nirmala.ttc"));
        assert_eq!(fallback_font('한').map(|f| f.0), Some("malgun.ttf"));
        assert_eq!(fallback_font('日').map(|f| f.0), Some("YuGothR.ttc"));
        assert_eq!(fallback_font('ا').map(|f| f.0), Some("segoeui.ttf"));
    }
}
