//! Reports what is playing to Windows (System Media Transport Controls): the media pop-up, the
//! lock screen and other apps read it from there. Player events arrive through `on_event`; the
//! tray thread lends its window and calls `tick` while the window may be hidden.

use crate::soloist::model::{Position, Status, Track};
use crate::soloist::{Event, PlayerEvent};
use crate::tray;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Media::{
    MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls, SystemMediaTransportControlsButton as Button,
    SystemMediaTransportControlsButtonPressedEventArgs, SystemMediaTransportControlsTimelineProperties,
};
use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream, RandomAccessStreamReference};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
use windows::core::{HSTRING, Ref, Result, factory};

/// How often the position is sent again while playing.
pub const TICK_MS: u32 = 5000;

static SESSION: Mutex<Session> =
    Mutex::new(Session { controls: None, playback: Playback::new(), art: None, shown: None });

struct Session {
    /// None until the tray window exists, and again once NoWave is closing.
    controls: Option<SystemMediaTransportControls>,
    playback: Playback,
    /// The last cover loaded: (URL, image).
    art: Option<(String, RandomAccessStreamReference)>,
    /// The song and cover Windows has now; None while the session is cleared.
    shown: Option<(Track, bool)>,
}

/// The playback state Windows is told about.
#[derive(Default)]
struct Playback {
    status: Status,
    track: Option<Track>,
    position: Position,
}

impl Playback {
    const fn new() -> Self {
        let position = Position { position_ms: 0.0, timestamp_ms: 0.0, speed: 0.0 };
        Self { status: Status::Idle, track: None, position }
    }

    /// Takes in an event; false if it changes nothing Windows shows.
    fn apply(&mut self, event: &Event) -> bool {
        match event {
            Event::Socket(false) => *self = Self::new(),
            Event::Player(PlayerEvent::Snapshot { status, track, position, .. }) => {
                *self = Self { status: *status, track: track.clone(), position: *position };
            }
            Event::Player(PlayerEvent::Track(track)) => {
                // Soloist sends the new song first and its position after, so start it at 0 here.
                let uri = |t: &Option<Track>| t.as_ref().map(|t| t.uri.clone());
                if uri(track) != uri(&self.track) {
                    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_millis() as f64);
                    self.position = Position { position_ms: 0.0, timestamp_ms: now, speed: self.position.speed };
                }
                self.track = track.clone();
            }
            Event::Player(PlayerEvent::Status(status)) => self.status = *status,
            Event::Player(PlayerEvent::Position(position)) => self.position = *position,
            _ => return false,
        }
        true
    }

    /// The song to show, or None when there is nothing to show: playback stopped, or the song's
    /// title hasn't loaded yet.
    fn song(&self) -> Option<&Track> {
        self.track.as_ref().filter(|t| self.status != Status::Idle && !t.title.is_empty())
    }

    fn playing(&self) -> bool {
        matches!(self.status, Status::Playing | Status::Buffering)
    }
}

fn session() -> MutexGuard<'static, Session> {
    SESSION.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Connects to Windows using the tray thread's window, which exists as long as NoWave runs.
pub fn attach(hwnd: *mut core::ffi::c_void) {
    match connect(HWND(hwnd)) {
        Ok(controls) => {
            let mut s = session();
            s.controls = Some(controls);
            s.publish();
        }
        Err(e) => tracing::warn!(%e, "Windows media controls unavailable"),
    }
}

/// Clears the session for good; NoWave is closing.
pub fn close() {
    let mut s = session();
    s.playback = Playback::new();
    s.publish();
    s.controls = None;
}

pub fn on_event(event: &Event) {
    let mut s = session();
    if s.playback.apply(event) {
        s.publish();
    }
}

/// Adds the cover once it has loaded.
pub fn on_art(url: &str, image: &[u8]) {
    match stream(image) {
        Ok(art) => {
            let mut s = session();
            s.art = Some((url.to_owned(), art));
            s.publish();
        }
        Err(e) => tracing::warn!(%e, "cover not shown in Windows media controls"),
    }
}

/// Sends the position again while playing.
pub fn tick() {
    let s = session();
    if s.playback.playing() {
        s.publish_timeline();
    }
}

fn connect(hwnd: HWND) -> Result<SystemMediaTransportControls> {
    let interop = factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
    let controls: SystemMediaTransportControls = unsafe { interop.GetForWindow(hwnd)? };
    controls.SetIsEnabled(false)?; // until there is a song
    controls.SetIsPlayEnabled(true)?;
    controls.SetIsPauseEnabled(true)?;
    controls.SetIsNextEnabled(true)?;
    controls.SetIsPreviousEnabled(true)?;
    controls.ButtonPressed(&TypedEventHandler::new(
        |_, args: Ref<SystemMediaTransportControlsButtonPressedEventArgs>| {
            match args.ok()?.Button()? {
                Button::Play => tray::play(),
                Button::Pause => tray::pause(),
                Button::Next => tray::command(tray::ID_NEXT),
                Button::Previous => tray::command(tray::ID_PREV),
                _ => {}
            }
            Ok(())
        },
    ))?;
    Ok(controls)
}

fn stream(image: &[u8]) -> Result<RandomAccessStreamReference> {
    let stream = InMemoryRandomAccessStream::new()?;
    let writer = DataWriter::CreateDataWriter(&stream)?;
    writer.WriteBytes(image)?;
    writer.StoreAsync()?.join()?;
    writer.DetachStream()?; // or dropping the writer closes the stream
    RandomAccessStreamReference::CreateFromStream(&stream)
}

fn span(ms: f64) -> TimeSpan {
    TimeSpan::try_from(Duration::from_millis(ms.max(0.0) as u64)).unwrap_or_default()
}

impl Session {
    fn publish(&mut self) {
        let Some(controls) = self.controls.clone() else { return };
        if let Err(e) = self.send(&controls) {
            tracing::warn!(%e, "Windows media controls not updated");
        }
    }

    fn send(&mut self, controls: &SystemMediaTransportControls) -> Result<()> {
        let display = controls.DisplayUpdater()?;
        let Some(track) = self.playback.song().cloned() else {
            if self.shown.take().is_some() {
                controls.SetPlaybackStatus(MediaPlaybackStatus::Stopped)?;
                controls.UpdateTimelineProperties(&SystemMediaTransportControlsTimelineProperties::new()?)?;
                display.ClearAll()?;
                display.Update()?;
                controls.SetIsEnabled(false)?;
            }
            return Ok(());
        };
        // Timeline before title: Windows takes them separately, and the old position must never
        // appear with the new song.
        self.publish_timeline();
        let art = self.art.as_ref().filter(|(url, _)| track.art_url.as_ref() == Some(url)).map(|(_, a)| a);
        let song = (track, art.is_some());
        if self.shown.as_ref() != Some(&song) {
            display.ClearAll()?;
            display.SetType(MediaPlaybackType::Music)?;
            let music = display.MusicProperties()?;
            music.SetTitle(&HSTRING::from(&song.0.title))?;
            music.SetArtist(&HSTRING::from(&song.0.artists))?;
            music.SetAlbumTitle(&HSTRING::from(&song.0.album))?;
            if let Some(art) = art {
                display.SetThumbnail(art)?;
            }
            display.Update()?;
            self.shown = Some(song);
        }
        let status = if self.playback.playing() { MediaPlaybackStatus::Playing } else { MediaPlaybackStatus::Paused };
        controls.SetPlaybackStatus(status)?;
        controls.SetIsEnabled(true)
    }

    fn publish_timeline(&self) {
        let (Some(controls), Some(track)) = (&self.controls, self.playback.song()) else { return };
        let sent = (|| {
            let t = SystemMediaTransportControlsTimelineProperties::new()?;
            let end = span(track.duration_ms);
            t.SetStartTime(span(0.0))?;
            t.SetMinSeekTime(span(0.0))?;
            t.SetEndTime(end)?;
            t.SetMaxSeekTime(end)?;
            t.SetPosition(span(self.playback.position.now_ms(track.duration_ms)))?;
            controls.UpdateTimelineProperties(&t)
        })();
        if let Err(e) = sent {
            tracing::warn!(%e, "Windows media timeline not updated");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(uri: &str) -> Option<Track> {
        Some(Track { uri: uri.into(), title: "T".into(), duration_ms: 200_000.0, ..Default::default() })
    }

    fn player(p: &mut Playback, e: PlayerEvent) -> bool {
        p.apply(&Event::Player(e))
    }

    #[test]
    fn a_new_song_starts_at_zero_before_its_position_arrives() {
        let mut p = Playback::new();
        player(&mut p, PlayerEvent::Status(Status::Playing));
        player(&mut p, PlayerEvent::Track(track("a")));
        // Paused at 2:30, so the position stands still.
        let late = Position { position_ms: 150_000.0, timestamp_ms: 0.0, speed: 0.0 };
        player(&mut p, PlayerEvent::Position(late));
        player(&mut p, PlayerEvent::Track(track("a"))); // same song again, e.g. its details changed
        assert_eq!(p.position.now_ms(200_000.0), 150_000.0);
        player(&mut p, PlayerEvent::Track(track("b")));
        assert_eq!(p.position.now_ms(200_000.0), 0.0);
    }

    #[test]
    fn nothing_is_shown_when_stopped_disconnected_or_untitled() {
        let mut p = Playback::new();
        player(&mut p, PlayerEvent::Track(track("a")));
        assert!(p.song().is_none()); // idle
        player(&mut p, PlayerEvent::Status(Status::Paused));
        assert!(p.song().is_some());
        assert!(!player(&mut p, PlayerEvent::Volume(10.0)));
        p.apply(&Event::Socket(false));
        assert!(p.song().is_none());
        player(&mut p, PlayerEvent::Status(Status::Playing));
        player(&mut p, PlayerEvent::Track(Some(Track { uri: "a".into(), ..Default::default() })));
        assert!(p.song().is_none());
    }
}
