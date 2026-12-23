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
    <td><img src="docs/screenshots/playlist.png" alt="A playlist's songs"></td>
  </tr>
  <tr>
    <td align="center">Queue</td>
    <td align="center">Search</td>
    <td align="center">Playlist</td>
  </tr>
</table>

<p align="center">
  <img src="docs/screenshots/mini.png" width="462" alt="The mini player"><br>
  <sub>Mini player</sub>
</p>

> NoWave is a personal, non-commercial project. It is not affiliated with, endorsed by or
> sponsored by Spotify. Spotify is a trademark of Spotify AB. The Spotify logo appears in the
> app only to attribute Spotify content, as Spotify's Design Guidelines require.

## Features

- **Now playing:** album art, title, artists and album, with play/pause, previous/next, shuffle,
  repeat, seek and volume. The heart saves the song to Liked Songs or removes it.
- **Play here:** moves what's playing on your phone or another device to NoWave in one click.
- **Queue:** what plays next, grouped by queue, context and autoplay.
- **Search:** tracks, albums, artists and playlists.
- **Your library:** your playlists (click one to see its songs), Liked Songs, and your last 50
  plays under **Recent**.
- **Right-click menu:** play any song or list item, add a song to the queue, or open it in
  Spotify.
- **Mini player:** a small always-on-top strip with the track and controls (Ctrl+M).
- **Keyboard shortcuts** for playback, seeking, volume, search and tabs.
- **Stays out of the way:** closing hides NoWave to the tray. The keyboard media keys work
  while it's hidden, and the taskbar thumbnail has previous, play/pause and next buttons while
  it's open or minimized. It can start with Windows, straight into the tray.
- **Windows media controls:** the song, cover and position show in the Windows media pop-up, with
  working play, pause, next and previous buttons.
- **Update check:** a dot on the menu button when a newer release is out.
- **Light on resources:** about 12 MB on disk. The UI repaints only when something changes, so it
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
   and put `soloist.exe` in `%LOCALAPPDATA%\NoWave`, or anywhere else if you set its `path` in
   `config.toml` (step 5). Builds expire after 90 days. NoWave then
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
  asks to read your playlists, Liked Songs and recently played songs, and to change your Liked
  Songs for the heart button (`playlist-read-private`, `playlist-read-collaborative`,
  `user-library-read`, `user-library-modify`, `user-read-recently-played`). **Log out** deletes
  the stored token. If you logged in with version 0.2.0 or earlier, log out and in again once for
  the heart button and **Recent**.
- **Searching.** Results show up to 10 of each kind, which is Spotify's limit for Personal-tier
  apps.
- **Playing.** Double-click a song, or click the play icon that appears on hover. Right-click
  for **Add to queue** and **Open in Spotify**. If music is playing on another device, choose
  **Play here** in the player, or **Play on this device** in the menu.
- **Library.** Click a playlist to see its songs; Esc goes back. **Liked Songs** loads 50 songs
  at a time, and its play button plays the whole collection. **Recent** shows your last 50 plays.
- **Menu.** The `⋯` button holds **Play on this device**, **Mini player**, **Start with
  Windows**, the keyboard shortcuts, your account and the Soloist controls.
- **Tray and media keys.** Closing the window keeps the music playing. Click the tray icon to
  bring NoWave back, or right-click it for Play/Pause, Next, Previous and **Quit**. Quit stops
  Soloist cleanly. Opening NoWave again while it's in the tray brings up the running window.

## Keyboard shortcuts

| Keys | Action |
| --- | --- |
| Space | Play or pause |
| Ctrl+Right / Ctrl+Left | Next / previous |
| Right / Left | Seek 5 seconds |
| Ctrl+Up / Ctrl+Down | Volume up / down |
| Ctrl+F | Search |
| Ctrl+1 to Ctrl+5 | Queue, Search, Playlists, Liked Songs, Recent |
| Ctrl+M | Mini player on or off |
| Esc | Back from a playlist |

## Build from source

Install [rustup](https://rustup.rs) with the MSVC toolchain and the Visual Studio C++ Build
Tools, then:

```powershell
cargo build --release
.\target\release\nowave.exe
```

`cargo run` builds a debug version that keeps a console window with logs.

Publishing a release on GitHub runs the **Release build** workflow, which tests and builds
NoWave and attaches `NoWave-<version>-windows-x64.zip` to the release.

## Notes

- If a Soloist process is already running, NoWave doesn't start a second one. It connects if that
  process uses NoWave's data folder with the WebSocket enabled. Otherwise it asks you to close it.
- Album art is cached in `%LOCALAPPDATA%\NoWave\image-cache` (configurable), capped at 100 MB. The
  least recently shown covers are removed first.
- Soloist caches the songs it plays in `%LOCALAPPDATA%\NoWave\soloist-cache` (configurable), capped
  at 2 GB.
- Titles in other scripts, such as Malayalam, Hindi, Korean and Japanese, and emoji and symbols
  use the first Windows font that has them. Each font loads only when a title first needs it.
- **Start with Windows** adds a `NoWave` entry under
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` that starts NoWave with `--hidden`.
- The update check asks GitHub for the latest NoWave release at startup, and tries again a few
  times if GitHub can't be reached. Nothing else is sent.
- If NoWave crashes, Windows ends Soloist along with it.
