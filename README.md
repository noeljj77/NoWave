<p align="center">
  <img src="assets/nowave.png" width="96" alt="NoWave icon">
</p>

<h1 align="center">NoWave</h1>

<p align="center">
  A lightweight player for Spotify on Windows.<br>
  Native, small and quiet: written in Rust, with playback through Spotify's official Soloist engine.
</p>

<p align="center">
  <a href="https://github.com/noeljj77/NoWave/releases/latest">Download</a> ·
  <a href="#setup">Setup</a> ·
  <a href="#build-from-source">Build from source</a>
</p>

<p align="center">
  <img src="docs/screenshots/liked.png" width="860" alt="NoWave showing Liked Songs, with a track in the player bar">
</p>

<table>
  <tr>
    <td><img src="docs/screenshots/queue.png" alt="The Queue view"></td>
    <td><img src="docs/screenshots/search.png" alt="Search results for an artist"></td>
    <td><img src="docs/screenshots/playlists.png" alt="Your playlists"></td>
  </tr>
  <tr>
    <td align="center">Queue</td>
    <td align="center">Search</td>
    <td align="center">Playlists</td>
  </tr>
</table>

> NoWave is a personal, non-commercial project. It is not affiliated with, endorsed by or
> sponsored by Spotify. Spotify is a trademark of Spotify AB. The Spotify logo appears in the
> app only to attribute Spotify content, as Spotify's Design Guidelines require.

## Features

- **Now playing:** album art, title, artists and album, with play/pause, previous/next, shuffle,
  repeat, seek and volume.
- **Queue:** what plays next, grouped by queue, context and autoplay.
- **Search:** tracks, albums, artists and playlists, each playable with one click.
- **Your library:** your playlists and Liked Songs.
- **Stays out of the way:** closing hides NoWave to the tray, and the keyboard media keys work
  while it's hidden.
- **Light on resources:** about 7 MB on disk. The UI repaints only when something changes, so it
  uses almost no CPU while idle.

## How it works

- **Playback** goes through [Spotify Soloist](https://developer.spotify.com/documentation/soloist),
  which NoWave runs as a hidden child process and controls over its local WebSocket API on
  `127.0.0.1`. NoWave never downloads or records audio.
- **Search and library** use the Spotify Web API with OAuth Authorization Code + PKCE, so there
  is no client secret. The refresh token is kept in Windows Credential Manager.

## Setup

You need **Spotify Premium**, which Soloist requires.

1. **Install NoWave.** Download `NoWave-<version>-windows-x64.zip` from
   [Releases](https://github.com/noeljj77/NoWave/releases/latest), unzip it, and run this in that
   folder:

   ```powershell
   powershell -ExecutionPolicy Bypass -File .\install.ps1
   ```

   This copies NoWave to `%LOCALAPPDATA%\Programs\NoWave` and adds Start menu and desktop
   shortcuts. Run it again to update, or add `-Uninstall` to remove it (your `config.toml` is
   kept). The exe is unsigned, so Windows SmartScreen may warn on first run.

2. **Get Soloist.** Download `soloist_release_windows_x86_64.zip` from the
   [Soloist downloads page](https://developer.spotify.com/documentation/soloist/reference/downloads-and-updates)
   and extract it, for example to `F:\Tools\soloist\`. Builds expire after 90 days. NoWave then
   shows **Build expired**, and you replace `soloist.exe` with a new build.

3. **Set the Soloist API key.** Store it in a Windows *user* environment variable named
   `SOLOIST_API_KEY` (System Properties → Environment Variables). Then sign out and back in so
   new programs see it. NoWave passes the key to Soloist and never logs it.

4. **Create a Web API app.** In the
   [Spotify Developer Dashboard](https://developer.spotify.com/dashboard), create an app and add
   the redirect URI `http://127.0.0.1:8888/callback`. Use `127.0.0.1`, not `localhost`.

5. **Configure.** Put the app's Client ID in `config.toml` next to `nowave.exe` (the installer
   creates it from `config.example.toml`). The Soloist path, device name and data and cache
   folders can be changed there too.

## Using NoWave

- **Pairing.** The first time, Soloist isn't signed in, and NoWave shows **Not paired**. Open
  Spotify on your phone, tap the devices icon and pick your NoWave device (the `device_name` in
  `config.toml`). The status changes to **Ready**, and Soloist remembers the session.
- **Logging in.** In **Search**, choose **Log in to Spotify** and approve in your browser. NoWave
  asks only for read access to your playlists and saved tracks (`playlist-read-private`,
  `playlist-read-collaborative`, `user-library-read`). **Log out** deletes the stored token.
- **Searching.** Results show up to 10 of each kind, which is Spotify's limit for Personal-tier
  apps.
- **Library.** **Playlists** lists your playlists. **Liked Songs** loads 50 songs at a time, and
  **Play Liked Songs** plays the whole collection.
- **Tray and media keys.** Closing the window keeps the music playing. Click the tray icon to
  bring NoWave back, or right-click it for Play/Pause, Next, Previous and **Quit**. Quit stops
  Soloist cleanly. Opening NoWave again while it's in the tray brings up the running window.

## Build from source

Install [rustup](https://rustup.rs) with the MSVC toolchain and the Visual Studio C++ Build
Tools, then:

```powershell
cargo build --release
.\target\release\nowave.exe
```

`cargo run` builds a debug version that keeps a console window with logs.

## Notes

- If a Soloist process is already running, NoWave doesn't start a second one. It connects if that
  process uses NoWave's data folder with the WebSocket enabled. Otherwise it asks you to close it.
- Album art is cached in `F:\Tools\NoWave\image-cache` (configurable), capped at 100 MB. The
  least recently shown covers are removed first.
- Titles in other scripts, such as Malayalam, Hindi, Korean and Japanese, use the matching
  Windows font. It loads only when a title first needs it.
- If NoWave crashes, Windows ends Soloist along with it.
