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
/// A request that takes longer than this fails instead of blocking everything behind it.
const TIMEOUT: Duration = Duration::from_secs(20);
/// Waits between attempts to restore the saved login while Spotify can't be reached.
const MIN_RECONNECT: Duration = Duration::from_secs(3);
const MAX_RECONNECT: Duration = Duration::from_secs(60);
/// Library endpoints return at most 50 items per page.
const PAGE_SIZE: u32 = 50;
/// Upper bound on playlists fetched (20 pages).
const MAX_PLAYLISTS: usize = 1000;
/// Playlist items come 100 per page.
const PLAYLIST_PAGE: u32 = 100;
/// How often the update check is tried when GitHub can't be reached.
const UPDATE_TRIES: u32 = 5;
const UPDATE_RETRY: Duration = Duration::from_secs(60);
const RELEASES: &str = "https://api.github.com/repos/noeljj77/NoWave/releases/latest";
const NEEDS_RELOGIN: &str =
    "NoWave needs new Spotify permissions for this. Open the menu at the top right, log out, then log in again.";

#[derive(Debug)]
pub enum WebCmd {
    Login,
    /// Stop waiting for the browser login.
    CancelLogin,
    Logout,
    Search(String),
    LoadPlaylists,
    /// Liked Songs page starting at this offset.
    LoadLiked(u32),
    /// The last 50 tracks played.
    LoadRecent,
    /// One page of a playlist's tracks.
    LoadPlaylist {
        uri: String,
        offset: u32,
    },
    /// Whether a track is in Liked Songs.
    CheckSaved(String),
    /// Add a track to Liked Songs (true) or remove it (false).
    Save {
        uri: String,
        saved: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Account {
    /// No client_id in config.toml.
    NotConfigured,
    /// Restoring the saved login; holds the reason once an attempt has failed (it keeps trying).
    Connecting(Option<String>),
    LoggedOut,
    LoggingIn,
    LoggedIn {
        name: String,
        id: String,
    },
}

#[derive(Debug)]
pub enum WebEvent {
    Account(Account),
    Results {
        query: String,
        results: SearchResults,
    },
    Playlists(Vec<Item>),
    /// One page of Liked Songs; `offset` 0 replaces the list, later pages append.
    /// `next` is the offset of the following page (unavailable tracks are skipped but still count).
    Liked {
        offset: u32,
        next: u32,
        items: Vec<Item>,
        total: u32,
    },
    Recent(Vec<Item>),
    /// One page of a playlist; `offset` 0 replaces the list.
    PlaylistTracks {
        uri: String,
        offset: u32,
        next: u32,
        items: Vec<Item>,
        total: u32,
    },
    /// Whether a track is in Liked Songs, after a check or a change.
    Saved {
        uri: String,
        saved: bool,
        changed: bool,
    },
    /// A newer NoWave release is out: version and release page.
    Update {
        version: String,
        url: String,
    },
    /// Something failed; `refused` when Spotify won't share the item, as opposed to a passing problem.
    Error {
        source: Source,
        message: String,
        refused: bool,
    },
}

/// What a request was for, so its error reaches the right view.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Account,
    Search,
    Playlists,
    Liked,
    Recent,
    Playlist(String),
    /// A heart click: the track and the state it asked for.
    Save {
        uri: String,
        saved: bool,
    },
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
    /// Spotify won't share this item (403 or 404).
    Refused(String),
    Other(String),
}

impl ApiError {
    /// What the user is told.
    fn message(self) -> String {
        match self {
            ApiError::NeedLogin => AuthError::NeedLogin.to_string(),
            ApiError::RateLimited(secs) => format!("Spotify is rate limiting requests. Try again in {secs} s."),
            ApiError::Refused(m) | ApiError::Other(m) => m,
        }
    }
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

/// An HTTP client that gives up on a dead connection.
pub fn http_client() -> reqwest::Client {
    reqwest::Client::builder().connect_timeout(Duration::from_secs(10)).timeout(TIMEOUT).build().expect("http client")
}

/// A short, readable reason for a failed request, without the URL.
fn network_error(e: reqwest::Error) -> ApiError {
    ApiError::Other(if e.is_timeout() {
        "Spotify took too long to answer. Try again.".into()
    } else if e.is_connect() {
        "Can't reach Spotify. Check your internet connection.".into()
    } else {
        format!("Network error: {}", e.without_url())
    })
}

struct WebApi {
    http: reqwest::Client,
    auth: Auth,
    tokens: Option<Tokens>,
}

async fn run(client_id: Option<String>, mut rx: mpsc::UnboundedReceiver<WebCmd>, n: Notifier) {
    let send = |e| n.send(Event::Web(e));
    let update_notifier = n.clone();
    tokio::spawn(async move {
        // At sign-in the network may not be up yet, so try a few times.
        for _ in 0..UPDATE_TRIES {
            match latest_release().await {
                Some((version, url)) => {
                    if newer(&version, env!("CARGO_PKG_VERSION")) {
                        update_notifier.send(Event::Web(WebEvent::Update { version, url }));
                    }
                    break;
                }
                None => tokio::time::sleep(UPDATE_RETRY).await,
            }
        }
    });
    let Some(client_id) = client_id else {
        send(WebEvent::Account(Account::NotConfigured));
        while rx.recv().await.is_some() {}
        return;
    };
    let http = http_client();
    let mut api = WebApi { auth: Auth::new(&client_id, http.clone()), http, tokens: None };

    // When to try the saved login again, and the wait after that. The network is often not up
    // yet when Windows starts NoWave.
    let mut delay = MIN_RECONNECT;
    let mut retry = api.connect(&n).await;
    loop {
        let cmd = tokio::select! {
            cmd = rx.recv() => match cmd {
                Some(cmd) => cmd,
                None => return,
            },
            _ = tokio::time::sleep(delay), if retry => {
                delay = (delay * 2).min(MAX_RECONNECT);
                retry = api.connect(&n).await;
                continue;
            }
        };
        match cmd {
            WebCmd::Login => {
                send(WebEvent::Account(Account::LoggingIn));
                match login_or_cancel(&api.auth, &mut rx).await {
                    Some(Ok(t)) => {
                        api.tokens = Some(t);
                        delay = MIN_RECONNECT;
                        retry = api.connect(&n).await;
                    }
                    Some(Err(e)) => {
                        send(WebEvent::Account(Account::LoggedOut));
                        send(WebEvent::Error { source: Source::Account, message: e.to_string(), refused: false });
                    }
                    None => send(WebEvent::Account(Account::LoggedOut)),
                }
            }
            WebCmd::CancelLogin => {}
            WebCmd::Logout => {
                retry = false;
                crate::auth::logout();
                api.tokens = None;
                send(WebEvent::Account(Account::LoggedOut));
            }
            WebCmd::Search(query) => match api.search(&query).await {
                Ok(results) => send(WebEvent::Results { query, results }),
                Err(e) => api.report(e, Source::Search, &n),
            },
            WebCmd::LoadPlaylists => match api.playlists().await {
                Ok(items) => send(WebEvent::Playlists(items)),
                Err(e) => api.report(e, Source::Playlists, &n),
            },
            WebCmd::LoadLiked(offset) => match api.liked(offset).await {
                Ok((items, next, total)) => send(WebEvent::Liked { offset, next, items, total }),
                Err(e) => api.report(e, Source::Liked, &n),
            },
            WebCmd::LoadRecent => match api.recent().await {
                Ok(items) => send(WebEvent::Recent(items)),
                Err(e) => api.report(e, Source::Recent, &n),
            },
            WebCmd::LoadPlaylist { uri, offset } => match api.playlist(&uri, offset).await {
                Ok((items, next, total)) => send(WebEvent::PlaylistTracks { uri, offset, next, items, total }),
                Err(e) => api.report(e, Source::Playlist(uri), &n),
            },
            WebCmd::CheckSaved(uri) => match api.is_saved(&uri).await {
                Ok(saved) => send(WebEvent::Saved { uri, saved, changed: false }),
                // A check is background work: stay quiet unless the login itself is gone.
                Err(ApiError::NeedLogin) => api.report(ApiError::NeedLogin, Source::Account, &n),
                Err(e) => tracing::debug!(?e, "saved check failed"),
            },
            WebCmd::Save { uri, saved } => match api.set_saved(&uri, saved).await {
                Ok(()) => send(WebEvent::Saved { uri, saved, changed: true }),
                Err(e) => api.report(e, Source::Save { uri, saved }, &n),
            },
        }
    }
}

/// Runs the browser login; None when the user cancels it.
async fn login_or_cancel(auth: &Auth, rx: &mut mpsc::UnboundedReceiver<WebCmd>) -> Option<Result<Tokens, AuthError>> {
    let mut login = std::pin::pin!(auth.login());
    loop {
        tokio::select! {
            result = &mut login => return Some(result),
            cmd = rx.recv() => if matches!(cmd, None | Some(WebCmd::CancelLogin | WebCmd::Logout)) { return None },
        }
    }
}

impl WebApi {
    /// Restores the saved login if needed and tells the UI who is logged in. Returns true when
    /// it failed for a passing reason, such as no network, and should be tried again.
    async fn connect(&mut self, n: &Notifier) -> bool {
        let account = |a| n.send(Event::Web(WebEvent::Account(a)));
        if self.tokens.is_none() {
            match self.auth.restore().await {
                Ok(Some(t)) => self.tokens = Some(t),
                Ok(None) => {
                    account(Account::LoggedOut);
                    return false;
                }
                Err(AuthError::NeedLogin) => {
                    self.report(ApiError::NeedLogin, Source::Account, n);
                    return false;
                }
                Err(AuthError::Other(m)) => {
                    tracing::warn!("{m}");
                    account(Account::Connecting(Some(m)));
                    return true;
                }
            }
        }
        #[derive(Deserialize)]
        struct Me {
            display_name: Option<String>,
            id: String,
        }
        match self.get::<Me>(&format!("{API}/me")).await {
            Ok(me) => {
                let name = me.display_name.unwrap_or_else(|| "Spotify user".into());
                account(Account::LoggedIn { name, id: me.id });
                false
            }
            Err(ApiError::NeedLogin) => {
                self.report(ApiError::NeedLogin, Source::Account, n);
                false
            }
            Err(e) => {
                let m = e.message();
                tracing::warn!("{m}");
                account(Account::Connecting(Some(m)));
                true
            }
        }
    }

    fn report(&mut self, e: ApiError, source: Source, n: &Notifier) {
        let refused = matches!(e, ApiError::Refused(_));
        if matches!(e, ApiError::NeedLogin) {
            self.tokens = None;
            n.send(Event::Web(WebEvent::Account(Account::LoggedOut)));
        }
        let msg = e.message();
        tracing::warn!("{msg}");
        n.send(Event::Web(WebEvent::Error { source, message: msg, refused }));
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

    /// All of the user's playlists, following pages up to MAX_PLAYLISTS.
    async fn playlists(&mut self) -> Result<Vec<Item>, ApiError> {
        let mut url = Some(format!("{API}/me/playlists?limit={PAGE_SIZE}"));
        let mut out = Vec::new();
        while let Some(u) = url.take() {
            let page: Page<Option<RawPlaylist>> = self.get(&u).await?;
            out.extend(page.items.into_iter().flatten().map(RawPlaylist::into_item));
            if out.len() < MAX_PLAYLISTS {
                url = page.next.filter(|n| n.starts_with(API));
            }
        }
        Ok(out)
    }

    /// One page of Liked Songs and the total count.
    async fn liked(&mut self, offset: u32) -> Result<(Vec<Item>, u32, u32), ApiError> {
        let page: Page<Saved> = self.get(&format!("{API}/me/tracks?limit={PAGE_SIZE}&offset={offset}")).await?;
        let next = offset + page.items.len() as u32;
        Ok((page.items.into_iter().filter_map(|s| s.track).map(RawTrack::into_item).collect(), next, page.total))
    }

    /// The last 50 tracks played, newest first.
    async fn recent(&mut self) -> Result<Vec<Item>, ApiError> {
        let page: Page<Played> = self.get(&format!("{API}/me/player/recently-played?limit=50")).await?;
        Ok(page.items.into_iter().filter_map(|p| p.track).map(RawTrack::into_item).collect())
    }

    /// One page of a playlist's tracks, the offset of the next page, and the total.
    async fn playlist(&mut self, uri: &str, offset: u32) -> Result<(Vec<Item>, u32, u32), ApiError> {
        let id = uri.strip_prefix("spotify:playlist:").ok_or_else(|| ApiError::Other("Not a playlist.".into()))?;
        let url = format!("{API}/playlists/{id}/items?limit={PLAYLIST_PAGE}&offset={offset}&additional_types=track");
        let page: Page<PlaylistEntry> = self.get(&url).await?;
        let next = offset + page.items.len() as u32;
        let items = page.items.into_iter().filter_map(|e| e.item.or(e.track)).filter(|t| !t.uri.is_empty());
        Ok((items.map(RawTrack::into_item).collect(), next, page.total))
    }

    async fn is_saved(&mut self, uri: &str) -> Result<bool, ApiError> {
        let url = with_uris(&format!("{API}/me/library/contains"), uri)?;
        let flags: Vec<bool> = self.get(url.as_str()).await?;
        Ok(flags.first().copied().unwrap_or(false))
    }

    async fn set_saved(&mut self, uri: &str, saved: bool) -> Result<(), ApiError> {
        let url = with_uris(&format!("{API}/me/library"), uri)?;
        let method = if saved { reqwest::Method::PUT } else { reqwest::Method::DELETE };
        self.send(method, url.as_str()).await.map(drop)
    }

    async fn get<T: DeserializeOwned>(&mut self, url: &str) -> Result<T, ApiError> {
        let bytes = self.send(reqwest::Method::GET, url).await?;
        serde_json::from_slice(&bytes).map_err(|e| ApiError::Other(format!("Unexpected response: {e}")))
    }

    /// A request with a fresh token, returning the body. 401 refreshes once; short 429s are
    /// waited out (Retry-After).
    async fn send(&mut self, method: reqwest::Method, url: &str) -> Result<Vec<u8>, ApiError> {
        let mut refreshed = false;
        for _ in 0..=MAX_RETRIES {
            let token = self.access_token().await?;
            let resp = self
                .http
                .request(method.clone(), url)
                .bearer_auth(token)
                .header(reqwest::header::CONTENT_LENGTH, 0)
                .send()
                .await
                .map_err(network_error)?;
            match resp.status().as_u16() {
                200..=299 => {
                    let bytes = resp.bytes().await.map_err(network_error)?;
                    return Ok(bytes.to_vec());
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
                    let message = api_message(&body);
                    // Logins from before a feature was added lack its scope.
                    if status == 403 && message.to_lowercase().contains("scope") {
                        return Err(ApiError::Other(NEEDS_RELOGIN.into()));
                    }
                    let message = format!("Spotify returned {status}: {message}");
                    return Err(if matches!(status, 403 | 404) {
                        ApiError::Refused(message)
                    } else {
                        ApiError::Other(message)
                    });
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

/// The latest GitHub release's version and page, or None if GitHub can't be reached.
async fn latest_release() -> Option<(String, String)> {
    #[derive(Deserialize)]
    struct Release {
        tag_name: String,
        html_url: String,
    }
    let resp = http_client()
        .get(RELEASES)
        .header(reqwest::header::USER_AGENT, "NoWave")
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .ok()?;
    let release: Release = serde_json::from_slice(&resp.bytes().await.ok()?).ok()?;
    let version = release.tag_name.trim_start_matches('v').to_owned();
    Some((version, release.html_url))
}

/// True when dotted version `a` is above `b` (missing parts count as 0).
fn newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| -> Vec<u64> { v.split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    let (mut a, mut b) = (parts(a), parts(b));
    let len = a.len().max(b.len());
    a.resize(len, 0);
    b.resize(len, 0);
    a > b
}

fn with_uris(base: &str, uri: &str) -> Result<reqwest::Url, ApiError> {
    reqwest::Url::parse_with_params(base, [("uris", uri)]).map_err(|e| ApiError::Other(e.to_string()))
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

// --- Responses (only the fields NoWave shows) ---

/// Reads null as the default: local files in playlists, for example, have no artist or album URI.
fn null_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawSearch {
    #[serde(deserialize_with = "null_default")]
    tracks: Page<RawTrack>,
    #[serde(deserialize_with = "null_default")]
    albums: Page<RawAlbum>,
    #[serde(deserialize_with = "null_default")]
    artists: Page<Named>,
    #[serde(deserialize_with = "null_default")]
    playlists: Page<Option<RawPlaylist>>,
}

#[derive(Deserialize)]
#[serde(default, bound(deserialize = "T: Deserialize<'de>"))]
struct Page<T> {
    #[serde(deserialize_with = "null_default")]
    items: Vec<T>,
    next: Option<String>,
    #[serde(deserialize_with = "null_default")]
    total: u32,
}

impl<T> Default for Page<T> {
    fn default() -> Self {
        Self { items: Vec::new(), next: None, total: 0 }
    }
}

/// A Liked Songs entry; `track` can be null when no longer available.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Saved {
    track: Option<RawTrack>,
}

/// A recently played entry.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Played {
    track: Option<RawTrack>,
}

/// A playlist entry: `item` is current, `track` the deprecated name; either can be null.
#[derive(Deserialize, Default)]
#[serde(default)]
struct PlaylistEntry {
    item: Option<RawTrack>,
    track: Option<RawTrack>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Count {
    total: Option<u32>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Named {
    #[serde(deserialize_with = "null_default")]
    uri: String,
    #[serde(deserialize_with = "null_default")]
    name: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawTrack {
    #[serde(deserialize_with = "null_default")]
    uri: String,
    #[serde(deserialize_with = "null_default")]
    name: String,
    #[serde(deserialize_with = "null_default")]
    artists: Vec<Named>,
    #[serde(deserialize_with = "null_default")]
    album: Named,
    #[serde(deserialize_with = "null_default")]
    explicit: bool,
    #[serde(deserialize_with = "null_default")]
    duration_ms: f64,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawAlbum {
    #[serde(deserialize_with = "null_default")]
    uri: String,
    #[serde(deserialize_with = "null_default")]
    name: String,
    #[serde(deserialize_with = "null_default")]
    artists: Vec<Named>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawPlaylist {
    #[serde(deserialize_with = "null_default")]
    uri: String,
    #[serde(deserialize_with = "null_default")]
    name: String,
    #[serde(deserialize_with = "null_default")]
    owner: Owner,
    #[serde(deserialize_with = "null_default")]
    items: Count,
    /// Deprecated in favour of `items`; read as a fallback.
    #[serde(deserialize_with = "null_default")]
    tracks: Count,
}

impl RawPlaylist {
    fn into_item(self) -> Item {
        let mut detail: Vec<String> = self.owner.display_name.map(|o| format!("By {o}")).into_iter().collect();
        if let Some(n) = self.items.total.or(self.tracks.total) {
            detail.push(format!("{n} tracks"));
        }
        Item { uri: self.uri, name: self.name, detail: detail.join(" · "), explicit: false, duration_ms: None }
    }
}

impl RawTrack {
    fn into_item(self) -> Item {
        Item {
            detail: [names(&self.artists), self.album.name]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · "),
            uri: self.uri,
            name: self.name,
            explicit: self.explicit,
            duration_ms: Some(self.duration_ms),
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Owner {
    display_name: Option<String>,
}

fn names(v: &[Named]) -> String {
    v.iter().map(|a| a.name.as_str()).filter(|n| !n.is_empty()).collect::<Vec<_>>().join(", ")
}

impl From<RawSearch> for SearchResults {
    fn from(r: RawSearch) -> Self {
        let item =
            |uri: String, name: String, detail: String| Item { uri, name, detail, explicit: false, duration_ms: None };
        SearchResults {
            tracks: r.tracks.items.into_iter().map(RawTrack::into_item).collect(),
            albums: r.albums.items.into_iter().map(|a| item(a.uri, a.name, names(&a.artists))).collect(),
            artists: r.artists.items.into_iter().map(|a| item(a.uri, a.name, "Artist".into())).collect(),
            // Playlist entries can be null when no longer available.
            playlists: r.playlists.items.into_iter().flatten().map(RawPlaylist::into_item).collect(),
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
    fn library_pages_map_to_items() {
        let playlists = r#"{"items":[{"uri":"spotify:playlist:1","name":"Mix","owner":{"display_name":"noel"},
            "items":{"total":12}},null,{"uri":"spotify:playlist:2","name":"Old","tracks":{"total":3}}],
            "next":"https://api.spotify.com/v1/me/playlists?offset=50","total":60}"#;
        let page: Page<Option<RawPlaylist>> = serde_json::from_str(playlists).unwrap();
        assert!(page.next.is_some());
        let items: Vec<_> = page.items.into_iter().flatten().map(RawPlaylist::into_item).collect();
        assert_eq!(items[0].detail, "By noel · 12 tracks");
        assert_eq!(items[1].detail, "3 tracks");

        let liked = r#"{"items":[{"added_at":"2026-01-01T00:00:00Z","track":{"uri":"spotify:track:9","name":"S",
            "artists":[{"name":"A"}],"album":{"name":"Al"},"duration_ms":5000}},{"track":null}],"total":321,"next":null}"#;
        let page: Page<Saved> = serde_json::from_str(liked).unwrap();
        assert_eq!(page.total, 321);
        let items: Vec<_> = page.items.into_iter().filter_map(|s| s.track).map(RawTrack::into_item).collect();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].detail, "A · Al");
    }

    #[test]
    fn playlist_and_recent_pages_map_to_items() {
        let body = r#"{"items":[{"item":{"uri":"spotify:track:1","name":"New","artists":[{"name":"A"}],
            "album":{"name":"Al"},"duration_ms":1000}},{"track":{"uri":"spotify:track:2","name":"Old"}},
            {"item":null,"track":null}],"total":3}"#;
        let page: Page<PlaylistEntry> = serde_json::from_str(body).unwrap();
        let items: Vec<_> =
            page.items.into_iter().filter_map(|e| e.item.or(e.track)).map(RawTrack::into_item).collect();
        assert_eq!(items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["New", "Old"]);
        let recent = r#"{"items":[{"track":{"uri":"spotify:track:9","name":"R"},"played_at":"x"}]}"#;
        let page: Page<Played> = serde_json::from_str(recent).unwrap();
        assert_eq!(page.items[0].track.as_ref().unwrap().name, "R");
        assert_eq!(
            with_uris("https://api.spotify.com/v1/me/library", "spotify:track:1").unwrap().as_str(),
            "https://api.spotify.com/v1/me/library?uris=spotify%3Atrack%3A1"
        );
    }

    #[test]
    fn local_files_and_nulls_do_not_break_a_page() {
        let body = r#"{"items":[{"item":{"uri":"spotify:local:A:B:C:10","name":"Mine","artists":[{"name":"A","uri":null}],
            "album":{"name":null,"uri":null},"explicit":null,"duration_ms":10000}},
            {"item":{"uri":"spotify:track:2","name":"Next","artists":null,"album":null}}],"next":null,"total":2}"#;
        let page: Page<PlaylistEntry> = serde_json::from_str(body).unwrap();
        let items: Vec<_> = page.items.into_iter().filter_map(|e| e.item).map(RawTrack::into_item).collect();
        assert_eq!((items[0].name.as_str(), items[0].detail.as_str()), ("Mine", "A"));
        assert_eq!((items[1].name.as_str(), items[1].detail.as_str()), ("Next", ""));
    }

    #[test]
    fn version_comparison() {
        assert!(newer("0.3.0", "0.2.0"));
        assert!(newer("0.10.0", "0.9.9"));
        assert!(newer("1.0", "0.9.9"));
        assert!(!newer("0.2.0", "0.2.0"));
        assert!(!newer("0.2", "0.2.0"));
        assert!(!newer("0.1.9", "0.2.0"));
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
