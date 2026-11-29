//! Last.fm scrobbling: API signing, the desktop auth handshake, and the two
//! track methods the tray app needs.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::settings::Settings;
use crate::state::{PendingScrobble, Track};

const ENDPOINT: &str = "https://ws.audioscrobbler.com/2.0/";

pub fn sign(params: &BTreeMap<String, String>, secret: &str) -> String {
    let mut raw = String::new();
    for (key, value) in params {
        if key == "format" || key == "callback" {
            continue;
        }
        raw.push_str(key);
        raw.push_str(value);
    }
    raw.push_str(secret);
    format!("{:x}", md5::compute(raw.as_bytes()))
}

async fn call(
    http: &reqwest::Client,
    method: &str,
    mut params: BTreeMap<String, String>,
    secret: Option<&str>,
    post: bool,
) -> Result<Value, String> {
    params.insert("method".into(), method.into());
    if let Some(secret) = secret {
        let signature = sign(&params, secret);
        params.insert("api_sig".into(), signature);
    }
    params.insert("format".into(), "json".into());

    let request = if post {
        http.post(ENDPOINT).form(&params)
    } else {
        http.get(ENDPOINT).query(&params)
    };
    let response = request.send().await.map_err(|e| e.to_string())?;
    let status = response.status();
    let body = response.text().await.map_err(|e| e.to_string())?;

    let value: Value = serde_json::from_str(&body)
        .map_err(|_| format!("Last.fm returned HTTP {status} with an invalid body"))?;

    if value.get("error").is_some() {
        let message = value
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("Unknown Last.fm error");
        return Err(message.to_string());
    }

    Ok(value)
}

pub async fn get_token(
    http: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
) -> Result<String, String> {
    let mut params = BTreeMap::new();
    params.insert("api_key".into(), api_key.trim().to_string());

    let value = call(http, "auth.getToken", params, Some(api_secret.trim()), false).await?;
    value
        .get("token")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| "Last.fm did not return a token".to_string())
}

pub async fn get_session(
    http: &reqwest::Client,
    api_key: &str,
    api_secret: &str,
    token: &str,
) -> Result<(String, String), String> {
    let mut params = BTreeMap::new();
    params.insert("api_key".into(), api_key.trim().to_string());
    params.insert("token".into(), token.to_string());

    let value = call(http, "auth.getSession", params, Some(api_secret.trim()), false).await?;
    let session = value
        .get("session")
        .ok_or_else(|| "Last.fm did not return a session".to_string())?;
    let key = session
        .get("key")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Last.fm session has no key".to_string())?;
    let username = session
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or_default();

    Ok((key.to_string(), username.to_string()))
}

fn track_params(settings: &Settings, artist: &str, track: &str, album: &str, duration: f64) -> BTreeMap<String, String> {
    let mut params = BTreeMap::new();
    params.insert("api_key".into(), settings.lastfm.api_key.trim().to_string());
    params.insert("sk".into(), settings.lastfm.session_key.trim().to_string());
    params.insert("artist".into(), artist.to_string());
    params.insert("track".into(), track.to_string());
    if !album.trim().is_empty() {
        params.insert("album".into(), album.to_string());
    }
    if duration > 0.0 {
        params.insert("duration".into(), (duration.round() as i64).to_string());
    }
    params
}

pub async fn update_now_playing(
    http: &reqwest::Client,
    settings: &Settings,
    track: &Track,
) -> Result<(), String> {
    let params = track_params(settings, &track.artist, &track.title, &track.album, track.duration);
    call(
        http,
        "track.updateNowPlaying",
        params,
        Some(settings.lastfm.api_secret.trim()),
        true,
    )
    .await
    .map(|_| ())
}

pub async fn scrobble(
    http: &reqwest::Client,
    settings: &Settings,
    track: &Track,
    timestamp: i64,
) -> Result<(), String> {
    let mut params = track_params(settings, &track.artist, &track.title, &track.album, track.duration);
    params.insert("timestamp".into(), timestamp.to_string());

    let value = call(
        http,
        "track.scrobble",
        params,
        Some(settings.lastfm.api_secret.trim()),
        true,
    )
    .await?;

    if value.get("scrobbles").is_some() {
        Ok(())
    } else {
        Err("Last.fm did not accept the scrobble".into())
    }
}

pub async fn scrobble_pending(
    http: &reqwest::Client,
    settings: &Settings,
    item: &PendingScrobble,
) -> Result<(), String> {
    let mut params = track_params(
        settings,
        &item.artist,
        &item.track,
        &item.album,
        item.duration,
    );
    params.insert("timestamp".into(), item.timestamp.to_string());

    let value = call(
        http,
        "track.scrobble",
        params,
        Some(settings.lastfm.api_secret.trim()),
        true,
    )
    .await?;

    if value.get("scrobbles").is_some() {
        Ok(())
    } else {
        Err("Last.fm did not accept the scrobble".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_matches_lastfm_example() {
        // The worked example from Last.fm's API docs.
        let mut params = BTreeMap::new();
        params.insert("method".into(), "auth.getSession".into());
        params.insert("api_key".into(), "0123456789abcdef0123456789abcdef".into());
        params.insert("token".into(), "abcdef0123456789abcdef0123456789".into());

        assert_eq!(
            sign(&params, "0123456789abcdef0123456789abcdef"),
            "ce80275685a9fed0092151d29ec1cb32"
        );
    }
}
