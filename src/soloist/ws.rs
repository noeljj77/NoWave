//! Client for Soloist's local WebSocket API. Reconnects until the task is aborted.

use super::model::{Control, Incoming, QueueItem, Track};
use super::{Event, Notifier, PlayerEvent};
use crate::cache::ImageCache;
use futures_util::{SinkExt, StreamExt};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio_tungstenite::{connect_async, tungstenite::Message};

/// Broadcast queue_changed events stop at this many upcoming entries.
const BROADCAST_QUEUE_CAP: usize = 10;
/// How many upcoming entries NoWave asks for with get_queue.
const QUEUE_LIMIT: u32 = 50;
/// Right after a session restore Soloist may report the current track before its metadata
/// has loaded, and sends no event when it arrives; re-ask a few times.
const METADATA_RETRY: Duration = Duration::from_secs(1);
const METADATA_RETRIES: u32 = 5;

pub async fn run(
    data_dir: std::path::PathBuf,
    images: Arc<ImageCache>,
    mut controls: UnboundedReceiver<Control>,
    notify: Notifier,
) {
    let min = Duration::from_millis(250);
    let mut delay = min;
    let mut art = ArtLoader { images, notify: notify.clone(), last: None };
    loop {
        if let Some(url) = endpoint(&data_dir) {
            match connect_async(url.as_str()).await {
                Ok((mut socket, _)) => {
                    tracing::info!(%url, "connected to Soloist");
                    delay = min;
                    art.last = None; // the UI dropped its art when the socket closed
                    let mut queue_pending = false;
                    let mut metadata_retries = 0;
                    let mut refetch: Option<tokio::time::Instant> = None;
                    notify.send(Event::Socket(true));
                    loop {
                        tokio::select! {
                            _ = sleep_until(refetch) => {
                                refetch = None;
                                let _ = send(&mut socket, Control::GetState).await;
                            }
                            msg = socket.next() => match msg {
                                Some(Ok(Message::Text(text))) => {
                                    let out = handle(text.as_str(), &notify, &mut art, &mut queue_pending);
                                    for c in out.send {
                                        let _ = send(&mut socket, c).await;
                                    }
                                    match out.metadata {
                                        Some(false) if metadata_retries < METADATA_RETRIES && refetch.is_none() => {
                                            metadata_retries += 1;
                                            refetch = Some(tokio::time::Instant::now() + METADATA_RETRY);
                                        }
                                        Some(true) => metadata_retries = 0,
                                        _ => {}
                                    }
                                }
                                Some(Ok(_)) => {}
                                Some(Err(e)) => { tracing::info!(%e, "Soloist socket error"); break }
                                None => break,
                            },
                            ctl = controls.recv() => match ctl {
                                Some(c) => if let Err(e) = send(&mut socket, c).await {
                                    tracing::info!(%e, "Soloist socket send failed");
                                    break;
                                },
                                None => return,
                            },
                        }
                    }
                    tracing::info!("Soloist socket closed");
                    super::socket_down(&notify);
                }
                Err(e) => tracing::debug!(%e, "Soloist socket connect failed"),
            }
        }
        // Drop controls queued while disconnected; replaying stale clicks later would surprise.
        while controls.try_recv().is_ok() {}
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(Duration::from_secs(5));
    }
}

fn set_playing(status: super::Status) {
    let playing = matches!(status, super::Status::Playing | super::Status::Buffering);
    super::PLAYING.store(playing, std::sync::atomic::Ordering::Relaxed);
}

async fn sleep_until(at: Option<tokio::time::Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

#[derive(Default)]
struct Outcome {
    /// Requests to send back to Soloist.
    send: Vec<Control>,
    /// Some(false) when the current track arrived without its metadata.
    metadata: Option<bool>,
}

async fn send<S>(socket: &mut S, control: Control) -> Result<(), String>
where
    S: SinkExt<Message> + Unpin,
    S::Error: std::fmt::Display,
{
    for msg in control.messages() {
        socket.send(Message::Text(msg.to_string().into())).await.map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Forwards one message to the UI and returns any requests to send back.
/// `queue_pending` is set while a get_queue reply (also a queue_changed) is outstanding.
fn handle(text: &str, n: &Notifier, art: &mut ArtLoader, queue_pending: &mut bool) -> Outcome {
    let mut out = Outcome::default();
    let has_metadata = |t: &Option<Track>| t.as_ref().map(|t| !t.title.is_empty());
    let player = |e| n.send(Event::Player(e));
    match serde_json::from_str::<Incoming>(text) {
        Ok(Incoming::AuthState { logged_in }) => {
            tracing::info!(logged_in, "auth_state");
            n.send(Event::Auth { logged_in });
            if logged_in {
                *queue_pending = true;
                out.send = vec![Control::GetState, Control::GetQueue(QUEUE_LIMIT)];
            }
        }
        Ok(Incoming::PlaybackState(s)) => {
            set_playing(s.status);
            let track = s.item.as_ref().and_then(Track::from_entity);
            art.want(track.as_ref());
            out.metadata = has_metadata(&track);
            player(PlayerEvent::Snapshot {
                status: s.status,
                track,
                position: s.position,
                volume: s.volume,
                options: s.options,
                actions: s.available_actions.keys().cloned().collect(),
            });
        }
        Ok(Incoming::TrackChanged { item }) => {
            let track = item.as_ref().and_then(Track::from_entity);
            art.want(track.as_ref());
            out.metadata = has_metadata(&track);
            player(PlayerEvent::Track(track));
        }
        Ok(Incoming::PlaybackChanged { status }) => {
            set_playing(status);
            player(PlayerEvent::Status(status));
        }
        Ok(Incoming::PositionSync { position }) => player(PlayerEvent::Position(position)),
        Ok(Incoming::VolumeChanged { volume }) => player(PlayerEvent::Volume(volume)),
        Ok(Incoming::OptionsChanged { options }) => player(PlayerEvent::Options(options)),
        Ok(Incoming::QueueChanged { upcoming }) => {
            let is_reply = std::mem::take(queue_pending);
            if !is_reply && upcoming.len() >= BROADCAST_QUEUE_CAP {
                // Truncated broadcast: fetch the longer list instead of showing a cut-off one.
                *queue_pending = true;
                out.send = vec![Control::GetQueue(QUEUE_LIMIT)];
                return out;
            }
            player(PlayerEvent::Queue(upcoming.iter().filter_map(QueueItem::from_entry).collect()));
        }
        Ok(Incoming::Error { message }) => {
            tracing::warn!(%message, "Soloist error");
            n.send(Event::SoloistError(message));
        }
        Ok(Incoming::Other) => {}
        Err(e) => tracing::debug!(%e, "unparsed Soloist message"),
    }
    out
}

struct ArtLoader {
    images: Arc<ImageCache>,
    notify: Notifier,
    last: Option<String>,
}

impl ArtLoader {
    /// Loads and decodes the cover off the UI thread, once per distinct URL.
    fn want(&mut self, track: Option<&Track>) {
        let Some(url) = track.and_then(|t| t.art_url.clone()) else { return };
        if self.last.as_ref() == Some(&url) {
            return;
        }
        self.last = Some(url.clone());
        let (images, n) = (self.images.clone(), self.notify.clone());
        tokio::spawn(async move {
            let decoded = images.get(&url).await.and_then(|bytes| {
                let rgba = image::load_from_memory(&bytes)
                    .inspect_err(|_| images.forget(&url))
                    .map_err(|e| e.to_string())?
                    .to_rgba8();
                crate::smtc::on_art(&url, &bytes);
                let size = [rgba.width() as usize, rgba.height() as usize];
                Ok(egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
            });
            match decoded {
                Ok(image) => n.send(Event::Player(PlayerEvent::Art { url, image: Arc::new(image) })),
                Err(e) => tracing::warn!(%e, "album art failed"),
            }
        });
    }
}

/// Builds the ws:// URL from the ws.addr / ws.port files Soloist writes into its data dir.
fn endpoint(data_dir: &Path) -> Option<String> {
    let port: u16 = std::fs::read_to_string(data_dir.join("ws.port")).ok()?.trim().parse().ok()?;
    let addr = std::fs::read_to_string(data_dir.join("ws.addr"))
        .map(|s| s.trim().to_owned())
        .ok()
        .filter(|s| !s.is_empty() && s != "0.0.0.0")
        .unwrap_or_else(|| "127.0.0.1".into());
    let host = if addr.contains(':') { format!("[{addr}]") } else { addr };
    Some(format!("ws://{host}:{port}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_auth_state_and_ignores_others() {
        let msg = r#"{"type":"auth_state","logged_in":false,"is_active":false,"device_name":"Desk"}"#;
        assert_eq!(serde_json::from_str::<Incoming>(msg).unwrap(), Incoming::AuthState { logged_in: false });
        let other = r#"{"type":"context_changed","context":{"uri":""}}"#;
        assert_eq!(serde_json::from_str::<Incoming>(other).unwrap(), Incoming::Other);
    }

    #[test]
    fn endpoint_from_port_files() {
        let dir = std::env::temp_dir().join(format!("nowave-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(endpoint(&dir), None);
        std::fs::write(dir.join("ws.port"), "54321\n").unwrap();
        assert_eq!(endpoint(&dir).as_deref(), Some("ws://127.0.0.1:54321"));
        std::fs::write(dir.join("ws.addr"), "::1").unwrap();
        assert_eq!(endpoint(&dir).as_deref(), Some("ws://[::1]:54321"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
