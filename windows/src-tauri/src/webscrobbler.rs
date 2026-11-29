//! Web Scrobbler receiver.
//!
//! A loopback HTTP endpoint the web-scrobbler browser extension's "Webhook"
//! scrobbler posts to, so browser playback (YouTube, SoundCloud web, …)
//! becomes a now-playing source called "Web Scrobbler". Port of the macOS
//! `WebScrobblerReceiver`; behaviour matches it.
//!
//! The extension sends no position heartbeat and no "stopped" event — closing
//! the tab just goes quiet — so position is projected from the last event and
//! the track expires on its own.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use tauri::{AppHandle, Manager};

use crate::settings::Settings;
use crate::state::{AppState, Track};

pub const PATH: &str = "/api/webscrobbler";
pub const DEFAULT_PORT: u16 = 8766;
pub const SOURCE_NAME: &str = "Web Scrobbler";
pub const SOURCE_ID: &str = "web_scrobbler";
const MAX_REQUEST_BYTES: usize = 1 << 20;

const PLAYING_GRACE: f64 = 30.0;
const PAUSED_TIMEOUT: f64 = 10.0 * 60.0;
/// For tracks without a duration (live streams, some connectors).
const UNKNOWN_DURATION_TIMEOUT: f64 = 15.0 * 60.0;

// ---------------------------------------------------------------------------
// Payload
// ---------------------------------------------------------------------------

/// One request from web-scrobbler's Webhook scrobbler. `song` is a
/// `JSON.stringify`d `Song`, so only plain fields arrive. Everything but
/// `eventName`, `time` and `data` is optional; unknown keys are ignored.
#[derive(Deserialize, Debug, Clone)]
pub struct WebScrobblerEvent {
    #[serde(rename = "eventName")]
    pub event_name: String,
    /// Milliseconds since epoch, when the extension sent it.
    pub time: f64,
    pub data: Payload,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Payload {
    #[serde(default)]
    pub song: Option<Song>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Song {
    #[serde(default)]
    pub parsed: Option<Fields>,
    #[serde(default)]
    pub processed: Option<Fields>,
    #[serde(default)]
    pub metadata: Option<Metadata>,
}

#[derive(Deserialize, Debug, Clone, Default)]
pub struct Fields {
    #[serde(default)]
    pub track: Option<String>,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub album: Option<String>,
    /// Seconds.
    #[serde(default)]
    pub duration: Option<f64>,
    #[serde(default, rename = "currentTime")]
    pub current_time: Option<f64>,
    #[serde(default, rename = "isPlaying")]
    pub is_playing: Option<bool>,
    #[serde(default, rename = "uniqueID")]
    pub unique_id: Option<String>,
}

#[derive(Deserialize, Debug, Clone, Default)]
pub struct Metadata {
    /// Seconds since epoch (unlike `time`). A replay of the same video gets a new one.
    #[serde(default, rename = "startTimestamp")]
    pub start_timestamp: Option<f64>,
}

// ---------------------------------------------------------------------------
// State: folds the event stream into one snapshot
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct WebSnapshot {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: f64,
    pub position: f64,
    pub playing: bool,
    /// `web:<uniqueID or artist|title>[@startTimestamp]` — a replay counts as a new play.
    pub persistent_id: String,
}

impl WebSnapshot {
    pub fn to_track(&self) -> Track {
        Track {
            title: self.title.clone(),
            artist: self.artist.clone(),
            album: self.album.clone(),
            duration: self.duration,
            position: self.position,
            playing: self.playing,
            source: SOURCE_NAME.to_string(),
            source_id: SOURCE_ID.to_string(),
            artwork: None,
        }
    }
}

#[derive(Debug, Default)]
pub struct WebScrobblerState {
    last: Option<WebSnapshot>,
    /// Unix seconds when `last` was applied.
    last_at: f64,
}

impl WebScrobblerState {
    pub const fn new() -> Self {
        Self { last: None, last_at: 0.0 }
    }

    pub fn clear(&mut self) {
        self.last = None;
        self.last_at = 0.0;
    }

    /// `now` is Unix seconds.
    pub fn apply(&mut self, event: &WebScrobblerEvent, now: f64) {
        let Some(song) = event.data.song.as_ref() else {
            return;
        };
        let p = song.parsed.as_ref();
        let q = song.processed.as_ref();
        // Same precedence as web-scrobbler's own getters: processed (user edits,
        // Last.fm corrections) for text, parsed for duration.
        let title = q
            .and_then(|f| f.track.clone())
            .or_else(|| p.and_then(|f| f.track.clone()))
            .unwrap_or_default();
        let artist = q
            .and_then(|f| f.artist.clone())
            .or_else(|| p.and_then(|f| f.artist.clone()))
            .unwrap_or_default();
        if title.is_empty() || artist.is_empty() {
            return;
        }

        let playing = match event.event_name.as_str() {
            "paused" => false,
            "nowplaying" | "resumedplaying" => true,
            // scrobble / loved carry no transition.
            _ => p
                .and_then(|f| f.is_playing)
                .or_else(|| self.last.as_ref().map(|l| l.playing))
                .unwrap_or(true),
        };

        let sent_at = event.time / 1000.0;
        let lag = if playing { (now - sent_at).max(0.0) } else { 0.0 };

        let album = q
            .and_then(|f| f.album.clone())
            .or_else(|| p.and_then(|f| f.album.clone()))
            .unwrap_or_default();
        let duration = p
            .and_then(|f| f.duration)
            .or_else(|| q.and_then(|f| f.duration))
            .unwrap_or(0.0);
        let position = p.and_then(|f| f.current_time).unwrap_or(0.0) + lag;
        let persistent_id = persistent_id(
            p.and_then(|f| f.unique_id.as_deref()),
            &artist,
            &title,
            song.metadata.as_ref().and_then(|m| m.start_timestamp),
        );

        self.last = Some(WebSnapshot {
            title,
            artist,
            album,
            duration,
            position,
            playing,
            persistent_id,
        });
        self.last_at = now;
    }

    /// Projects the last event forward to `now` (Unix seconds); `None` once expired.
    pub fn snapshot(&self, now: f64) -> Option<WebSnapshot> {
        let mut snap = self.last.clone()?;
        let elapsed = now - self.last_at;
        if !snap.playing {
            return if elapsed > PAUSED_TIMEOUT { None } else { Some(snap) };
        }
        let position = snap.position + elapsed;
        if snap.duration > 0.0 {
            if position > snap.duration + PLAYING_GRACE {
                return None;
            }
            snap.position = position.min(snap.duration);
        } else {
            if elapsed > UNKNOWN_DURATION_TIMEOUT {
                return None;
            }
            snap.position = position;
        }
        Some(snap)
    }
}

pub fn persistent_id(
    unique_id: Option<&str>,
    artist: &str,
    title: &str,
    start_timestamp: Option<f64>,
) -> String {
    let id = match unique_id {
        Some(u) => u.to_string(),
        None => format!("{artist}|{title}"),
    };
    let start = start_timestamp
        .map(|s| format!("@{}", s as i64))
        .unwrap_or_default();
    format!("web:{id}{start}")
}

static STATE: Mutex<WebScrobblerState> = Mutex::new(WebScrobblerState::new());

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// The current Web Scrobbler track (position projected to now), if any.
#[allow(dead_code)] // public API for other modules; smtc uses `snapshot_full`
pub fn snapshot() -> Option<Track> {
    snapshot_full().map(|s| s.to_track())
}

/// Like [`snapshot`], with the persistent id (changes on replay of the same song).
pub fn snapshot_full() -> Option<WebSnapshot> {
    STATE.lock().ok()?.snapshot(now_secs())
}

fn clear_state() {
    if let Ok(mut s) = STATE.lock() {
        s.clear();
    }
}

// ---------------------------------------------------------------------------
// URLs
// ---------------------------------------------------------------------------

pub fn effective_port(settings: &Settings) -> u16 {
    let p = settings.web_scrobbler.port;
    if p >= 1024 {
        p
    } else {
        DEFAULT_PORT
    }
}

/// What goes into web-scrobbler's "API URL" field.
pub fn webhook_url(settings: &Settings) -> String {
    format!(
        "http://127.0.0.1:{}{}?token={}",
        effective_port(settings),
        PATH,
        settings.web_scrobbler.token
    )
}

/// web-scrobbler's one-click flow: its content script on this page asks the
/// user to accept, then adds the webhook itself.
pub fn connect_url(settings: &Settings) -> String {
    format!(
        "https://webscrobbler.com/webhook?applicationName=Musique&userApiUrl={}",
        percent_encode_alnum(&webhook_url(settings))
    )
}

/// Percent-encodes every byte except ASCII alphanumerics.
pub fn percent_encode_alnum(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn generate_token() -> String {
    uuid::Uuid::new_v4().hyphenated().to_string().to_uppercase()
}

// ---------------------------------------------------------------------------
// HTTP
// ---------------------------------------------------------------------------

#[derive(Debug, PartialEq)]
pub struct Request {
    pub method: String,
    pub target: String,
    pub body: Vec<u8>,
}

/// `None` until the headers and the whole `Content-Length` body have arrived.
pub fn parse_request(buf: &[u8]) -> Option<Request> {
    let header_end = buf.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = head.split("\r\n");
    let request_line: Vec<&str> = lines
        .next()
        .unwrap_or("")
        .split(' ')
        .filter(|s| !s.is_empty())
        .collect();
    let length = lines
        .filter_map(|line| {
            let (k, v) = line.split_once(':')?;
            if k.trim().eq_ignore_ascii_case("content-length") {
                v.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
        .next()
        .unwrap_or(0);
    let body_start = header_end + 4;
    if buf.len() - body_start < length {
        return None;
    }
    Some(Request {
        method: request_line.first().map(|s| s.to_string()).unwrap_or_default(),
        target: request_line.get(1).map(|s| s.to_string()).unwrap_or_default(),
        body: buf[body_start..body_start + length].to_vec(),
    })
}

fn split_target(target: &str) -> (&str, Option<&str>) {
    let target = target.split('#').next().unwrap_or(target);
    match target.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (target, None),
    }
}

fn query_value(query: Option<&str>, name: &str) -> Option<String> {
    query?.split('&').find_map(|item| {
        let (k, v) = match item.split_once('=') {
            Some((k, v)) => (k, Some(v)),
            None => (item, None),
        };
        if percent_decode(k) == name {
            Some(v.map(percent_decode))
        } else {
            None
        }
    })?
}

/// Routes one request; applies the event to `state` on success. Returns the status code.
pub fn handle_request(
    request: &Request,
    token: &str,
    state: &mut WebScrobblerState,
    now: f64,
) -> u16 {
    let (path, query) = split_target(&request.target);
    if percent_decode(path) != PATH {
        return 404;
    }
    if request.method != "POST" {
        return 405;
    }
    // Any web page can POST to localhost; the token is what keeps them out.
    if token.is_empty() || query_value(query, "token").as_deref() != Some(token) {
        return 403;
    }
    let Ok(event) = serde_json::from_slice::<WebScrobblerEvent>(&request.body) else {
        return 400;
    };
    eprintln!("[WebScrobbler] {}", event.event_name);
    state.apply(&event, now);
    // web-scrobbler treats anything but exactly 200 as a failed call.
    200
}

pub fn response_bytes(status: u16) -> String {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "",
    };
    format!("HTTP/1.1 {status} {reason}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
}

fn serve_connection(mut stream: TcpStream, current_token: impl Fn() -> String) {
    // On Windows an accepted socket inherits the listener's non-blocking mode.
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 65536];
    let request = loop {
        let n = match stream.read(&mut chunk) {
            Ok(n) => n,
            Err(_) => return,
        };
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > MAX_REQUEST_BYTES {
            return;
        }
        if let Some(req) = parse_request(&buf) {
            break req;
        }
        if n == 0 {
            return;
        }
    };

    let token = current_token();
    let status = match STATE.lock() {
        Ok(mut state) => handle_request(&request, &token, &mut state, now_secs()),
        Err(_) => 500,
    };
    // A stale URL in the extension (old token, wrong path) only ever shows up here.
    if status != 200 {
        eprintln!("[WebScrobbler] rejected request: {status}");
    }
    let _ = stream.write_all(response_bytes(status).as_bytes());
    let _ = stream.flush();
}

struct Running {
    port: u16,
    stop: Arc<AtomicBool>,
}

fn start_listener(app: &AppHandle, port: u16) -> Option<Running> {
    let listener = match TcpListener::bind(("127.0.0.1", port)) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("[WebScrobbler] cannot listen on 127.0.0.1:{port}: {e}");
            return None;
        }
    };
    if let Err(e) = listener.set_nonblocking(true) {
        eprintln!("[WebScrobbler] listener setup failed: {e}");
        return None;
    }
    eprintln!("[WebScrobbler] listening on 127.0.0.1:{port}");
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = stop.clone();
    let app = app.clone();
    std::thread::spawn(move || {
        while !stop_flag.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let app = app.clone();
                    std::thread::spawn(move || {
                        serve_connection(stream, || {
                            app.state::<AppState>()
                                .settings
                                .read()
                                .map(|s| s.web_scrobbler.token.clone())
                                .unwrap_or_default()
                        })
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
        // Dropping the listener closes the port.
    });
    Some(Running { port, stop })
}

/// Makes sure a token exists, persisting a freshly generated one.
fn ensure_token(app: &AppHandle) {
    let state = app.state::<AppState>();
    let Ok(mut settings) = state.settings.write() else {
        return;
    };
    if settings.web_scrobbler.token.is_empty() {
        settings.web_scrobbler.token = generate_token();
        if let Err(e) = settings.save() {
            eprintln!("[WebScrobbler] cannot save token: {e}");
        }
    }
}

/// Starts the supervisor that keeps the receiver in line with settings:
/// listening only while `sources.web_scrobbler_enabled`, restarting on port changes.
pub fn start(app: AppHandle) {
    std::thread::spawn(move || {
        let mut running: Option<Running> = None;
        loop {
            let settings = app.state::<AppState>().settings_snapshot();
            if !settings.sources.web_scrobbler_enabled {
                if let Some(r) = running.take() {
                    r.stop.store(true, Ordering::Relaxed);
                    eprintln!("[WebScrobbler] stopped");
                }
                clear_state();
            } else {
                let port = effective_port(&settings);
                if running.as_ref().map(|r| r.port) != Some(port) {
                    if let Some(r) = running.take() {
                        r.stop.store(true, Ordering::Relaxed);
                        // Let the accept loop drop the old socket before rebinding.
                        std::thread::sleep(Duration::from_millis(200));
                    }
                    ensure_token(&app);
                    running = start_listener(&app, port);
                }
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(json: &str) -> WebScrobblerEvent {
        serde_json::from_str(json).expect("valid event")
    }

    const NOW: f64 = 1_700_000_000.0;

    #[test]
    fn parses_payload_ignoring_unknown_keys() {
        let e = event(
            r#"{"eventName":"nowplaying","time":1700000000000,"controllerTabId":5,
                "data":{"song":{"parsed":{"track":"T","artist":"A","duration":200,"currentTime":12.5,
                "isPlaying":true,"uniqueID":"yt1","extra":1},"processed":{"track":"PT","album":null},
                "metadata":{"startTimestamp":1699999990.7,"label":"YouTube"}},"isLoved":false}}"#,
        );
        assert_eq!(e.event_name, "nowplaying");
        let song = e.data.song.unwrap();
        assert_eq!(song.parsed.as_ref().unwrap().unique_id.as_deref(), Some("yt1"));
        assert_eq!(song.processed.as_ref().unwrap().track.as_deref(), Some("PT"));
        assert_eq!(song.metadata.unwrap().start_timestamp, Some(1699999990.7));
    }

    #[test]
    fn rejects_missing_required_fields() {
        assert!(serde_json::from_str::<WebScrobblerEvent>(r#"{"time":1,"data":{}}"#).is_err());
        assert!(serde_json::from_str::<WebScrobblerEvent>(r#"{"eventName":"x","data":{}}"#).is_err());
        assert!(serde_json::from_str::<WebScrobblerEvent>(r#"{"eventName":"x","time":1}"#).is_err());
        assert!(serde_json::from_str::<WebScrobblerEvent>(r#"{"eventName":"x","time":1,"data":{}}"#).is_ok());
    }

    #[test]
    fn applies_with_processed_precedence_and_lag() {
        let mut s = WebScrobblerState::new();
        s.apply(
            &event(
                r#"{"eventName":"nowplaying","time":1699999998000,"data":{"song":{
                "parsed":{"track":"raw","artist":"raw a","album":"raw al","duration":200,"currentTime":10},
                "processed":{"track":"Fixed","artist":"Fixed A","duration":999}}}}"#,
            ),
            NOW,
        );
        let snap = s.snapshot(NOW).unwrap();
        assert_eq!(snap.title, "Fixed");
        assert_eq!(snap.artist, "Fixed A");
        assert_eq!(snap.album, "raw al");
        assert_eq!(snap.duration, 200.0);
        assert!(snap.playing);
        assert!((snap.position - 12.0).abs() < 1e-9); // 10 + 2 s lag
        assert_eq!(snap.persistent_id, "web:Fixed A|Fixed");
    }

    #[test]
    fn ignores_events_without_song_title_or_artist() {
        let mut s = WebScrobblerState::new();
        s.apply(&event(r#"{"eventName":"nowplaying","time":0,"data":{}}"#), NOW);
        assert!(s.snapshot(NOW).is_none());
        s.apply(
            &event(r#"{"eventName":"nowplaying","time":0,"data":{"song":{"parsed":{"track":"T","artist":""}}}}"#),
            NOW,
        );
        assert!(s.snapshot(NOW).is_none());
        s.apply(
            &event(r#"{"eventName":"nowplaying","time":0,"data":{"song":{"processed":{"artist":"A"}}}}"#),
            NOW,
        );
        assert!(s.snapshot(NOW).is_none());
    }

    #[test]
    fn playing_state_from_event_name_and_fallbacks() {
        let base = |name: &str, extra: &str| {
            format!(
                r#"{{"eventName":"{name}","time":{t},"data":{{"song":{{"parsed":{{"track":"T","artist":"A","currentTime":5{extra}}}}}}}}}"#,
                t = (NOW - 3.0) * 1000.0
            )
        };
        let mut s = WebScrobblerState::new();
        s.apply(&event(&base("paused", ",\"isPlaying\":true")), NOW);
        let snap = s.snapshot(NOW).unwrap();
        assert!(!snap.playing);
        assert_eq!(snap.position, 5.0); // no lag while paused

        // scrobble without isPlaying → previous state (paused)
        s.apply(&event(&base("scrobble", "")), NOW);
        assert!(!s.snapshot(NOW).unwrap().playing);

        // scrobble with parsed.isPlaying wins over previous state
        s.apply(&event(&base("scrobble", ",\"isPlaying\":true")), NOW);
        assert!(s.snapshot(NOW).unwrap().playing);

        s.apply(&event(&base("resumedplaying", ",\"isPlaying\":false")), NOW);
        assert!(s.snapshot(NOW).unwrap().playing);

        // Fresh state, unknown event, nothing known → playing
        let mut fresh = WebScrobblerState::new();
        fresh.apply(&event(&base("loved", "")), NOW);
        let snap = fresh.snapshot(NOW).unwrap();
        assert!(snap.playing);
        assert!((snap.position - 8.0).abs() < 1e-6);
    }

    #[test]
    fn persistent_id_variants() {
        assert_eq!(persistent_id(Some("abc"), "A", "T", None), "web:abc");
        assert_eq!(persistent_id(None, "A", "T", None), "web:A|T");
        assert_eq!(persistent_id(Some("abc"), "A", "T", Some(1700000000.9)), "web:abc@1700000000");
        assert_eq!(persistent_id(None, "A", "T", Some(12.0)), "web:A|T@12");
    }

    fn state_with(playing: bool, duration: f64, position: f64) -> WebScrobblerState {
        WebScrobblerState {
            last: Some(WebSnapshot {
                title: "T".into(),
                artist: "A".into(),
                album: String::new(),
                duration,
                position,
                playing,
                persistent_id: "web:x".into(),
            }),
            last_at: NOW,
        }
    }

    #[test]
    fn projection_and_expiry() {
        // Paused: held, dropped after 10 min.
        let s = state_with(false, 200.0, 50.0);
        assert_eq!(s.snapshot(NOW + 600.0).unwrap().position, 50.0);
        assert!(s.snapshot(NOW + 600.5).is_none());

        // Playing with duration: advances, clamps, dropped past duration + 30.
        let s = state_with(true, 200.0, 50.0);
        assert_eq!(s.snapshot(NOW + 10.0).unwrap().position, 60.0);
        assert_eq!(s.snapshot(NOW + 170.0).unwrap().position, 200.0);
        assert!(s.snapshot(NOW + 180.0).is_some());
        assert!(s.snapshot(NOW + 180.5).is_none());

        // Playing, unknown duration: advances, dropped after 15 min.
        let s = state_with(true, 0.0, 5.0);
        assert_eq!(s.snapshot(NOW + 100.0).unwrap().position, 105.0);
        assert!(s.snapshot(NOW + 900.0).is_some());
        assert!(s.snapshot(NOW + 900.5).is_none());

        assert!(WebScrobblerState::new().snapshot(NOW).is_none());
    }

    #[test]
    fn urls_and_encoding() {
        assert_eq!(percent_encode_alnum("aZ9-_.~ /?é"), "aZ9%2D%5F%2E%7E%20%2F%3F%C3%A9");
        let mut settings = Settings::default();
        settings.web_scrobbler.port = 9000;
        settings.web_scrobbler.token = "ABC-1".into();
        assert_eq!(webhook_url(&settings), "http://127.0.0.1:9000/api/webscrobbler?token=ABC-1");
        assert_eq!(
            connect_url(&settings),
            "https://webscrobbler.com/webhook?applicationName=Musique&userApiUrl=\
             http%3A%2F%2F127%2E0%2E0%2E1%3A9000%2Fapi%2Fwebscrobbler%3Ftoken%3DABC%2D1"
        );
        settings.web_scrobbler.port = 80;
        assert_eq!(effective_port(&settings), DEFAULT_PORT);
        settings.web_scrobbler.port = 1024;
        assert_eq!(effective_port(&settings), 1024);
        settings.web_scrobbler.port = 65535;
        assert_eq!(effective_port(&settings), 65535);
    }

    #[test]
    fn token_is_uuid_like() {
        let t = generate_token();
        assert_eq!(t.len(), 36);
        assert_ne!(t, generate_token());
    }

    #[test]
    fn parses_requests_incrementally() {
        let full = b"POST /api/webscrobbler?token=x HTTP/1.1\r\nHost: a\r\ncontent-LENGTH: 4\r\n\r\nabcd";
        assert!(parse_request(&full[..20]).is_none());
        assert!(parse_request(&full[..full.len() - 1]).is_none());
        let req = parse_request(full).unwrap();
        assert_eq!(req.method, "POST");
        assert_eq!(req.target, "/api/webscrobbler?token=x");
        assert_eq!(req.body, b"abcd");

        let no_len = parse_request(b"GET / HTTP/1.1\r\n\r\nignored").unwrap();
        assert!(no_len.body.is_empty());
    }

    #[test]
    fn routes_in_order() {
        let mut s = WebScrobblerState::new();
        let body = br#"{"eventName":"nowplaying","time":0,"data":{"song":{"parsed":{"track":"T","artist":"A"}}}}"#.to_vec();
        let req = |method: &str, target: &str, body: &[u8]| Request {
            method: method.into(),
            target: target.into(),
            body: body.to_vec(),
        };
        assert_eq!(handle_request(&req("GET", "/other?token=t", &body), "t", &mut s, NOW), 404);
        assert_eq!(handle_request(&req("GET", "/api/webscrobbler?token=t", &body), "t", &mut s, NOW), 405);
        assert_eq!(handle_request(&req("POST", "/api/webscrobbler?token=bad", &body), "t", &mut s, NOW), 403);
        assert_eq!(handle_request(&req("POST", "/api/webscrobbler", &body), "t", &mut s, NOW), 403);
        assert_eq!(handle_request(&req("POST", "/api/webscrobbler?token=", &body), "", &mut s, NOW), 403);
        assert_eq!(handle_request(&req("POST", "/api/webscrobbler?token=t", b"{nope"), "t", &mut s, NOW), 400);
        assert!(s.snapshot(NOW).is_none());
        assert_eq!(
            handle_request(&req("POST", "/api/webscrobbler?a=1&token=t", &body), "t", &mut s, NOW),
            200
        );
        assert_eq!(s.snapshot(NOW).unwrap().title, "T");
        assert_eq!(
            response_bytes(405),
            "HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
    }

    #[test]
    fn serves_over_loopback_tcp() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (stream, _) = listener.accept().unwrap();
                serve_connection(stream, || "tok".to_string());
            }
        });
        let send = |parts: &[&[u8]]| {
            let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
            for p in parts {
                c.write_all(p).unwrap();
                c.flush().unwrap();
                std::thread::sleep(Duration::from_millis(30));
            }
            let mut out = String::new();
            c.read_to_string(&mut out).unwrap();
            out
        };
        let body = r#"{"eventName":"nowplaying","time":0,"data":{"song":{"parsed":{"track":"Loop","artist":"Back"}}}}"#;
        let head = format!(
            "POST /api/webscrobbler?token=tok HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        // Body arrives in a separate write from the headers.
        let resp = send(&[head.as_bytes(), &body.as_bytes()[..10], &body.as_bytes()[10..]]);
        assert_eq!(resp, response_bytes(200));
        let resp = send(&[b"POST /api/webscrobbler?token=nope HTTP/1.1\r\nContent-Length: 0\r\n\r\n"]);
        assert_eq!(resp, response_bytes(403));
        server.join().unwrap();
        // Shared global state: the event landed (other tests use their own state).
        assert_eq!(snapshot_full().unwrap().title, "Loop");
    }
}
