# NoWave

A lightweight player for Spotify, for Windows 11. It's written in Rust with a small native UI, and
it uses the official [Spotify Soloist](https://developer.spotify.com/documentation/soloist) daemon
for playback.

> NoWave is a personal, non-commercial project. It is not affiliated with, endorsed by, or
> sponsored by Spotify. Spotify is a trademark of Spotify AB. The Spotify logo appears in the
> app only to attribute Spotify content, as Spotify's Design Guidelines require.

## Status

| Milestone | Feature | State |
|---|---|---|
| 1 | Start/stop Soloist, status indicator | done |
| 2 | Now-playing bar and controls | done |
| 3 | Queue view | done |
| 4 | Web API login and search | planned |
| 5 | Playlists and Liked Songs | planned |
| 6 | Media keys and tray icon | planned |

## How it works

- **Playback** goes through Spotify Soloist, which runs as a hidden child process. NoWave controls
  it over Soloist's local WebSocket API on `127.0.0.1`. No audio is downloaded or recorded.
- **Library and search** (from milestone 4) use the Spotify Web API with OAuth Authorization Code +
  PKCE. Tokens are stored in Windows Credential Manager.

## Setup

1. **Spotify Premium** is required by Soloist.
2. **Download Soloist** (`soloist_release_windows_x86_64.zip`) from the
   [Soloist downloads page](https://developer.spotify.com/documentation/soloist/reference/downloads-and-updates)
   and extract it, for example to `F:\Tools\soloist\`. Builds expire after 90 days. When that
   happens NoWave shows "Build expired", and you download a new build and replace `soloist.exe`.
3. **API key**: store your Soloist API key in a Windows *user* environment variable named
   `SOLOIST_API_KEY` (System Properties Ã¢â€ â€™ Environment Variables), then sign out and back in, or
   restart Explorer, so new programs see it. NoWave passes it to Soloist and never logs it.
4. **Web API app**: in the [Spotify Developer Dashboard](https://developer.spotify.com/dashboard),
   create an app and add the redirect URI `http://127.0.0.1:8888/callback`. Use `127.0.0.1`, not
   `localhost`.
5. **Config**: copy `config.example.toml` to `config.toml` and set your `client_id`. The Soloist
   path, device name and data/cache folders can be changed there too.
6. **Rust**: install [rustup](https://rustup.rs) with the MSVC toolchain and the Visual Studio C++
   Build Tools.

## Build and run

```powershell
cargo build --release
.\target\release\nowave.exe
```

Use `cargo run` for a debug build that keeps a console window with logs.

## Pairing

The first time, Soloist uses a new, empty data folder, so it isn't signed in. NoWave shows
**"Not paired: open Spotify on your phone and select Noel Laptop"**. Open Spotify on your phone,
tap the devices icon and choose the device. The status changes to **Ready**, and Soloist remembers
the session from then on.

## Notes

- If a Soloist process is already running, NoWave doesn't start a second one. If that process
  uses NoWave's data folder with the WebSocket enabled, NoWave connects to it. Otherwise it asks
  you to close it.
- Album art is cached in `F:\Tools\NoWave\image-cache` (configurable) and capped at 100 MB;
  the least recently shown covers are removed first.
- Closing NoWave stops Soloist cleanly. If NoWave crashes, Windows ends Soloist along with it.
