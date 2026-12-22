//! Spotify login: OAuth Authorization Code with PKCE (no client secret).
//! The refresh token is kept in Windows Credential Manager; access tokens stay in memory.

use oauth2::basic::{BasicClient, BasicErrorResponseType};
use oauth2::{
    AuthUrl, AuthorizationCode, ClientId, CsrfToken, EndpointNotSet, EndpointSet,
    PkceCodeChallenge, RedirectUrl, RefreshToken, RequestTokenError, Scope, TokenResponse, TokenUrl,
};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

const AUTH_URL: &str = "https://accounts.spotify.com/authorize";
const TOKEN_URL: &str = "https://accounts.spotify.com/api/token";
pub const REDIRECT_URI: &str = "http://127.0.0.1:8888/callback";
const CALLBACK_ADDR: &str = "127.0.0.1:8888";
const SCOPES: [&str; 5] = [
    "playlist-read-private",
    "playlist-read-collaborative",
    "user-library-read",
    "user-library-modify",
    "user-read-recently-played",
];
const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);
const KEYRING_SERVICE: &str = "NoWave";
const KEYRING_USER: &str = "spotify-refresh-token";

type Client = BasicClient<EndpointSet, EndpointNotSet, EndpointNotSet, EndpointNotSet, EndpointSet>;

#[derive(Debug)]
pub enum AuthError {
    /// The stored session is gone or was revoked; the user has to log in again.
    NeedLogin,
    Other(String),
}

impl std::fmt::Display for AuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AuthError::NeedLogin => f.write_str("Your Spotify login expired. Log in again."),
            AuthError::Other(e) => f.write_str(e),
        }
    }
}

pub struct Tokens {
    pub access: String,
    expires_at: Instant,
    refresh: String,
}

impl Tokens {
    pub fn fresh(&self) -> bool {
        Instant::now() + Duration::from_secs(60) < self.expires_at
    }
}

pub struct Auth {
    client: Client,
    http: reqwest::Client,
}

impl Auth {
    pub fn new(client_id: &str, http: reqwest::Client) -> Self {
        let client = BasicClient::new(ClientId::new(client_id.to_owned()))
            .set_auth_uri(AuthUrl::new(AUTH_URL.into()).expect("valid auth url"))
            .set_token_uri(TokenUrl::new(TOKEN_URL.into()).expect("valid token url"))
            .set_redirect_uri(RedirectUrl::new(REDIRECT_URI.into()).expect("valid redirect url"));
        Self { client, http }
    }

    /// Opens the browser, waits for Spotify to redirect back, and stores the session.
    pub async fn login(&self) -> Result<Tokens, AuthError> {
        // Bind first so a busy port fails before the browser opens.
        let listener = TcpListener::bind(CALLBACK_ADDR)
            .await
            .map_err(|e| AuthError::Other(format!("Can't listen on {CALLBACK_ADDR} for the login callback: {e}")))?;

        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let (url, state) = self
            .client
            .authorize_url(CsrfToken::new_random)
            .add_scopes(SCOPES.iter().map(|s| Scope::new((*s).into())))
            .set_pkce_challenge(challenge)
            .url();
        webbrowser::open(url.as_str()).map_err(|e| AuthError::Other(format!("Couldn't open the browser: {e}")))?;

        let code = tokio::time::timeout(LOGIN_TIMEOUT, wait_for_code(&listener, state.secret()))
            .await
            .map_err(|_| AuthError::Other("Login timed out. Try again.".into()))??;

        let resp = self
            .client
            .exchange_code(AuthorizationCode::new(code))
            .set_pkce_verifier(verifier)
            .request_async(&|req| send(self.http.clone(), req))
            .await
            .map_err(|e| AuthError::Other(format!("Login failed: {e}")))?;
        let tokens = to_tokens(&resp, None)?;
        store_refresh(&tokens.refresh)?;
        Ok(tokens)
    }

    /// Restores the session saved in Credential Manager, if any.
    pub async fn restore(&self) -> Result<Option<Tokens>, AuthError> {
        match entry()?.get_password() {
            Ok(refresh) => self.refresh(&refresh).await.map(Some),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(AuthError::Other(format!("Couldn't read the saved login: {e}"))),
        }
    }

    pub async fn refresh_tokens(&self, tokens: &Tokens) -> Result<Tokens, AuthError> {
        self.refresh(&tokens.refresh).await
    }

    async fn refresh(&self, refresh: &str) -> Result<Tokens, AuthError> {
        let result = self
            .client
            .exchange_refresh_token(&RefreshToken::new(refresh.to_owned()))
            .request_async(&|req| send(self.http.clone(), req))
            .await;
        match result {
            Ok(resp) => {
                let tokens = to_tokens(&resp, Some(refresh))?;
                // Spotify rotated it; the old one stops working. If saving fails, this session still works.
                if tokens.refresh != refresh
                    && let Err(e) = store_refresh(&tokens.refresh)
                {
                    tracing::warn!("{e}");
                }
                Ok(tokens)
            }
            Err(RequestTokenError::ServerResponse(e)) if *e.error() == BasicErrorResponseType::InvalidGrant => {
                logout();
                Err(AuthError::NeedLogin)
            }
            Err(RequestTokenError::Request(_)) => {
                Err(AuthError::Other("Can't reach Spotify. Check your internet connection.".into()))
            }
            Err(e) => Err(AuthError::Other(format!("Couldn't refresh the Spotify login: {e}"))),
        }
    }
}

/// Forgets the saved session.
pub fn logout() {
    if let Ok(e) = entry() {
        let _ = e.delete_credential();
    }
}

fn entry() -> Result<keyring::Entry, AuthError> {
    keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER)
        .map_err(|e| AuthError::Other(format!("Credential Manager is unavailable: {e}")))
}

fn store_refresh(refresh: &str) -> Result<(), AuthError> {
    entry()?
        .set_password(refresh)
        .map_err(|e| AuthError::Other(format!("Couldn't save the login to Credential Manager: {e}")))
}

fn to_tokens(resp: &impl TokenResponse, old_refresh: Option<&str>) -> Result<Tokens, AuthError> {
    let refresh = resp
        .refresh_token()
        .map(|r| r.secret().clone())
        .or_else(|| old_refresh.map(str::to_owned))
        .ok_or_else(|| AuthError::Other("Spotify didn't return a refresh token.".into()))?;
    Ok(Tokens {
        access: resp.access_token().secret().clone(),
        expires_at: Instant::now() + resp.expires_in().unwrap_or(Duration::from_secs(3600)),
        refresh,
    })
}

/// Serves the redirect: answers each browser request until one carries the code for our state.
async fn wait_for_code(listener: &TcpListener, state: &str) -> Result<String, AuthError> {
    loop {
        let (mut stream, _) = listener.accept().await.map_err(|e| AuthError::Other(e.to_string()))?;
        let mut line = String::new();
        let mut reader = BufReader::new(&mut stream);
        // Browsers may open idle preconnect sockets; don't let one block the real callback.
        match tokio::time::timeout(Duration::from_secs(5), reader.read_line(&mut line)).await {
            Ok(Ok(n)) if n > 0 => {}
            _ => continue,
        }
        let outcome = parse_callback(&line, state);
        let (status, body) = match &outcome {
            Some(Ok(_)) => ("200 OK", "Logged in. You can close this tab and return to NoWave."),
            Some(Err(_)) => ("400 Bad Request", "Login didn't complete. Return to NoWave and try again."),
            None => ("404 Not Found", "Not found."),
        };
        let page = format!(
            "<!doctype html><meta charset=utf-8><title>NoWave</title>\
             <body style=\"font-family:sans-serif;padding:2em\">{body}</body>"
        );
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
            page.len()
        );
        let _ = stream.write_all(response.as_bytes()).await;
        let _ = stream.shutdown().await;
        if let Some(result) = outcome {
            return result;
        }
    }
}

/// None for requests that aren't the callback (e.g. favicon).
fn parse_callback(request_line: &str, state: &str) -> Option<Result<String, AuthError>> {
    let target = request_line.strip_prefix("GET ")?.split(' ').next()?;
    let url = reqwest::Url::parse(&format!("http://127.0.0.1{target}")).ok()?;
    if url.path() != "/callback" {
        return None;
    }
    let param = |k: &str| url.query_pairs().find(|(name, _)| name == k).map(|(_, v)| v.into_owned());
    // A page left over from an earlier attempt must not end this one.
    if param("state").as_deref() != Some(state) {
        return None;
    }
    if let Some(err) = param("error") {
        return Some(Err(AuthError::Other(format!("Spotify login was cancelled ({err})."))));
    }
    Some(param("code").ok_or_else(|| AuthError::Other("Spotify didn't return a login code.".into())))
}

/// Adapts oauth2's HTTP requests to the app's reqwest client.
async fn send(http: reqwest::Client, req: oauth2::HttpRequest) -> Result<oauth2::HttpResponse, std::io::Error> {
    let (parts, body) = req.into_parts();
    let resp = http
        .request(parts.method, parts.uri.to_string())
        .headers(parts.headers)
        .body(body)
        .send()
        .await
        .map_err(std::io::Error::other)?;
    let mut out = oauth2::http::Response::builder().status(resp.status());
    for (k, v) in resp.headers() {
        out = out.header(k, v);
    }
    let bytes = resp.bytes().await.map_err(std::io::Error::other)?;
    out.body(bytes.to_vec()).map_err(std::io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callback_parsing() {
        let ok = parse_callback("GET /callback?code=abc&state=s1 HTTP/1.1\r\n", "s1");
        assert!(matches!(ok, Some(Ok(c)) if c == "abc"));
        assert!(parse_callback("GET /callback?code=abc&state=bad HTTP/1.1", "s1").is_none());
        assert!(matches!(parse_callback("GET /callback?error=access_denied&state=s1 HTTP/1.1", "s1"), Some(Err(_))));
        assert!(parse_callback("GET /favicon.ico HTTP/1.1", "s1").is_none());
        assert!(parse_callback("POST /callback HTTP/1.1", "s1").is_none());
    }
}
