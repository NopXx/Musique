use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::PathBuf;

/// Settings live in %APPDATA%\Musique\settings.json, next to the caches the
/// macOS app keeps in ~/Library/Application Support/Musique.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    pub language: String,
    pub general: GeneralSettings,
    pub lastfm: LastfmSettings,
    pub scrobble: ScrobbleSettings,
    pub ui: UiSettings,
    pub lyrics: LyricsSettings,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct GeneralSettings {
    pub start_minimized: bool,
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
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct UiSettings {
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
            lastfm: LastfmSettings::default(),
            scrobble: ScrobbleSettings::default(),
            ui: UiSettings::default(),
            lyrics: LyricsSettings::default(),
        }
    }
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            start_minimized: false,
        }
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
        }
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
