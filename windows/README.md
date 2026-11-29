# Musique for Windows

A Windows port of [Musique](../README.md): a small always-on-top now-playing
widget with synced lyrics, Last.fm scrobbling and a tray icon.

Built with **Tauri v2** (Rust + a vanilla HTML/CSS/JS frontend). No Node.js
build step — the frontend is plain files loaded straight into WebView2.

## What it does

- **Any player.** Reads the Windows System Media Transport Controls (SMTC)
  session, so Spotify, Chrome, Edge, Firefox, Media Player, TIDAL, VLC and
  anything else in the volume flyout works with no configuration.
- **Synced lyrics.** Fetches from [LRCLIB](https://lrclib.net) and highlights
  the current line and word. Thai, Korean, Japanese and Chinese text render
  without extra spacing.
- **Last.fm.** Now-playing updates, scrobbles at 50% (configurable), and an
  offline queue retried every five minutes.
- **Mini player.** Frameless glass window pinned to the top-right corner,
  expandable to a lyrics view. Drag it anywhere; use the tray icon to show or
  hide it.
- **Settings.** Last.fm connection, scrobble threshold, always-on-top, open
  with lyrics, start hidden.

## Requirements

- Windows 10/11 with the WebView2 runtime (preinstalled on Windows 11 and on
  up-to-date Windows 10).
- [Rust](https://rustup.rs) 1.92 or newer with the MSVC toolchain, plus the
  Visual Studio C++ Build Tools.

## Run it

```powershell
cd windows/src-tauri
cargo run
```

The first build takes a few minutes. After that, launch
`windows/src-tauri/target/debug/musique.exe` (or `cargo run --release` for a
faster, smaller build).

To build an installer:

```powershell
cd windows/src-tauri
cargo tauri build
```

That needs the Tauri CLI (`cargo install tauri-cli --version "^2"`).

## Last.fm setup

1. Create an API account at <https://www.last.fm/api/account/create>.
   Any callback URL works — the app uses the desktop auth flow.
2. Open **Settings**, paste the API key and shared secret, then press
   **Connect Last.fm**.
3. Authorize Musique in the browser window that opens, then press **Finish**.

Keys are stored only on this PC, in `%APPDATA%\Musique\settings.json`.

## Where things live

| Path | Contents |
| --- | --- |
| `%APPDATA%\Musique\settings.json` | Settings and Last.fm session |
| `%APPDATA%\Musique\pending_scrobbles.json` | Offline scrobble queue |

## Project layout

```
windows/
  scripts/make-icons.ps1     Regenerate the icon set from scratch
  src/                       Mini player + settings frontend
    index.html, main.js      Mini player and lyrics
    settings.html, settings.js
    styles.css, settings.css
  src-tauri/
    src/main.rs              Tauri setup, tray, commands
    src/smtc.rs              Windows media session polling and transport
    src/lyrics.rs            LRCLIB client and lyrics parsers
    src/lastfm.rs            Last.fm API client
    src/scrobbler.rs         Now-playing / scrobble state machine
    src/settings.rs          Settings model and persistence
    src/state.rs             Shared app state and caches
```

## Notes

- The macOS app's per-source scrobble toggles are not in this MVP; every SMTC
  source scrobbles when Last.fm is connected.
- Scrobble timestamps are derived from the player's reported position, so a
  track already in progress when Musique starts still gets a sensible time.
