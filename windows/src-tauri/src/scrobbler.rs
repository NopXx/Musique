//! Watches the current SMTC snapshot and sends Last.fm now-playing updates and
//! scrobbles at the same thresholds the macOS app uses. Failures are queued and
//! retried every five minutes.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Emitter, Manager};

use crate::lastfm;
use crate::state::{AppState, PendingScrobble};

pub fn start(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut last_key = String::new();
        let mut start_ts = 0i64;
        let mut scrobbled = false;
        let mut now_playing_sent = false;
        let mut tick: u64 = 0;

        loop {
            tokio::time::sleep(Duration::from_millis(1000)).await;
            tick += 1;

            let state = app.state::<AppState>();
            let settings = state.settings_snapshot();
            let current = state.current.read().unwrap().clone();

            let Some(track) = current.filter(|track| track.has_track()) else {
                {
                    let mut status = state.status.lock().unwrap();
                    status.percent = 0.0;
                    status.scrobbled = false;
                    status.connected = settings.lastfm.is_connected();
                    status.enabled = settings.lastfm.enabled;
                    status.username = settings.lastfm.username.clone();
                }
                let status = state.status.lock().unwrap().clone();
                let _ = app.emit("status", status);
                if tick % 300 == 0 {
                    drain_pending(&app).await;
                }
                continue;
            };

            let key = track.key();
            if key != last_key {
                last_key = key;
                // SMTC reports the position inside the track, so the start of
                // the play is now minus how far in we already are.
                start_ts = unix_now() - track.position.max(0.0) as i64;
                scrobbled = false;
                now_playing_sent = false;
            }

            let percent = if track.duration > 0.0 {
                (track.position / track.duration * 100.0).clamp(0.0, 100.0)
            } else {
                0.0
            };

            let connected = settings.lastfm.is_connected();
            let enabled = settings.lastfm.enabled && connected;
            let has_artist = !track.artist.trim().is_empty();

            if enabled && track.playing && !now_playing_sent && has_artist {
                now_playing_sent = true;
                let _ = lastfm::update_now_playing(&state.http, &settings, &track).await;
            }

            if track.playing
                && !scrobbled
                && has_artist
                && track.duration > settings.scrobble.min_seconds as f64
                && percent >= settings.scrobble.percent as f64
            {
                scrobbled = true;
                if enabled {
                    match lastfm::scrobble(&state.http, &settings, &track, start_ts).await {
                        Ok(()) => {
                            state.status.lock().unwrap().error = None;
                        }
                        Err(error) => {
                            state.status.lock().unwrap().error = Some(error);
                            state.push_pending(PendingScrobble {
                                artist: track.artist.clone(),
                                track: track.title.clone(),
                                album: track.album.clone(),
                                duration: track.duration,
                                timestamp: start_ts,
                            });
                        }
                    }
                }
            }

            {
                let mut status = state.status.lock().unwrap();
                status.percent = percent;
                status.scrobbled = scrobbled;
                status.connected = connected;
                status.enabled = settings.lastfm.enabled;
                status.username = settings.lastfm.username.clone();
            }
            let status = state.status.lock().unwrap().clone();
            let _ = app.emit("status", status);

            if tick % 300 == 0 {
                drain_pending(&app).await;
            }
        }
    });
}

async fn drain_pending(app: &AppHandle) {
    let state = app.state::<AppState>();
    let settings = state.settings_snapshot();
    if !settings.lastfm.is_connected() {
        return;
    }

    let items = state.pending.lock().unwrap().clone();
    if items.is_empty() {
        return;
    }

    let mut remaining = Vec::new();
    for item in items {
        if lastfm::scrobble_pending(&state.http, &settings, &item)
            .await
            .is_err()
        {
            remaining.push(item);
        }
    }

    *state.pending.lock().unwrap() = remaining;
    state.save_pending();
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
