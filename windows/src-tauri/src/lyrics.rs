//! Time-synced lyrics from LRCLIB, the same fallback the macOS app uses.
//!
//! LRCLIB returns either `lyricsfile` (a small YAML document with line and
//! word timings) or plain `syncedLyrics` (LRC). Word timing is preferred
//! because it lets the UI light up each word as it is sung.

use serde::Serialize;

#[derive(Serialize, Clone, Debug, Default)]
pub struct LyricsResult {
    pub lines: Vec<LyricLine>,
    pub provider: String,
    pub instrumental: bool,
    #[serde(default)]
    pub leading_silence: f64,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct LyricLine {
    pub time: f64,
    pub end: Option<f64>,
    pub text: String,
    pub segments: Vec<Segment>,
    #[serde(default)]
    pub background: Vec<Segment>,
    #[serde(default)]
    pub background_text: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct Segment {
    pub text: String,
    pub start: f64,
    pub end: f64,
}

pub fn is_word_timed(lines: &[LyricLine]) -> bool {
    lines.iter().any(|l| l.segments.len() > 1)
}

/// Fetches Apple Music TTML first (when configured or cached), falling back to
/// LRCLIB. Mirrors macOS `LyricsService.preferred`: word-timed beats line-timed.
pub async fn fetch_best(
    http: &reqwest::Client,
    cfg: &crate::settings::LyricsSettings,
    artist: &str,
    title: &str,
    album: &str,
    duration: f64,
) -> LyricsResult {
    let (apple, leading_silence) =
        crate::apple_lyrics::fetch(http, cfg, artist, title, album, duration).await;
    if is_word_timed(&apple) {
        return LyricsResult {
            lines: apple,
            provider: "Apple Music".into(),
            instrumental: false,
            leading_silence,
        };
    }

    let lrclib = fetch(http, artist, title, album, duration).await;
    if is_word_timed(&lrclib.lines) {
        return lrclib;
    }

    if !apple.is_empty() {
        return LyricsResult {
            lines: apple,
            provider: "Apple Music".into(),
            instrumental: false,
            leading_silence,
        };
    }

    lrclib
}

pub async fn fetch(
    http: &reqwest::Client,
    artist: &str,
    title: &str,
    album: &str,
    duration: f64,
) -> LyricsResult {
    let mut result = LyricsResult {
        provider: "LRCLIB".into(),
        ..Default::default()
    };

    let params = vec![
        ("artist_name", artist.to_string()),
        ("track_name", title.to_string()),
        ("album_name", album.to_string()),
        ("duration", (duration.round().max(0.0) as i64).to_string()),
    ];

    // The exact endpoint first: artist, track, album and duration must all
    // agree, so a hit is certainly the right release.
    if let Some(value) = get_json(http, "get", &params).await {
        if let Some(object) = value.as_object() {
            result.instrumental = object
                .get("instrumental")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            result.lines = parse_entry(&value);
            if !result.lines.is_empty() || result.instrumental {
                return result;
            }
        }
    }

    // Then search: a player's album string rarely matches LRCLIB's word for
    // word, and /get 404s on any difference, including a few seconds of length.
    let search_params = vec![
        ("artist_name", artist.to_string()),
        ("track_name", title.to_string()),
    ];
    if let Some(value) = get_json(http, "search", &search_params).await {
        if let Some(items) = value.as_array() {
            let best = items
                .iter()
                .filter(|item| {
                    item.get("lyricsfile").and_then(|v| v.as_str()).is_some()
                        || item.get("syncedLyrics").and_then(|v| v.as_str()).is_some()
                })
                .min_by(|a, b| {
                    score(a, duration)
                        .partial_cmp(&score(b, duration))
                        .unwrap_or(std::cmp::Ordering::Equal)
                });

            if let Some(best) = best {
                result.instrumental = best
                    .get("instrumental")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                result.lines = parse_entry(best);
            }
        }
    }

    result
}

async fn get_json(
    http: &reqwest::Client,
    path: &str,
    params: &[(&str, String)],
) -> Option<serde_json::Value> {
    let response = http
        .get(format!("https://lrclib.net/api/{path}"))
        .query(params)
        .send()
        .await
        .ok()?;
    if response.status() != reqwest::StatusCode::OK {
        return None;
    }
    response.json::<serde_json::Value>().await.ok()
}

/// Word timing is worth a few seconds of length: same-length entries are often
/// one master uploaded twice, one with word timings and one without.
fn score(entry: &serde_json::Value, duration: f64) -> f64 {
    let candidate = entry
        .get("duration")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let words = entry
        .get("lyricsfile")
        .and_then(|v| v.as_str())
        .map(|file| file.contains("words:"))
        .unwrap_or(false);
    (candidate - duration).abs() + if words { 0.0 } else { 3.0 }
}

fn parse_entry(value: &serde_json::Value) -> Vec<LyricLine> {
    if let Some(file) = value.get("lyricsfile").and_then(|v| v.as_str()) {
        let lines = parse_lyrics_file(file);
        if !lines.is_empty() {
            return lines;
        }
    }
    if let Some(synced) = value.get("syncedLyrics").and_then(|v| v.as_str()) {
        return parse_lrc(synced);
    }
    Vec::new()
}

#[derive(Default)]
struct Word {
    text: String,
    start: f64,
    end: Option<f64>,
}

#[derive(Default)]
struct LineBuilder {
    text: Option<String>,
    start: Option<f64>,
    end: Option<f64>,
    words: Vec<Word>,
    word_text: Option<String>,
    word_start: Option<f64>,
    word_end: Option<f64>,
}

impl LineBuilder {
    fn flush_word(&mut self) {
        match (self.word_text.take(), self.word_start.take()) {
            (Some(text), Some(start)) => self.words.push(Word {
                text,
                start,
                end: self.word_end.take(),
            }),
            _ => {
                self.word_text = None;
                self.word_start = None;
                self.word_end = None;
            }
        }
    }

    fn flush(&mut self, out: &mut Vec<LyricLine>) {
        self.flush_word();
        if let (Some(text), Some(start)) = (self.text.take(), self.start.take()) {
            let end = self.end;
            let segments = self
                .words
                .iter()
                .enumerate()
                .map(|(index, word)| {
                    // A word runs until the next one starts, the last until the
                    // line ends.
                    let stop = word
                        .end
                        .or_else(|| self.words.get(index + 1).map(|next| next.start))
                        .or(end)
                        .unwrap_or(word.start + 0.3);
                    Segment {
                        // Keep the original spacing: LRCLIB's word chunks carry
                        // their own trailing spaces, and languages such as Thai
                        // do not want one inserted between words.
                        text: word.text.clone(),
                        start: word.start,
                        end: stop.max(word.start),
                    }
                })
                .collect();

            out.push(LyricLine {
                time: start,
                end,
                text,
                segments,
                background: Vec::new(),
                background_text: String::new(),
            });
        }
        self.text = None;
        self.start = None;
        self.end = None;
        self.words.clear();
    }
}

/// Reads the `lines:` block of LRCLIB's `lyricsfile`. The shape is fixed:
///
/// ```yaml
/// lines:
/// - text: Hello
///   start_ms: 6320
///   end_ms: 9500
///   words:
///   - text: 'Hello, '
///     start_ms: 6320
/// ```
///
/// A line dash sits at indent 0, line fields at 2, word dashes at 2 and word
/// fields at 4. Anything else stops the parse, and the caller falls back to LRC.
fn parse_lyrics_file(yaml: &str) -> Vec<LyricLine> {
    let mut out = Vec::new();
    let mut builder = LineBuilder::default();
    let mut in_lines = false;

    for raw in yaml.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let trimmed = line.trim();

        if !in_lines {
            if trimmed == "lines:" {
                in_lines = true;
            }
            continue;
        }

        // Any other top-level key (`plain:`) ends the list.
        if !line.starts_with(' ') && !line.starts_with('-') {
            break;
        }

        let indent = line.chars().take_while(|c| *c == ' ').count();
        let dashed = trimmed.starts_with("- ");
        if dashed && indent == 0 {
            builder.flush(&mut out);
        }
        // Line fields sit at indent 2 (or on the line's own dash); a word's
        // dash is at 2 and its other fields at 4.
        let is_word = (dashed && indent >= 2) || indent >= 4;
        if dashed && is_word {
            builder.flush_word();
        }

        let body = if dashed { &trimmed[2..] } else { trimmed };
        let Some(colon) = body.find(':') else {
            continue;
        };
        let key = &body[..colon];
        let value = body[colon + 1..].trim();
        let milliseconds = value.parse::<f64>().ok().map(|v| v / 1000.0);

        match (is_word, key) {
            (false, "text") => builder.text = Some(scalar(value)),
            (false, "start_ms") => builder.start = milliseconds,
            (false, "end_ms") => builder.end = milliseconds,
            (true, "text") => builder.word_text = Some(scalar(value)),
            (true, "start_ms") => builder.word_start = milliseconds,
            (true, "end_ms") => builder.word_end = milliseconds,
            _ => {}
        }
    }

    builder.flush(&mut out);
    out
}

fn scalar(value: &str) -> String {
    let bytes = value.as_bytes();
    if bytes.len() >= 2 && bytes[0] == b'\'' && bytes[bytes.len() - 1] == b'\'' {
        return value[1..value.len() - 1].replace("''", "'");
    }
    if bytes.len() >= 2 && bytes[0] == b'"' && bytes[bytes.len() - 1] == b'"' {
        return value[1..value.len() - 1]
            .replace("\\\"", "\"")
            .replace("\\\\", "\\");
    }
    value.to_string()
}

/// `[mm:ss.xx] text`, one entry per timestamp. A line can carry several
/// timestamps when the same words repeat (a chorus), and metadata tags
/// (`[ar:…]`, `[length:…]`) share the bracket syntax — those parse to no
/// timestamp and drop out on their own.
pub fn parse_lrc(text: &str) -> Vec<LyricLine> {
    let mut out = Vec::new();

    for raw in text.split('\n') {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        let mut rest = raw;
        let mut stamps = Vec::new();

        while rest.starts_with('[') {
            let Some(close) = rest.find(']') else {
                break;
            };
            if let Some(seconds) = lrc_seconds(&rest[1..close]) {
                stamps.push(seconds);
            }
            rest = &rest[close + 1..];
        }

        if stamps.is_empty() {
            continue;
        }
        let line = rest.trim().to_string();
        for time in stamps {
            out.push(LyricLine {
                time,
                end: None,
                text: line.clone(),
                segments: Vec::new(),
                background: Vec::new(),
                background_text: String::new(),
            });
        }
    }

    out.sort_by(|a, b| a.time.partial_cmp(&b.time).unwrap_or(std::cmp::Ordering::Equal));
    out
}

fn lrc_seconds(body: &str) -> Option<f64> {
    let mut parts = body.split(':');
    let minutes: f64 = parts.next()?.trim().parse().ok()?;
    let seconds: f64 = parts.next()?.trim().parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(minutes * 60.0 + seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lrc_parses_timestamps_and_tags() {
        let text = "[ar:Adele]\n[00:01.50]Hello\n[00:05.00][00:10.00]Chorus\n";
        let lines = parse_lrc(text);
        assert_eq!(lines.len(), 3);
        assert!((lines[0].time - 1.5).abs() < 1e-9);
        assert_eq!(lines[0].text, "Hello");
        assert!((lines[1].time - 5.0).abs() < 1e-9);
        assert!((lines[2].time - 10.0).abs() < 1e-9);
    }

    #[test]
    fn lyrics_file_reads_lines_and_words() {
        let yaml = "version: '1.0'\nlines:\n- text: Hello, it's me\n  start_ms: 6320\n  end_ms: 9500\n  words:\n  - text: 'Hello, '\n    start_ms: 6320\n  - text: 'it''s '\n    start_ms: 9000\n  - text: me\n    start_ms: 9340\n- text: Next\n  start_ms: 10000\n";
        let lines = parse_lyrics_file(yaml);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "Hello, it's me");
        assert!((lines[0].time - 6.32).abs() < 1e-9);
        assert_eq!(lines[0].segments.len(), 3);
        assert_eq!(lines[0].segments[1].text.trim(), "it's");
        assert!((lines[0].segments[2].end - 9.5).abs() < 1e-9);
        assert!((lines[1].time - 10.0).abs() < 1e-9);
    }

    #[test]
    fn lyrics_file_stops_at_plain_block() {
        let yaml = "lines:\n- text: One\n  start_ms: 1000\nplain:\n  - not a line\n";
        let lines = parse_lyrics_file(yaml);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "One");
    }
}
