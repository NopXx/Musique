//! Windows toast notifications for "now playing" and "scrobbled".

use std::path::PathBuf;

use base64::Engine;
use tauri_winrt_notification::{Sound, Toast};

use crate::settings::data_dir;
use crate::state::Track;

/// An unpackaged debug build has no registered app id, so its toasts would be
/// dropped; borrow PowerShell's there. The installer registers ours.
fn app_id() -> &'static str {
    let dev = std::env::current_exe()
        .map(|p| {
            let p = p.to_string_lossy().to_lowercase();
            p.contains("\\target\\debug\\") || p.contains("\\target\\release\\")
        })
        .unwrap_or(true);
    if dev { Toast::POWERSHELL_APP_ID } else { "com.nopxx.musique" }
}

/// The SMTC thumbnail is already a data URL; write it out for the toast.
fn artwork_file(track: &Track) -> Option<PathBuf> {
    let data = track.artwork.as_deref()?;
    let (head, body) = data.split_once(',')?;
    let ext = if head.contains("png") { "png" } else { "jpg" };
    let bytes = base64::engine::general_purpose::STANDARD.decode(body).ok()?;
    let dir = data_dir().join("NotificationArtwork");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("cover.{ext}"));
    std::fs::write(&path, bytes).ok()?;
    Some(path)
}

fn show(title: &str, line1: &str, line2: &str, track: &Track) {
    let mut toast = Toast::new(app_id()).title(title).sound(None::<Sound>);
    if !line1.is_empty() {
        toast = toast.text1(line1);
    }
    if !line2.is_empty() {
        toast = toast.text2(line2);
    }
    let image = artwork_file(track);
    if let Some(path) = image.as_ref() {
        toast = toast.icon(path, tauri_winrt_notification::IconCrop::Square, "");
    }
    if let Err(e) = toast.show() {
        eprintln!("notification: {e:?}");
    }
}

/// `track` is the edited snapshot.
pub fn now_playing(track: &Track) {
    show(&track.title, &track.artist, &track.album, track);
}

pub fn scrobbled(track: &Track, thai: bool) {
    let title = if thai { "Scrobble ไปที่ Last.fm แล้ว" } else { "Scrobbled to Last.fm" };
    show(title, &track.title, &track.artist, track);
}

pub fn test(thai: bool) {
    let track = Track::default();
    if thai {
        show("Musique", "การแจ้งเตือนทำงานแล้ว", "", &track);
    } else {
        show("Musique", "Notifications are working", "", &track);
    }
}
