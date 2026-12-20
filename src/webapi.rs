//! Spotify Web API client (library and search). Runs on its own thread and runtime.

use crate::auth::{Auth, AuthError, Tokens};
use crate::soloist::{Event, Notifier};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::time::Duration;
use tokio::sync::mpsc;

const API: &str = "https://api.spotify.com/v1";
/// Search returns at most 10 items per type for Personal-tier apps.
const SEARCH_LIMIT: u32 = 10;
/// Longest Retry-After NoWave waits out on its own before reporting the limit.
const MAX_AUTO_WAIT: Duration = Duration::from_secs(10);
const MAX_RETRIES: u32 = 3;

#[derive(Debug)]
pub enum WebCmd {
    Login,
    Logout,
    Search(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Account {
    /// No client_id in config.toml.
    NotConfigured,
    LoggedOut,
    LoggingIn,
    LoggedIn(String),
}

#[derive(Debug)]
pub enum WebEvent {
    Account(Account),
    Results { query: String, results: SearchResults },
    Error(String),
}

/// One playable search result.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub uri: String,
    pub name: String,
    pub detail: String,
    pub explicit: bool,
    pub duration_ms: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SearchResults {
    pub tracks: Vec<Item>,
    pub albums: Vec<Item>,
    pub artists: Vec<Item>,
    pub playlists: Vec<Item>,
}

#[derive(Debug)]
enum ApiError {
    NeedLogin,
    RateLimited(u64),
    Other(String),
}

impl From<AuthError> for ApiError {
    fn from(e: AuthError) -> Self {
        match e {
            AuthError::NeedLogin => ApiError::NeedLogin,
            AuthError::Other(m) => ApiError::Other(m),
        }
    }
}

pub fn spawn(client_id: Option<String>, notify: Notifier) -> mpsc::UnboundedSender<WebCmd> {
    let (tx, rx) = mpsc::unbounded_channel();
    std::thread::Builder::new()
        .name("webapi".into())
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("tokio runtime")
                .block_on(run(client_id, rx, notify))
        })
        .expect("spawn webapi thread");
    tx
}

struct WebApi {
    http: reqwest::Client,
    auth: Auth,
    tokens: Option<Tokens>,
}

async fn run(client_id: Option<String>, mut rx: mpsc::UnboundedReceiver<WebCmd>, n: Notifier) {
    let send = |e| n.send(Event::Web(e));
    let Some(client_id) = client_id else {
        send(WebEvent::Account(Account::NotConfigured));
        while rx.recv().await.is_some() {}
        return;
    };
    let http = reqwest::Client::new();
    let mut api = WebApi { auth: Auth::new(&client_id, http.clone()), http, tokens: None };

    match api.auth.restore().await {
        Ok(Some(t)) => {
            api.tokens = Some(t);
            api.announce(&n).await;
        }
        Ok(None) => send(WebEvent::Account(Account::LoggedOut)),
        Err(e) => {
            send(WebEvent::Account(Account::LoggedOut));
            send(WebEvent::Error(e.to_string()));
        }
    }

    while let Some(cmd) = rx.recv().await {
        match cmd {
            WebCmd::Login => {
                send(WebEvent::Account(Account::LoggingIn));
                match api.auth.login().await {
                    Ok(t) => {
                        api.tokens = Some(t);
                        api.announce(&n).await;
                    }
                    Err(e) => {
                        send(WebEvent::Account(Account::LoggedOut));
                        send(WebEvent::Error(e.to_string()));
                    }
                }
            }
            WebCmd::Logout => {
                crate::auth::logout();
                api.tokens = None;
                send(WebEvent::Account(Account::LoggedOut));
            }
            WebCmd::Search(query) => match api.search(&query).await {
                Ok(results) => send(WebEvent::Results { query, results }),
                Err(e) => api.report(e, &n),
            },
        }
    }
}

impl WebApi {
    /// Tells the UI who is logged in.
    async fn announce(&mut self, n: &Notifier) {
        #[derive(Deserialize)]
        struct Me {
            display_name: Option<String>,
        }
        match self.get::<Me>(&format!("{API}/me")).await {
            Ok(me) => {
                let name = me.display_name.unwrap_or_else(|| "Spotify user".into());
                n.send(Event::Web(WebEvent::Account(Account::LoggedIn(name))));
            }
            Err(e) => self.report(e, n),
        }
    }

    fn report(&mut self, e: ApiError, n: &Notifier) {
        let msg = match e {
            ApiError::NeedLogin => {
                self.tokens = None;
                n.send(Event::Web(WebEvent::Account(Account::LoggedOut)));
                AuthError::NeedLogin.to_string()
            }
            ApiError::RateLimited(secs) => format!("Spotify is rate limiting requests. Try again in {secs} s."),
            ApiError::Other(m) => m,
        };
        tracing::warn!("{msg}");
        n.send(Event::Web(WebEvent::Error(msg)));
    }

    async fn search(&mut self, query: &str) -> Result<SearchResults, ApiError> {
        let url = reqwest::Url::parse_with_params(
            &format!("{API}/search"),
            [("q", query), ("type", "track,album,artist,playlist"), ("limit", &SEARCH_LIMIT.to_string())],
        )
        .map_err(|e| ApiError::Other(e.to_string()))?;
        let raw: RawSearch = self.get(url.as_str()).await?;
        Ok(raw.into())
    }

    /// GET with a fresh token. 401 refreshes once; short 429s are waited out (Retry-After).
    async fn get<T: DeserializeOwned>(&mut self, url: &str) -> Result<T, ApiError> {
        let mut refreshed = false;
        for _ in 0..=MAX_RETRIES {
            let token = self.access_token().await?;
            let resp = self
                .http
                .get(url)
                .bearer_auth(token)
                .send()
                .await
                .map_err(|e| ApiError::Other(format!("Network error: {e}")))?;
            match resp.status().as_u16() {
                200..=299 => {
                    let bytes = resp.bytes().await.map_err(|e| ApiError::Other(format!("Network error: {e}")))?;
                    return serde_json::from_slice(&bytes).map_err(|e| ApiError::Other(format!("Unexpected response: {e}")));
                }
                401 if !refreshed => {
                    refreshed = true;
                    self.force_refresh().await?;
                }
                401 => return Err(ApiError::NeedLogin),
                429 => {
                    let secs = retry_after(resp.headers());
                    let quota = resp.text().await.unwrap_or_default().contains("QUOTA_EXCEEDED");
                    // Quota errors must not be retried automatically.
                    if quota || Duration::from_secs(secs) > MAX_AUTO_WAIT {
                        return Err(ApiError::RateLimited(secs));
                    }
                    tokio::time::sleep(Duration::from_secs(secs.max(1))).await;
                }
                status => {
                    let body = resp.text().await.unwrap_or_default();
                    return Err(ApiError::Other(format!("Spotify returned {status}: {}", api_message(&body))));
                }
            }
        }
        Err(ApiError::Other("Spotify kept rejecting the request. Try again later.".into()))
    }

    async fn access_token(&mut self) -> Result<String, ApiError> {
        match &self.tokens {
            None => Err(ApiError::NeedLogin),
            Some(t) if t.fresh() => Ok(t.access.clone()),
            Some(_) => {
                self.force_refresh().await?;
                Ok(self.tokens.as_ref().map(|t| t.access.clone()).unwrap_or_default())
            }
        }
    }

    async fn force_refresh(&mut self) -> Result<(), ApiError> {
        let Some(old) = &self.tokens else { return Err(ApiError::NeedLogin) };
        self.tokens = Some(self.auth.refresh_tokens(old).await?);
        Ok(())
    }
}

fn retry_after(headers: &reqwest::header::HeaderMap) -> u64 {
    headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(5)
}

fn api_message(body: &str) -> String {
    #[derive(Deserialize)]
    struct E {
        error: Inner,
    }
    #[derive(Deserialize)]
    struct Inner {
        message: String,
    }
    serde_json::from_str::<E>(body).map(|e| e.error.message).unwrap_or_else(|_| "request failed".into())
}

// --- Search response (only the fields NoWave shows) ---

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawSearch {
    tracks: Page<RawTrack>,
    albums: Page<RawAlbum>,
    artists: Page<Named>,
    playlists: Page<Option<RawPlaylist>>,
}

#[derive(Deserialize)]
#[serde(default)]
struct Page<T> {
    items: Vec<T>,
}

impl<T> Default for Page<T> {
    fn default() -> Self {
        Self { items: Vec::new() }
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Named {
    uri: String,
    name: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawTrack {
    uri: String,
    name: String,
    artists: Vec<Named>,
    album: Named,
    explicit: bool,
    duration_ms: f64,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawAlbum {
    uri: String,
    name: String,
    artists: Vec<Named>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawPlaylist {
    uri: String,
    name: String,
    owner: Owner,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Owner {
    display_name: Option<String>,
}

fn names(v: &[Named]) -> String {
    v.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ")
}

impl From<RawSearch> for SearchResults {
    fn from(r: RawSearch) -> Self {
        let item = |uri: String, name: String, detail: String| Item { uri, name, detail, explicit: false, duration_ms: None };
        SearchResults {
            tracks: r.tracks.items.into_iter().map(|t| Item {
                detail: format!("{} · {}", names(&t.artists), t.album.name),
                uri: t.uri,
                name: t.name,
                explicit: t.explicit,
                duration_ms: Some(t.duration_ms),
            }).collect(),
            albums: r.albums.items.into_iter().map(|a| item(a.uri, a.name, names(&a.artists))).collect(),
            artists: r.artists.items.into_iter().map(|a| item(a.uri, a.name, "Artist".into())).collect(),
            // Playlist entries can be null when no longer available.
            playlists: r.playlists.items.into_iter().flatten().map(|p| {
                let by = p.owner.display_name.map(|o| format!("By {o}")).unwrap_or_default();
                item(p.uri, p.name, by)
            }).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_response_maps_to_items() {
        let body = r#"{
          "tracks":{"items":[{"uri":"spotify:track:1","name":"T","explicit":true,"duration_ms":1000,
             "artists":[{"name":"A"},{"name":"B"}],"album":{"name":"Al"}}]},
          "albums":{"items":[{"uri":"spotify:album:2","name":"Al","artists":[{"name":"A"}]}]},
          "artists":{"items":[{"uri":"spotify:artist:3","name":"A"}]},
          "playlists":{"items":[null,{"uri":"spotify:playlist:4","name":"P","owner":{"display_name":"me"}}]}}"#;
        let r: SearchResults = serde_json::from_str::<RawSearch>(body).unwrap().into();
        assert_eq!(r.tracks[0].detail, "A, B · Al");
        assert!(r.tracks[0].explicit);
        assert_eq!(r.albums[0].detail, "A");
        assert_eq!(r.artists[0].uri, "spotify:artist:3");
        assert_eq!(r.playlists.len(), 1);
        assert_eq!(r.playlists[0].detail, "By me");
    }

    #[test]
    fn retry_after_defaults_and_parses() {
        let mut h = reqwest::header::HeaderMap::new();
        assert_eq!(retry_after(&h), 5);
        h.insert(reqwest::header::RETRY_AFTER, "7".parse().unwrap());
        assert_eq!(retry_after(&h), 7);
        assert_eq!(api_message(r#"{"error":{"status":400,"message":"bad"}}"#), "bad");
    }
}
