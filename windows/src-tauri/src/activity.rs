//! Watches the now-playing snapshot and turns its changes into listening
//! events: play history, toast notifications, webhooks and the tray tooltip.
//! The scrobbler reports the "scrobbled" moment through `scrobbled`.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};

use crate::history;
use crate::notify;
use crate::settings::{MenubarSettings, Settings};
use crate::state::{AppState, Track};
use crate::webhook;

/// A paused player stops sending webhooks after this long, as on macOS.
const PAUSED_TOO_LONG: Duration = Duration::from_secs(120);

#[derive(Default)]
struct Watch {
    last_key: String,
    last_playing: bool,
    paused_at: Option<Instant>,
    last_play_notice: String,
    last_scrobble_notice: String,
    last_heartbeat: Option<Instant>,
    tooltip: String,
}

static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

fn notice_key(t: &Track) -> String {
    format!("{}|{}|{}", t.title, t.artist, t.album).to_lowercase()
}

fn paused_too_long(w: &Watch) -> bool {
    w.paused_at.map(|at| at.elapsed() > PAUSED_TOO_LONG).unwrap_or(false)
}

pub fn start(app: AppHandle) {
    *WATCH.lock().unwrap() = Some(Watch::default());
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            tick(&app);
        }
    });
}

fn tick(app: &AppHandle) {
    let state = app.state::<AppState>();
    let settings = state.settings_snapshot();
    let current = state.current.read().unwrap().clone().filter(|t| t.has_track());
    let mut guard = WATCH.lock().unwrap();
    let Some(w) = guard.as_mut() else { return };

    match current.as_ref() {
        None => {
            if !w.last_key.is_empty() {
                if w.last_playing && !paused_too_long(w) {
                    webhook::send(app, "paused", &Track::default(), None);
                }
                history::record("stopped", None);
                w.paused_at.get_or_insert_with(Instant::now);
                w.last_key.clear();
                w.last_playing = false;
            }
        }
        Some(raw) => {
            let edited = history::apply(raw);
            let key = raw.key();
            let changed = key != w.last_key;
            let flipped = !changed && raw.playing != w.last_playing;

            if raw.playing {
                w.paused_at = None;
            } else {
                w.paused_at.get_or_insert_with(Instant::now);
            }

            if changed {
                history::record("play", Some(raw));
            } else if flipped {
                history::record(if raw.playing { "resume" } else { "pause" }, Some(raw));
            }

            if (changed || flipped) && !paused_too_long(w) {
                let event = if raw.playing { "nowplaying" } else { "paused" };
                webhook::send(app, event, raw, Some(&edited));
            }

            // Once per track: resuming the same song doesn't notify again, and
            // a snapshot without an artist is a player mid-change.
            let n = &settings.notifications;
            let nkey = notice_key(&edited);
            if n.enabled && n.on_play && raw.playing && !raw.artist.trim().is_empty() && nkey != w.last_play_notice {
                w.last_play_notice = nkey;
                let edited = edited.clone();
                std::thread::spawn(move || notify::now_playing(&edited));
            }

            w.last_key = key;
            w.last_playing = raw.playing;
        }
    }

    heartbeat(app, &settings, w, current.as_ref());
    update_tooltip(app, &settings, w, current.as_ref());
}

fn heartbeat(app: &AppHandle, settings: &Settings, w: &mut Watch, current: Option<&Track>) {
    let every = settings.webhook.heartbeat_seconds;
    if every == 0 || !settings.webhook.enabled {
        w.last_heartbeat = None;
        return;
    }
    let due = w.last_heartbeat.map(|t| t.elapsed() >= Duration::from_secs(every as u64)).unwrap_or(true);
    if !due {
        return;
    }
    w.last_heartbeat = Some(Instant::now());
    if let Some(raw) = current {
        if !paused_too_long(w) {
            let edited = history::apply(raw);
            webhook::send(app, if raw.playing { "nowplaying" } else { "paused" }, raw, Some(&edited));
        }
    }
}

/// The macOS menu bar text, shown as the tray icon's tooltip.
pub fn tray_text(m: &MenubarSettings, track: Option<&Track>) -> String {
    let mut parts: Vec<String> = Vec::new();
    if m.show_icon {
        parts.push("♪".into());
    }
    match track {
        Some(t) => {
            if m.show_state {
                parts.push(if t.playing { "▶" } else { "❙❙" }.into());
            }
            let mut info = Vec::new();
            if m.show_track && !t.title.is_empty() {
                info.push(t.title.clone());
            }
            if m.show_artist && !t.artist.is_empty() {
                info.push(t.artist.clone());
            }
            let info = info.join(" — ");
            if !info.is_empty() {
                parts.push(info);
            }
        }
        None if !m.show_icon => parts.push("Musique".into()),
        None => {}
    }
    let label = parts.join(" ");
    let label = if label.is_empty() { "♪ Musique".to_string() } else { label };
    // Windows cuts tooltips at 127 characters.
    let max = (m.max_length.max(8) as usize).min(120);
    if label.chars().count() > max {
        format!("{}…", label.chars().take(max).collect::<String>())
    } else {
        label
    }
}

fn update_tooltip(app: &AppHandle, settings: &Settings, w: &mut Watch, current: Option<&Track>) {
    let edited = current.map(history::apply);
    let text = tray_text(&settings.menubar, edited.as_ref());
    if text != w.tooltip {
        if let Some(tray) = app.tray_by_id("musique-tray") {
            let _ = tray.set_tooltip(Some(&text));
        }
        w.tooltip = text;
    }
}

/// Called once per track when it crosses the scrobble threshold, whether or
/// not Last.fm is connected — history, notifications and webhooks follow it.
pub fn scrobbled(app: &AppHandle, raw: &Track) {
    let settings = app.state::<AppState>().settings_snapshot();
    history::record("scrobble", Some(raw));
    let edited = history::apply(raw);
    webhook::send(app, "scrobble", raw, Some(&edited));

    let n = &settings.notifications;
    if n.enabled && n.on_scrobble {
        let mut guard = WATCH.lock().unwrap();
        if let Some(w) = guard.as_mut() {
            let key = notice_key(&edited);
            if key != w.last_scrobble_notice {
                w.last_scrobble_notice = key;
                let thai = settings.language == "th";
                std::thread::spawn(move || notify::scrobbled(&edited, thai));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_text_follows_menubar_rules() {
        let m = MenubarSettings::default();
        let t = Track { title: "Song".into(), artist: "Band".into(), playing: true, ..Default::default() };
        assert_eq!(tray_text(&m, Some(&t)), "♪ ▶ Song");
        assert_eq!(tray_text(&m, None), "♪");
        let m2 = MenubarSettings { show_icon: false, show_artist: true, max_length: 8, ..m };
        assert_eq!(tray_text(&m2, Some(&t)), "▶ Song —…");
        assert_eq!(tray_text(&MenubarSettings { show_icon: false, ..MenubarSettings::default() }, None), "Musique");
    }
}
