//! POSTs listening events to the user's URLs in the Music-Scrobbler payload
//! format the macOS app sends: eventName nowplaying / paused / scrobble.

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::artwork;
use crate::state::{AppState, Track};

/// `raw` is the snapshot as the player reported it; `edited` is after edit
/// rules (None for the empty "stopped" snapshot).
pub fn send(app: &AppHandle, event: &str, raw: &Track, edited: Option<&Track>) {
    let state = app.state::<AppState>();
    let settings = state.settings_snapshot();
    let urls: Vec<String> = settings
        .webhook
        .urls
        .iter()
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty())
        .collect();
    if !settings.webhook.enabled || urls.is_empty() {
        return;
    }
    let app = app.clone();
    let event = event.to_string();
    let raw = raw.clone();
    let edited = edited.cloned();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let art = if raw.title.is_empty() {
            artwork::ArtworkResult::default()
        } else {
            artwork::cached(&state, &raw.title, &raw.artist, &raw.album).await
        };
        let body = payload(&event, &raw, edited.as_ref(), &art);
        for url in urls {
            let result = state.http.post(&url).json(&body).send().await;
            if let Err(e) = result {
                eprintln!("webhook {url}: {e}");
            }
        }
    });
}

pub fn payload(event: &str, raw: &Track, edited: Option<&Track>, art: &artwork::ArtworkResult) -> Value {
    let e = edited.unwrap_or(raw);
    let time = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    let connector = if raw.source.is_empty() { "Windows".to_string() } else { raw.source.clone() };
    json!({
        "eventName": event,
        "time": time,
        "data": {
            "song": {
                "processed": {
                    "artist": e.artist,
                    "track": e.title,
                    "album": e.album,
                    "duration": e.duration as i64,
                },
                "parsed": {
                    "artist": raw.artist,
                    "track": raw.title,
                    "duration": raw.duration as i64,
                    "currentTime": raw.position as i64,
                    "isPlaying": event != "paused",
                },
                "flags": { "isValid": true },
                "metadata": {
                    "label": "Musique",
                    "trackArtUrl": art.artwork_url.clone().unwrap_or_default(),
                    "animationUrl": art.animation_url.clone().unwrap_or_default(),
                    "masterTallUrl": art.animation_tall_url.clone().unwrap_or_default(),
                    "trackUrl": "",
                    "albumUrl": "",
                    "artistUrl": "",
                    "primaryMediaUrl": "",
                    "primaryMediaType": "",
                },
                "connector": { "label": connector },
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_has_processed_and_parsed_blocks() {
        let raw = Track { title: "a".into(), artist: "b".into(), duration: 200.7, position: 12.9, ..Default::default() };
        let edited = Track { title: "A".into(), ..raw.clone() };
        let v = payload("paused", &raw, Some(&edited), &Default::default());
        assert_eq!(v["eventName"], "paused");
        assert_eq!(v["data"]["song"]["processed"]["track"], "A");
        assert_eq!(v["data"]["song"]["parsed"]["track"], "a");
        assert_eq!(v["data"]["song"]["parsed"]["currentTime"], 12);
        assert_eq!(v["data"]["song"]["parsed"]["isPlaying"], false);
        assert_eq!(v["data"]["song"]["processed"]["duration"], 200);
    }
}
