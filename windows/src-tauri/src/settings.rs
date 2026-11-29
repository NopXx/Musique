use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::PathBuf;

/// Settings live in %APPDATA%\Musique\settings.json, next to the caches the
/// macOS app keeps in ~/Library/Application Support/Musique. Keys follow the
/// macOS settings file so the two stay recognisable side by side.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    /// "th" or "en".
    pub language: String,
    pub general: GeneralSettings,
    pub updates: UpdateSettings,
    pub sources: SourceSettings,
    pub web_scrobbler: WebScrobblerSettings,
    pub lastfm: LastfmSettings,
    pub scrobble: ScrobbleSettings,
    pub notifications: NotificationSettings,
    pub webhook: WebhookSettings,
    /// The tray icon's tooltip — Windows' stand-in for the macOS menu bar text.
    pub menubar: MenubarSettings,
    pub miniplayer: MiniplayerSettings,
    /// On Windows the "lock screen" player is the fullscreen player shown when
    /// the PC sits idle, plus the clock and display options it shares with
    /// the fullscreen view.
    pub lockscreen: LockscreenSettings,
    pub debug: DebugSettings,
    pub ui: UiSettings,
    pub lyrics: LyricsSettings,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct GeneralSettings {
    pub start_minimized: bool,
    pub launch_at_login: bool,
    /// The Windows taskbar stands in for the macOS Dock.
    pub show_in_taskbar: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct UpdateSettings {
    pub auto_check: bool,
    pub notified_version: String,
    /// Unix seconds of the last check, successful or not.
    pub last_check: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct SourceSettings {
    pub apple_music_enabled: bool,
    pub spotify_enabled: bool,
    /// Browsers, Media Player, VLC, TIDAL … every other media session.
    pub other_enabled: bool,
    pub web_scrobbler_enabled: bool,
    /// Which one wins when several play: apple_music | spotify | other | web_scrobbler.
    pub priority: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct WebScrobblerSettings {
    pub port: u16,
    pub token: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct LastfmSettings {
    pub api_key: String,
    pub api_secret: String,
    pub session_key: String,
    pub username: String,
    pub enabled: bool,
    pub pending_token: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct ScrobbleSettings {
    pub percent: u32,
    pub min_seconds: u32,
    pub scrobble_apple_music: bool,
    pub scrobble_spotify: bool,
    pub scrobble_other: bool,
    pub scrobble_web_scrobbler: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct NotificationSettings {
    pub enabled: bool,
    pub on_play: bool,
    pub on_scrobble: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct WebhookSettings {
    pub enabled: bool,
    pub urls: Vec<String>,
    /// 0 = off.
    pub heartbeat_seconds: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct MenubarSettings {
    /// tooltip (hover text on the tray icon only) | text | dynamic_island —
    /// the last two draw on the taskbar itself.
    pub style: String,
    /// Where on the taskbar: auto | left | tray (just left of the tray icons).
    pub position: String,
    pub show_icon: bool,
    pub show_track: bool,
    pub show_artist: bool,
    pub show_state: bool,
    pub max_length: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct MiniplayerSettings {
    /// artist | album | artist_album
    pub meta_display: String,
    /// off | art | full
    pub animation: String,
    /// classic (centered artwork) | fullbleed (immersive). Classic style only.
    pub artwork_style: String,
    /// Clicking the artwork opens the fullscreen player.
    pub animation_fullscreen: bool,
    /// floating (above all windows) | normal | desktop (pinned under windows)
    pub desktop_level: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct LockscreenSettings {
    /// Show the fullscreen player when the PC has been idle `idle_minutes`.
    pub enabled: bool,
    pub idle_minutes: u32,
    pub show_album: bool,
    pub show_progress: bool,
    pub animated_artwork: bool,
    /// 0…100
    pub background_blur: u32,
    /// 0…120 px
    pub padding: u32,
    /// main | all
    pub screens: String,
    pub clock: bool,
    /// system | 24h | 12h
    pub clock_format: String,
    /// full | short | off
    pub clock_date_style: String,
    /// 48…220 px
    pub clock_size: u32,
    pub lyrics: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct DebugSettings {
    pub server_enabled: bool,
    pub server_port: u16,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct UiSettings {
    /// Kept for older settings files; `miniplayer.desktop_level` decides.
    pub always_on_top: bool,
    pub show_lyrics: bool,
    /// Mini player design: "classic" (tall card), "card" (square artwork
    /// card) or "compact" (glass bar).
    pub desktop_style: String,
    /// Lyrics beside the cover in the fullscreen view.
    pub fullscreen_lyrics: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct LyricsSettings {
    pub enabled: bool,
    /// Positive values make lyrics appear later, in milliseconds.
    pub offset_ms: i64,
    /// Apple Music web `media-user-token` cookie for TTML syllable-synced lyrics.
    pub apple_music_token: String,
    /// Apple Music storefront code (e.g. "th", "us", "jp").
    pub storefront: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: "en".into(),
            general: GeneralSettings::default(),
            updates: UpdateSettings::default(),
            sources: SourceSettings::default(),
            web_scrobbler: WebScrobblerSettings::default(),
            lastfm: LastfmSettings::default(),
            scrobble: ScrobbleSettings::default(),
            notifications: NotificationSettings::default(),
            webhook: WebhookSettings::default(),
            menubar: MenubarSettings::default(),
            miniplayer: MiniplayerSettings::default(),
            lockscreen: LockscreenSettings::default(),
            debug: DebugSettings::default(),
            ui: UiSettings::default(),
            lyrics: LyricsSettings::default(),
        }
    }
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self { start_minimized: false, launch_at_login: false, show_in_taskbar: false }
    }
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self { auto_check: true, notified_version: String::new(), last_check: 0 }
    }
}

impl Default for SourceSettings {
    fn default() -> Self {
        Self {
            apple_music_enabled: true,
            spotify_enabled: true,
            other_enabled: true,
            web_scrobbler_enabled: false,
            priority: "apple_music".into(),
        }
    }
}

impl Default for WebScrobblerSettings {
    fn default() -> Self {
        Self { port: 8766, token: String::new() }
    }
}

impl Default for LastfmSettings {
    fn default() -> Self {
        Self {
            api_key: String::new(),
            api_secret: String::new(),
            session_key: String::new(),
            username: String::new(),
            enabled: false,
            pending_token: String::new(),
        }
    }
}

impl LastfmSettings {
    pub fn is_connected(&self) -> bool {
        !self.api_key.trim().is_empty()
            && !self.api_secret.trim().is_empty()
            && !self.session_key.trim().is_empty()
    }
}

impl Default for ScrobbleSettings {
    fn default() -> Self {
        Self {
            percent: 50,
            min_seconds: 30,
            scrobble_apple_music: true,
            scrobble_spotify: true,
            scrobble_other: true,
            scrobble_web_scrobbler: false,
        }
    }
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self { enabled: false, on_play: true, on_scrobble: false }
    }
}

impl Default for WebhookSettings {
    fn default() -> Self {
        Self { enabled: false, urls: Vec::new(), heartbeat_seconds: 0 }
    }
}

impl Default for MenubarSettings {
    fn default() -> Self {
        Self {
            style: "dynamic_island".into(),
            position: "auto".into(),
            show_icon: true,
            show_track: true,
            show_artist: false,
            show_state: true,
            max_length: 40,
        }
    }
}

impl Default for MiniplayerSettings {
    fn default() -> Self {
        Self {
            meta_display: "artist_album".into(),
            animation: "full".into(),
            artwork_style: "fullbleed".into(),
            animation_fullscreen: false,
            desktop_level: "floating".into(),
        }
    }
}

impl Default for LockscreenSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            idle_minutes: 5,
            show_album: true,
            show_progress: true,
            animated_artwork: true,
            background_blur: 60,
            padding: 32,
            screens: "main".into(),
            clock: true,
            clock_format: "system".into(),
            clock_date_style: "full".into(),
            clock_size: 96,
            lyrics: true,
        }
    }
}

impl Default for DebugSettings {
    fn default() -> Self {
        Self { server_enabled: false, server_port: 8765 }
    }
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            always_on_top: true,
            show_lyrics: false,
            desktop_style: "classic".into(),
            fullscreen_lyrics: true,
        }
    }
}

impl Default for LyricsSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            offset_ms: 0,
            apple_music_token: String::new(),
            storefront: "th".into(),
        }
    }
}

/// Which source group a media session belongs to, for the per-source
/// follow / scrobble toggles: apple_music | spotify | web_scrobbler | other.
pub fn source_group(source: &str) -> &'static str {
    let s = source.to_lowercase();
    if s.contains("apple music") || s.contains("applemusic") || s.contains("itunes") {
        "apple_music"
    } else if s.contains("spotify") {
        "spotify"
    } else if s == "web scrobbler" {
        "web_scrobbler"
    } else {
        "other"
    }
}

impl Settings {
    /// Whether Musique follows this source at all (Sources tab).
    pub fn follows(&self, source: &str) -> bool {
        match source_group(source) {
            "apple_music" => self.sources.apple_music_enabled,
            "spotify" => self.sources.spotify_enabled,
            "web_scrobbler" => self.sources.web_scrobbler_enabled,
            _ => self.sources.other_enabled,
        }
    }

    /// Whether plays from this source go to Last.fm (Last.fm tab).
    pub fn scrobbles(&self, source: &str) -> bool {
        match source_group(source) {
            "apple_music" => self.scrobble.scrobble_apple_music,
            "spotify" => self.scrobble.scrobble_spotify,
            "web_scrobbler" => self.scrobble.scrobble_web_scrobbler,
            _ => self.scrobble.scrobble_other,
        }
    }
}

pub fn data_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata).join("Musique");
    }
    PathBuf::from(".").join("Musique")
}

pub fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

impl Settings {
    pub fn load() -> Self {
        let path = settings_path();
        let Ok(text) = fs::read_to_string(&path) else {
            return Self::default();
        };
        serde_json::from_str(&text).unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let dir = data_dir();
        fs::create_dir_all(&dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(settings_path(), text).map_err(|e| e.to_string())
    }

    /// Merge a partial JSON object into the settings, so the settings window can
    /// send only the fields it changed.
    pub fn apply_patch(&mut self, patch: &Value) -> Result<(), String> {
        let mut base = serde_json::to_value(&*self).map_err(|e| e.to_string())?;
        merge(&mut base, patch);
        *self = serde_json::from_value(base).map_err(|e| format!("Invalid settings: {e}"))?;
        Ok(())
    }
}

pub fn merge(base: &mut Value, patch: &Value) {
    match (base, patch) {
        (Value::Object(base_map), Value::Object(patch_map)) => {
            for (key, value) in patch_map {
                match base_map.get_mut(key) {
                    Some(slot) => merge(slot, value),
                    None => {
                        base_map.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (base_slot, patch_value) => *base_slot = patch_value.clone(),
    }
}
