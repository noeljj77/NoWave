//! Soloist WebSocket message types and the playback state NoWave keeps.

use serde::Deserialize;
use serde_json::{Value, json};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Incoming {
    AuthState {
        logged_in: bool,
    },
    PlaybackState(Snapshot),
    TrackChanged {
        item: Option<Entity>,
    },
    PlaybackChanged {
        status: Status,
    },
    PositionSync {
        position: Position,
    },
    VolumeChanged {
        volume: f32,
    },
    OptionsChanged {
        options: Options,
    },
    QueueChanged {
        #[serde(default)]
        upcoming: Vec<QueueEntry>,
    },
    Error {
        message: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Snapshot {
    pub status: Status,
    pub item: Option<Entity>,
    pub position: Position,
    pub volume: f32,
    pub options: Options,
    pub available_actions: serde_json::Map<String, Value>,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    #[default]
    Idle,
    Playing,
    Paused,
    Buffering,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Position {
    pub position_ms: f64,
    pub timestamp_ms: f64,
    pub speed: f64,
}

impl Position {
    /// Current position, extrapolated from the last anchor Soloist sent.
    pub fn now_ms(&self, duration_ms: f64) -> f64 {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_millis() as f64);
        let elapsed = (now - self.timestamp_ms).max(0.0) * self.speed;
        let pos = self.position_ms + elapsed;
        if duration_ms > 0.0 { pos.clamp(0.0, duration_ms) } else { pos.max(0.0) }
    }
}

#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Options {
    pub shuffle: bool,
    pub repeat: Repeat,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Repeat {
    #[default]
    Off,
    Context,
    Track,
}

impl Repeat {
    pub fn next(self) -> Self {
        match self {
            Repeat::Off => Repeat::Context,
            Repeat::Context => Repeat::Track,
            Repeat::Track => Repeat::Off,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct QueueEntry {
    pub uid: String,
    pub source: Source,
    pub item: Entity,
}

/// Where an upcoming entry comes from.
#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// Added with "add to queue"; plays before the rest.
    Queue,
    #[default]
    Context,
    Autoplay,
    #[serde(other)]
    Unknown,
}

/// One row of the queue view.
#[derive(Debug, Clone, PartialEq)]
pub struct QueueItem {
    pub uid: String,
    pub source: Source,
    pub track: Track,
}

impl QueueItem {
    /// None for entries Soloist sends without metadata (no URI or no name).
    pub fn from_entry(e: &QueueEntry) -> Option<Self> {
        let track = Track::from_entity(&e.item).filter(|t| !t.title.is_empty())?;
        Some(QueueItem { uid: e.uid.clone(), source: e.source, track })
    }
}

/// Soloist's entity envelope; only the fields NoWave shows are kept.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Entity {
    pub uri: String,
    pub decorations: Decorations,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Decorations {
    pub identity: Identity,
    pub visual_identity: VisualIdentity,
    pub parent: Option<Box<Wrapped>>,
    pub creators: Vec<Wrapped>,
    pub playback: PlaybackInfo,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Wrapped {
    pub entity: Entity,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Identity {
    pub name: String,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct VisualIdentity {
    pub cover: Vec<Cover>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Cover {
    pub url: String,
    pub size: String,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct PlaybackInfo {
    pub duration_ms: f64,
    pub content_ratings: Vec<String>,
}

/// What the now-playing bar shows for the current item.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Track {
    pub uri: String,
    pub title: String,
    pub artists: String,
    pub album: String,
    pub duration_ms: f64,
    pub explicit: bool,
    pub art_url: Option<String>,
}

impl Track {
    /// None when Soloist reports no current item (empty URI).
    pub fn from_entity(e: &Entity) -> Option<Self> {
        if e.uri.is_empty() {
            return None;
        }
        let d = &e.decorations;
        let art = |size: &str| d.visual_identity.cover.iter().find(|c| c.size == size);
        let art_url = art("default")
            .or_else(|| art("large"))
            .or_else(|| d.visual_identity.cover.first())
            .map(|c| c.url.clone())
            .filter(|u| u.starts_with("https://"));
        Some(Track {
            uri: e.uri.clone(),
            title: d.identity.name.clone(),
            artists: d
                .creators
                .iter()
                .map(|c| c.entity.decorations.identity.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            album: d.parent.as_ref().map(|p| p.entity.decorations.identity.name.clone()).unwrap_or_default(),
            duration_ms: d.playback.duration_ms,
            explicit: d.playback.content_ratings.iter().any(|r| r == "explicit"),
            art_url,
        })
    }

    pub fn web_url(&self) -> Option<String> {
        web_url(&self.uri)
    }
}

/// https://open.spotify.com link for "spotify:<kind>:<id>" URIs.
pub fn web_url(uri: &str) -> Option<String> {
    let mut parts = uri.split(':');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some("spotify"), Some(kind), Some(id), None) => Some(format!("https://open.spotify.com/{kind}/{id}")),
        _ => None,
    }
}

/// Playback controls the UI can send.
#[derive(Debug, Clone, PartialEq)]
pub enum Control {
    Play,
    /// Play a track, album, playlist, artist or episode URI on this device.
    PlayUri(String),
    Pause,
    Next,
    Previous,
    Seek(u64),
    Volume(u8),
    Shuffle(bool),
    Repeat(Repeat),
    GetState,
    GetQueue(u32),
    /// Make this device the active Spotify Connect device, taking over playback.
    Activate,
    /// Add a track URI to the end of the user's queue.
    AddToQueue(String),
}

impl Control {
    /// The WebSocket command(s) for this control. Repeat needs two, ordered as the docs say.
    pub fn messages(self) -> Vec<Value> {
        let cmd = |name: &str, extra: Value| {
            let mut v = json!({ "type": "command", "command": name });
            if let (Some(o), Value::Object(e)) = (v.as_object_mut(), extra) {
                o.extend(e);
            }
            v
        };
        let none = Value::Null;
        match self {
            Control::Play => vec![cmd("play", none)],
            Control::PlayUri(uri) => vec![cmd("play", json!({ "uri": uri }))],
            Control::Pause => vec![cmd("pause", none)],
            Control::Next => vec![cmd("skip_next", none)],
            Control::Previous => vec![cmd("skip_prev", none)],
            Control::Seek(ms) => vec![cmd("seek", json!({ "position_ms": ms }))],
            Control::Volume(v) => vec![cmd("set_volume", json!({ "volume": v.min(100) }))],
            Control::Shuffle(on) => vec![cmd("set_shuffle", json!({ "enabled": on }))],
            Control::GetState => vec![cmd("get_state", none)],
            Control::GetQueue(limit) => vec![cmd("get_queue", json!({ "limit": limit }))],
            Control::Activate => vec![cmd("activate", none)],
            Control::AddToQueue(uri) => vec![cmd("add_to_queue", json!({ "uri": uri }))],
            Control::Repeat(mode) => {
                let ctx = |on| cmd("set_repeat_context", json!({ "enabled": on }));
                let trk = |on| cmd("set_repeat_track", json!({ "enabled": on }));
                match mode {
                    Repeat::Off => vec![trk(false), ctx(false)],
                    Repeat::Context => vec![trk(false), ctx(true)],
                    Repeat::Track => vec![ctx(false), trk(true)],
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATE: &str = r#"{"type":"playback_state","status":"playing",
        "item":{"uri":"spotify:track:abc","entity_type":"track","decorations":{
            "identity":{"name":"Song"},
            "visual_identity":{"cover":[{"url":"https://i.example/s","size":"small"},{"url":"https://i.example/d","size":"default"}]},
            "parent":{"entity":{"uri":"spotify:album:x","decorations":{"identity":{"name":"Album"}}}},
            "creators":[{"entity":{"decorations":{"identity":{"name":"A"}}}},{"entity":{"decorations":{"identity":{"name":"B"}}}}],
            "playback":{"duration_ms":200000,"content_ratings":["explicit"]}}},
        "context":{"uri":""},
        "position":{"position_ms":45000,"timestamp_ms":1747654321000,"speed":1.0},
        "volume":65,"is_active":true,
        "options":{"shuffle":true,"repeat":"context","playback_speed":1.0,"modes":{}},
        "available_actions":{"pause":{},"seek":{},"skip_next":{}}}"#;

    #[test]
    fn parses_playback_state_into_track() {
        let Incoming::PlaybackState(s) = serde_json::from_str(STATE).unwrap() else { panic!() };
        assert_eq!(s.status, Status::Playing);
        assert_eq!(s.options, Options { shuffle: true, repeat: Repeat::Context });
        assert!(s.available_actions.contains_key("seek"));
        let t = Track::from_entity(s.item.as_ref().unwrap()).unwrap();
        assert_eq!((t.title.as_str(), t.artists.as_str(), t.album.as_str()), ("Song", "A, B", "Album"));
        assert_eq!(t.art_url.as_deref(), Some("https://i.example/d"));
        assert!(t.explicit);
        assert_eq!(t.web_url().as_deref(), Some("https://open.spotify.com/track/abc"));
        assert_eq!(Track::from_entity(&Entity::default()), None);
    }

    #[test]
    fn position_extrapolates_and_clamps() {
        let paused = Position { position_ms: 1000.0, timestamp_ms: 0.0, speed: 0.0 };
        assert_eq!(paused.now_ms(5000.0), 1000.0);
        let playing = Position { position_ms: 1000.0, timestamp_ms: 0.0, speed: 1.0 };
        assert_eq!(playing.now_ms(5000.0), 5000.0); // anchor is decades old, so clamps to the end
    }

    #[test]
    fn parses_queue_changed() {
        let msg = r#"{"type":"queue_changed","previous":[],"upcoming":[
            {"uid":"q1","source":"queue","item":{"uri":"spotify:track:a","decorations":{"identity":{"name":"A"}}}},
            {"uid":"c1","source":"context","item":{"uri":"spotify:track:b","decorations":{"identity":{"name":"B"}}}},
            {"uid":"x","source":"autoplay","item":{"uri":""}},
            {"uid":"m","source":"context","item":{"uri":"spotify:media:5BQ2"}}]}"#;
        let Incoming::QueueChanged { upcoming } = serde_json::from_str(msg).unwrap() else { panic!() };
        let items: Vec<_> = upcoming.iter().filter_map(QueueItem::from_entry).collect();
        assert_eq!(items.len(), 2); // entries without a URI or a name are skipped
        assert_eq!((items[0].source, items[0].track.title.as_str()), (Source::Queue, "A"));
        assert_eq!(items[1].source, Source::Context);
        assert_eq!(Control::GetQueue(50).messages()[0], json!({"type":"command","command":"get_queue","limit":50}));
    }

    #[test]
    fn repeat_track_sends_context_off_first() {
        let m = Control::Repeat(Repeat::Track).messages();
        assert_eq!(m[0], json!({"type":"command","command":"set_repeat_context","enabled":false}));
        assert_eq!(m[1], json!({"type":"command","command":"set_repeat_track","enabled":true}));
        assert_eq!(Control::Seek(30000).messages()[0]["position_ms"], 30000);
        assert_eq!(Control::Activate.messages()[0], json!({"type":"command","command":"activate"}));
        assert_eq!(Control::AddToQueue("spotify:track:a".into()).messages()[0]["uri"], "spotify:track:a");
        assert_eq!(web_url("spotify:album:x").as_deref(), Some("https://open.spotify.com/album/x"));
        assert_eq!(web_url("spotify:user:u:collection"), None);
        assert_eq!(
            Control::PlayUri("spotify:album:x".into()).messages()[0],
            json!({"type":"command","command":"play","uri":"spotify:album:x"})
        );
    }
}
