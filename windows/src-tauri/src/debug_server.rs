//! Local debug HTTP server — a port of the macOS `DebugServer`.
//!
//! Serves a small dashboard plus JSON endpoints for inspecting the player on
//! `http://127.0.0.1:<port>` (loopback only). It follows
//! `settings.debug.server_enabled` / `server_port` at runtime: `start` spawns a
//! watcher that calls `apply` every second, and `apply` can also be called
//! directly right after the settings change.
//!
//! Hand-rolled on `std::net`: one accept thread, one short-lived thread per
//! connection. Only the request head is read; the method is ignored.

use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::state::{AppState, Track};

const POLL_INTERVAL: Duration = Duration::from_secs(1);
const ACCEPT_IDLE: Duration = Duration::from_millis(50);
const IO_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_HEAD: usize = 16 * 1024;
const MAX_CONNECTIONS: usize = 32;

// ---------------------------------------------------------------------------
// Lifecycle
// ---------------------------------------------------------------------------

struct Running {
    port: u16,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Running {
    fn shutdown(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

static SERVER: Mutex<Option<Running>> = Mutex::new(None);
static WATCHER_STARTED: AtomicBool = AtomicBool::new(false);
/// The port that last failed to bind, so a busy port is logged once rather
/// than every poll.
static LAST_BIND_FAILURE: Mutex<Option<u16>> = Mutex::new(None);

/// Apply the current settings now, then keep following them (polled every
/// second). Call once at app setup; later calls are no-ops.
pub fn start(app: AppHandle) {
    apply(&app);
    if WATCHER_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("debug-server-watch".into())
        .spawn(move || loop {
            std::thread::sleep(POLL_INTERVAL);
            apply(&app);
        });
    if let Err(e) = spawned {
        eprintln!("[debug-server] failed to spawn watcher: {e}");
        WATCHER_STARTED.store(false, Ordering::SeqCst);
    }
}

/// Start, stop or restart the server to match the current settings.
pub fn apply(app: &AppHandle) {
    let settings = app.state::<AppState>().settings_snapshot();
    let desired = settings
        .debug
        .server_enabled
        .then(|| clamp_port(settings.debug.server_port));
    reconcile(desired, Arc::new(app.clone()));
}

/// The port the server is currently listening on, if any.
#[allow(dead_code)]
pub fn running_port() -> Option<u16> {
    SERVER.lock().ok()?.as_ref().map(|r| r.port)
}

pub fn clamp_port(port: u16) -> u16 {
    port.max(1024)
}

fn reconcile(desired: Option<u16>, source: Arc<dyn StateSource>) {
    let Ok(mut slot) = SERVER.lock() else { return };
    if slot.as_ref().map(|r| r.port) == desired {
        return;
    }
    if let Some(old) = slot.take() {
        old.shutdown();
        eprintln!("[debug-server] stopped");
    }
    let Some(port) = desired else { return };
    match spawn_server(SocketAddr::from(([127, 0, 0, 1], port)), source) {
        Ok(running) => {
            eprintln!("[debug-server] ready on http://127.0.0.1:{}", running.port);
            if let Ok(mut f) = LAST_BIND_FAILURE.lock() {
                *f = None;
            }
            *slot = Some(running);
        }
        Err(e) => {
            if let Ok(mut f) = LAST_BIND_FAILURE.lock() {
                if *f != Some(port) {
                    eprintln!("[debug-server] cannot listen on 127.0.0.1:{port}: {e} (will retry)");
                    *f = Some(port);
                }
            }
        }
    }
}

/// Bind and spawn the accept loop. Port 0 picks a free port (tests).
fn spawn_server(addr: SocketAddr, source: Arc<dyn StateSource>) -> std::io::Result<Running> {
    let listener = TcpListener::bind(addr)?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::clone(&stop);
    let handle = std::thread::Builder::new()
        .name("debug-server".into())
        .spawn(move || accept_loop(listener, source, stop_flag))?;
    Ok(Running { port, stop, handle: Some(handle) })
}

fn accept_loop(listener: TcpListener, source: Arc<dyn StateSource>, stop: Arc<AtomicBool>) {
    let open = Arc::new(AtomicUsize::new(0));
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                if open.load(Ordering::SeqCst) >= MAX_CONNECTIONS {
                    continue; // drop it
                }
                open.fetch_add(1, Ordering::SeqCst);
                let source = Arc::clone(&source);
                let open_c = Arc::clone(&open);
                let spawned = std::thread::Builder::new()
                    .name("debug-server-conn".into())
                    .spawn(move || {
                        handle_connection(stream, source.as_ref());
                        open_c.fetch_sub(1, Ordering::SeqCst);
                    });
                if spawned.is_err() {
                    open.fetch_sub(1, Ordering::SeqCst);
                }
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => std::thread::sleep(ACCEPT_IDLE),
            Err(_) => std::thread::sleep(ACCEPT_IDLE),
        }
    }
}

/// Gives the request handlers access to `AppState` — the app handle in
/// production, a bare `AppState` in tests.
trait StateSource: Send + Sync + 'static {
    fn with_state(&self, f: &mut dyn FnMut(&AppState));
}

impl StateSource for AppHandle {
    fn with_state(&self, f: &mut dyn FnMut(&AppState)) {
        f(&self.state::<AppState>())
    }
}

impl StateSource for AppState {
    fn with_state(&self, f: &mut dyn FnMut(&AppState)) {
        f(self)
    }
}

// ---------------------------------------------------------------------------
// HTTP plumbing
// ---------------------------------------------------------------------------

struct Response {
    status: u16,
    content_type: &'static str,
    body: Vec<u8>,
    headers: Vec<(&'static str, String)>,
}

impl Response {
    fn text(status: u16, body: &str) -> Self {
        Self {
            status,
            content_type: "text/plain; charset=utf-8",
            body: body.as_bytes().to_vec(),
            headers: Vec::new(),
        }
    }

    fn html(body: &str) -> Self {
        Self {
            status: 200,
            content_type: "text/html; charset=utf-8",
            body: body.as_bytes().to_vec(),
            headers: Vec::new(),
        }
    }

    fn json<T: Serialize + ?Sized>(value: &T) -> Self {
        match serde_json::to_vec_pretty(value) {
            Ok(body) => Self {
                status: 200,
                content_type: "application/json; charset=utf-8",
                body,
                headers: Vec::new(),
            },
            Err(_) => Self::text(500, "{}"),
        }
    }

    fn redirect(location: &str) -> Self {
        Self {
            status: 302,
            content_type: "text/plain; charset=utf-8",
            body: Vec::new(),
            headers: vec![
                ("Location", location.replace(['\r', '\n'], "")),
                ("Cache-Control", "public, max-age=86400".into()),
            ],
        }
    }

    fn to_bytes(&self) -> Vec<u8> {
        let reason = match self.status {
            200 => "OK",
            302 => "Found",
            400 => "Bad Request",
            404 => "Not Found",
            _ => "Internal Server Error",
        };
        let mut head = format!("HTTP/1.1 {} {}\r\n", self.status, reason);
        head += &format!("Content-Type: {}\r\n", self.content_type);
        head += &format!("Content-Length: {}\r\n", self.body.len());
        if !self.headers.iter().any(|(k, _)| *k == "Cache-Control") {
            head += "Cache-Control: no-store\r\n";
        }
        for (k, v) in &self.headers {
            head += &format!("{k}: {v}\r\n");
        }
        head += "Connection: close\r\nAccess-Control-Allow-Origin: *\r\n\r\n";
        let mut out = head.into_bytes();
        out.extend_from_slice(&self.body);
        out
    }
}

fn handle_connection(mut stream: TcpStream, source: &dyn StateSource) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

    let Some(head) = read_head(&mut stream) else { return };
    let response = match parse_target(&head) {
        None => Response::text(400, ""),
        Some(target) => {
            let (path, query) = split_target(&target);
            let params = parse_query(query);
            let mut out = None;
            source.with_state(&mut |state| {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    route(state, path, &params)
                }));
                out = Some(r.unwrap_or_else(|_| Response::text(500, "internal error")));
            });
            out.unwrap_or_else(|| Response::text(500, "internal error"))
        }
    };
    let _ = stream.write_all(&response.to_bytes());
    let _ = stream.flush();
}

/// Read until the blank line ending the request head (or EOF / size cap).
fn read_head(stream: &mut TcpStream) -> Option<String> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 2048];
    let mut complete = false;
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if let Some(end) = find_head_end(&buf) {
                    buf.truncate(end);
                    complete = true;
                    break;
                }
                if buf.len() > MAX_HEAD {
                    return None;
                }
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    }
    if buf.is_empty() && !complete {
        return None; // the client sent nothing
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn find_head_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

/// The request target (second token of the request line).
fn parse_target(head: &str) -> Option<String> {
    let first = head.lines().next()?;
    let mut parts = first.split_whitespace();
    parts.next()?;
    parts.next().map(str::to_string)
}

fn split_target(target: &str) -> (&str, &str) {
    match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target, ""),
    }
}

/// `a=1&b=x+y` → map. `+` becomes a space before percent-decoding, as on macOS.
pub fn parse_query(query: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        out.insert(percent_decode(k), percent_decode(&v.replace('+', " ")));
    }
    out
}

/// Percent-decode; malformed escapes are kept literally, invalid UTF-8 is
/// replaced.
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |b: u8| (b as char).to_digit(16);
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ---------------------------------------------------------------------------
// Routes
// ---------------------------------------------------------------------------

fn param<'a>(params: &'a HashMap<String, String>, key: &str) -> &'a str {
    params.get(key).map(String::as_str).unwrap_or("")
}

fn route(state: &AppState, path: &str, params: &HashMap<String, String>) -> Response {
    match path {
        "/" | "/index.html" => Response::html(INDEX_HTML),
        "/songs" | "/songs.html" => Response::html(SONGS_HTML),
        "/api/all" => Response::json(&collect_all(state)),
        "/api/snapshot" => Response::json(&collect_snapshot(state)),
        "/api/raw" | "/api/raw/refresh" => {
            let current = state.current.read().ok().and_then(|c| c.clone());
            let selected = state.selected_source.read().ok().and_then(|s| s.clone());
            let sources = crate::smtc::list_sources(selected.as_deref());
            Response::json(&json!({
                "track": current,
                "selected_source": selected,
                "sources": sources,
            }))
        }
        "/api/pending" => {
            let items: Vec<Value> = state
                .pending
                .lock()
                .map(|p| {
                    p.iter()
                        .rev()
                        .take(200)
                        .map(|p| {
                            json!({
                                "artist": p.artist,
                                "track": p.track,
                                "album": p.album,
                                "duration": p.duration,
                                "timestamp": iso8601(p.timestamp),
                                "unixTimestamp": p.timestamp,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            Response::json(&json!({ "count": items.len(), "items": items }))
        }
        "/api/history/songs" => {
            let q = param(params, "q");
            let sort = if param(params, "sort") == "plays" { "plays" } else { "recent" };
            let limit = parse_limit(params.get("limit").map(String::as_str));
            match crate::history::search_songs(q, sort, limit) {
                Ok((total_songs, total_plays, songs)) => Response::json(&json!({
                    "totalSongs": total_songs,
                    "totalPlays": total_plays,
                    "songs": songs,
                })),
                Err(e) => Response::text(500, &e),
            }
        }
        "/api/history/detail" => {
            let (track, artist) = (param(params, "track"), param(params, "artist"));
            if track.is_empty() || artist.is_empty() {
                return Response::text(400, "Missing track or artist parameter");
            }
            let events = crate::history::song_events(track, artist).unwrap_or_default();
            let summary = crate::history::search_songs(track, "recent", 50)
                .ok()
                .and_then(|(_, _, songs)| {
                    songs.into_iter().find(|s| {
                        s.track_name.to_lowercase() == track.to_lowercase()
                            && s.artist_name.to_lowercase() == artist.to_lowercase()
                    })
                });
            let album = summary.as_ref().map(|s| s.album_name.clone()).unwrap_or_default();
            let artwork = tauri::async_runtime::block_on(crate::artwork::cached(
                state, track, artist, &album,
            ));
            Response::json(&json!({ "summary": summary, "events": events, "artwork": artwork }))
        }
        "/api/artwork" => {
            let (track, artist) = (param(params, "track"), param(params, "artist"));
            if track.is_empty() || artist.is_empty() {
                return Response::text(400, "Missing track or artist parameter");
            }
            let album = param(params, "album");
            let res = tauri::async_runtime::block_on(crate::artwork::cached(
                state, track, artist, album,
            ));
            if param(params, "redirect") == "1" {
                match res.artwork_url.as_deref().filter(|u| !u.is_empty()) {
                    Some(url) => Response::redirect(url),
                    None => Response::text(404, "artwork not found"),
                }
            } else {
                Response::json(&res)
            }
        }
        "/api/lyrics" => {
            let (track, artist) = (param(params, "track"), param(params, "artist"));
            if track.is_empty() || artist.is_empty() {
                return Response::text(400, "Missing track or artist parameter");
            }
            let album = param(params, "album");
            let duration = param(params, "duration").parse::<f64>().unwrap_or(0.0);
            let cfg = state.settings_snapshot().lyrics;
            let result = tauri::async_runtime::block_on(crate::lyrics::fetch_best(
                &state.http, &cfg, artist, track, album, duration,
            ));
            let has_segments = result.lines.iter().any(|l| !l.segments.is_empty());
            Response::json(&json!({
                "track": track,
                "artist": artist,
                "lines": result.lines,
                "hasSegments": has_segments,
            }))
        }
        "/api/settings" => Response::json(&public_settings(state)),
        "/api/audio" => Response::json(&collect_audio()),
        _ => Response::text(404, "not found"),
    }
}

fn parse_limit(raw: Option<&str>) -> u32 {
    raw.and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(100)
        .clamp(1, 500) as u32
}

fn collect_snapshot(state: &AppState) -> Value {
    let current = state.current.read().ok().and_then(|c| c.clone());
    let edited = current.as_ref().filter(|t| t.has_track()).map(crate::history::apply);
    snapshot_json(current.as_ref(), edited.as_ref())
}

/// The `/api/snapshot` shape. `{}` when nothing plays; `edited` only when an
/// edit rule changed title, artist or album.
pub fn snapshot_json(track: Option<&Track>, edited: Option<&Track>) -> Value {
    let Some(t) = track.filter(|t| t.has_track()) else {
        return json!({});
    };
    let mut out = json!({
        "state": if t.playing { "playing" } else { "paused" },
        "title": t.title,
        "artist": t.artist,
        "album": t.album,
        "duration": t.duration,
        "position": t.position,
        "persistentID": t.key(),
        "isPlaying": t.playing,
        "hasTrack": t.has_track(),
        "source": t.source,
    });
    if let Some(e) = edited {
        if e.title != t.title || e.artist != t.artist || e.album != t.album {
            out["edited"] = json!({ "title": e.title, "artist": e.artist, "album": e.album });
        }
    }
    out
}

fn collect_audio() -> Value {
    json!({
        "bands": crate::audio::latest_bands(),
        "active": crate::audio::is_active(),
    })
}

fn public_settings(state: &AppState) -> Value {
    let mut v = serde_json::to_value(state.settings_snapshot()).unwrap_or_else(|_| json!({}));
    if let Some(lf) = v.get_mut("lastfm").and_then(Value::as_object_mut) {
        let secret_set = lf
            .get("api_secret")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty());
        let has_token = lf
            .get("pending_token")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty());
        lf.insert("api_secret".into(), json!(""));
        lf.insert("api_secret_set".into(), json!(secret_set));
        lf.insert("has_pending_token".into(), json!(has_token));
    }
    v
}

fn collect_all(state: &AppState) -> Value {
    let status = state
        .status
        .lock()
        .ok()
        .and_then(|s| serde_json::to_value(&*s).ok())
        .unwrap_or_else(|| json!({}));
    json!({
        "timestamp": iso8601(now_secs()),
        "snapshot": collect_snapshot(state),
        "audio": collect_audio(),
        "settings": public_settings(state),
        "status": status,
    })
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Unix seconds → `YYYY-MM-DDTHH:MM:SSZ` (UTC).
pub fn iso8601(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

// ---------------------------------------------------------------------------
// Pages
// ---------------------------------------------------------------------------

const INDEX_HTML: &str = r##"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Musique debug</title>
<style>
:root{color-scheme:dark}body{margin:0;background:#111;color:#ddd;font:13px/1.4 ui-monospace,Consolas,monospace;padding:16px}
h1{font-size:16px;margin:0 0 12px}h2{font-size:12px;text-transform:uppercase;color:#888;margin:0 0 8px}
.grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(300px,1fr));gap:12px}
.card{background:#1b1b1b;border:1px solid #2a2a2a;border-radius:8px;padding:12px}
a{color:#7ab7ff}pre{white-space:pre-wrap;word-break:break-word;margin:0;max-height:320px;overflow:auto}
.bars{display:flex;gap:4px;align-items:flex-end;height:80px}.bars div{flex:1;background:#4caf87;min-height:1px}
.k{color:#888}.big{font-size:15px;color:#fff}
</style></head><body>
<h1>Musique debug · <span id="ts" class="k"></span></h1>
<div class="grid">
<div class="card"><h2>now playing</h2><div id="np" class="big">—</div><pre id="snap"></pre></div>
<div class="card"><h2>scrobble status</h2><pre id="status">—</pre></div>
<div class="card"><h2>audio bands <span id="aa" class="k"></span></h2><div class="bars" id="bars"></div></div>
<div class="card"><h2>endpoints</h2>
<a href="/songs">/songs</a><br><a href="/api/all">/api/all</a><br><a href="/api/snapshot">/api/snapshot</a><br>
<a href="/api/raw">/api/raw</a><br><a href="/api/pending">/api/pending</a><br><a href="/api/history/songs">/api/history/songs</a><br>
<a href="/api/settings">/api/settings</a><br><a href="/api/audio">/api/audio</a></div>
</div>
<script>
const $=id=>document.getElementById(id);
async function tick(){
 try{
  const a=await fetch("/api/all",{cache:"no-store"}).then(r=>r.json());
  $("ts").textContent=a.timestamp;const s=a.snapshot||{};
  if(s.hasTrack){let t=`${s.state==="playing"?"▶":"❚❚"} ${s.title} — ${s.artist}`;
   if(s.edited)t+=`  ⇒ ${s.edited.title} — ${s.edited.artist}`;$("np").textContent=t;}
  else $("np").textContent="nothing playing";
  $("snap").textContent=JSON.stringify(s,null,2);
  $("status").textContent=JSON.stringify(a.status,null,2);
  const b=(a.audio&&a.audio.bands)||[];$("aa").textContent=a.audio&&a.audio.active?"(active)":"(inactive)";
  $("bars").innerHTML=b.map(v=>`<div style="height:${Math.round(Math.max(0,Math.min(1,v))*100)}%"></div>`).join("");
 }catch(e){$("ts").textContent="offline";}
}
tick();setInterval(tick,2000);
</script></body></html>"##;

const SONGS_HTML: &str = r##"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Musique songs</title>
<style>
:root{color-scheme:dark}body{margin:0;background:#111;color:#ddd;font:13px/1.4 system-ui,sans-serif;padding:16px}
input,select,button{background:#1b1b1b;color:#ddd;border:1px solid #333;border-radius:6px;padding:6px 8px;font:inherit}
input{width:min(360px,100%)}table{width:100%;border-collapse:collapse;margin-top:12px}
td,th{text-align:left;padding:6px;border-bottom:1px solid #222}th{color:#888;font-weight:500}
tr.s{cursor:pointer}tr.s:hover{background:#1b1b1b}a{color:#7ab7ff}.k{color:#888}
#detail{display:none}#detail img{width:160px;height:160px;border-radius:8px;object-fit:cover;background:#222}
</style></head><body>
<div id="list"><a href="/">← dashboard</a>
<h1 style="font-size:16px">Songs <span id="tot" class="k"></span></h1>
<input id="q" placeholder="search track, artist, album"> <select id="sort"><option value="recent">recent</option><option value="plays">plays</option></select>
<table><thead><tr><th>track</th><th>artist</th><th>album</th><th>plays</th><th>last played</th></tr></thead><tbody id="rows"></tbody></table></div>
<div id="detail"><a href="#" id="back">← songs</a><div style="display:flex;gap:16px;margin:12px 0"><img id="art" alt=""><div id="sum"></div></div>
<table><thead><tr><th>time</th><th>event</th><th>position</th></tr></thead><tbody id="ev"></tbody></table></div>
<script>
const $=id=>document.getElementById(id);
const esc=s=>String(s??"").replace(/[&<>"]/g,c=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;"}[c]));
const when=t=>t?new Date(t*1000).toLocaleString():"";
let timer;
async function load(){
 const p=new URLSearchParams({q:$("q").value,sort:$("sort").value,limit:"300"});
 const d=await fetch("/api/history/songs?"+p).then(r=>r.json());
 $("tot").textContent=`${d.totalSongs} songs · ${d.totalPlays} plays`;
 $("rows").innerHTML=d.songs.map((s,i)=>`<tr class="s" data-i="${i}"><td>${esc(s.trackName)}</td><td>${esc(s.artistName)}</td><td>${esc(s.albumName)}</td><td>${s.playCount}</td><td>${when(s.lastPlayed)}</td></tr>`).join("");
 [...document.querySelectorAll("tr.s")].forEach(tr=>tr.onclick=()=>show(d.songs[tr.dataset.i]));
}
async function show(s){
 $("list").style.display="none";$("detail").style.display="block";$("sum").textContent="loading…";$("ev").innerHTML="";$("art").removeAttribute("src");
 const p=new URLSearchParams({track:s.trackName,artist:s.artistName});
 const d=await fetch("/api/history/detail?"+p).then(r=>r.json());
 const m=d.summary||s;
 $("sum").innerHTML=`<div style="font-size:16px;color:#fff">${esc(m.trackName)}</div><div>${esc(m.artistName)}</div><div class="k">${esc(m.albumName)}</div><div class="k">${m.playCount} plays · first ${when(m.firstPlayed)}</div>`;
 if(d.artwork&&d.artwork.artwork_url)$("art").src=d.artwork.artwork_url;
 $("ev").innerHTML=d.events.map(e=>`<tr><td>${when(e.timestamp)}</td><td>${esc(e.eventType)}</td><td>${Math.round(e.position||0)}s</td></tr>`).join("");
}
$("back").onclick=e=>{e.preventDefault();$("detail").style.display="none";$("list").style.display="block";};
$("q").oninput=()=>{clearTimeout(timer);timer=setTimeout(load,250);};
$("sort").onchange=load;
load();
</script></body></html>"##;

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> Track {
        Track {
            title: "Song".into(),
            artist: "Artist".into(),
            album: "Album".into(),
            duration: 200.0,
            position: 12.5,
            playing: true,
            source: "Spotify".into(),
            source_id: "Spotify.exe".into(),
            artwork: None,
        }
    }

    #[test]
    fn query_parsing_plus_and_percent() {
        let q = parse_query("q=hello+world&track=%E0%B8%A3%E0%B8%B1%E0%B8%81&a%20b=1%2B1&flag&empty=");
        assert_eq!(q["q"], "hello world");
        assert_eq!(q["track"], "รัก");
        assert_eq!(q["a b"], "1+1");
        assert_eq!(q["flag"], "");
        assert_eq!(q["empty"], "");
        assert!(parse_query("").is_empty());
    }

    #[test]
    fn percent_decode_is_lenient() {
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz%4"), "%zz%4");
        assert_eq!(percent_decode("%41%42c"), "ABc");
        assert_eq!(percent_decode("%FF"), "\u{FFFD}");
    }

    #[test]
    fn target_and_limit_parsing() {
        assert_eq!(parse_target("GET /api/x?a=1 HTTP/1.1\r\nHost: x").as_deref(), Some("/api/x?a=1"));
        assert_eq!(parse_target("garbage"), None);
        assert_eq!(split_target("/p?a=1?b"), ("/p", "a=1?b"));
        assert_eq!(parse_limit(None), 100);
        assert_eq!(parse_limit(Some("0")), 1);
        assert_eq!(parse_limit(Some("9999")), 500);
        assert_eq!(parse_limit(Some("x")), 100);
        assert_eq!(clamp_port(80), 1024);
        assert_eq!(clamp_port(8765), 8765);
    }

    #[test]
    fn snapshot_shape() {
        assert_eq!(snapshot_json(None, None), json!({}));
        assert_eq!(snapshot_json(Some(&Track::default()), None), json!({}));

        let t = track();
        let v = snapshot_json(Some(&t), Some(&t));
        assert_eq!(v["state"], "playing");
        assert_eq!(v["title"], "Song");
        assert_eq!(v["artist"], "Artist");
        assert_eq!(v["album"], "Album");
        assert_eq!(v["duration"], 200.0);
        assert_eq!(v["position"], 12.5);
        assert_eq!(v["persistentID"], t.key());
        assert_eq!(v["isPlaying"], true);
        assert_eq!(v["hasTrack"], true);
        assert_eq!(v["source"], "Spotify");
        assert!(v.get("edited").is_none(), "no edit → no `edited`");

        let mut paused = t.clone();
        paused.playing = false;
        let mut edited = paused.clone();
        edited.artist = "Fixed Artist".into();
        let v = snapshot_json(Some(&paused), Some(&edited));
        assert_eq!(v["state"], "paused");
        assert_eq!(v["isPlaying"], false);
        assert_eq!(v["edited"], json!({ "title": "Song", "artist": "Fixed Artist", "album": "Album" }));
    }

    #[test]
    fn iso8601_formats_utc() {
        assert_eq!(iso8601(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso8601(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(iso8601(1_700_000_000), "2023-11-14T22:13:20Z");
    }

    #[test]
    fn response_headers() {
        let text = String::from_utf8(Response::json(&json!({"a": 1})).to_bytes()).unwrap();
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"));
        for h in [
            "Content-Type: application/json; charset=utf-8",
            "Cache-Control: no-store",
            "Connection: close",
            "Access-Control-Allow-Origin: *",
        ] {
            assert!(text.contains(h), "{h} missing in {text}");
        }
        let redirect = String::from_utf8(Response::redirect("https://x/y.jpg").to_bytes()).unwrap();
        assert!(redirect.starts_with("HTTP/1.1 302 Found\r\n"));
        assert!(redirect.contains("Location: https://x/y.jpg\r\n"));
        assert!(redirect.contains("Cache-Control: public, max-age=86400"));
        assert!(!redirect.contains("no-store"));
    }

    fn get(port: u16, raw: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s.write_all(raw.as_bytes()).unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        out
    }

    #[test]
    fn serves_snapshot_over_http() {
        let state = AppState::new();
        *state.current.write().unwrap() = Some(track());
        let server = spawn_server(SocketAddr::from(([127, 0, 0, 1], 0)), Arc::new(state)).unwrap();
        let port = server.port;

        let resp = get(port, "GET /api/snapshot HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert!(resp.starts_with("HTTP/1.1 200 OK"), "{resp}");
        assert!(resp.contains("Connection: close"));
        let body = resp.split_once("\r\n\r\n").unwrap().1;
        let v: Value = serde_json::from_str(body).unwrap();
        assert_eq!(v["title"], "Song");
        assert_eq!(v["state"], "playing");

        let resp = get(port, "POST /nope HTTP/1.1\r\n\r\n");
        assert!(resp.starts_with("HTTP/1.1 404 Not Found"), "{resp}");
        assert!(resp.ends_with("not found"));

        let resp = get(port, "GET /api/history/detail?track=x HTTP/1.1\r\n\r\n");
        assert!(resp.starts_with("HTTP/1.1 400"), "{resp}");

        let resp = get(port, "\r\n\r\n");
        assert!(resp.starts_with("HTTP/1.1 400"), "{resp}");

        let resp = get(port, "GET /api/audio HTTP/1.1\r\n\r\n");
        let v: Value = serde_json::from_str(resp.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert!(v["bands"].is_array());
        assert_eq!(v["active"], false);

        server.shutdown();
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
    }
}
