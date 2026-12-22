use crate::config::Config;
use crate::soloist::model::{Control, Options, Position, QueueItem, Repeat, Source, Status, Track, web_url};
use crate::soloist::{Cmd, Event, PlayerEvent, Proc};
use crate::webapi::{self, Account, Item, SearchResults, WebCmd, WebEvent};
use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Galley, Layout, Margin, Rect, Response, RichText,
    Sense, Stroke, TextureHandle, TextureOptions, UiBuilder, Vec2, WidgetInfo, pos2, vec2,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc::UnboundedSender;

/// How long a --hidden start waits for the tray icon before the window just stays.
const TRAY_WAIT: Duration = Duration::from_secs(20);
const DOWNLOADS_URL: &str = "https://developer.spotify.com/documentation/soloist/reference/downloads-and-updates";
const ART_SIZE: f32 = 56.0;
const SHORTCUTS: &str = "Space  Play or pause\n\
Ctrl+Right / Ctrl+Left  Next / previous\n\
Right / Left  Seek 5 s\n\
Ctrl+Up / Ctrl+Down  Volume\n\
Ctrl+F  Search\n\
Ctrl+1 \u{2026} Ctrl+5  Switch tabs\n\
Ctrl+M  Mini player\n\
Esc  Back";
/// Official white full logo (Spotify design guidelines: monochrome white on dark backgrounds,
/// at least 70 px wide, clear space of half the icon height, never on top of artwork).
const LOGO_PNG: &[u8] = include_bytes!("../assets/spotify-full-logo-white.png");
const LOGO_HEIGHT: f32 = 22.0;
const MINI_SIZE: Vec2 = vec2(460.0, 164.0);
const ICON_FONTS: [&str; 2] = [r"C:\Windows\Fonts\segmdl2.ttf", r"C:\Windows\Fonts\SegoeIcons.ttf"];
const UI_FONT: &str = r"C:\Windows\Fonts\segoeui.ttf";
const UI_SEMIBOLD_FONT: &str = r"C:\Windows\Fonts\seguisb.ttf";

// Black and white only: one black ground, three raised greys, white and one muted text tone.
const BG: Color32 = Color32::BLACK;
const SURFACE: Color32 = Color32::from_gray(0x12);
const RAISED: Color32 = Color32::from_gray(0x1F);
const HOVER: Color32 = Color32::from_gray(0x2A);
const ROW_HOVER: Color32 = Color32::from_gray(0x1A);
const POPUP: Color32 = Color32::from_gray(0x28);
const RAIL: Color32 = Color32::from_gray(0x4D);
const OUTLINE: Color32 = Color32::from_gray(0x72);
const TEXT: Color32 = Color32::WHITE;
/// Secondary text: 10:1 on black, 9:1 on the content surface.
const MUTED: Color32 = Color32::from_gray(0xB3);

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
    Mute,
    More,
    Search,
    Refresh,
    Warning,
    Info,
    Music,
    Heart,
    HeartFill,
    Mini,
    Expand,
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
            Icon::Mute => ("\u{E74F}", "Muted"),
            Icon::More => ("\u{E712}", "Menu"),
            Icon::Search => ("\u{E721}", ""),
            Icon::Refresh => ("\u{E72C}", "Refresh"),
            Icon::Warning => ("\u{E7BA}", "!"),
            Icon::Info => ("\u{E946}", "i"),
            Icon::Music => ("\u{E8D6}", ""),
            Icon::Heart => ("\u{EB51}", "Like"),
            Icon::HeartFill => ("\u{EB52}", "Liked"),
            Icon::Mini => ("\u{E73F}", "Mini"),
            Icon::Expand => ("\u{E740}", "Full"),
        }
    }
}

/// NoWave's window icon.
pub fn app_icon() -> egui::IconData {
    let img = image::load_from_memory(include_bytes!("../assets/nowave.png")).expect("bundled icon").into_rgba8();
    egui::IconData { width: img.width(), height: img.height(), rgba: img.into_raw() }
}

fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

/// egui fonts plus Windows fonts: Segoe UI for text and the media icon font at startup, and a
/// fallback font only when a title first needs a character the loaded fonts lack
/// (CJK fonts are 13+ MB each).
pub struct Fonts {
    defs: egui::FontDefinitions,
    /// The text font and the fallback files added so far, in lookup order.
    loaded: Vec<&'static str>,
    /// Fonts read for coverage checks, by file; None when the file is missing. The bytes are
    /// shared with `defs`, and only fonts in use are kept.
    files: HashMap<&'static str, Option<egui::FontData>>,
    /// Characters already looked up.
    seen: HashSet<char>,
    pub icons: bool,
}

/// Windows fonts tried, in order, for a character Segoe UI lacks: (file, collection index).
const FALLBACKS: [(&str, u32); 10] = [
    ("seguisym.ttf", 0), // symbols, arrows, dingbats, many emoji in outline
    ("seguiemj.ttf", 0), // emoji, drawn in one colour
    ("Nirmala.ttc", 0),  // Indic scripts, incl. Malayalam, Tamil, Devanagari
    ("LeelawUI.ttf", 0), // Thai, Lao
    ("YuGothR.ttc", 0),  // Japanese and CJK ideographs
    ("malgun.ttf", 0),   // Korean
    ("ebrima.ttf", 0),   // African scripts
    ("seguihis.ttf", 0), // historic scripts
    ("cambria.ttc", 1),  // Cambria Math: styled letters such as bold or script maths letters
    ("micross.ttf", 0),  // broad last resort
];

impl Fonts {
    pub fn new(ctx: &egui::Context) -> Self {
        let mut defs = egui::FontDefinitions::default();
        let add = |defs: &mut egui::FontDefinitions, name: &str, path: &str| {
            let bytes = std::fs::read(path).ok()?;
            defs.font_data.insert(name.into(), Arc::new(egui::FontData::from_owned(bytes)));
            Some(())
        };
        let ui = add(&mut defs, "ui", UI_FONT).is_some();
        let semi = add(&mut defs, "ui-semibold", UI_SEMIBOLD_FONT).is_some();
        let icons = ICON_FONTS.iter().any(|p| add(&mut defs, "icons", p).is_some());

        let proportional = defs.families.entry(FontFamily::Proportional).or_default();
        if ui {
            proportional.insert(0, "ui".into());
        }
        let mut strong = proportional.clone();
        if semi {
            strong.insert(0, "ui-semibold".into());
        }
        defs.families.insert(FontFamily::Name("semibold".into()), strong);
        if icons {
            defs.families.insert(FontFamily::Name("icons".into()), vec!["icons".into()]);
        }
        ctx.set_fonts(defs.clone());
        Fonts { defs, loaded: vec!["segoeui.ttf"], files: HashMap::new(), seen: HashSet::new(), icons }
    }

    /// Loads a fallback font for any character in `text` that the loaded fonts lack.
    fn cover(&mut self, ctx: &egui::Context, text: &str) {
        let mut changed = false;
        for c in text.chars() {
            // Latin, Greek and Cyrillic are in Segoe UI; zero-width characters and selectors draw nothing.
            let invisible = matches!(c, '\u{200B}'..='\u{200F}' | '\u{FE00}'..='\u{FE0F}');
            if (c as u32) < 0x0500 || invisible || !self.seen.insert(c) {
                continue;
            }
            let loaded = self.loaded.clone();
            if loaded.into_iter().any(|f| self.has_glyph(f, index_of(f), c)) {
                continue;
            }
            let Some(&(file, index)) = FALLBACKS.iter().find(|(f, i)| self.has_glyph(f, *i, c)) else {
                continue;
            };
            let Some(Some(data)) = self.files.get(file) else { continue };
            let mut data = data.clone();
            data.index = index;
            self.defs.font_data.insert(file.into(), Arc::new(data));
            let icons = FontFamily::Name("icons".into());
            for (family, fonts) in self.defs.families.iter_mut() {
                if *family != icons {
                    fonts.push(file.into());
                }
            }
            self.loaded.push(file);
            tracing::info!(file, "loaded fallback font");
            changed = true;
        }
        let loaded = &self.loaded;
        self.files.retain(|f, _| loaded.contains(f));
        if changed {
            ctx.set_fonts(self.defs.clone());
        }
    }

    fn has_glyph(&mut self, file: &'static str, index: u32, c: char) -> bool {
        use skrifa::MetadataProvider;
        let font = self
            .files
            .entry(file)
            .or_insert_with(|| std::fs::read(format!(r"C:\Windows\Fonts\{file}")).ok().map(egui::FontData::from_owned));
        font.as_ref()
            .and_then(|d| skrifa::FontRef::from_index((*d.font).as_ref(), index).ok())
            .is_some_and(|f| f.charmap().map(c).is_some())
    }
}

fn index_of(file: &str) -> u32 {
    FALLBACKS.iter().find(|(f, _)| *f == file).map_or(0, |(_, i)| *i)
}

/// The black-and-white theme, applied regardless of the Windows light/dark setting.
pub fn install_style(ctx: &egui::Context) {
    use egui::TextStyle;
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        s.text_styles = [
            (TextStyle::Small, FontId::proportional(12.0)),
            (TextStyle::Body, FontId::proportional(14.0)),
            (TextStyle::Button, FontId::proportional(14.0)),
            (TextStyle::Heading, semibold(20.0)),
            (TextStyle::Monospace, FontId::monospace(13.0)),
        ]
        .into();
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(14.0, 6.0);
        s.interaction.selectable_labels = false;

        let v = &mut s.visuals;
        v.dark_mode = true;
        v.override_text_color = None;
        v.panel_fill = BG;
        v.window_fill = POPUP;
        v.window_stroke = Stroke::NONE;
        v.faint_bg_color = SURFACE;
        v.extreme_bg_color = RAISED;
        v.hyperlink_color = TEXT;
        v.warn_fg_color = TEXT;
        v.error_fg_color = TEXT;
        v.selection.bg_fill = Color32::from_gray(0x5A);
        v.selection.stroke = Stroke::new(1.0, TEXT);
        v.window_corner_radius = CornerRadius::same(8);
        v.menu_corner_radius = CornerRadius::same(6);

        let w = &mut v.widgets;
        w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        w.noninteractive.bg_stroke = Stroke::new(1.0, HOVER);
        w.noninteractive.bg_fill = SURFACE;
        for (state, fill, fg) in [
            (&mut w.inactive, RAISED, MUTED),
            (&mut w.hovered, Color32::from_gray(0x3E), TEXT),
            (&mut w.active, Color32::from_gray(0x4A), TEXT),
            (&mut w.open, Color32::from_gray(0x3E), TEXT),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.bg_stroke = Stroke::NONE;
            state.fg_stroke = Stroke::new(1.5, fg);
            state.corner_radius = CornerRadius::same(4);
            state.expansion = 0.0;
        }
    });
}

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

/// What a list row asked for.
enum RowAction {
    Play(String),
    Queue(String),
    /// Open the playlist at this index of the user's playlists.
    Open(usize),
}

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

/// How the status indicator draws: a filled dot, a ring, or an alert.
#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Ready,
    Waiting,
    Attention,
    Alert,
}

/// A message shown in a strip under the header. Alerts are inverted (black on white).
struct Notice {
    alert: bool,
    text: String,
    link: Option<(&'static str, &'static str)>,
}

/// One row of a track or library list.
struct Row<'a> {
    number: Option<usize>,
    title: &'a str,
    subtitle: &'a str,
    explicit: bool,
    duration_ms: Option<f64>,
    /// A click opens it (a playlist) instead of a double-click playing it.
    opens: bool,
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

    fn icon(&self, icon: Icon, size: f32) -> RichText {
        let (glyph, word) = icon.glyph();
        if self.fonts.icons {
            RichText::new(glyph).family(FontFamily::Name("icons".into())).size(size)
        } else {
            RichText::new(word).size(size.min(13.0))
        }
    }

    /// Paints an icon centred on `at`.
    fn paint_icon(&self, painter: &egui::Painter, at: egui::Pos2, icon: Icon, size: f32, color: Color32) {
        let (glyph, word) = icon.glyph();
        if self.fonts.icons {
            painter.text(at, Align2::CENTER_CENTER, glyph, FontId::new(size, FontFamily::Name("icons".into())), color);
        } else {
            painter.text(at, Align2::CENTER_CENTER, word, FontId::proportional(11.0), color);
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

    /// Short status for the header, and the full sentence for its tooltip.
    fn status(&self) -> (Mark, &'static str, String) {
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

    fn notices(&self) -> Vec<Notice> {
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

    fn header(&mut self, ui: &mut egui::Ui) {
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

    fn notice(&self, ui: &mut egui::Ui, n: &Notice) {
        let (fill, fg, icon) = if n.alert { (TEXT, BG, Icon::Warning) } else { (RAISED, TEXT, Icon::Info) };
        Frame::new().fill(fill).corner_radius(6).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(self.icon(icon, 13.0).color(fg));
                ui.label(RichText::new(&n.text).color(fg));
                if let Some((label, url)) = n.link {
                    ui.hyperlink_to(RichText::new(label).font(semibold(14.0)).color(fg).underline(), url);
                }
            });
        });
    }

    fn select_tab(&mut self, tab: Tab) {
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
    fn menu(&mut self, ui: &mut egui::Ui) {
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

    fn login(&mut self) {
        self.web_error = None;
        let _ = self.web.send(WebCmd::Login);
    }

    fn now_playing(&mut self, ui: &mut egui::Ui) {
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), Sense::hover());
        let side = (bar.width() * 0.3).floor();
        let left = Rect::from_min_max(bar.min, pos2(bar.left() + side, bar.bottom()));
        let right = Rect::from_min_max(pos2(bar.right() - side, bar.top()), bar.max);
        let mid = Rect::from_min_max(pos2(left.right(), bar.top()), pos2(right.left(), bar.bottom()));
        ui.scope_builder(UiBuilder::new().max_rect(left).layout(Layout::left_to_right(Align::Center)), |ui| {
            self.track_info(ui)
        });
        let (controls, progress) = ui
            .scope_builder(UiBuilder::new().max_rect(mid).layout(Layout::top_down(Align::Center)), |ui| {
                let c = ui.scope(|ui| self.controls(ui)).response.rect;
                let p = ui.scope(|ui| self.progress(ui)).response.rect;
                (c.center().y, p.center().y)
            })
            .inner;
        self.attribution_and_volume(ui, right, controls, progress);
    }

    fn track_info(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing = vec2(12.0, 2.0);
        let track = self.player.track.clone();
        match (&track, &self.player.art) {
            (Some(t), Some((url, tex))) if t.art_url.as_ref() == Some(url) => {
                ui.add(egui::Image::from_texture(tex).fit_to_exact_size(vec2(ART_SIZE, ART_SIZE)).corner_radius(4));
            }
            _ => {
                let (rect, _) = ui.allocate_exact_size(vec2(ART_SIZE, ART_SIZE), Sense::hover());
                ui.painter().rect_filled(rect, 4, RAISED);
                self.paint_icon(ui.painter(), rect.center(), Icon::Music, 20.0, MUTED);
            }
        }
        let like =
            self.saved.as_ref().filter(|(uri, _)| track.as_ref().is_some_and(|t| t.uri == *uri)).map(|(_, s)| *s);
        let text_w = ui.available_width() - if like.is_some() { 40.0 } else { 0.0 };
        let mut here = false;
        ui.vertical(|ui| {
            ui.set_max_width(text_w);
            let Some(track) = track else {
                ui.label(RichText::new("Nothing playing").font(semibold(14.0)).color(TEXT));
                if self.ready() {
                    here = ui
                        .add(
                            egui::Button::new(RichText::new("Play here").font(semibold(12.0)).color(TEXT)).frame(false),
                        )
                        .on_hover_text(format!("Move what's playing on your other devices to {}", self.device_name))
                        .clicked();
                } else {
                    ui.add(egui::Label::new(RichText::new("Waiting for Soloist.").small().color(MUTED)).truncate());
                }
                return;
            };
            ui.add(egui::Label::new(RichText::new(&track.title).font(semibold(14.0)).color(TEXT)).truncate())
                .on_hover_text(&track.title);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if track.explicit {
                    explicit_badge(ui);
                }
                ui.add(egui::Label::new(RichText::new(&track.artists).small().color(MUTED)).truncate())
                    .on_hover_text(format!("{} · {}", track.artists, track.album));
            });
            if let Some(url) = track.web_url() {
                ui.hyperlink_to(RichText::new("OPEN SPOTIFY").font(semibold(10.5)).color(MUTED), url)
                    .on_hover_text("Open this track in Spotify");
            }
        });
        if here {
            self.soloist_error = None;
            self.control(Control::Activate);
        }
        if let Some(saved) = like {
            let (icon, tip) =
                if saved { (Icon::HeartFill, "Remove from Liked Songs") } else { (Icon::Heart, "Save to Liked Songs") };
            let color = if saved { TEXT } else { MUTED };
            let b =
                ui.add(egui::Button::new(self.icon(icon, 15.0).color(color)).frame(false).min_size(vec2(32.0, 32.0)));
            focus_ring(ui, &b);
            if b.on_hover_text(tip).clicked() {
                self.toggle_saved();
            }
        }
    }

    fn controls(&mut self, ui: &mut egui::Ui) {
        let p = &self.player;
        let button = 32.0;
        let play = 34.0;
        let gap = 10.0;
        let total = 4.0 * button + play + 4.0 * gap;
        let mut send = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.add_space(((ui.available_width() - total) / 2.0).max(0.0));
            let shuffle = p.options.shuffle;
            if self
                .toggle_button(
                    ui,
                    Icon::Shuffle,
                    shuffle,
                    p.can("shuffle"),
                    if shuffle { "Shuffle on" } else { "Shuffle off" },
                )
                .clicked()
            {
                send = Some(Control::Shuffle(!shuffle));
            }
            if self.icon_button(ui, Icon::Previous, 16.0, p.can("skip_prev"), "Previous").clicked() {
                send = Some(Control::Previous);
            }
            let (icon, tip, c, action) = if p.playing() {
                (Icon::Pause, "Pause", Control::Pause, "pause")
            } else {
                (Icon::Play, "Play", Control::Play, "play")
            };
            if self.round_button(ui, icon, play, p.can(action), tip).clicked() {
                send = Some(c);
            }
            if self.icon_button(ui, Icon::Next, 16.0, p.can("skip_next"), "Next").clicked() {
                send = Some(Control::Next);
            }
            let repeat = p.options.repeat;
            let (icon, tip) = match repeat {
                Repeat::Off => (Icon::RepeatAll, "Repeat off"),
                Repeat::Context => (Icon::RepeatAll, "Repeat all"),
                Repeat::Track => (Icon::RepeatOne, "Repeat one"),
            };
            if self.toggle_button(ui, icon, repeat != Repeat::Off, p.can("set_repeat"), tip).clicked() {
                send = Some(Control::Repeat(repeat.next()));
            }
        });
        if let Some(c) = send {
            self.control(c);
        }
    }

    fn progress(&mut self, ui: &mut egui::Ui) {
        let duration = self.player.track.as_ref().map_or(0.0, |t| t.duration_ms);
        let pos = self.player.position.now_ms(duration);
        let shown = self.player.seek_drag.unwrap_or(pos);
        let can_seek = self.player.track.is_some() && self.player.can("seek");
        let mut commit = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let label_w = 40.0;
            let bar_w = (ui.available_width() - 2.0 * label_w - 16.0).max(60.0);
            time_label(ui, if duration > 0.0 { fmt_time(shown) } else { "-:--".into() }, label_w, Align::Max);
            let (resp, value) = scrub(ui, shown, duration.max(1.0), bar_w, can_seek, "Seek");
            if let Some(v) = value {
                self.player.seek_drag = Some(v);
            }
            if self.player.seek_drag.is_some() && !resp.is_pointer_button_down_on() {
                commit = self.player.seek_drag.take();
            }
            time_label(ui, if duration > 0.0 { fmt_time(duration) } else { "-:--".into() }, label_w, Align::Min);
        });
        if let Some(ms) = commit {
            self.control(Control::Seek(ms as u64));
            // Move locally right away; Soloist's position_sync will confirm.
            self.player.position =
                Position { position_ms: ms, timestamp_ms: now_ms(), speed: self.player.position.speed };
        }

        // Tick once per displayed second while playing; idle otherwise.
        if self.player.playing() && self.player.position.speed > 0.0 {
            let to_next = 1000.0 - (pos % 1000.0);
            ui.ctx().request_repaint_after(Duration::from_millis(to_next.clamp(50.0, 1000.0) as u64));
        }
    }

    /// The Spotify logo on the controls row and volume on the seek row, both flush right.
    fn attribution_and_volume(&mut self, ui: &mut egui::Ui, zone: Rect, logo_y: f32, volume_y: f32) {
        // The volume rail is inset by its handle radius; the logo ends where the rail does.
        let edge = zone.right() - 6.0;
        // The logo attributes the content shown, so it appears only with a track.
        if self.player.track.is_some()
            && let Some(logo) = self.logo(ui.ctx())
        {
            let s = logo.resolution_vec2();
            let size = vec2(LOGO_HEIGHT * s.x / s.y, LOGO_HEIGHT);
            let rect = Rect::from_min_size(pos2(edge - size.x, logo_y - size.y / 2.0), size);
            ui.put(rect, egui::Image::from_texture(&logo).fit_to_exact_size(size))
                .on_hover_text("Content provided by Spotify");
        }

        let mut value = self.player.volume_drag.unwrap_or(self.player.volume);
        let mut commit = None;
        let enabled = self.ready();
        let row = Rect::from_min_max(pos2(zone.left(), volume_y - 8.0), pos2(zone.right(), volume_y + 8.0));
        ui.scope_builder(UiBuilder::new().max_rect(row).layout(Layout::right_to_left(Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let bar_w = (ui.available_width() - 28.0).clamp(48.0, 110.0);
            let (resp, v) = scrub(ui, value as f64, 100.0, bar_w, enabled, "Volume");
            if let Some(v) = v {
                value = v as f32;
                self.player.volume_drag = Some(value);
            }
            if self.player.volume_drag.is_some() && !resp.is_pointer_button_down_on() {
                commit = self.player.volume_drag.take();
            }
            let icon = if value < 0.5 { Icon::Mute } else { Icon::Volume };
            ui.label(self.icon(icon, 14.0).color(MUTED)).on_hover_text(format!("Volume {value:.0}%"));
        });
        if let Some(v) = commit {
            self.player.volume = v;
            self.control(Control::Volume(v.round() as u8));
        }
    }

    fn icon_button(&self, ui: &mut egui::Ui, icon: Icon, size: f32, enabled: bool, tip: &str) -> Response {
        let resp = ui
            .add_enabled(enabled, egui::Button::new(self.icon(icon, size)).frame(false).min_size(vec2(32.0, 32.0)))
            .on_hover_text(tip)
            .on_disabled_hover_text(tip);
        focus_ring(ui, &resp);
        resp
    }

    /// Shuffle and repeat: white with a dot underneath when on, grey when off.
    fn toggle_button(&self, ui: &mut egui::Ui, icon: Icon, on: bool, enabled: bool, tip: &str) -> Response {
        let text = if on { self.icon(icon, 15.0).color(TEXT) } else { self.icon(icon, 15.0) };
        let resp = ui
            .add_enabled(enabled, egui::Button::new(text).frame(false).min_size(vec2(32.0, 32.0)))
            .on_hover_text(tip)
            .on_disabled_hover_text(tip);
        if on && enabled {
            ui.painter().circle_filled(pos2(resp.rect.center().x, resp.rect.bottom() - 2.0), 2.0, TEXT);
        }
        focus_ring(ui, &resp);
        resp
    }

    /// The main play/pause button: a white disc with a black glyph.
    fn round_button(&self, ui: &mut egui::Ui, icon: Icon, size: f32, enabled: bool, tip: &str) -> Response {
        let sense = if enabled { Sense::click() } else { Sense::hover() };
        let (rect, resp) = ui.allocate_exact_size(vec2(size, size), sense);
        let grow = if enabled && resp.hovered() { 1.0 } else { 0.0 };
        let fill = if enabled { TEXT } else { Color32::from_gray(0x5A) };
        ui.painter().circle_filled(rect.center(), size / 2.0 + grow, fill);
        // The play triangle's visual centre sits right of its box.
        let nudge = if matches!(icon, Icon::Play) { vec2(1.0, 0.0) } else { Vec2::ZERO };
        self.paint_icon(ui.painter(), rect.center() + nudge, icon, size * 0.42, BG);
        if resp.has_focus() {
            ui.painter().circle_stroke(rect.center(), size / 2.0 + 3.0, Stroke::new(1.5, TEXT));
        }
        resp.widget_info(|| WidgetInfo::labeled(egui::Role::Button, enabled, tip));
        resp.on_hover_text(tip).on_disabled_hover_text(tip)
    }

    /// A list row: number (or play on hover), title over subtitle, duration at the right.
    /// Returns whether the user asked to play it (play glyph, or double-click unless the row
    /// opens on click), and the row's response.
    fn row(&self, ui: &mut egui::Ui, r: Row, playable: bool) -> (bool, Response) {
        let height = if r.subtitle.is_empty() { 36.0 } else { 50.0 };
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(egui::Role::Button, playable, format!("{} {}", r.title, r.subtitle)));
        if resp.gained_focus() {
            resp.scroll_to_me(None);
        }
        // Enter and Space play a focused row; one that opens gets them as a click.
        let key = resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space));
        let mut play = playable && !r.opens && (key || resp.double_clicked());
        if !ui.is_rect_visible(rect) {
            return (play, resp); // scrolled out of view: nothing to draw
        }
        let hovered = resp.hovered();
        let painter = ui.painter_at(rect);
        if hovered {
            painter.rect_filled(rect, 4, ROW_HOVER);
        }
        if resp.has_focus() {
            painter.rect_stroke(rect, 4, Stroke::new(1.5, TEXT), egui::StrokeKind::Inside);
        }

        let lead = Rect::from_min_size(rect.min, vec2(40.0, height));
        if playable && hovered {
            self.paint_icon(&painter, lead.center(), Icon::Play, 12.0, TEXT);
            let on_lead = resp.interact_pointer_pos().is_some_and(|p| lead.contains(p));
            play |= resp.clicked() && on_lead;
        } else if let Some(n) = r.number {
            painter.text(lead.center(), Align2::CENTER_CENTER, n.to_string(), FontId::proportional(13.0), MUTED);
        }

        let mut right = rect.right() - 14.0;
        if let Some(ms) = r.duration_ms {
            let g = painter.layout_no_wrap(fmt_time(ms), FontId::proportional(13.0), MUTED);
            let w = g.size().x;
            painter.galley(pos2(right - w, rect.center().y - g.size().y / 2.0), g, MUTED);
            right -= w + 20.0;
        }
        let x = lead.right() + 2.0;
        let width = (right - x).max(40.0);
        let title = one_line(&painter, r.title, FontId::proportional(14.5), TEXT, width);
        if r.subtitle.is_empty() {
            painter.galley(pos2(x, rect.center().y - title.size().y / 2.0), title, TEXT);
        } else {
            painter.galley(pos2(x, rect.top() + 7.0), title, TEXT);
            let mut sx = x;
            let sy = rect.top() + 28.0;
            if r.explicit {
                let badge = Rect::from_min_size(pos2(sx, sy + 1.0), vec2(15.0, 15.0));
                painter.rect_filled(badge, 2, MUTED);
                painter.text(badge.center(), Align2::CENTER_CENTER, "E", semibold(10.0), BG);
                sx += 21.0;
            }
            let sub = one_line(&painter, r.subtitle, FontId::proportional(13.0), MUTED, (width - (sx - x)).max(20.0));
            painter.galley(pos2(sx, sy), sub, MUTED);
        }
        let resp = match (r.opens, playable) {
            (true, _) => resp.on_hover_text("Click to open. Click the play icon to play. Right-click for more."),
            (false, true) => resp.on_hover_text("Double-click, or click the play icon, to play. Right-click for more."),
            (false, false) => resp,
        };
        (play, resp)
    }

    /// Right-click menu for a row: play, add to queue (tracks only) and open in Spotify.
    fn row_menu(&self, resp: &Response, uri: &str, can_play: bool) -> Option<RowAction> {
        let mut action = None;
        resp.context_menu(|ui| {
            ui.set_min_width(180.0);
            if ui.add_enabled(can_play, egui::Button::new(RichText::new("Play").color(TEXT))).clicked() {
                action = Some(RowAction::Play(uri.to_owned()));
                ui.close();
            }
            if uri.starts_with("spotify:track:")
                && ui.add_enabled(can_play, egui::Button::new(RichText::new("Add to queue").color(TEXT))).clicked()
            {
                action = Some(RowAction::Queue(uri.to_owned()));
                ui.close();
            }
            if let Some(url) = web_url(uri)
                && ui.button(RichText::new("Open in Spotify").color(TEXT)).clicked()
            {
                ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                ui.close();
            }
        });
        action
    }

    /// Rows for a list of Web API items, numbered or not. Returns what the user asked for.
    fn item_rows(&self, ui: &mut egui::Ui, items: &[Item], numbered: bool, can_play: bool) -> Option<RowAction> {
        let mut action = None;
        for (i, item) in items.iter().enumerate() {
            // Files on the user's own disk are listed, but Soloist can't stream them.
            let can_play = can_play && !item.uri.starts_with("spotify:local:");
            let (play, resp) = self.row(ui, item_row(item, numbered.then_some(i + 1)), can_play);
            if play {
                action = Some(RowAction::Play(item.uri.clone()));
            }
            if let Some(a) = self.row_menu(&resp, &item.uri, can_play) {
                action = Some(a);
            }
        }
        action
    }

    fn section(&self, ui: &mut egui::Ui, title: &str) {
        ui.add_space(14.0);
        ui.label(RichText::new(title).font(semibold(16.0)).color(TEXT));
        ui.add_space(4.0);
    }

    /// A centred message for a view that has nothing to show yet.
    fn empty(&self, ui: &mut egui::Ui, title: &str, body: &str) {
        ui.add_space((ui.available_height() * 0.22).max(16.0));
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(title).font(semibold(17.0)).color(TEXT));
            ui.add_space(4.0);
            ui.label(RichText::new(body).color(MUTED));
        });
    }

    /// Shared by the Web API views. Returns true when logged in.
    fn require_login(&mut self, ui: &mut egui::Ui) -> bool {
        if let Some(e) = self.web_error.clone() {
            self.notice(ui, &Notice { alert: true, text: e, link: None });
            ui.add_space(8.0);
        }
        match &self.account {
            Account::LoggedIn { .. } => return true,
            Account::NotConfigured => self.empty(
                ui,
                "Add your Spotify Client ID",
                "Put it in config.toml under [spotify] client_id, then restart NoWave.",
            ),
            Account::Connecting(error) => {
                let body = match error {
                    Some(e) => format!("{e} NoWave keeps trying."),
                    None => "Restoring your login.".to_owned(),
                };
                self.empty(ui, "Connecting to Spotify", &body);
            }
            Account::LoggingIn => {
                self.empty(ui, "Finish logging in", "Approve NoWave in the browser window that just opened.");
                let mut cancel = false;
                ui.vertical_centered(|ui| {
                    ui.add_space(16.0);
                    cancel = pill(ui, "Cancel", false).clicked();
                });
                if cancel {
                    let _ = self.web.send(WebCmd::CancelLogin);
                }
            }
            Account::LoggedOut => {
                self.empty(ui, "Log in to search and see your library", "Spotify's login page opens in your browser.");
                let mut clicked = false;
                ui.vertical_centered(|ui| {
                    ui.add_space(16.0);
                    clicked = pill(ui, "Log in to Spotify", true).clicked();
                });
                if clicked {
                    self.login();
                }
            }
        }
        false
    }

    fn queue(&mut self, ui: &mut egui::Ui) {
        if !self.ready() {
            self.empty(
                ui,
                "Your queue appears here",
                &format!("Once Soloist is ready, play something on {} to see what's next.", self.device_name),
            );
            return;
        }
        let queue = &self.player.queue;
        if queue.is_empty() {
            self.empty(ui, "Nothing queued", "Play an album or playlist, or add songs to the queue in Spotify.");
            return;
        }
        let mut action = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let mut section = None;
            for (i, item) in queue.iter().enumerate() {
                if section != Some(item.source) {
                    section = Some(item.source);
                    let title = match item.source {
                        Source::Queue => "Next in queue",
                        Source::Autoplay => "Autoplay",
                        Source::Context | Source::Unknown => "Next up",
                    };
                    self.section(ui, title);
                }
                let t = &item.track;
                let row = Row {
                    number: Some(i + 1),
                    title: &t.title,
                    subtitle: &t.artists,
                    explicit: t.explicit,
                    duration_ms: Some(t.duration_ms),
                    opens: false,
                };
                let (_, resp) = self.row(ui, row, false);
                if let Some(a) = self.row_menu(&resp, &t.uri, true) {
                    action = Some(a);
                }
            }
        });
        if let Some(a) = action {
            self.act(a);
        }
    }

    fn search(&mut self, ui: &mut egui::Ui) {
        if !self.require_login(ui) {
            return;
        }
        let id = ui.make_persistent_id("search-box");
        let focused = ui.memory(|m| m.has_focus(id));
        let mut submit = false;
        Frame::new()
            .fill(RAISED)
            .stroke(Stroke::new(1.0, if focused { TEXT } else { RAISED }))
            .corner_radius(20)
            .inner_margin(Margin::symmetric(14, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(self.icon(Icon::Search, 15.0).color(MUTED));
                    let w = ui.available_width() - if self.searching { 28.0 } else { 0.0 };
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut self.query)
                            .id(id)
                            .frame(Frame::new())
                            .hint_text(RichText::new("Search songs, albums, artists and playlists").color(MUTED))
                            .text_color(TEXT)
                            .desired_width(w),
                    );
                    if edit.changed() {
                        self.fonts.cover(ui.ctx(), &self.query);
                    }
                    submit = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if std::mem::take(&mut self.focus_search) {
                        edit.request_focus();
                    }
                    if self.searching {
                        ui.spinner();
                    }
                });
            });
        let query = self.query.trim().to_owned();
        if submit && !query.is_empty() {
            self.searching = true;
            self.web_error = None;
            self.last_search = query.clone();
            let _ = self.web.send(WebCmd::Search(query));
        }

        let Some((q, results)) = &self.results else {
            self.empty(ui, "Find something to play", "Type a search and press Enter. Results play on this device.");
            return;
        };
        let can_play = self.ready();
        let mut action = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            if [&results.tracks, &results.albums, &results.artists, &results.playlists].iter().all(|v| v.is_empty()) {
                self.empty(
                    ui,
                    &format!("No results for \u{201C}{q}\u{201D}"),
                    "Check the spelling, or try fewer words.",
                );
            }
            for (title, items, numbered) in [
                ("Songs", &results.tracks, true),
                ("Albums", &results.albums, false),
                ("Artists", &results.artists, false),
                ("Playlists", &results.playlists, false),
            ] {
                if items.is_empty() {
                    continue;
                }
                self.section(ui, title);
                if let Some(a) = self.item_rows(ui, items, numbered, can_play) {
                    action = Some(a);
                }
            }
        });
        if let Some(a) = action {
            self.act(a);
        }
    }

    fn playlists_tab(&mut self, ui: &mut egui::Ui) {
        if !self.require_login(ui) {
            return;
        }
        if self.open.is_some() {
            self.playlist_page(ui);
            return;
        }
        if self.playlists.is_none() && !self.loading_playlists && self.web_error.is_none() {
            self.loading_playlists = true;
            let _ = self.web.send(WebCmd::LoadPlaylists);
        }
        let summary = match &self.playlists {
            Some(p) if p.len() == 1 => "1 playlist".to_owned(),
            Some(p) => format!("{} playlists", p.len()),
            None => String::new(),
        };
        if self.list_header(ui, None, "Your playlists", &summary, self.loading_playlists).0 {
            self.web_error = None;
            self.loading_playlists = true;
            let _ = self.web.send(WebCmd::LoadPlaylists);
        }
        let Some(items) = &self.playlists else { return };
        if items.is_empty() {
            self.empty(ui, "No playlists yet", "Playlists you make or save in Spotify show up here.");
            return;
        }
        let can_play = self.ready();
        let mut action = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for (i, item) in items.iter().enumerate() {
                let (play, resp) = self.row(ui, Row { opens: true, ..item_row(item, None) }, can_play);
                if play {
                    action = Some(RowAction::Play(item.uri.clone()));
                } else if resp.clicked() {
                    action = Some(RowAction::Open(i));
                }
                if let Some(a) = self.row_menu(&resp, &item.uri, can_play) {
                    action = Some(a);
                }
            }
        });
        if let Some(a) = action {
            self.act(a);
        }
    }

    /// One playlist's songs, opened from the Playlists tab.
    fn playlist_page(&mut self, ui: &mut egui::Ui) {
        let Some(open) = &self.open else { return };
        let back = ui
            .add(egui::Button::new(RichText::new("\u{2190}  Your playlists").small().color(MUTED)).frame(false))
            .on_hover_text("Back (Esc)")
            .clicked();
        ui.add_space(4.0);
        let can_play = self.ready();
        let summary = match open.total {
            Some(n) => format!("{} · {n} songs", open.item.detail.split(" · ").next().unwrap_or_default()),
            None => open.item.detail.clone(),
        };
        let (refresh, all) = self.list_header(ui, Some(can_play), &open.item.name, &summary, open.loading);
        let mut action = all.then(|| RowAction::Play(open.item.uri.clone()));
        let mut more = false;
        // Songs already listed stay when a refresh or "Load more" fails.
        if let Some((e, _)) = open.failed.as_ref().filter(|_| !open.tracks.is_empty()) {
            self.notice(ui, &Notice { alert: true, text: e.clone(), link: None });
            ui.add_space(8.0);
        }
        if let Some((e, refused)) = open.failed.as_ref().filter(|_| open.tracks.is_empty()) {
            let (title, body) = if *refused {
                (
                    "Spotify won't list these songs",
                    "It shares the songs of playlists you own. You can still play this one with the play button.",
                )
            } else {
                ("Couldn't load this playlist", "Use the refresh button to try again.")
            };
            self.empty(ui, title, body);
            ui.vertical_centered(|ui| {
                ui.add_space(6.0);
                ui.label(RichText::new(e).small().color(MUTED));
            });
        } else if open.total == Some(0) {
            self.empty(ui, "This playlist is empty", "Songs added in Spotify show up here.");
        } else {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                if let Some(a) = self.item_rows(ui, &open.tracks, true, can_play) {
                    action = Some(a);
                }
                if open.total.is_some_and(|t| open.next < t) {
                    ui.add_space(12.0);
                    ui.vertical_centered(|ui| {
                        more = ui.add_enabled_ui(!open.loading, |ui| pill(ui, "Load more", false)).inner.clicked();
                    });
                    ui.add_space(12.0);
                }
            });
        }
        if back {
            self.open = None;
            return;
        }
        if let Some(o) = self.open.as_mut()
            && (refresh || more)
        {
            o.loading = true;
            o.failed = None;
            let offset = if refresh { 0 } else { o.next };
            let _ = self.web.send(WebCmd::LoadPlaylist { uri: o.item.uri.clone(), offset });
        }
        if let Some(a) = action {
            self.act(a);
        }
    }

    fn recent_tab(&mut self, ui: &mut egui::Ui) {
        if !self.require_login(ui) {
            return;
        }
        if self.recent.is_none() && !self.loading_recent && self.web_error.is_none() {
            self.loading_recent = true;
            let _ = self.web.send(WebCmd::LoadRecent);
        }
        let summary = match &self.recent {
            Some(r) if !r.is_empty() => "Your last 50 plays, newest first".to_owned(),
            _ => String::new(),
        };
        if self.list_header(ui, None, "Recently played", &summary, self.loading_recent).0 {
            self.web_error = None;
            self.loading_recent = true;
            let _ = self.web.send(WebCmd::LoadRecent);
        }
        let Some(items) = &self.recent else { return };
        if items.is_empty() {
            self.empty(ui, "Nothing played yet", "Songs you play on any device show up here.");
            return;
        }
        let can_play = self.ready();
        let mut action = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            action = self.item_rows(ui, items, true, can_play);
        });
        if let Some(a) = action {
            self.act(a);
        }
    }

    fn liked_tab(&mut self, ui: &mut egui::Ui) {
        if !self.require_login(ui) {
            return;
        }
        if self.liked_total.is_none() && !self.loading_liked && self.web_error.is_none() {
            self.loading_liked = true;
            let _ = self.web.send(WebCmd::LoadLiked(0));
        }
        let can_play = self.ready();
        let collection = match &self.account {
            Account::LoggedIn { id, .. } if !id.is_empty() => Some(format!("spotify:user:{id}:collection")),
            _ => None,
        };
        let summary = match self.liked_total {
            Some(1) => "1 song".to_owned(),
            Some(n) => format!("{n} songs"),
            None => String::new(),
        };
        let mut play = None;
        let (refresh, all) =
            self.list_header(ui, collection.as_ref().map(|_| can_play), "Liked Songs", &summary, self.loading_liked);
        if refresh {
            self.web_error = None;
            self.loading_liked = true;
            let _ = self.web.send(WebCmd::LoadLiked(0));
        }
        if all {
            play = collection;
        }
        if self.liked_total == Some(0) {
            self.empty(ui, "No liked songs yet", "Songs you like in Spotify show up here.");
        }
        let mut more = false;
        let mut action = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            action = self.item_rows(ui, &self.liked, true, can_play);
            if self.liked_total.is_some_and(|t| self.liked_next < t) {
                ui.add_space(12.0);
                ui.vertical_centered(|ui| {
                    more = ui.add_enabled_ui(!self.loading_liked, |ui| pill(ui, "Load more", false)).inner.clicked();
                });
                ui.add_space(12.0);
            }
        });
        if more {
            self.loading_liked = true;
            let _ = self.web.send(WebCmd::LoadLiked(self.liked_next));
        }
        if let Some(uri) = play {
            self.play(uri);
        }
        if let Some(a) = action {
            self.act(a);
        }
    }

    /// Title, count and a refresh button, with an optional play-all disc (`Some(enabled)`).
    /// Returns (refresh clicked, play-all clicked).
    fn list_header(
        &self,
        ui: &mut egui::Ui,
        play_all: Option<bool>,
        title: &str,
        summary: &str,
        loading: bool,
    ) -> (bool, bool) {
        let mut refresh = false;
        let mut all = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            if let Some(enabled) = play_all {
                let tip = if enabled { "Play all" } else { "Soloist isn't ready" };
                all = self.round_button(ui, Icon::Play, 40.0, enabled, tip).clicked();
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(RichText::new(title).font(semibold(18.0)).color(TEXT));
                ui.label(
                    RichText::new(if loading && summary.is_empty() { "Loading…" } else { summary })
                        .small()
                        .color(MUTED),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if loading {
                    ui.spinner();
                } else {
                    refresh = self.icon_button(ui, Icon::Refresh, 14.0, true, "Refresh").clicked();
                }
            });
        });
        ui.add_space(8.0);
        (refresh, all)
    }

    fn play(&mut self, uri: String) {
        self.soloist_error = None;
        self.control(Control::PlayUri(uri));
    }

    /// App-wide keys, skipped while typing in a text field.
    fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers};
        if ctx.text_edit_focused() {
            return;
        }
        // Space and arrows belong to a focused button or slider.
        let free = ctx.memory(|m| m.focused().is_none());
        let ctrl = Modifiers::COMMAND;
        // Esc closes an open menu before it leaves a page.
        let on_page = self.tab == Tab::Playlists && self.open.is_some() && !self.mini && !egui::Popup::is_any_open(ctx);
        let mut tab = None;
        let (mut play, mut next, mut prev, mut seek, mut volume) = (false, false, false, 0.0, 0.0);
        let (mut search, mut mini, mut back) = (false, false, false);
        ctx.input_mut(|i| {
            for (n, key) in [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5].into_iter().enumerate() {
                if i.consume_key(ctrl, key) {
                    tab = Some(TABS[n].0);
                }
            }
            search = i.consume_key(ctrl, Key::F);
            mini = i.consume_key(ctrl, Key::M);
            next = i.consume_key(ctrl, Key::ArrowRight);
            prev = i.consume_key(ctrl, Key::ArrowLeft);
            if i.consume_key(ctrl, Key::ArrowUp) {
                volume = 5.0;
            }
            if i.consume_key(ctrl, Key::ArrowDown) {
                volume = -5.0;
            }
            back = on_page && i.consume_key(Modifiers::NONE, Key::Escape);
            if free {
                play = i.consume_key(Modifiers::NONE, Key::Space);
                if i.consume_key(Modifiers::NONE, Key::ArrowRight) {
                    seek = 5000.0;
                }
                if i.consume_key(Modifiers::NONE, Key::ArrowLeft) {
                    seek = -5000.0;
                }
            }
        });
        if let Some(t) = tab {
            self.set_mini(ctx, false);
            self.select_tab(t);
        }
        if search {
            self.set_mini(ctx, false);
            self.select_tab(Tab::Search);
            self.focus_search = true;
        }
        if mini {
            self.set_mini(ctx, !self.mini);
        }
        if back {
            self.open = None;
        }
        let p = &self.player;
        if play && p.can(if p.playing() { "pause" } else { "play" }) {
            self.control(if p.playing() { Control::Pause } else { Control::Play });
        }
        if next && p.can("skip_next") {
            self.control(Control::Next);
        }
        if prev && p.can("skip_prev") {
            self.control(Control::Previous);
        }
        if volume != 0.0 && self.ready() {
            let v = (p.volume + volume).clamp(0.0, 100.0);
            self.player.volume = v;
            self.control(Control::Volume(v.round() as u8));
        }
        let p = &self.player;
        if seek != 0.0 && p.can("seek") {
            let duration = p.track.as_ref().map_or(0.0, |t| t.duration_ms);
            let ms = (p.position.now_ms(duration) + seek).clamp(0.0, duration);
            self.control(Control::Seek(ms as u64));
            self.player.position =
                Position { position_ms: ms, timestamp_ms: now_ms(), speed: self.player.position.speed };
        }
    }

    /// The mini player is a small always-on-top window with just the player.
    fn set_mini(&mut self, ctx: &egui::Context, on: bool) {
        use egui::ViewportCommand as V;
        if self.mini == on {
            return;
        }
        self.mini = on;
        if on {
            self.was_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            if self.was_maximized {
                // A maximized window ignores size changes.
                ctx.send_viewport_cmd(V::Maximized(false));
                self.full_size = None;
            } else {
                self.full_size = ctx.input(|i| i.viewport().inner_rect.map(|r| r.size()));
            }
            ctx.send_viewport_cmd(V::MinInnerSize(MINI_SIZE));
            ctx.send_viewport_cmd(V::InnerSize(MINI_SIZE));
            ctx.send_viewport_cmd(V::WindowLevel(egui::WindowLevel::AlwaysOnTop));
        } else {
            ctx.send_viewport_cmd(V::WindowLevel(egui::WindowLevel::Normal));
            ctx.send_viewport_cmd(V::MinInnerSize(vec2(560.0, 420.0)));
            ctx.send_viewport_cmd(V::InnerSize(self.full_size.unwrap_or(vec2(720.0, 560.0)).max(vec2(560.0, 420.0))));
            if self.was_maximized {
                ctx.send_viewport_cmd(V::Maximized(true));
            }
        }
    }

    /// Track, controls and attribution in a strip.
    fn mini_player(&mut self, ui: &mut egui::Ui) {
        let full = ui.available_rect_before_wrap();
        let side = 128.0;
        let top = Rect::from_min_size(full.min, vec2(full.width(), ART_SIZE));
        let info = Rect::from_min_max(top.min, pos2(top.right() - side, top.bottom()));
        ui.scope_builder(UiBuilder::new().max_rect(info).layout(Layout::left_to_right(Align::Center)), |ui| {
            self.track_info(ui)
        });
        // Back to the full window at the top right, the logo under it.
        let expand = Rect::from_min_size(pos2(top.right() - 32.0, top.top() - 4.0), vec2(32.0, 28.0));
        let mut leave = false;
        ui.scope_builder(UiBuilder::new().max_rect(expand), |ui| {
            leave = self.icon_button(ui, Icon::Expand, 13.0, true, "Full window (Ctrl+M)").clicked();
        });
        if self.player.track.is_some()
            && let Some(logo) = self.logo(ui.ctx())
        {
            let s = logo.resolution_vec2();
            let size = vec2(LOGO_HEIGHT * s.x / s.y, LOGO_HEIGHT);
            let rect = Rect::from_min_size(pos2(top.right() - size.x, top.bottom() - size.y), size);
            ui.put(rect, egui::Image::from_texture(&logo).fit_to_exact_size(size))
                .on_hover_text("Content provided by Spotify");
        }
        let rest = Rect::from_min_max(pos2(full.left(), top.bottom() + 8.0), full.max);
        ui.scope_builder(UiBuilder::new().max_rect(rest).layout(Layout::top_down(Align::Center)), |ui| {
            self.controls(ui);
            self.progress(ui);
        });
        if leave {
            self.set_mini(ui.ctx(), false);
        }
    }
}

fn item_row(item: &Item, number: Option<usize>) -> Row<'_> {
    Row {
        number,
        title: &item.name,
        subtitle: &item.detail,
        explicit: item.explicit,
        duration_ms: item.duration_ms,
        opens: false,
    }
}

/// A pill tab: white with black text when selected, dark grey otherwise.
fn chip(ui: &mut egui::Ui, selected: bool, text: &str) -> Response {
    let fg = if selected { BG } else { TEXT };
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::proportional(13.0), fg);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 24.0, 30.0), Sense::click());
    let fill = if selected {
        TEXT
    } else if resp.hovered() {
        HOVER
    } else {
        RAISED
    };
    ui.painter().rect_filled(rect, 15, fill);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, fg);
    if resp.has_focus() {
        ui.painter().rect_stroke(rect.expand(2.0), 17, Stroke::new(1.5, TEXT), egui::StrokeKind::Outside);
    }
    resp.widget_info(|| WidgetInfo::selected(egui::Role::Tab, true, selected, text));
    resp
}

/// An outline around a frameless button that has the keyboard focus.
fn focus_ring(ui: &egui::Ui, resp: &Response) {
    if resp.has_focus() {
        ui.painter().rect_stroke(resp.rect, 6, Stroke::new(1.5, TEXT), egui::StrokeKind::Inside);
    }
}

/// Primary: white with black text. Secondary: outlined.
fn pill(ui: &mut egui::Ui, text: &str, primary: bool) -> Response {
    let (fill, fg, stroke) =
        if primary { (TEXT, BG, Stroke::NONE) } else { (Color32::TRANSPARENT, TEXT, Stroke::new(1.0, OUTLINE)) };
    let resp = ui.add(
        egui::Button::new(RichText::new(text).font(semibold(13.5)).color(fg))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(18)
            .min_size(vec2(0.0, 36.0)),
    );
    if resp.has_focus() {
        ui.painter().rect_stroke(resp.rect.expand(2.0), 20, Stroke::new(1.5, TEXT), egui::StrokeKind::Outside);
    }
    resp
}

fn status_mark(ui: &mut egui::Ui, mark: Mark, text: &str) -> Response {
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

fn explicit_badge(ui: &mut egui::Ui) {
    ui.label(RichText::new(" E ").font(semibold(9.5)).background_color(MUTED).color(BG)).on_hover_text("Explicit");
}

fn time_label(ui: &mut egui::Ui, text: String, width: f32, align: Align) {
    ui.allocate_ui_with_layout(vec2(width, 16.0), Layout::top_down(align), |ui| {
        ui.label(RichText::new(text).font(FontId::proportional(11.5)).color(MUTED));
    });
}

/// A thin bar for seeking and volume: white fill on a grey rail, with a handle while hovered.
/// Returns the value the pointer or arrow keys set, if any.
fn scrub(ui: &mut egui::Ui, value: f64, max: f64, width: f32, enabled: bool, label: &str) -> (Response, Option<f64>) {
    let sense = if enabled { Sense::click_and_drag() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 16.0), sense);
    let rail = Rect::from_center_size(rect.center(), vec2(width - 12.0, 4.0));
    let mut out = None;
    if enabled {
        if resp.is_pointer_button_down_on()
            && let Some(p) = resp.interact_pointer_pos()
        {
            out = Some(((p.x - rail.left()) / rail.width()).clamp(0.0, 1.0) as f64 * max);
        }
        if resp.has_focus() {
            // Keep left and right for the slider; egui would move the focus with them.
            let keys = egui::EventFilter { horizontal_arrows: true, ..Default::default() };
            ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, keys));
            let step = max / 20.0;
            ui.input(|i| {
                if i.key_pressed(egui::Key::ArrowRight) {
                    out = Some((value + step).min(max));
                }
                if i.key_pressed(egui::Key::ArrowLeft) {
                    out = Some((value - step).max(0.0));
                }
            });
        }
    }
    let frac = (out.unwrap_or(value) / max).clamp(0.0, 1.0) as f32;
    let painter = ui.painter();
    let color = |c: Color32| if enabled { c } else { c.gamma_multiply(0.5) };
    painter.rect_filled(rail, 2, color(RAIL));
    let filled = Rect::from_min_max(rail.min, pos2(rail.left() + rail.width() * frac, rail.max.y));
    painter.rect_filled(filled, 2, color(TEXT));
    if enabled && (resp.hovered() || resp.dragged() || resp.has_focus()) {
        painter.circle_filled(pos2(filled.right(), rail.center().y), 6.0, TEXT);
    }
    resp.widget_info(|| WidgetInfo::slider(enabled, value, label));
    (resp, out)
}

/// One line of text, cut with an ellipsis at `width`.
fn one_line(painter: &egui::Painter, text: &str, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = TextWrapping::truncate_at_width(width);
    painter.layout_job(job)
}

fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_millis() as f64)
}

fn fmt_time(ms: f64) -> String {
    let s = (ms / 1000.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_fonts_cover_scripts_and_symbols() {
        let ctx = egui::Context::default();
        let mut f = Fonts::new(&ctx);
        // Malayalam, Korean, Japanese, an emoji, a control-knobs emoji with its selector, a script S.
        f.cover(&ctx, "Kiliye \u{0D05} \u{D55C} \u{65E5}\u{3042} \u{1F525} \u{1F39B}\u{FE0F} \u{1D4E2}");
        for c in ['\u{0D05}', '\u{D55C}', '\u{65E5}', '\u{3042}', '\u{1F525}', '\u{1F39B}', '\u{1D4E2}'] {
            // Build machines may lack some fonts; only characters some installed font has must be covered.
            if !FALLBACKS.iter().any(|(file, i)| f.has_glyph(file, *i, c)) {
                continue;
            }
            let loaded = f.loaded.clone();
            assert!(loaded.into_iter().any(|l| f.has_glyph(l, index_of(l), c)), "{c:?} not covered by {:?}", f.loaded);
        }
        // Plain Latin text loads nothing new.
        let before = f.loaded.len();
        f.cover(&ctx, "Plain title");
        assert_eq!(f.loaded.len(), before);
    }

    type Sent = (tokio::sync::mpsc::UnboundedReceiver<Cmd>, tokio::sync::mpsc::UnboundedReceiver<WebCmd>);

    /// A logged-in app with a track playing, and the commands it sends.
    fn app(ctx: &egui::Context) -> (App, Sent) {
        let (cmd, cmds) = tokio::sync::mpsc::unbounded_channel();
        let (web, webs) = tokio::sync::mpsc::unbounded_channel();
        let events = std::sync::mpsc::channel().1;
        let mut app = App::new(events, cmd, web, &Config::default(), None, Fonts::new(ctx), false);
        app.socket = true;
        app.logged_in = Some(true);
        app.account = Account::LoggedIn { name: "n".into(), id: "u".into() };
        app.player.track = Some(track("spotify:track:1"));
        app.player.actions = ["play", "seek", "skip_next"].map(String::from).to_vec();
        (app, (cmds, webs))
    }

    fn track(uri: &str) -> Track {
        Track {
            uri: uri.into(),
            title: "T".into(),
            artists: "A".into(),
            album: "Al".into(),
            duration_ms: 200_000.0,
            ..Default::default()
        }
    }

    fn item(uri: &str) -> Item {
        Item { uri: uri.into(), name: "I".into(), detail: "D".into(), explicit: false, duration_ms: None }
    }

    fn error(source: webapi::Source) -> Event {
        Event::Web(WebEvent::Error { source, message: "no".into(), refused: false })
    }

    #[test]
    fn heart_goes_back_when_saving_fails() {
        let ctx = egui::Context::default();
        let (mut app, mut sent) = app(&ctx);
        app.saved = Some(("spotify:track:1".into(), false));
        app.toggle_saved();
        assert!(app.saved.as_ref().unwrap().1);
        assert!(matches!(sent.1.try_recv(), Ok(WebCmd::Save { saved: true, .. })));
        app.apply(error(webapi::Source::Save { uri: "spotify:track:1".into(), saved: true }), &ctx);
        assert!(!app.saved.as_ref().unwrap().1);
        assert_eq!(app.notices().len(), 1); // the Queue tab says why
    }

    #[test]
    fn liked_songs_follow_the_heart_without_reloading() {
        let ctx = egui::Context::default();
        let (mut app, mut sent) = app(&ctx);
        app.liked = vec![item("spotify:track:2")];
        (app.liked_next, app.liked_total) = (1, Some(5));
        app.update_liked("spotify:track:1", true);
        assert_eq!((app.liked[0].uri.as_str(), app.liked_next, app.liked_total), ("spotify:track:1", 2, Some(6)));
        app.update_liked("spotify:track:1", false);
        assert_eq!((app.liked.len(), app.liked_next, app.liked_total), (1, 1, Some(5)));
        assert!(sent.1.try_recv().is_err());
    }

    #[test]
    fn errors_reach_only_their_own_view() {
        let ctx = egui::Context::default();
        let (mut app, _sent) = app(&ctx);
        let open = |tracks| OpenList {
            item: item("spotify:playlist:1"),
            tracks,
            next: 1,
            total: Some(2),
            loading: true,
            failed: None,
        };
        app.open = Some(open(vec![item("spotify:track:2")]));
        app.loading_recent = true;
        app.apply(error(webapi::Source::Recent), &ctx);
        assert!(!app.loading_recent && app.web_error.is_none() && app.open.as_ref().unwrap().loading);
        app.apply(error(webapi::Source::Playlist("spotify:playlist:1".into())), &ctx);
        let o = app.open.as_ref().unwrap();
        assert!(!o.loading && o.failed.is_some() && o.tracks.len() == 1); // listed songs stay
    }

    /// Runs one frame with these keys pressed.
    fn press(ctx: &egui::Context, keys: &[(egui::Modifiers, egui::Key)], mut f: impl FnMut(&mut egui::Ui)) {
        let events = keys
            .iter()
            .map(|&(modifiers, key)| egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            })
            .collect();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0))),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| f(ui)).textures_delta.clear();
    }

    #[test]
    fn enter_plays_a_focused_row() {
        use egui::{Key, Modifiers};
        let ctx = egui::Context::default();
        let (app, _sent) = app(&ctx);
        let items = [item("spotify:track:1"), item("spotify:track:2")];
        let mut action = None;
        let mut rows = |keys: &[(Modifiers, Key)]| {
            press(&ctx, keys, |ui| action = app.item_rows(ui, &items, true, true));
            action.take()
        };
        assert!(rows(&[]).is_none());
        rows(&[(Modifiers::NONE, Key::Tab)]);
        rows(&[]);
        assert!(matches!(rows(&[(Modifiers::NONE, Key::Enter)]), Some(RowAction::Play(u)) if u == "spotify:track:1"));
    }

    #[test]
    fn shortcuts_work_while_a_button_has_focus() {
        use egui::{Key, Modifiers};
        let ctx = egui::Context::default();
        let (mut app, mut sent) = app(&ctx);
        let frame = |app: &mut App, keys: &[(Modifiers, Key)]| {
            press(&ctx, keys, |ui| {
                app.shortcuts(ui.ctx());
                let _ = ui.button("a");
            });
        };
        frame(&mut app, &[(Modifiers::NONE, Key::Space)]);
        assert!(matches!(sent.0.try_recv(), Ok(Cmd::Control(Control::Play))));
        frame(&mut app, &[(Modifiers::NONE, Key::Tab)]);
        frame(&mut app, &[]);
        assert!(ctx.memory(|m| m.focused().is_some()));
        frame(&mut app, &[(Modifiers::COMMAND, Key::ArrowRight)]);
        assert!(matches!(sent.0.try_recv(), Ok(Cmd::Control(Control::Next))));
        // Space belongs to the focused button.
        frame(&mut app, &[(Modifiers::NONE, Key::Space)]);
        assert!(sent.0.try_recv().is_err());
    }

    #[test]
    fn arrow_keys_move_a_focused_slider_and_keep_the_focus() {
        use egui::{Key, Modifiers};
        let ctx = egui::Context::default();
        let mut set = None;
        let mut frame = |keys: &[(Modifiers, Key)]| {
            press(&ctx, keys, |ui| {
                ui.horizontal(|ui| {
                    set = scrub(ui, 50.0, 100.0, 100.0, true, "Volume").1;
                    let _ = ui.button("next");
                });
            });
            set
        };
        frame(&[]);
        frame(&[(Modifiers::NONE, Key::Tab)]);
        frame(&[]);
        assert_eq!(frame(&[(Modifiers::NONE, Key::ArrowRight)]), Some(55.0));
        assert_eq!(frame(&[(Modifiers::NONE, Key::ArrowLeft)]), Some(45.0));
    }

    #[test]
    fn time_format() {
        assert_eq!(fmt_time(0.0), "0:00");
        assert_eq!(fmt_time(61_500.0), "1:01");
        assert_eq!(fmt_time(3_600_000.0), "60:00");
    }
}
