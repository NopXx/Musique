//! Windows System Media Transport Controls (SMTC).
//!
//! Anything that publishes to the Windows media overlay — Spotify, browsers,
//! the new Media Player, TIDAL, VLC — shows up here. That replaces the macOS
//! ScriptingBridge + Web Scrobbler receiver with one source.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use windows::core::Interface;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession,
    GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionMediaProperties,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Storage::Streams::{DataReader, IInputStream};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

use crate::state::{AppState, Track};

const TICKS_PER_SECOND: f64 = 10_000_000.0;
/// Windows FILETIME epoch (1601-01-01) to Unix epoch (1970-01-01) in 100ns ticks.
const FILETIME_UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;

fn now_filetime_ticks() -> i64 {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    dur.as_secs() as i64 * 10_000_000
        + (dur.subsec_nanos() / 100) as i64
        + FILETIME_UNIX_EPOCH_TICKS
}

/// Extrapolates live playback position from SMTC's snapshot (`position` at `last_updated_ticks`).
/// Players like Chrome and Spotify only push a new timeline when starting, pausing, or seeking;
/// while playing, the real position advances from `last_updated_ticks` at `playback_rate`.
fn compute_live_position(
    start: f64,
    end: f64,
    raw_pos: f64,
    last_updated_ticks: i64,
    now_ticks: i64,
    playing: bool,
    playback_rate: f64,
) -> (f64, f64) {
    let duration = (end - start).max(0.0);
    let mut position = (raw_pos - start).max(0.0);

    if playing && last_updated_ticks > 0 && now_ticks > last_updated_ticks {
        let elapsed = (now_ticks - last_updated_ticks) as f64 / TICKS_PER_SECOND;
        if elapsed < 86_400.0 {
            let rate = if playback_rate > 0.0 && playback_rate.is_finite() {
                playback_rate
            } else {
                1.0
            };
            position += elapsed * rate;
        }
    }

    if duration > 0.0 {
        position = position.clamp(0.0, duration);
    }

    (duration, position)
}

fn init_com() {
    // WinRT needs a COM apartment on every thread that touches it. Ignore
    // RPC_E_CHANGED_MODE: a thread that is already in an apartment is fine.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

pub fn start(app: AppHandle) {
    std::thread::spawn(move || {
        init_com();
        let mut manager: Option<GlobalSystemMediaTransportControlsSessionManager> = None;
        let mut last_key = String::new();
        let mut had_track = false;
        let mut tracker = TimelineTracker::default();

        loop {
            if manager.is_none() {
                manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                    .ok()
                    .and_then(|op| op.get().ok());
            }

            let Some(mgr) = manager.as_ref() else {
                std::thread::sleep(Duration::from_secs(2));
                continue;
            };

            match read_session(mgr, &app, &mut tracker) {
                Some(track) => {
                    let key = track.key();
                    let changed = key != last_key;
                    if changed {
                        tracker.reset_for_new_track();
                    }
                    last_key = key;

                    {
                        let state = app.state::<AppState>();
                        *state.current.write().unwrap() = Some(track.clone());
                    }

                    if changed || !had_track {
                        had_track = true;
                        let _ = app.emit("now-playing", &track);
                    }

                    let emitted_at_ms = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|d| d.as_millis() as u64)
                        .unwrap_or(0);
                    let _ = app.emit(
                        "playback",
                        serde_json::json!({
                            "position": track.position,
                            "duration": track.duration,
                            "playing": track.playing,
                            "emitted_at_ms": emitted_at_ms,
                        }),
                    );
                }
                None => {
                    if had_track {
                        had_track = false;
                        last_key.clear();
                        tracker = TimelineTracker::default();
                        let state = app.state::<AppState>();
                        *state.current.write().unwrap() = None;
                        let _ = app.emit("now-playing", Option::<Track>::None);
                        let _ = app.emit(
                            "playback",
                            serde_json::json!({ "position": 0.0, "duration": 0.0, "playing": false }),
                        );
                    }
                }
            }

            std::thread::sleep(Duration::from_millis(400));
        }
    });
}

#[derive(Default)]
struct TimelineTracker {
    was_playing: bool,
    last_updated_ticks: i64,
    resume_anchor_ticks: Option<i64>,
    resume_anchor_pos: f64,
}

impl TimelineTracker {
    fn reset_for_new_track(&mut self) {
        self.resume_anchor_ticks = None;
    }

    fn resolve(
        &mut self,
        start: f64,
        end: f64,
        raw_pos: f64,
        last_updated_ticks: i64,
        now_ticks: i64,
        playing: bool,
        playback_rate: f64,
    ) -> (f64, f64) {
        // When resuming from pause, some players flip PlaybackStatus to Playing
        // before refreshing LastUpdatedTime. Anchor from "now" until the player
        // publishes a fresh LastUpdatedTime so the paused duration is not added.
        if playing && !self.was_playing && last_updated_ticks == self.last_updated_ticks {
            self.resume_anchor_ticks = Some(now_ticks);
            self.resume_anchor_pos = (raw_pos - start).max(0.0);
        } else if last_updated_ticks != self.last_updated_ticks || !playing {
            self.resume_anchor_ticks = None;
        }

        self.was_playing = playing;
        self.last_updated_ticks = last_updated_ticks;

        if let Some(anchor_ticks) = self.resume_anchor_ticks {
            compute_live_position(
                0.0,
                (end - start).max(0.0),
                self.resume_anchor_pos,
                anchor_ticks,
                now_ticks,
                playing,
                playback_rate,
            )
        } else {
            compute_live_position(
                start,
                end,
                raw_pos,
                last_updated_ticks,
                now_ticks,
                playing,
                playback_rate,
            )
        }
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct SourceInfo {
    pub source_id: String,
    pub name: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub active: bool,
}

#[derive(Serialize, Clone, Debug)]
pub struct SourcesSnapshot {
    pub auto: bool,
    pub selected_source_id: Option<String>,
    pub items: Vec<SourceInfo>,
}

fn select_session_index(source_ids: &[String], selected: Option<&str>) -> Option<usize> {
    let wanted = selected?.trim();
    if wanted.is_empty() {
        return None;
    }
    source_ids
        .iter()
        .position(|id| id.eq_ignore_ascii_case(wanted))
}

fn resolve_session(
    manager: &GlobalSystemMediaTransportControlsSessionManager,
    selected_source: Option<&str>,
) -> Option<GlobalSystemMediaTransportControlsSession> {
    if let Some(wanted) = selected_source.filter(|s| !s.trim().is_empty()) {
        if let Ok(sessions) = manager.GetSessions() {
            let count = sessions.Size().unwrap_or(0);
            let mut ids = Vec::with_capacity(count as usize);
            let mut list = Vec::with_capacity(count as usize);
            for i in 0..count {
                if let Ok(sess) = sessions.GetAt(i) {
                    let id = sess
                        .SourceAppUserModelId()
                        .map(|s| s.to_string())
                        .unwrap_or_default();
                    ids.push(id);
                    list.push(sess);
                }
            }
            if let Some(idx) = select_session_index(&ids, Some(wanted)) {
                return list.into_iter().nth(idx);
            }
        }
    }
    manager.GetCurrentSession().ok()
}

pub fn list_sources(selected_source: Option<&str>) -> SourcesSnapshot {
    init_com();
    let auto = selected_source.is_none();
    let Ok(op) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync() else {
        return SourcesSnapshot {
            auto,
            selected_source_id: selected_source.map(str::to_string),
            items: Vec::new(),
        };
    };
    let Ok(manager) = op.get() else {
        return SourcesSnapshot {
            auto,
            selected_source_id: selected_source.map(str::to_string),
            items: Vec::new(),
        };
    };

    let active_id = resolve_session(&manager, selected_source)
        .and_then(|s| s.SourceAppUserModelId().ok())
        .map(|s| s.to_string())
        .unwrap_or_default();

    let mut items = Vec::new();
    if let Ok(sessions) = manager.GetSessions() {
        let count = sessions.Size().unwrap_or(0);
        for i in 0..count {
            let Ok(session) = sessions.GetAt(i) else {
                continue;
            };
            let source_id = session
                .SourceAppUserModelId()
                .map(|s| s.to_string())
                .unwrap_or_default();
            if source_id.is_empty() {
                continue;
            }
            let playing = session
                .GetPlaybackInfo()
                .ok()
                .and_then(|info| info.PlaybackStatus().ok())
                .map(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
                .unwrap_or(false);
            let (title, artist) = match session
                .TryGetMediaPropertiesAsync()
                .ok()
                .and_then(|o| o.get().ok())
            {
                Some(props) => {
                    let t = props.Title().map(|s| s.to_string()).unwrap_or_default();
                    let raw_a = props.Artist().map(|s| s.to_string()).unwrap_or_default();
                    let raw_al = props.AlbumTitle().map(|s| s.to_string()).unwrap_or_default();
                    let (a, _) = normalize_artist_album(raw_a, raw_al);
                    (t, a)
                }
                None => (String::new(), String::new()),
            };
            let active = !active_id.is_empty() && source_id.eq_ignore_ascii_case(&active_id);
            items.push(SourceInfo {
                name: friendly_source(&source_id),
                source_id,
                title,
                artist,
                playing,
                active,
            });
        }
    }

    SourcesSnapshot {
        auto,
        selected_source_id: selected_source.map(str::to_string),
        items,
    }
}

fn read_session(
    manager: &GlobalSystemMediaTransportControlsSessionManager,
    app: &AppHandle,
    tracker: &mut TimelineTracker,
) -> Option<Track> {
    let selected = app
        .state::<AppState>()
        .selected_source
        .read()
        .unwrap()
        .clone();
    let session = resolve_session(manager, selected.as_deref())?;
    let props = session.TryGetMediaPropertiesAsync().ok()?.get().ok()?;

    let title = props.Title().map(|s| s.to_string()).unwrap_or_default();
    if title.trim().is_empty() {
        return None;
    }
    let raw_artist = props.Artist().map(|s| s.to_string()).unwrap_or_default();
    let raw_album = props.AlbumTitle().map(|s| s.to_string()).unwrap_or_default();
    let (artist, album) = normalize_artist_album(raw_artist, raw_album);

    let source_id = session
        .SourceAppUserModelId()
        .map(|s| s.to_string())
        .unwrap_or_default();

    let mut track = Track {
        title,
        artist,
        album,
        duration: 0.0,
        position: 0.0,
        playing: false,
        source: friendly_source(&source_id),
        source_id,
        artwork: None,
    };

    // Read/cache thumbnail BEFORE sampling the timeline so slow artwork I/O
    // never adds latency to the emitted playback position.
    track.artwork = thumbnail(&props, app, &track.key());

    let playback_info = session.GetPlaybackInfo().ok();
    let playing = playback_info
        .as_ref()
        .and_then(|info| info.PlaybackStatus().ok())
        .map(|status| status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
        .unwrap_or(false);
    let playback_rate = playback_info
        .as_ref()
        .and_then(|info| info.PlaybackRate().ok())
        .and_then(|r| r.Value().ok())
        .unwrap_or(1.0);

    let (duration, position) = match session.GetTimelineProperties() {
        Ok(timeline) => {
            let start = timeline
                .StartTime()
                .map(|t| t.Duration as f64 / TICKS_PER_SECOND)
                .unwrap_or(0.0);
            let end = timeline
                .EndTime()
                .map(|t| t.Duration as f64 / TICKS_PER_SECOND)
                .unwrap_or(0.0);
            let pos = timeline
                .Position()
                .map(|t| t.Duration as f64 / TICKS_PER_SECOND)
                .unwrap_or(0.0);
            let last_updated = timeline
                .LastUpdatedTime()
                .map(|dt| dt.UniversalTime)
                .unwrap_or(0);
            tracker.resolve(
                start,
                end,
                pos,
                last_updated,
                now_filetime_ticks(),
                playing,
                playback_rate,
            )
        }
        Err(_) => (0.0, 0.0),
    };

    track.duration = duration;
    track.position = position;
    track.playing = playing;
    Some(track)
}

fn thumbnail(
    props: &GlobalSystemMediaTransportControlsSessionMediaProperties,
    app: &AppHandle,
    key: &str,
) -> Option<String> {
    let state = app.state::<AppState>();
    if let Some(hit) = state.artwork_cache.lock().unwrap().get(key) {
        return Some(hit.clone());
    }

    let reference = props.Thumbnail().ok()?;
    let stream = reference.OpenReadAsync().ok()?.get().ok()?;
    let size = stream.Size().ok()? as usize;
    if size == 0 || size > 12_000_000 {
        return None;
    }

    let input: IInputStream = stream.cast().ok()?;
    let reader = DataReader::CreateDataReader(&input).ok()?;
    reader.LoadAsync(size as u32).ok()?.get().ok()?;
    let mut bytes = vec![0u8; size];
    reader.ReadBytes(&mut bytes).ok()?;

    let mime = stream
        .ContentType()
        .map(|m| m.to_string())
        .ok()
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| "image/jpeg".into());

    let data = format!(
        "data:{};base64,{}",
        mime,
        base64::engine::general_purpose::STANDARD.encode(&bytes)
    );

    let mut cache = state.artwork_cache.lock().unwrap();
    if cache.len() > 80 {
        cache.clear();
    }
    cache.insert(key.to_string(), data.clone());
    Some(data)
}

/// Apple Music for Windows packs `"Artist — Album"` into SMTC's `Artist` field
/// and leaves `AlbumTitle` empty. Split it back into separate artist and album
/// fields so lyrics, artwork, scrobbling and UI all receive clean metadata.
fn normalize_artist_album(artist: String, album: String) -> (String, String) {
    if !album.trim().is_empty() {
        return (artist, album);
    }
    for sep in [" — ", " – "] {
        if let Some((a, al)) = artist.split_once(sep) {
            let a = a.trim();
            let al = al.trim();
            if !a.is_empty() && !al.is_empty() {
                return (a.to_string(), al.to_string());
            }
        }
    }
    (artist, album)
}

fn friendly_source(aumid: &str) -> String {
    let lower = aumid.to_lowercase();
    let known = [
        ("spotify", "Spotify"),
        ("applemusic", "Apple Music"),
        ("itunes", "Apple Music"),
        ("zunemusic", "Media Player"),
        ("media player", "Media Player"),
        ("chrome", "Chrome"),
        ("msedge", "Edge"),
        ("firefox", "Firefox"),
        ("opera", "Opera"),
        ("brave", "Brave"),
        ("vivaldi", "Vivaldi"),
        ("tidal", "TIDAL"),
        ("deezer", "Deezer"),
        ("soundcloud", "SoundCloud"),
        ("foobar", "foobar2000"),
        ("vlc", "VLC"),
        ("aimp", "AIMP"),
        ("youtube", "YouTube"),
    ];
    for (needle, name) in known {
        if lower.contains(needle) {
            return name.to_string();
        }
    }

    // Unpackaged players report an executable path, packaged ones an AUMID
    // such as "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify".
    let tail = aumid
        .rsplit(|c| c == '\\' || c == '/')
        .next()
        .unwrap_or(aumid);
    let tail = tail.split('!').next().unwrap_or(tail);
    let tail = tail.trim_end_matches(".exe");
    if tail.is_empty() {
        "Unknown player".into()
    } else {
        tail.to_string()
    }
}

fn target_session(selected_source: Option<&str>) -> Result<GlobalSystemMediaTransportControlsSession, String> {
    init_com();
    let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
        .map_err(|e| e.to_string())?
        .get()
        .map_err(|e| e.to_string())?;
    resolve_session(&manager, selected_source)
        .ok_or_else(|| "No active media session".to_string())
}

pub fn action(action: &str, selected_source: Option<&str>) -> Result<(), String> {
    let session = target_session(selected_source)?;
    match action {
        "play" => session.TryPlayAsync().map_err(|e| e.to_string())?.get().map(|_| ()).map_err(|e| e.to_string()),
        "pause" => session.TryPauseAsync().map_err(|e| e.to_string())?.get().map(|_| ()).map_err(|e| e.to_string()),
        "playpause" | "toggle" => session
            .TryTogglePlayPauseAsync()
            .map_err(|e| e.to_string())?
            .get()
            .map(|_| ())
            .map_err(|e| e.to_string()),
        "next" => session
            .TrySkipNextAsync()
            .map_err(|e| e.to_string())?
            .get()
            .map(|_| ())
            .map_err(|e| e.to_string()),
        "previous" => session
            .TrySkipPreviousAsync()
            .map_err(|e| e.to_string())?
            .get()
            .map(|_| ())
            .map_err(|e| e.to_string()),
        other => Err(format!("Unknown player action: {other}")),
    }
}

pub fn seek(seconds: f64, selected_source: Option<&str>) -> Result<(), String> {
    let session = target_session(selected_source)?;
    let start = session
        .GetTimelineProperties()
        .ok()
        .and_then(|t| t.StartTime().ok())
        .map(|t| t.Duration)
        .unwrap_or(0);
    let ticks = start + (seconds.max(0.0) * TICKS_PER_SECOND) as i64;
    session
        .TryChangePlaybackPositionAsync(ticks)
        .map_err(|e| e.to_string())?
        .get()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extrapolates_live_position_while_playing() {
        let updated = FILETIME_UNIX_EPOCH_TICKS + 1_000_000_000 * 10_000_000;
        let now = updated + 45 * 10_000_000;
        let (dur, pos) = compute_live_position(0.0, 167.0, 0.0, updated, now, true, 1.0);
        assert_eq!(dur, 167.0);
        assert!((pos - 45.0).abs() < 0.001);
    }

    #[test]
    fn paused_position_does_not_advance() {
        let updated = FILETIME_UNIX_EPOCH_TICKS + 1_000_000_000 * 10_000_000;
        let now = updated + 45 * 10_000_000;
        let (_, pos) = compute_live_position(0.0, 167.0, 30.0, updated, now, false, 1.0);
        assert!((pos - 30.0).abs() < 0.001);
    }

    #[test]
    fn clamps_position_to_duration() {
        let updated = FILETIME_UNIX_EPOCH_TICKS + 1_000_000_000 * 10_000_000;
        let now = updated + 120 * 10_000_000;
        let (_, pos) = compute_live_position(0.0, 167.0, 100.0, updated, now, true, 1.0);
        assert!((pos - 167.0).abs() < 0.001);
    }

    #[test]
    fn ignores_zero_last_updated_time() {
        let now = FILETIME_UNIX_EPOCH_TICKS + 1_000_000_000 * 10_000_000;
        let (_, pos) = compute_live_position(0.0, 167.0, 12.0, 0, now, true, 1.0);
        assert!((pos - 12.0).abs() < 0.001);
    }

    #[test]
    fn resume_with_stale_last_updated_does_not_add_paused_duration() {
        let mut tracker = TimelineTracker::default();
        let t0 = FILETIME_UNIX_EPOCH_TICKS + 1_000_000_000 * 10_000_000;
        // Paused at 60s
        let (_, p1) = tracker.resolve(0.0, 200.0, 60.0, t0, t0 + 10 * 10_000_000, false, 1.0);
        assert!((p1 - 60.0).abs() < 0.001);
        // Resumed 20s later, player hasn't bumped LastUpdatedTime yet
        let (_, p2) = tracker.resolve(0.0, 200.0, 60.0, t0, t0 + 20 * 10_000_000, true, 1.0);
        assert!((p2 - 60.0).abs() < 0.001);
        // 3s into resumed playback, still stale LastUpdatedTime -> 63s, not 83s
        let (_, p3) = tracker.resolve(0.0, 200.0, 60.0, t0, t0 + 23 * 10_000_000, true, 1.0);
        assert!((p3 - 63.0).abs() < 0.001);
    }

    #[test]
    fn splits_apple_music_windows_artist_album() {
        let (artist, album) = normalize_artist_album(
            "KiiiKiii — I DO ME - Single".into(),
            "".into(),
        );
        assert_eq!(artist, "KiiiKiii");
        assert_eq!(album, "I DO ME - Single");

        // Preserves artist untouched when album is already populated
        let (artist2, album2) = normalize_artist_album("KiiiKiii".into(), "UNCUT GEM".into());
        assert_eq!(artist2, "KiiiKiii");
        assert_eq!(album2, "UNCUT GEM");
    }

    #[test]
    fn selects_matching_session_case_insensitively() {
        let ids = vec![
            "Spotify.exe".to_string(),
            "AppleInc.AppleMusicWin_nzyj5cx40ttqa!App".to_string(),
            "chrome.exe".to_string(),
        ];
        assert_eq!(
            select_session_index(&ids, Some("appleinc.applemusicwin_nzyj5cx40ttqa!app")),
            Some(1)
        );
        assert_eq!(select_session_index(&ids, Some("vlc.exe")), None);
        assert_eq!(select_session_index(&ids, None), None);
    }
}
