use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::sync::{Mutex, RwLock};
use std::time::Duration;

use crate::artwork::ArtworkResult;
use crate::lyrics::LyricsResult;
use crate::settings::{data_dir, Settings};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: f64,
    pub position: f64,
    pub playing: bool,
    pub source: String,
    pub source_id: String,
    pub artwork: Option<String>,
}

impl Track {
    pub fn key(&self) -> String {
        format!("{}|{}|{}", self.title, self.artist, self.album).to_lowercase()
    }

    pub fn has_track(&self) -> bool {
        !self.title.trim().is_empty()
    }
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct ScrobbleStatus {
    pub percent: f64,
    pub scrobbled: bool,
    pub connected: bool,
    pub enabled: bool,
    pub username: String,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PendingScrobble {
    pub artist: String,
    pub track: String,
    pub album: String,
    pub duration: f64,
    pub timestamp: i64,
}

pub struct AppState {
    pub settings: RwLock<Settings>,
    pub current: RwLock<Option<Track>>,
    /// `None` = Auto (follow Windows' current active SMTC session);
    /// `Some(aumid)` = pinned to the SMTC session with matching SourceAppUserModelId.
    pub selected_source: RwLock<Option<String>>,
    pub lyrics_cache: Mutex<HashMap<String, LyricsResult>>,
    pub artwork_cache: Mutex<HashMap<String, String>>,
    pub artwork_meta_cache: Mutex<HashMap<String, ArtworkResult>>,
    pub status: Mutex<ScrobbleStatus>,
    pub pending: Mutex<Vec<PendingScrobble>>,
    pub http: reqwest::Client,
}

impl AppState {
    pub fn new() -> Self {
        let pending = load_pending();
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(12))
            .user_agent("Musique (Windows tray player)")
            .build()
            .unwrap_or_default();

        Self {
            settings: RwLock::new(Settings::load()),
            current: RwLock::new(None),
            selected_source: RwLock::new(None),
            lyrics_cache: Mutex::new(HashMap::new()),
            artwork_cache: Mutex::new(HashMap::new()),
            artwork_meta_cache: Mutex::new(HashMap::new()),
            status: Mutex::new(ScrobbleStatus::default()),
            pending: Mutex::new(pending),
            http,
        }
    }

    pub fn settings_snapshot(&self) -> Settings {
        self.settings.read().unwrap().clone()
    }

    pub fn save_pending(&self) {
        let items = self.pending.lock().unwrap().clone();
        let dir = data_dir();
        let _ = fs::create_dir_all(&dir);
        if let Ok(text) = serde_json::to_string_pretty(&items) {
            let _ = fs::write(dir.join("pending_scrobbles.json"), text);
        }
    }

    pub fn push_pending(&self, item: PendingScrobble) {
        {
            let mut pending = self.pending.lock().unwrap();
            if pending.len() >= 500 {
                pending.remove(0);
            }
            pending.push(item);
        }
        self.save_pending();
    }
}

fn load_pending() -> Vec<PendingScrobble> {
    let path = data_dir().join("pending_scrobbles.json");
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str(&text).unwrap_or_default()
}
