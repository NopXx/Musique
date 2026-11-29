//! Play history and edit rules, in %APPDATA%\Musique\history.db with the same
//! tables as the macOS app's history.db.

use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::settings::data_dir;
use crate::state::Track;

static DB: OnceLock<Mutex<Option<Connection>>> = OnceLock::new();

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS events (id INTEGER PRIMARY KEY AUTOINCREMENT, timestamp INTEGER NOT NULL, event_type TEXT NOT NULL, track_name TEXT NOT NULL, artist_name TEXT NOT NULL, album_name TEXT, duration REAL, position REAL);
CREATE INDEX IF NOT EXISTS idx_events_time ON events(timestamp DESC);
CREATE INDEX IF NOT EXISTS idx_events_track ON events(artist_name, track_name);
CREATE TABLE IF NOT EXISTS edit_history (id INTEGER PRIMARY KEY AUTOINCREMENT, artist_match TEXT NOT NULL, track_match TEXT NOT NULL DEFAULT '', album_match TEXT NOT NULL DEFAULT '', artist_to TEXT NOT NULL DEFAULT '', track_to TEXT NOT NULL DEFAULT '', album_to TEXT NOT NULL DEFAULT '', created_at INTEGER NOT NULL);
";

fn with_db<T>(f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T, String> {
    let cell = DB.get_or_init(|| {
        let _ = std::fs::create_dir_all(data_dir());
        let conn = Connection::open(data_dir().join("history.db"))
            .and_then(|c| c.execute_batch(SCHEMA).map(|_| c));
        match conn {
            Ok(c) => Mutex::new(Some(c)),
            Err(e) => {
                eprintln!("history.db unavailable: {e}");
                Mutex::new(None)
            }
        }
    });
    let guard = cell.lock().unwrap();
    let conn = guard.as_ref().ok_or("History database is unavailable")?;
    f(conn).map_err(|e| e.to_string())
}

#[cfg(test)]
fn with_memory_db() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(SCHEMA).unwrap();
    let _ = DB.set(Mutex::new(Some(conn)));
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/* ── events ─────────────────────────────────────────────── */

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEvent {
    pub id: i64,
    pub timestamp: i64,
    pub event_type: String,
    pub track_name: String,
    pub artist_name: String,
    pub album_name: String,
    pub duration: f64,
    pub position: f64,
}

/// `event_type`: play | pause | resume | stopped | scrobble. Values are the
/// raw snapshot, before edit rules, as on macOS.
pub fn record(event_type: &str, track: Option<&Track>) {
    let empty = Track::default();
    let t = track.unwrap_or(&empty);
    let result = with_db(|db| {
        db.execute(
            "INSERT INTO events (timestamp, event_type, track_name, artist_name, album_name, duration, position) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![now(), event_type, t.title, t.artist, t.album, t.duration, t.position],
        )
    });
    if let Err(e) = result {
        eprintln!("history: {e}");
    }
}

fn row_event(row: &rusqlite::Row) -> rusqlite::Result<HistoryEvent> {
    Ok(HistoryEvent {
        id: row.get(0)?,
        timestamp: row.get(1)?,
        event_type: row.get(2)?,
        track_name: row.get(3)?,
        artist_name: row.get(4)?,
        album_name: row.get::<_, Option<String>>(5)?.unwrap_or_default(),
        duration: row.get::<_, Option<f64>>(6)?.unwrap_or(0.0),
        position: row.get::<_, Option<f64>>(7)?.unwrap_or(0.0),
    })
}

pub fn recent(limit: u32) -> Result<Vec<HistoryEvent>, String> {
    with_db(|db| {
        let mut stmt = db.prepare(
            "SELECT id, timestamp, event_type, track_name, artist_name, album_name, duration, position FROM events ORDER BY timestamp DESC, id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map([limit], row_event)?;
        rows.collect()
    })
}

pub fn total_events() -> i64 {
    with_db(|db| db.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))).unwrap_or(0)
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SongSummary {
    pub track_name: String,
    pub artist_name: String,
    pub album_name: String,
    pub duration: f64,
    pub play_count: i64,
    pub first_played: i64,
    pub last_played: i64,
}

/// Songs grouped by track + artist, searched over track, artist and album.
/// `sort`: "plays" or "recent".
pub fn search_songs(query: &str, sort: &str, limit: u32) -> Result<(i64, i64, Vec<SongSummary>), String> {
    let like = format!("%{}%", query.trim());
    let order = if sort == "plays" { "play_count DESC, last_played DESC" } else { "last_played DESC" };
    with_db(|db| {
        let sql = format!(
            "SELECT track_name, artist_name, MAX(album_name), MAX(duration),
                    SUM(CASE WHEN event_type = 'play' THEN 1 ELSE 0 END) AS play_count,
                    MIN(timestamp), MAX(timestamp) AS last_played
             FROM events
             WHERE track_name != '' AND (track_name LIKE ?1 OR artist_name LIKE ?1 OR album_name LIKE ?1)
             GROUP BY lower(track_name), lower(artist_name)
             ORDER BY {order} LIMIT ?2"
        );
        let mut stmt = db.prepare(&sql)?;
        let songs: Vec<SongSummary> = stmt
            .query_map(params![like, limit], |r| {
                Ok(SongSummary {
                    track_name: r.get(0)?,
                    artist_name: r.get(1)?,
                    album_name: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    duration: r.get::<_, Option<f64>>(3)?.unwrap_or(0.0),
                    play_count: r.get(4)?,
                    first_played: r.get(5)?,
                    last_played: r.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let total_songs: i64 = db.query_row(
            "SELECT COUNT(*) FROM (SELECT 1 FROM events WHERE track_name != '' GROUP BY lower(track_name), lower(artist_name))",
            [],
            |r| r.get(0),
        )?;
        let total_plays: i64 =
            db.query_row("SELECT COUNT(*) FROM events WHERE event_type = 'play'", [], |r| r.get(0))?;
        Ok((total_songs, total_plays, songs))
    })
}

pub fn song_events(track: &str, artist: &str) -> Result<Vec<HistoryEvent>, String> {
    with_db(|db| {
        let mut stmt = db.prepare(
            "SELECT id, timestamp, event_type, track_name, artist_name, album_name, duration, position FROM events
             WHERE lower(track_name) = lower(?1) AND lower(artist_name) = lower(?2) ORDER BY timestamp DESC, id DESC LIMIT 500",
        )?;
        let rows = stmt.query_map(params![track, artist], row_event)?;
        rows.collect()
    })
}

/* ── edit rules ─────────────────────────────────────────── */

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct EditRule {
    pub id: i64,
    pub artist_match: String,
    pub track_match: String,
    pub album_match: String,
    pub artist_to: String,
    pub track_to: String,
    pub album_to: String,
}

impl EditRule {
    fn is_no_op(&self) -> bool {
        self.artist_to.is_empty() && self.track_to.is_empty() && self.album_to.is_empty()
    }

    fn matches(&self, track: &Track) -> bool {
        let eq = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
        eq(&self.artist_match, &track.artist)
            && (self.track_match.is_empty() || eq(&self.track_match, &track.title))
            && (self.album_match.is_empty() || eq(&self.album_match, &track.album))
    }
}

pub fn rules() -> Result<Vec<EditRule>, String> {
    with_db(|db| {
        let mut stmt = db.prepare(
            "SELECT id, artist_match, track_match, album_match, artist_to, track_to, album_to FROM edit_history ORDER BY id ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(EditRule {
                id: r.get(0)?,
                artist_match: r.get(1)?,
                track_match: r.get(2)?,
                album_match: r.get(3)?,
                artist_to: r.get(4)?,
                track_to: r.get(5)?,
                album_to: r.get(6)?,
            })
        })?;
        rows.collect()
    })
}

/// Adds a rule, replacing any rule with the same match fields. A rule that
/// changes nothing only removes the old one.
pub fn add_rule(rule: EditRule) -> Result<(), String> {
    let r = EditRule {
        id: 0,
        artist_match: rule.artist_match.trim().into(),
        track_match: rule.track_match.trim().into(),
        album_match: rule.album_match.trim().into(),
        artist_to: rule.artist_to.trim().into(),
        track_to: rule.track_to.trim().into(),
        album_to: rule.album_to.trim().into(),
    };
    if r.artist_match.is_empty() {
        return Err("Artist is required".into());
    }
    with_db(|db| {
        db.execute(
            "DELETE FROM edit_history WHERE lower(artist_match) = lower(?1) AND lower(track_match) = lower(?2) AND lower(album_match) = lower(?3)",
            params![r.artist_match, r.track_match, r.album_match],
        )?;
        if !r.is_no_op() {
            db.execute(
                "INSERT INTO edit_history (artist_match, track_match, album_match, artist_to, track_to, album_to, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![r.artist_match, r.track_match, r.album_match, r.artist_to, r.track_to, r.album_to, now()],
            )?;
        }
        Ok(())
    })
}

pub fn delete_rule(id: i64) -> Result<(), String> {
    with_db(|db| db.execute("DELETE FROM edit_history WHERE id = ?1", [id]).map(|_| ()))
}

/// The first matching rule (oldest first) rewrites the fields it sets.
pub fn apply(track: &Track) -> Track {
    let mut edited = track.clone();
    let Ok(list) = rules() else { return edited };
    if let Some(rule) = list.iter().find(|r| r.matches(track)) {
        if !rule.artist_to.is_empty() {
            edited.artist = rule.artist_to.clone();
        }
        if !rule.track_to.is_empty() {
            edited.title = rule.track_to.clone();
        }
        if !rule.album_to.is_empty() {
            edited.album = rule.album_to.clone();
        }
    }
    edited
}

/// The macOS `edit_history.json` format: `{"artist||||track": {artist, track, album, timestamp}}`.
pub fn export_rules() -> Result<String, String> {
    let mut map = Map::new();
    for r in rules()? {
        let key = format!("{}||||{}", r.artist_match, r.track_match);
        map.insert(
            key,
            json!({
                "artist": if r.artist_to.is_empty() { &r.artist_match } else { &r.artist_to },
                "track": if r.track_to.is_empty() { &r.track_match } else { &r.track_to },
                "album": r.album_to,
                "timestamp": now().to_string(),
            }),
        );
    }
    serde_json::to_string_pretty(&Value::Object(map)).map_err(|e| e.to_string())
}

/// Returns how many rules were added. Rules already present are skipped.
pub fn import_rules(text: &str) -> Result<usize, String> {
    let value: Value = serde_json::from_str(text).map_err(|e| format!("Not a rules file: {e}"))?;
    let obj = value.as_object().ok_or("Not a rules file")?;
    let existing = rules()?;
    let mut added = 0;
    for (key, entry) in obj {
        let parts: Vec<&str> = key.split("||||").collect();
        if parts.len() != 2 || parts[0].trim().is_empty() {
            continue;
        }
        let (artist, track) = (parts[0].trim(), parts[1].trim());
        let taken = existing.iter().any(|r| {
            r.artist_match.to_lowercase() == artist.to_lowercase()
                && r.track_match.to_lowercase() == track.to_lowercase()
        });
        if taken {
            continue;
        }
        let field = |k: &str| entry.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
        let differs = |to: String, matched: &str| if to.to_lowercase() == matched.to_lowercase() { String::new() } else { to };
        let rule = EditRule {
            artist_match: artist.into(),
            track_match: track.into(),
            artist_to: differs(field("artist"), artist),
            track_to: differs(field("track"), track),
            album_to: field("album"),
            ..Default::default()
        };
        if !rule.is_no_op() {
            add_rule(rule)?;
            added += 1;
        }
    }
    Ok(added)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(title: &str, artist: &str, album: &str) -> Track {
        Track { title: title.into(), artist: artist.into(), album: album.into(), ..Default::default() }
    }

    #[test]
    fn rules_match_case_insensitively_and_first_wins() {
        with_memory_db();
        add_rule(EditRule { artist_match: "ive".into(), artist_to: "IVE".into(), ..Default::default() }).unwrap();
        add_rule(EditRule {
            artist_match: "IVE".into(),
            track_match: "Love Dive".into(),
            track_to: "LOVE DIVE".into(),
            ..Default::default()
        })
        .unwrap();
        let edited = apply(&track("love dive", "Ive", "x"));
        assert_eq!(edited.artist, "IVE");
        assert_eq!(edited.title, "love dive", "the older, broader rule wins");

        // A rule with no replacement removes the matching rule.
        add_rule(EditRule { artist_match: "IVE".into(), ..Default::default() }).unwrap();
        assert_eq!(rules().unwrap().len(), 1);

        let exported = export_rules().unwrap();
        assert!(exported.contains("IVE||||Love Dive"));

        record("play", Some(&track("A", "B", "C")));
        record("play", Some(&track("a", "b", "C")));
        let (songs, plays, list) = search_songs("", "plays", 10).unwrap();
        assert_eq!((songs, plays, list[0].play_count), (1, 2, 2));
    }
}

/// What the player windows show: the edited track, plus the raw fields the
/// Edit Track Info overlay keys its rule on.
pub fn for_display(track: &Track) -> Value {
    let mut value = serde_json::to_value(apply(track)).unwrap_or(Value::Null);
    if let Some(obj) = value.as_object_mut() {
        obj.insert(
            "raw".into(),
            json!({ "title": track.title, "artist": track.artist, "album": track.album }),
        );
    }
    value
}
