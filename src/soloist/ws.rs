//! Client for Soloist's local WebSocket API. Reconnects until the task is aborted.

use super::{Event, Notifier};
use futures_util::StreamExt;
use serde::Deserialize;
use std::path::Path;
use std::time::Duration;
use tokio_tungstenite::{connect_async, tungstenite::Message};

#[derive(Debug, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Incoming {
    AuthState { logged_in: bool },
    Error { message: String },
    #[serde(other)]
    Other,
}

pub async fn run(data_dir: std::path::PathBuf, notify: Notifier) {
    let min = Duration::from_millis(250);
    let mut delay = min;
    loop {
        if let Some(url) = endpoint(&data_dir) {
            match connect_async(url.as_str()).await {
                Ok((mut socket, _)) => {
                    tracing::info!(%url, "connected to Soloist");
                    delay = min;
                    notify.send(Event::Socket(true));
                    while let Some(Ok(msg)) = socket.next().await {
                        if let Message::Text(text) = msg {
                            handle(text.as_str(), &notify);
                        }
                    }
                    tracing::info!("Soloist socket closed");
                    notify.send(Event::Socket(false));
                }
                Err(e) => tracing::debug!(%e, "Soloist socket connect failed"),
            }
        }
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(Duration::from_secs(5));
    }
}

fn handle(text: &str, notify: &Notifier) {
    match serde_json::from_str::<Incoming>(text) {
        Ok(Incoming::AuthState { logged_in }) => {
            tracing::info!(logged_in, "auth_state");
            notify.send(Event::Auth { logged_in });
        }
        Ok(Incoming::Error { message }) => tracing::warn!(%message, "Soloist error"),
        Ok(Incoming::Other) => {}
        Err(e) => tracing::debug!(%e, "unparsed Soloist message"),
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
        let msg = r#"{"type":"auth_state","logged_in":false,"is_active":false,"device_name":"Noel Laptop"}"#;
        assert_eq!(
            serde_json::from_str::<Incoming>(msg).unwrap(),
            Incoming::AuthState { logged_in: false }
        );
        let other = r#"{"type":"volume_changed","volume":42}"#;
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
