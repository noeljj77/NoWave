//! The window: app state, events from the workers, and which view is shown.

mod fonts;
mod header;
mod player;
mod rows;
mod shortcuts;
mod tabs;
#[cfg(test)]
mod tests;
mod theme;
mod widgets;

use crate::config::Config;
use crate::soloist::model::{Control, Options, Position, QueueItem, Repeat, Source, Status, Track, web_url};
use crate::soloist::{Cmd, Event, PlayerEvent, Proc};
use crate::webapi::{self, Account, Item, SearchResults, WebCmd, WebEvent};
use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Galley, Layout, Margin, Rect, Response, RichText,
    Sense, Stroke, TextureHandle, TextureOptions, UiBuilder, Vec2, WidgetInfo, pos2, vec2,
};
pub use fonts::Fonts;
use header::*;
use rows::*;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use theme::*;
pub use theme::{app_icon, install_style};
use tokio::sync::mpsc::UnboundedSender;
use widgets::*;

/// How long a --hidden start waits for the tray icon before the window just stays.
const TRAY_WAIT: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Queue,
    Search,
    Playlists,
    Liked,
    Recent,
}

const TABS: [(Tab, &str); 5] = [
    (Tab::Queue, "Queue"),
    (Tab::Search, "Search"),
    (Tab::Playlists, "Playlists"),
    (Tab::Liked, "Liked Songs"),
    (Tab::Recent, "Recent"),
];

/// A playlist opened from the Playlists tab.
struct OpenList {
    item: Item,
    tracks: Vec<Item>,
    next: u32,
    total: Option<u32>,
    loading: bool,
    /// Why the last request failed, and whether Spotify refuses to list the songs at all.
    failed: Option<(String, bool)>,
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
    /// The search sent most recently.
    last_search: String,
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
    recent: Option<Vec<Item>>,
    loading_recent: bool,
    open: Option<OpenList>,
    /// Whether the current track is in Liked Songs: (track URI, saved).
    saved: Option<(String, bool)>,
    mini: bool,
    full_size: Option<Vec2>,
    was_maximized: bool,
    focus_search: bool,
    autostart: bool,
    /// A newer release: (version, page URL).
    update: Option<(String, String)>,
    /// Hide to the tray once the first frames are drawn (started with --hidden).
    start_hidden: bool,
    started: Instant,
    frames: u32,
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
        start_hidden: bool,
    ) -> Self {
        Self {
            events,
            cmd,
            web,
            account: Account::Connecting(None),
            tab: Tab::Queue,
            query: String::new(),
            results: None,
            searching: false,
            last_search: String::new(),
            web_error: None,
            soloist_error: None,
            playlists: None,
            loading_playlists: false,
            liked: Vec::new(),
            liked_next: 0,
            liked_total: None,
            loading_liked: false,
            recent: None,
            loading_recent: false,
            open: None,
            saved: None,
            mini: false,
            full_size: None,
            was_maximized: false,
            focus_search: false,
            autostart: crate::autostart::enabled(),
            update: None,
            start_hidden,
            started: Instant::now(),
            frames: 0,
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
                self.apply_player(e, ctx);
                self.check_saved();
            }
            Event::SoloistError(m) => self.soloist_error = Some(m),
            Event::Web(WebEvent::Account(a)) => {
                let logged_in = matches!(a, Account::LoggedIn { .. });
                if !logged_in {
                    self.searching = false;
                    self.loading_playlists = false;
                    self.loading_liked = false;
                    self.loading_recent = false;
                    self.results = None;
                    self.playlists = None;
                    self.liked.clear();
                    self.liked_total = None;
                    self.recent = None;
                    self.open = None;
                }
                self.saved = None;
                if let Account::LoggedIn { name, .. } = &a {
                    self.fonts.cover(ctx, name);
                }
                self.account = a;
                if logged_in {
                    self.check_saved();
                }
            }
            Event::Web(WebEvent::Recent(items)) => {
                for i in &items {
                    self.fonts.cover(ctx, &format!("{} {}", i.name, i.detail));
                }
                self.loading_recent = false;
                self.recent = Some(items);
            }
            Event::Web(WebEvent::PlaylistTracks { uri, offset, next, items, total }) => {
                for i in &items {
                    self.fonts.cover(ctx, &format!("{} {}", i.name, i.detail));
                }
                if let Some(o) = self.open.as_mut().filter(|o| o.item.uri == uri) {
                    o.loading = false;
                    if offset == 0 {
                        o.tracks.clear();
                    }
                    o.tracks.extend(items);
                    o.next = next;
                    o.total = Some(total);
                }
            }
            Event::Web(WebEvent::Saved { uri, saved, changed }) => {
                if self.player.track.as_ref().is_some_and(|t| t.uri == uri) {
                    self.saved = Some((uri.clone(), saved));
                }
                if changed {
                    self.update_liked(&uri, saved);
                }
            }
            Event::Web(WebEvent::Update { version, url }) => self.update = Some((version, url)),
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
                for i in [&results.tracks, &results.albums, &results.artists, &results.playlists].into_iter().flatten()
                {
                    self.fonts.cover(ctx, &format!("{} {}", i.name, i.detail));
                }
                // A newer search may still be running.
                self.searching = self.last_search != query;
                self.web_error = None;
                self.results = Some((query, results));
            }
            Event::Web(WebEvent::Error { source, message, refused }) => {
                let tab = match source {
                    webapi::Source::Account => None,
                    webapi::Source::Search => {
                        self.searching = false;
                        Some(Tab::Search)
                    }
                    webapi::Source::Playlists => {
                        self.loading_playlists = false;
                        Some(Tab::Playlists)
                    }
                    webapi::Source::Liked => {
                        self.loading_liked = false;
                        Some(Tab::Liked)
                    }
                    webapi::Source::Recent => {
                        self.loading_recent = false;
                        Some(Tab::Recent)
                    }
                    // A playlist shows its error on its own page.
                    webapi::Source::Playlist(uri) => {
                        if let Some(o) = self.open.as_mut().filter(|o| o.item.uri == uri) {
                            o.loading = false;
                            o.failed = Some((message, refused));
                        }
                        return;
                    }
                    // The heart changed when it was clicked; put it back.
                    webapi::Source::Save { uri, saved } => {
                        if let Some((_, shown)) = self.saved.as_mut().filter(|(u, _)| *u == uri) {
                            *shown = !saved;
                        }
                        None
                    }
                };
                // A view that isn't open drops its error and loads again when it's opened.
                if tab.is_none_or(|t| t == self.tab) {
                    self.web_error = Some(message);
                }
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

    fn ready(&self) -> bool {
        self.socket && self.logged_in == Some(true)
    }

    fn logged_in(&self) -> bool {
        matches!(self.account, Account::LoggedIn { .. })
    }

    /// Asks whether the current track is in Liked Songs, once per track.
    fn check_saved(&mut self) {
        let Some(t) = &self.player.track else {
            self.saved = None;
            return;
        };
        if !self.logged_in() || !t.uri.starts_with("spotify:track:") {
            return;
        }
        if self.saved.as_ref().is_none_or(|(uri, _)| *uri != t.uri) {
            self.saved = Some((t.uri.clone(), false));
            let _ = self.web.send(WebCmd::CheckSaved(t.uri.clone()));
        }
    }

    /// Keeps Liked Songs in step with a heart click once it has been loaded, without losing the
    /// pages already shown.
    fn update_liked(&mut self, uri: &str, saved: bool) {
        let Some(total) = self.liked_total else { return };
        let at = self.liked.iter().position(|i| i.uri == uri);
        match (saved, at) {
            (false, Some(i)) => {
                self.liked.remove(i);
                self.liked_next = self.liked_next.saturating_sub(1);
                self.liked_total = Some(total.saturating_sub(1));
            }
            (false, None) => self.liked_total = Some(total.saturating_sub(1)),
            (true, None) => {
                let Some(t) = self.player.track.as_ref().filter(|t| t.uri == uri) else { return };
                let item = Item {
                    uri: t.uri.clone(),
                    name: t.title.clone(),
                    detail: format!("{} · {}", t.artists, t.album),
                    explicit: t.explicit,
                    duration_ms: Some(t.duration_ms),
                };
                self.liked.insert(0, item);
                self.liked_next += 1;
                self.liked_total = Some(total + 1);
            }
            (true, Some(_)) => {}
        }
    }

    fn toggle_saved(&mut self) {
        self.web_error = None;
        if let Some((uri, saved)) = &mut self.saved {
            *saved = !*saved;
            let _ = self.web.send(WebCmd::Save { uri: uri.clone(), saved: *saved });
        }
    }

    fn act(&mut self, action: RowAction) {
        match action {
            RowAction::Play(uri) => self.play(uri),
            RowAction::Queue(uri) => {
                self.soloist_error = None;
                self.control(Control::AddToQueue(uri));
            }
            RowAction::Open(i) => {
                let Some(item) = self.playlists.as_ref().and_then(|p| p.get(i)).cloned() else { return };
                self.web_error = None;
                let _ = self.web.send(WebCmd::LoadPlaylist { uri: item.uri.clone(), offset: 0 });
                self.open =
                    Some(OpenList { item, tracks: Vec::new(), next: 0, total: None, loading: true, failed: None });
            }
        }
    }

    fn play(&mut self, uri: String) {
        self.soloist_error = None;
        self.control(Control::PlayUri(uri));
    }
}

fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_millis() as f64)
}

impl eframe::App for App {
    /// Runs before every frame, and on its own while the window is hidden or minimized, so the
    /// playback state and the taskbar buttons stay current.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(event) = self.events.try_recv() {
            self.apply(event, ctx);
        }
        crate::taskbar::update(self.player.playing(), self.ready());
    }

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
        // Started by Windows at sign-in: go to the tray once the window exists.
        self.frames = self.frames.saturating_add(1);
        if self.frames < 3 {
            ctx.request_repaint();
        } else if self.start_hidden {
            if crate::tray::READY.load(std::sync::atomic::Ordering::Acquire) {
                self.start_hidden = false;
                crate::tray::hide_main();
            } else if self.started.elapsed() < TRAY_WAIT {
                ctx.request_repaint_after(Duration::from_millis(100));
            } else {
                self.start_hidden = false;
            }
        }
        self.shortcuts(&ctx);
        if self.mini {
            egui::CentralPanel::default()
                .frame(Frame::new().fill(BG).inner_margin(Margin::symmetric(14, 12)))
                .show(ui, |ui| self.mini_player(ui));
            return;
        }

        egui::Panel::top("header")
            .frame(Frame::new().fill(BG).inner_margin(Margin { left: 24, right: 16, top: 12, bottom: 12 }))
            .show_separator_line(false)
            .show(ui, |ui| self.header(ui));
        egui::Panel::bottom("now-playing")
            .frame(Frame::new().fill(BG).inner_margin(Margin { left: 24, right: 24, top: 14, bottom: 14 }))
            .show_separator_line(false)
            .resizable(false)
            .show(ui, |ui| self.now_playing(ui));
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(SURFACE)
                    .corner_radius(8)
                    .inner_margin(Margin::symmetric(16, 14))
                    .outer_margin(Margin { left: 8, right: 8, top: 0, bottom: 0 }),
            )
            .show(ui, |ui| match self.tab {
                Tab::Queue => self.queue(ui),
                Tab::Search => self.search(ui),
                Tab::Playlists => self.playlists_tab(ui),
                Tab::Liked => self.liked_tab(ui),
                Tab::Recent => self.recent_tab(ui),
            });
    }
}
