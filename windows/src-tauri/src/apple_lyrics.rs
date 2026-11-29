//! Apple Music TTML syllable-synced lyrics client & parser.
//! Ported from Musique/Sources/Lyrics/LyricsService.swift and BackgroundVocals.swift.

use base64::Engine as _;
use reqwest::Client;
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::lyrics::{LyricLine, Segment};
use crate::settings::{data_dir, LyricsSettings};

const BROWSER_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Clone)]
struct CachedToken {
    token: String,
    expiry_unix: i64,
}

static TOKEN_CACHE: OnceLock<Mutex<Option<CachedToken>>> = OnceLock::new();

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub async fn fetch(
    http: &Client,
    cfg: &LyricsSettings,
    artist: &str,
    title: &str,
    album: &str,
    duration: f64,
) -> (Vec<LyricLine>, f64) {
    if title.trim().is_empty() || artist.trim().is_empty() {
        return (Vec::new(), 0.0);
    }

    let cache_file = ttml_cache_key(artist, title, album, duration);
    if let Some(cached_ttml) = load_ttml_cache(&cache_file) {
        let lines = parse_ttml(&cached_ttml);
        if !lines.is_empty() {
            return (lines, parse_leading_silence(&cached_ttml));
        }
    }

    let user_token = cfg.apple_music_token.trim();
    if user_token.is_empty() {
        return (Vec::new(), 0.0);
    }

    let storefront = if cfg.storefront.trim().is_empty() {
        "th"
    } else {
        cfg.storefront.trim()
    };

    let Some(dev_token) = web_playback_token(http, storefront).await else {
        return (Vec::new(), 0.0);
    };

    let mut song_id =
        catalog_song_id(http, &dev_token, storefront, artist, title, album, duration).await;
    if song_id.is_none() {
        song_id = itunes_song_id(http, storefront, artist, title, album, duration).await;
    }
    let Some(song_id) = song_id else {
        return (Vec::new(), 0.0);
    };

    let ttml = match fetch_syllable_ttml(http, &song_id, storefront, &dev_token, user_token).await {
        Some(raw) => raw,
        None => match fetch_line_ttml(http, &song_id, storefront, &dev_token, user_token).await {
            Some(raw) => raw,
            None => return (Vec::new(), 0.0),
        },
    };

    let parsed = parse_ttml(&ttml);
    let leading_silence = parse_leading_silence(&ttml);
    if !parsed.is_empty() {
        save_ttml_cache(&cache_file, &ttml);
    }
    (parsed, leading_silence)
}

async fn web_playback_token(http: &Client, storefront: &str) -> Option<String> {
    let cache = TOKEN_CACHE.get_or_init(|| Mutex::new(None));
    {
        let guard = cache.lock().unwrap();
        if let Some(entry) = guard.as_ref() {
            if entry.expiry_unix > now_unix() + 60 {
                return Some(entry.token.clone());
            }
        }
    }

    let page_url = format!("https://music.apple.com/{storefront}/new");
    let html = http
        .get(&page_url)
        .header("User-Agent", BROWSER_UA)
        .send()
        .await
        .ok()?
        .text()
        .await
        .ok()?;

    let script_path = find_index_script_path(&html)?;
    let script_url = format!("https://music.apple.com{script_path}");
    let script = http
        .get(&script_url)
        .header("User-Agent", BROWSER_UA)
        .send()
        .await
        .ok()?
        .text()
        .await
        .ok()?;

    let (token, exp) = find_amp_webplay_jwt(&script, now_unix())?;
    *cache.lock().unwrap() = Some(CachedToken {
        token: token.clone(),
        expiry_unix: exp,
    });
    Some(token)
}

fn find_index_script_path(html: &str) -> Option<String> {
    let needle = "/assets/index~";
    let start = html.find(needle)?;
    let rest = &html[start..];
    let end = rest.find(".js")?;
    let candidate = &rest[..end + 3];
    if candidate.len() > needle.len() + 3 && candidate.len() < 120 {
        Some(candidate.to_string())
    } else {
        None
    }
}

fn find_amp_webplay_jwt(script: &str, now: i64) -> Option<(String, i64)> {
    let bytes = script.as_bytes();
    let mut i = 0;
    while i + 3 < bytes.len() {
        if &bytes[i..i + 3] == b"eyJ" {
            let start = i;
            let mut end = i + 3;
            while end < bytes.len() {
                let b = bytes[end];
                if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.' {
                    end += 1;
                } else {
                    break;
                }
            }
            let candidate = &script[start..end];
            if let Some((iss, exp)) = jwt_claims(candidate) {
                if iss == "AMPWebPlay" && exp > now {
                    return Some((candidate.to_string(), exp));
                }
            }
            i = end;
        } else {
            i += 1;
        }
    }
    None
}

fn jwt_claims(jwt: &str) -> Option<(String, i64)> {
    let mut parts = jwt.split('.');
    let header = parts.next()?;
    let payload = parts.next()?;
    let sig = parts.next()?;
    if parts.next().is_some() || header.len() < 10 || payload.len() < 10 || sig.len() < 10 {
        return None;
    }
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .ok()?;
    let json: Value = serde_json::from_slice(&decoded).ok()?;
    let iss = json.get("iss")?.as_str()?.to_string();
    let exp = json.get("exp")?.as_i64()?;
    Some((iss, exp))
}

async fn catalog_song_id(
    http: &Client,
    token: &str,
    storefront: &str,
    artist: &str,
    title: &str,
    album: &str,
    duration: f64,
) -> Option<String> {
    let url = format!("https://amp-api.music.apple.com/v1/catalog/{storefront}/search");
    let term = format!("{title} {artist}");
    let resp = http
        .get(&url)
        .query(&[
            ("term", term.as_str()),
            ("types", "songs"),
            ("limit", "10"),
        ])
        .header("Authorization", format!("Bearer {token}"))
        .header("Origin", "https://music.apple.com")
        .header("Referer", "https://music.apple.com/")
        .header("User-Agent", BROWSER_UA)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let root: Value = resp.json().await.ok()?;
    let candidates = root
        .get("results")?
        .get("songs")?
        .get("data")?
        .as_array()?;

    let wanted_title = normalized(title);
    let wanted_album = normalized(album);

    candidates
        .iter()
        .filter_map(|item| {
            let id = item.get("id")?.as_str()?;
            let attrs = item.get("attributes")?;
            if attrs.get("hasLyrics").and_then(|v| v.as_bool()) != Some(true) {
                return None;
            }
            let cand_title = normalized(attrs.get("name").and_then(|v| v.as_str()).unwrap_or(""));
            let cand_artist = attrs
                .get("artistName")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if cand_title != wanted_title || !artists_match(artist, cand_artist) {
                return None;
            }
            let cand_album =
                normalized(attrs.get("albumName").and_then(|v| v.as_str()).unwrap_or(""));
            let mut score: i64 = if !wanted_album.is_empty() && cand_album == wanted_album {
                1_000
            } else {
                0
            };
            if let Some(ms) = attrs.get("durationInMillis").and_then(|v| v.as_f64()) {
                score -= (ms / 1000.0 - duration).abs().round() as i64;
            }
            Some((id.to_string(), score))
        })
        .max_by_key(|(_, score)| *score)
        .map(|(id, _)| id)
}

async fn itunes_song_id(
    http: &Client,
    storefront: &str,
    artist: &str,
    title: &str,
    album: &str,
    duration: f64,
) -> Option<String> {
    let term = format!("{title} {artist}");
    let resp = http
        .get("https://itunes.apple.com/search")
        .query(&[
            ("term", term.as_str()),
            ("country", storefront),
            ("entity", "song"),
            ("limit", "25"),
        ])
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let root: Value = resp.json().await.ok()?;
    let candidates = root.get("results")?.as_array()?;

    let wanted_title = normalized(title);
    let wanted_album = normalized(album);

    candidates
        .iter()
        .filter_map(|item| {
            let id = item.get("trackId")?.as_i64()?;
            let cand_title =
                normalized(item.get("trackName").and_then(|v| v.as_str()).unwrap_or(""));
            let cand_artist = item
                .get("artistName")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if cand_title != wanted_title || !artists_match(artist, cand_artist) {
                return None;
            }
            let cand_album = normalized(
                item.get("collectionName")
                    .and_then(|v| v.as_str())
                    .unwrap_or(""),
            );
            let mut score: i64 = if !wanted_album.is_empty() && cand_album == wanted_album {
                1_000
            } else {
                0
            };
            if let Some(ms) = item.get("trackTimeMillis").and_then(|v| v.as_f64()) {
                score -= (ms / 1000.0 - duration).abs().round() as i64;
            }
            Some((id.to_string(), score))
        })
        .max_by_key(|(_, score)| *score)
        .map(|(id, _)| id)
}

async fn fetch_syllable_ttml(
    http: &Client,
    song_id: &str,
    storefront: &str,
    dev_token: &str,
    user_token: &str,
) -> Option<String> {
    let base = format!("https://amp-api.music.apple.com/v1/catalog/{storefront}/songs");
    let attempts: Vec<(String, Vec<(&str, &str)>)> = vec![
        (
            base.clone(),
            vec![
                ("filter[equivalents]", song_id),
                ("l[lyrics]", "en-TH,th-TH"),
                ("l[script]", "en-Latn,th-Thai"),
                ("extend[syllable-lyrics]", "ttmlLocalizations"),
                ("include", "syllable-lyrics"),
            ],
        ),
        (
            format!("{base}/{song_id}/syllable-lyrics"),
            vec![
                ("l[lyrics]", "en-TH,th-TH"),
                ("l[script]", "en-Latn,th-Thai"),
                ("extend", "ttmlLocalizations"),
            ],
        ),
    ];

    for (url, query) in attempts {
        let Ok(resp) = http
            .get(&url)
            .query(&query)
            .header("Authorization", format!("Bearer {dev_token}"))
            .header("media-user-token", user_token)
            .header("Origin", "https://music.apple.com")
            .header("Referer", "https://music.apple.com/")
            .header("User-Agent", BROWSER_UA)
            .send()
            .await
        else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        if let Ok(json) = resp.json::<Value>().await {
            if let Some(ttml) = first_ttml(&json) {
                return Some(ttml);
            }
        }
    }
    None
}

async fn fetch_line_ttml(
    http: &Client,
    song_id: &str,
    storefront: &str,
    dev_token: &str,
    user_token: &str,
) -> Option<String> {
    let url = format!("https://amp-api.music.apple.com/v1/catalog/{storefront}/songs/{song_id}/lyrics");
    let resp = http
        .get(&url)
        .header("Authorization", format!("Bearer {dev_token}"))
        .header("media-user-token", user_token)
        .header("Origin", "https://music.apple.com")
        .header("Referer", "https://music.apple.com/")
        .header("User-Agent", BROWSER_UA)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let json: Value = resp.json().await.ok()?;
    first_ttml(&json)
}

fn first_ttml(node: &Value) -> Option<String> {
    match node {
        Value::Object(map) => {
            for key in ["ttmlLocalizations", "ttml"] {
                if let Some(s) = map.get(key).and_then(|v| v.as_str()) {
                    if s.contains("<tt") {
                        return Some(s.to_string());
                    }
                }
            }
            for value in map.values() {
                if let Some(s) = first_ttml(value) {
                    return Some(s);
                }
            }
            None
        }
        Value::Array(items) => {
            for item in items {
                if let Some(s) = first_ttml(item) {
                    return Some(s);
                }
            }
            None
        }
        _ => None,
    }
}

/* ── Artist / metadata matching ──────────────────────────── */

fn normalized(value: &str) -> String {
    value
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

pub fn artists_match(reported: &str, catalog: &str) -> bool {
    let a = artist_credits(reported);
    let b = artist_credits(catalog);
    !a.is_empty() && !b.is_empty() && a.iter().any(|credit| b.contains(credit))
}

fn artist_credits(value: &str) -> HashSet<String> {
    let lower = value.to_lowercase();
    let replaced = lower
        .replace(" featuring ", "|")
        .replace(" feat. ", "|")
        .replace(" feat ", "|")
        .replace(" with ", "|")
        .replace(" x ", "|")
        .replace(['&', ',', '/', ';', '×'], "|");
    replaced
        .split('|')
        .map(normalized)
        .filter(|s| !s.is_empty())
        .collect()
}

/* ── Disk cache (FNV-1a, matching macOS TTMLCacheKey) ────── */

fn ttml_cache_dir() -> PathBuf {
    data_dir().join("TTML")
}

fn ttml_cache_key(artist: &str, title: &str, album: &str, duration: f64) -> String {
    let identity = format!(
        "{}|{}|{}|{}",
        artist.to_lowercase(),
        title.to_lowercase(),
        album.to_lowercase(),
        duration.round() as i64
    );
    let raw_slug = format!("{artist}-{title}").to_lowercase();
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in raw_slug.chars() {
        if ch.is_alphanumeric() {
            slug.push(ch);
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
    }
    let slug = slug.trim_matches('-');
    let slug_prefix: String = slug.chars().take(80).collect();

    let mut hash: u64 = 14_695_981_039_346_656_037;
    for b in identity.as_bytes() {
        hash = (hash ^ u64::from(*b)).wrapping_mul(1_099_511_628_211);
    }
    format!("{slug_prefix}-{hash:x}.ttml")
}

fn load_ttml_cache(file_name: &str) -> Option<String> {
    let path = ttml_cache_dir().join(file_name);
    let text = fs::read_to_string(path).ok()?;
    if text.trim().is_empty() {
        None
    } else {
        Some(text)
    }
}

fn save_ttml_cache(file_name: &str, ttml: &str) {
    let dir = ttml_cache_dir();
    if fs::create_dir_all(&dir).is_ok() {
        let _ = fs::write(dir.join(file_name), ttml);
    }
}

/* ── TTML XML Parser (syllables + x-bg backing vocals) ───── */

pub fn parse_leading_silence(ttml: &str) -> f64 {
    extract_attr(ttml, "leadingSilence")
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0 && *v <= 10.0)
        .unwrap_or(0.0)
}

pub fn parse_ttml(ttml: &str) -> Vec<LyricLine> {
    let mut out = Vec::new();
    let mut cursor = 0;

    while let Some(rel_start) = ttml[cursor..].find("<p") {
        let tag_start = cursor + rel_start;
        let after_p = tag_start + 2;
        if after_p >= ttml.len() {
            break;
        }
        let next_ch = ttml.as_bytes()[after_p];
        if next_ch != b' ' && next_ch != b'>' && next_ch != b'\n' && next_ch != b'\r' && next_ch != b'\t' {
            cursor = after_p;
            continue;
        }

        let Some(rel_tag_end) = ttml[tag_start..].find('>') else {
            break;
        };
        let open_tag = &ttml[tag_start..tag_start + rel_tag_end + 1];
        let body_start = tag_start + rel_tag_end + 1;
        if open_tag.ends_with("/>") {
            cursor = body_start;
            continue;
        }

        let Some(rel_close) = ttml[body_start..].find("</p>") else {
            break;
        };
        let body = &ttml[body_start..body_start + rel_close];
        cursor = body_start + rel_close + 4;

        let p_begin = extract_attr(open_tag, "begin").and_then(parse_ttml_time);
        let p_end = extract_attr(open_tag, "end").and_then(parse_ttml_time);

        if let Some(line) = parse_p_body(body, p_begin, p_end) {
            out.push(line);
        }
    }

    out.sort_by(|a, b| a.time.partial_cmp(&b.time).unwrap_or(std::cmp::Ordering::Equal));
    out
}

fn parse_p_body(body: &str, p_begin: Option<f64>, p_end: Option<f64>) -> Option<LyricLine> {
    let mut main_segments: Vec<Segment> = Vec::new();
    let mut bg_segments: Vec<Segment> = Vec::new();
    let mut main_text = String::new();
    let mut bg_text = String::new();

    // Stack of open <span> frames: (is_bg, Option<(start, end)>, accumulated_text)
    struct SpanFrame {
        is_bg: bool,
        timing: Option<(f64, f64)>,
        text: String,
    }

    let mut stack: Vec<SpanFrame> = Vec::new();
    let mut i = 0;
    let bytes = body.as_bytes();

    while i < bytes.len() {
        if bytes[i] == b'<' {
            let Some(rel_end) = body[i..].find('>') else {
                break;
            };
            let tag = &body[i..i + rel_end + 1];
            i += rel_end + 1;

            if tag.starts_with("<span") && !tag.ends_with("/>") {
                let role_bg = extract_attr(tag, "ttm:role")
                    .map(|r| r == "x-bg")
                    .unwrap_or(false);
                let inherited_bg = stack.last().map(|f| f.is_bg).unwrap_or(false);
                let begin = extract_attr(tag, "begin").and_then(parse_ttml_time);
                let end = extract_attr(tag, "end").and_then(parse_ttml_time);
                let timing = match (begin, end) {
                    (Some(s), Some(e)) => Some((s, e.max(s))),
                    _ => None,
                };
                stack.push(SpanFrame {
                    is_bg: role_bg || inherited_bg,
                    timing,
                    text: String::new(),
                });
            } else if tag.starts_with("</span") {
                if let Some(frame) = stack.pop() {
                    if let Some((start, end)) = frame.timing {
                        if !frame.text.is_empty() {
                            let seg = Segment {
                                text: frame.text.clone(),
                                start,
                                end,
                            };
                            if frame.is_bg {
                                bg_segments.push(seg);
                                bg_text.push_str(&frame.text);
                            } else {
                                main_segments.push(seg);
                                main_text.push_str(&frame.text);
                            }
                        }
                    } else if !frame.text.is_empty() {
                        if frame.is_bg {
                            bg_text.push_str(&frame.text);
                        } else {
                            main_text.push_str(&frame.text);
                        }
                    }
                }
            }
        } else {
            let next_tag = body[i..].find('<').map(|o| i + o).unwrap_or(bytes.len());
            let raw_text = &body[i..next_tag];
            i = next_tag;
            let unescaped = unescape_xml(raw_text);
            if unescaped.is_empty() {
                continue;
            }
            if let Some(top) = stack.last_mut() {
                if top.timing.is_some() {
                    top.text.push_str(&unescaped);
                } else if unescaped.chars().all(|c| c.is_whitespace()) {
                    // Whitespace between timed spans inside a wrapper (e.g. x-bg)
                    if top.is_bg {
                        if let Some(last) = bg_segments.last_mut() {
                            if !last.text.ends_with(' ') {
                                last.text.push(' ');
                            }
                        }
                        if !bg_text.is_empty() && !bg_text.ends_with(' ') {
                            bg_text.push(' ');
                        }
                    } else {
                        if let Some(last) = main_segments.last_mut() {
                            if !last.text.ends_with(' ') {
                                last.text.push(' ');
                            }
                        }
                        if !main_text.is_empty() && !main_text.ends_with(' ') {
                            main_text.push(' ');
                        }
                    }
                } else {
                    top.text.push_str(&unescaped);
                }
            } else {
                // Direct text inside <p> (either whitespace between spans, or plain line-timed text)
                if unescaped.chars().all(|c| c.is_whitespace()) {
                    if let Some(last) = main_segments.last_mut() {
                        if !last.text.ends_with(' ') {
                            last.text.push(' ');
                        }
                    }
                    if !main_text.is_empty() && !main_text.ends_with(' ') {
                        main_text.push(' ');
                    }
                } else {
                    main_text.push_str(&unescaped);
                }
            }
        }
    }

    // If the whole line was x-bg with no main vocals, promote it to main so it's not lost.
    if main_segments.is_empty() && main_text.trim().is_empty() && !bg_segments.is_empty() {
        main_segments = bg_segments;
        main_text = bg_text;
        bg_segments = Vec::new();
        bg_text = String::new();
    }

    // Strip outer parentheses from backing vocals row (matching BackgroundVocals.swift)
    let mut bg_text = bg_text.trim().to_string();
    if bg_text.starts_with('(') && bg_text.ends_with(')') && bg_text.len() >= 2 {
        bg_text = bg_text[1..bg_text.len() - 1].trim().to_string();
        if let Some(first) = bg_segments.first_mut() {
            if let Some(stripped) = first.text.strip_prefix('(') {
                first.text = stripped.to_string();
            }
        }
        if let Some(last) = bg_segments.last_mut() {
            let trimmed_end = last.text.trim_end();
            if let Some(stripped) = trimmed_end.strip_suffix(')') {
                last.text = stripped.to_string();
            }
        }
    }

    // Trim trailing space on final segments
    if let Some(last) = main_segments.last_mut() {
        last.text = last.text.trim_end().to_string();
    }
    if let Some(last) = bg_segments.last_mut() {
        last.text = last.text.trim_end().to_string();
    }

    let clean_main = main_text.trim().to_string();
    if clean_main.is_empty() && main_segments.is_empty() {
        return None;
    }

    let start = main_segments
        .first()
        .map(|s| s.start)
        .or(p_begin)?;
    let end = main_segments
        .last()
        .map(|s| s.end)
        .or(p_end);

    Some(LyricLine {
        time: start,
        end,
        text: clean_main,
        segments: main_segments,
        background: bg_segments,
        background_text: bg_text,
    })
}

fn extract_attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let pattern = format!("{name}=\"");
    let start = tag.find(&pattern)? + pattern.len();
    let end = tag[start..].find('"')?;
    Some(&tag[start..start + end])
}

fn parse_ttml_time(raw: &str) -> Option<f64> {
    let s = raw.trim();
    if let Some(ms) = s.strip_suffix("ms") {
        return ms.parse::<f64>().ok().map(|v| v / 1000.0);
    }
    let s = s.strip_suffix('s').unwrap_or(s);
    let mut total = 0.0;
    for part in s.split(':') {
        let v: f64 = part.trim().parse().ok()?;
        total = total * 60.0 + v;
    }
    Some(total)
}

fn unescape_xml(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        if let Some(semi) = rest.find(';') {
            let entity = &rest[1..semi];
            match entity {
                "amp" => out.push('&'),
                "lt" => out.push('<'),
                "gt" => out.push('>'),
                "quot" => out.push('"'),
                "apos" => out.push('\''),
                num if num.starts_with("#x") || num.starts_with("#X") => {
                    if let Some(ch) = u32::from_str_radix(&num[2..], 16).ok().and_then(char::from_u32)
                    {
                        out.push(ch);
                    }
                }
                num if num.starts_with('#') => {
                    if let Some(ch) = num[1..].parse::<u32>().ok().and_then(char::from_u32) {
                        out.push(ch);
                    }
                }
                _ => {
                    out.push('&');
                    out.push_str(entity);
                    out.push(';');
                }
            }
            rest = &rest[semi + 1..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_syllable_ttml_and_backing_vocals() {
        let ttml = r#"
        <tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata">
          <body><div>
            <p begin="00:10.000" end="00:14.500">
              <span begin="00:10.000" end="00:11.200">For</span><span begin="00:11.200" end="00:12.800">ever</span>
              <span ttm:role="x-bg"><span begin="00:12.500" end="00:13.400">(Live </span><span begin="00:13.400" end="00:14.500">forever)</span></span>
            </p>
            <p begin="1:10.500" end="1:13.000">Plain line &amp; more</p>
          </div></body>
        </tt>
        "#;

        let lines = parse_ttml(ttml);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "Forever");
        assert_eq!(lines[0].segments.len(), 2);
        assert!((lines[0].segments[0].start - 10.0).abs() < 0.001);
        assert_eq!(lines[0].background_text, "Live forever");
        assert_eq!(lines[0].background.len(), 2);
        assert_eq!(lines[0].background[0].text, "Live ");
        assert_eq!(lines[0].background[1].text, "forever");

        assert_eq!(lines[1].text, "Plain line & more");
        assert!((lines[1].time - 70.5).abs() < 0.001);
        assert!(lines[1].segments.is_empty());
    }

    #[test]
    fn artist_credit_matching_handles_collaborations() {
        assert!(artists_match("IVE", "IVE & David Guetta"));
        assert!(artists_match("Saweetie, IVE", "IVE & Saweetie"));
        assert!(!artists_match("IVE", "ILLIT"));
    }
}
