//! High-resolution & motion artwork lookup via iTunes Search + apple-music-artwork.nopxx.site.
//! Mirrors Musique/Sources/Artwork/ArtworkService.swift on macOS.

use reqwest::Client;
use serde::{Deserialize, Serialize};

const ARTWORK_ENDPOINT: &str = "https://apple-music-artwork.nopxx.site/api/search";
const ITUNES_ENDPOINT: &str = "https://itunes.apple.com/search";

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct ArtworkResult {
    pub artwork_url: Option<String>,
    pub animation_url: Option<String>,
    pub animation_tall_url: Option<String>,
}

#[derive(Deserialize, Debug)]
struct SearchResponse {
    #[serde(default)]
    results: Vec<SearchItem>,
}

#[derive(Deserialize, Debug, Clone)]
struct SearchItem {
    track: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    artwork: Option<String>,
    #[serde(rename = "artworkHi")]
    artwork_hi: Option<String>,
    animation: Option<AnimationObject>,
}

#[derive(Deserialize, Debug, Clone)]
struct AnimationObject {
    best: Option<String>,
    #[serde(rename = "bestTall")]
    best_tall: Option<String>,
}

#[derive(Deserialize, Debug)]
struct ItunesResponse {
    #[serde(default)]
    results: Vec<ItunesItem>,
}

#[derive(Deserialize, Debug)]
struct ItunesItem {
    #[serde(rename = "trackName")]
    track_name: Option<String>,
    #[serde(rename = "artistName")]
    artist_name: Option<String>,
    #[serde(rename = "collectionName")]
    collection_name: Option<String>,
    #[serde(rename = "collectionViewUrl")]
    collection_view_url: Option<String>,
    #[serde(rename = "trackViewUrl")]
    track_view_url: Option<String>,
}

pub async fn lookup(http: &Client, title: &str, artist: &str, album: &str) -> ArtworkResult {
    let text = if title.trim().is_empty() {
        artist.trim().to_string()
    } else {
        format!("{} {}", title.trim(), artist.trim())
    };
    if text.trim().is_empty() {
        return ArtworkResult::default();
    }

    let mut results: Option<Vec<SearchItem>> = None;
    if let Some(music_url) = apple_music_url(http, title, artist, album).await {
        let fetched = query(http, &music_url, 1).await;
        if fetched.as_ref().is_some_and(|v| !v.is_empty()) {
            results = fetched;
        }
    }

    if results.as_ref().is_none_or(|v| v.is_empty()) {
        results = query(http, &text, 10).await;
    }

    let Some(items) = results else {
        return ArtworkResult::default();
    };

    let Some(pick) = pick_best(&items, title, artist, album) else {
        return ArtworkResult::default();
    };

    ArtworkResult {
        artwork_url: pick.artwork_hi.clone().or_else(|| pick.artwork.clone()),
        animation_url: pick.animation.as_ref().and_then(|a| a.best.clone()),
        animation_tall_url: pick.animation.as_ref().and_then(|a| a.best_tall.clone()),
    }
}

async fn query(http: &Client, term: &str, limit: usize) -> Option<Vec<SearchItem>> {
    let response = http
        .get(ARTWORK_ENDPOINT)
        .query(&[
            ("term", term),
            ("limit", &limit.to_string()),
            ("animation", "1"),
        ])
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    response
        .json::<SearchResponse>()
        .await
        .ok()
        .map(|r| r.results)
}

async fn apple_music_url(http: &Client, title: &str, artist: &str, album: &str) -> Option<String> {
    if title.trim().is_empty() || artist.trim().is_empty() {
        return None;
    }
    let term = format!("{} {}", title.trim(), artist.trim());
    let response = http
        .get(ITUNES_ENDPOINT)
        .query(&[
            ("term", term.as_str()),
            ("country", "th"),
            ("entity", "song"),
            ("limit", "25"),
        ])
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let parsed = response.json::<ItunesResponse>().await.ok()?;
    pick_itunes_url(&parsed.results, title, artist, album)
}

fn norm(value: &str) -> String {
    value
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

fn strip_album_suffix(value: &str) -> String {
    let lower = value.to_lowercase();
    let trimmed = lower
        .trim_end_matches(" - ep")
        .trim_end_matches(" - single")
        .trim();
    norm(trimmed)
}

fn artists_match(reported: &str, catalog: &str) -> bool {
    let r = norm(reported);
    let c = norm(catalog);
    if r.is_empty() || c.is_empty() {
        return false;
    }
    r == c || r.contains(&c) || c.contains(&r)
}

fn pick_itunes_url(
    candidates: &[ItunesItem],
    title: &str,
    artist: &str,
    album: &str,
) -> Option<String> {
    let wanted_title = norm(title);
    let wanted_album = strip_album_suffix(album);

    let matches: Vec<&ItunesItem> = candidates
        .iter()
        .filter(|item| {
            let t = norm(item.track_name.as_deref().unwrap_or(""));
            let a = item.artist_name.as_deref().unwrap_or("");
            t == wanted_title && artists_match(artist, a)
        })
        .collect();

    if matches.is_empty() {
        return None;
    }

    // 1. Exact album match (ignoring " - EP" / " - Single" suffix)
    let best = if !wanted_album.is_empty() {
        matches
            .iter()
            .find(|item| {
                strip_album_suffix(item.collection_name.as_deref().unwrap_or("")) == wanted_album
            })
            // 2. Album starts with wanted_album but isn't a member-specific "(... Ver.)"
            .or_else(|| {
                matches.iter().find(|item| {
                    let col = item.collection_name.as_deref().unwrap_or("");
                    strip_album_suffix(col).contains(&wanted_album)
                        && !col.to_lowercase().contains("ver.")
                })
            })
            .or_else(|| {
                matches.iter().find(|item| {
                    strip_album_suffix(item.collection_name.as_deref().unwrap_or(""))
                        .contains(&wanted_album)
                })
            })
    } else {
        None
    };

    let chosen = best
        .copied()
        .or_else(|| {
            matches
                .iter()
                .find(|item| {
                    !item
                        .collection_name
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains("ver.")
                })
                .copied()
        })
        .unwrap_or(matches[0]);

    chosen
        .collection_view_url
        .clone()
        .or_else(|| chosen.track_view_url.clone())
}

fn pick_best<'a>(
    results: &'a [SearchItem],
    title: &str,
    artist: &str,
    album: &str,
) -> Option<&'a SearchItem> {
    if results.is_empty() {
        return None;
    }
    let t = norm(title);
    let al = strip_album_suffix(album);

    // Prefer a match that also has animation when multiple releases exist
    if !al.is_empty() {
        if let Some(m) = results.iter().find(|item| {
            norm(item.track.as_deref().unwrap_or("")) == t
                && artists_match(artist, item.artist.as_deref().unwrap_or(""))
                && strip_album_suffix(item.album.as_deref().unwrap_or("")) == al
                && item.animation.is_some()
        }) {
            return Some(m);
        }
        if let Some(m) = results.iter().find(|item| {
            norm(item.track.as_deref().unwrap_or("")) == t
                && artists_match(artist, item.artist.as_deref().unwrap_or(""))
                && strip_album_suffix(item.album.as_deref().unwrap_or("")).contains(&al)
        }) {
            return Some(m);
        }
    }

    if let Some(m) = results.iter().find(|item| {
        norm(item.track.as_deref().unwrap_or("")) == t
            && artists_match(artist, item.artist.as_deref().unwrap_or(""))
            && item.animation.is_some()
    }) {
        return Some(m);
    }

    if let Some(m) = results.iter().find(|item| {
        norm(item.track.as_deref().unwrap_or("")) == t
            && artists_match(artist, item.artist.as_deref().unwrap_or(""))
    }) {
        return Some(m);
    }

    results.first()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_main_ep_over_member_version() {
        let items = vec![
            ItunesItem {
                track_name: Some("Storm is...".into()),
                artist_name: Some("TOMORROW X TOGETHER".into()),
                collection_name: Some("PERFECT STORM (TAEHYUN Ver.)".into()),
                collection_view_url: Some("https://music.apple.com/th/album/taehyun".into()),
                track_view_url: None,
            },
            ItunesItem {
                track_name: Some("Storm is...".into()),
                artist_name: Some("TOMORROW X TOGETHER".into()),
                collection_name: Some("PERFECT STORM - EP".into()),
                collection_view_url: Some("https://music.apple.com/th/album/main-ep".into()),
                track_view_url: None,
            },
        ];
        let url = pick_itunes_url(&items, "Storm is...", "TOMORROW X TOGETHER", "PERFECT STORM");
        assert_eq!(
            url.as_deref(),
            Some("https://music.apple.com/th/album/main-ep")
        );
    }
}

/// `lookup`, through the app-wide cache the `get_artwork` command fills.
pub async fn cached(state: &crate::state::AppState, title: &str, artist: &str, album: &str) -> ArtworkResult {
    let key = format!("{}|{}|{}", title.to_lowercase(), artist.to_lowercase(), album.to_lowercase());
    if let Some(hit) = state.artwork_meta_cache.lock().unwrap().get(&key).cloned() {
        return hit;
    }
    let result = lookup(&state.http, title, artist, album).await;
    let mut cache = state.artwork_meta_cache.lock().unwrap();
    if cache.len() > 120 {
        cache.clear();
    }
    cache.insert(key, result.clone());
    result
}
