#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod activity;
mod apple_lyrics;
mod audio;
mod artwork;
mod debug_server;
mod fullscreen;
mod history;
mod lastfm;
mod notify;
mod popover;
mod lyrics;
mod scrobbler;
mod settings;
mod smtc;
mod startup;
mod state;
mod taskbar;
mod updater;
mod webhook;
mod webscrobbler;

use std::sync::atomic::{AtomicI32, Ordering};

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State};

use state::{AppState, ScrobbleStatus};

#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> serde_json::Value {
    serde_json::to_value(state.settings_snapshot()).unwrap_or_default()
}

#[tauri::command]
fn update_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    patch: serde_json::Value,
) -> Result<serde_json::Value, String> {
    // Launch at login lives in the registry; only keep the setting if that worked.
    if let Some(on) = patch.pointer("/general/launch_at_login").and_then(|v| v.as_bool()) {
        startup::set_enabled(on)?;
    }

    let snapshot = {
        let mut settings = state.settings.write().unwrap();
        settings.apply_patch(&patch)?;
        settings.save()?;
        settings.clone()
    };

    apply_window_settings(&app, &snapshot);
    if patch.get("debug").is_some() {
        debug_server::apply(&app);
    }
    if patch.get("language").is_some() {
        let _ = rebuild_tray_menu(&app);
    }
    let _ = app.emit("settings-changed", &snapshot);

    if patch.pointer("/ui/desktop_style").is_some() {
        let _ = app.emit("desktop-style", &snapshot.ui.desktop_style);
    }

    // Clear cached lyrics and notify mini player when lyrics settings change
    if patch.get("lyrics").is_some() {
        state.lyrics_cache.lock().unwrap().clear();
        let _ = app.emit("lyrics-refresh", snapshot.lyrics.offset_ms);
    }

    serde_json::to_value(snapshot).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_now_playing(state: State<'_, AppState>) -> Option<serde_json::Value> {
    state.current.read().unwrap().as_ref().map(history::for_display)
}

#[tauri::command]
async fn get_lyrics(
    state: State<'_, AppState>,
    artist: String,
    title: String,
    album: String,
    duration: f64,
) -> Result<lyrics::LyricsResult, String> {
    let key = format!(
        "{}|{}|{}|{}",
        artist.to_lowercase(),
        title.to_lowercase(),
        album.to_lowercase(),
        duration.round() as i64
    );

    let cached = state.lyrics_cache.lock().unwrap().get(&key).cloned();
    if let Some(hit) = cached {
        return Ok(hit);
    }

    let lyrics_cfg = state.settings_snapshot().lyrics;
    let result = lyrics::fetch_best(&state.http, &lyrics_cfg, &artist, &title, &album, duration).await;
    state.lyrics_cache.lock().unwrap().insert(key, result.clone());
    Ok(result)
}

#[tauri::command]
async fn get_artwork(
    state: State<'_, AppState>,
    title: String,
    artist: String,
    album: String,
) -> Result<artwork::ArtworkResult, String> {
    let key = format!(
        "{}|{}|{}",
        title.to_lowercase(),
        artist.to_lowercase(),
        album.to_lowercase()
    );
    if let Some(hit) = state.artwork_meta_cache.lock().unwrap().get(&key).cloned() {
        return Ok(hit);
    }

    let result = artwork::lookup(&state.http, &title, &artist, &album).await;
    let mut cache = state.artwork_meta_cache.lock().unwrap();
    if cache.len() > 120 {
        cache.clear();
    }
    cache.insert(key, result.clone());
    Ok(result)
}

#[tauri::command]
fn get_status(state: State<'_, AppState>) -> ScrobbleStatus {
    state.status.lock().unwrap().clone()
}

#[tauri::command]
fn get_sources(state: State<'_, AppState>) -> smtc::SourcesSnapshot {
    let selected = state.selected_source.read().unwrap().clone();
    smtc::list_sources(selected.as_deref())
}

#[tauri::command]
fn select_source(
    state: State<'_, AppState>,
    source_id: Option<String>,
) -> smtc::SourcesSnapshot {
    let cleaned = source_id.and_then(|s| {
        let t = s.trim().to_string();
        if t.is_empty() { None } else { Some(t) }
    });
    *state.selected_source.write().unwrap() = cleaned.clone();
    smtc::list_sources(cleaned.as_deref())
}

#[tauri::command]
fn player_action(state: State<'_, AppState>, action: String) -> Result<(), String> {
    let selected = state.selected_source.read().unwrap().clone();
    smtc::action(&action, selected.as_deref())
}

#[tauri::command]
fn seek(state: State<'_, AppState>, seconds: f64) -> Result<(), String> {
    let selected = state.selected_source.read().unwrap().clone();
    smtc::seek(seconds, selected.as_deref())
}

#[tauri::command]
fn open_settings(app: AppHandle) {
    open_settings_window(&app);
}

#[tauri::command]
fn open_external(url: String) {
    open_url(&url);
}

#[tauri::command]
fn hide_window(app: AppHandle, label: String) {
    if let Some(window) = app.get_webview_window(&label) {
        let _ = window.hide();
    }
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}

#[tauri::command]
fn set_lyrics_visible(
    state: State<'_, AppState>,
    visible: bool,
) -> Result<(), String> {
    let mut settings = state.settings.write().unwrap();
    settings.ui.show_lyrics = visible;
    settings.save()
}

#[tauri::command]
async fn lastfm_start_auth(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    let settings = state.settings_snapshot();
    if settings.lastfm.api_key.trim().is_empty() || settings.lastfm.api_secret.trim().is_empty() {
        return Err("Add your Last.fm API key and shared secret first.".into());
    }

    let token = lastfm::get_token(
        &state.http,
        &settings.lastfm.api_key,
        &settings.lastfm.api_secret,
    )
    .await?;

    {
        let mut current = state.settings.write().unwrap();
        current.lastfm.pending_token = token.clone();
        current.save()?;
    }

    let url = format!(
        "https://www.last.fm/api/auth/?api_key={}&token={}",
        settings.lastfm.api_key.trim(),
        token
    );
    open_url(&url);

    Ok(serde_json::json!({ "url": url, "token": token }))
}

#[tauri::command]
async fn lastfm_finish_auth(state: State<'_, AppState>) -> Result<serde_json::Value, String> {
    let settings = state.settings_snapshot();
    if settings.lastfm.pending_token.is_empty() {
        return Err("Start the Last.fm connection first.".into());
    }

    let (session_key, username) = lastfm::get_session(
        &state.http,
        &settings.lastfm.api_key,
        &settings.lastfm.api_secret,
        &settings.lastfm.pending_token,
    )
    .await?;

    {
        let mut current = state.settings.write().unwrap();
        current.lastfm.session_key = session_key;
        current.lastfm.username = username.clone();
        current.lastfm.enabled = true;
        current.lastfm.pending_token.clear();
        current.save()?;
    }

    Ok(serde_json::json!({ "username": username }))
}

/// Window level, taskbar button — the parts of the settings that live on the
/// mini player window itself.
fn apply_window_settings(app: &AppHandle, settings: &settings::Settings) {
    let Some(window) = app.get_webview_window("main") else { return };
    match settings.miniplayer.desktop_level.as_str() {
        "normal" => {
            let _ = window.set_always_on_bottom(false);
            let _ = window.set_always_on_top(false);
        }
        "desktop" => {
            let _ = window.set_always_on_top(false);
            let _ = window.set_always_on_bottom(true);
        }
        _ => {
            let _ = window.set_always_on_bottom(false);
            let _ = window.set_always_on_top(true);
        }
    }
    let _ = window.set_skip_taskbar(!settings.general.show_in_taskbar);
}

#[tauri::command]
fn get_app_info(app: AppHandle) -> serde_json::Value {
    serde_json::json!({
        "version": app.package_info().version.to_string(),
        "launch_at_login": startup::is_enabled(),
    })
}

#[tauri::command]
fn history_recent(state: State<'_, AppState>, limit: Option<u32>) -> Result<serde_json::Value, String> {
    let events = history::recent(limit.unwrap_or(200).clamp(1, 1000))?;
    Ok(serde_json::json!({
        "events": events,
        "total": history::total_events(),
        "pending": state.pending.lock().unwrap().len(),
    }))
}

/// Edit rules changed: tell the settings page, and re-send the playing track
/// so the player shows the new metadata.
fn refresh_now_playing(app: &AppHandle) {
    let _ = app.emit("rules-changed", ());
    let current = app.state::<AppState>().current.read().unwrap().clone();
    if let Some(track) = current.filter(|t| t.has_track()) {
        let _ = app.emit("now-playing", history::for_display(&track));
    }
}

#[tauri::command]
fn rules_list() -> Result<Vec<history::EditRule>, String> {
    history::rules()
}

#[tauri::command]
fn rules_add(app: AppHandle, rule: history::EditRule) -> Result<Vec<history::EditRule>, String> {
    history::add_rule(rule)?;
    refresh_now_playing(&app);
    history::rules()
}

#[tauri::command]
fn rules_delete(app: AppHandle, id: i64) -> Result<Vec<history::EditRule>, String> {
    history::delete_rule(id)?;
    refresh_now_playing(&app);
    history::rules()
}

/// Writes `edit_history.json` (the macOS export format) to Downloads and
/// shows it in Explorer.
#[tauri::command]
fn rules_export() -> Result<String, String> {
    let text = history::export_rules()?;
    let dir = std::env::var("USERPROFILE")
        .map(|home| std::path::PathBuf::from(home).join("Downloads"))
        .unwrap_or_else(|_| settings::data_dir());
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("edit_history.json");
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    let _ = std::process::Command::new("explorer").arg(format!("/select,{}", path.display())).spawn();
    Ok(path.display().to_string())
}

#[tauri::command]
fn rules_import(app: AppHandle, text: String) -> Result<usize, String> {
    let added = history::import_rules(&text)?;
    refresh_now_playing(&app);
    Ok(added)
}

/// The mini player's "Edit Track Info": a rule keyed on what the player
/// reports now, rewriting only the fields the user changed.
#[tauri::command]
fn edit_current_track(
    app: AppHandle,
    state: State<'_, AppState>,
    title: String,
    artist: String,
    album: String,
) -> Result<(), String> {
    let raw = state
        .current
        .read()
        .unwrap()
        .clone()
        .filter(|t| t.has_track())
        .ok_or("Nothing is playing")?;
    let (title, artist, album) = (title.trim(), artist.trim(), album.trim());
    if title.is_empty() || artist.is_empty() {
        return Err("Track and artist are required".into());
    }
    let changed = |new: &str, old: &str| if new == old.trim() { String::new() } else { new.to_string() };
    history::add_rule(history::EditRule {
        artist_match: raw.artist.clone(),
        track_match: raw.title.clone(),
        album_match: String::new(),
        artist_to: changed(artist, &raw.artist),
        track_to: changed(title, &raw.title),
        album_to: changed(album, &raw.album),
        id: 0,
    })?;
    let _ = app.emit("rules-changed", ());
    let _ = app.emit("now-playing", history::for_display(&raw));
    Ok(())
}

#[derive(serde::Serialize)]
struct WebScrobblerUrls {
    webhook_url: String,
    connect_url: String,
}

#[tauri::command]
fn web_scrobbler_urls(state: State<'_, AppState>) -> WebScrobblerUrls {
    let settings = state.settings_snapshot();
    WebScrobblerUrls {
        webhook_url: webscrobbler::webhook_url(&settings),
        connect_url: webscrobbler::connect_url(&settings),
    }
}

/// The taskbar item's click: show or hide the mini player.
#[tauri::command]
fn toggle_main_window(app: AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        if window.is_visible().unwrap_or(false) {
            let _ = window.hide();
        } else {
            show_window(&app, "main");
        }
    }
}

#[tauri::command]
fn set_taskbar_audio(active: bool) {
    audio::set_taskbar_active(active);
}

#[tauri::command]
fn test_notification(state: State<'_, AppState>) {
    let thai = state.settings_snapshot().language == "th";
    std::thread::spawn(move || notify::test(thai));
}

const DESKTOP_STYLES: [&str; 3] = ["classic", "card", "compact"];

/// Switches the mini player's design, saves it, and tells every window.
fn apply_desktop_style(app: &AppHandle, style: &str) -> Result<(), String> {
    if !DESKTOP_STYLES.contains(&style) {
        return Err(format!("Unknown player style: {style}"));
    }
    {
        let state = app.state::<AppState>();
        let mut settings = state.settings.write().unwrap();
        settings.ui.desktop_style = style.to_string();
        settings.save()?;
    }
    let _ = app.emit("desktop-style", style);
    Ok(())
}

#[tauri::command]
fn set_desktop_style(app: AppHandle, style: String) -> Result<(), String> {
    apply_desktop_style(&app, &style)
}

#[tauri::command]
fn set_fullscreen_lyrics(state: State<'_, AppState>, visible: bool) -> Result<(), String> {
    let mut settings = state.settings.write().unwrap();
    settings.ui.fullscreen_lyrics = visible;
    settings.save()
}

/// How far (physical px) the mini player was moved left to make room for a
/// wider layout, so shrinking back puts its left edge where it was.
static LEFT_GROWTH: AtomicI32 = AtomicI32::new(0);

/// Resizes the mini player to `width` × `height` (logical px). It grows to
/// the right, or to the left when the screen has no room, and stays inside
/// the work area. Returns whether it grew to the left, so the page can pin its
/// content to the right edge and keep it still on screen.
#[tauri::command]
fn resize_main(app: AppHandle, width: f64, height: f64) -> bool {
    let Some(window) = app.get_webview_window("main") else {
        return false;
    };
    let scale = window.scale_factor().unwrap_or(1.0);
    let w = (width * scale).round() as i32;
    let h = (height * scale).round() as i32;
    let (Ok(pos), Ok(Some(monitor))) = (window.outer_position(), window.current_monitor()) else {
        let _ = window.set_size(tauri::LogicalSize::new(width, height));
        return false;
    };
    let area = monitor.work_area();
    let left = area.position.x;
    let right = left + area.size.width as i32;
    let top = area.position.y;
    let bottom = top + area.size.height as i32;

    let home_x = pos.x + LEFT_GROWTH.load(Ordering::Relaxed);
    let x = if home_x + w <= right { home_x } else { (right - w).max(left) };
    let growth = (home_x - x).max(0);
    LEFT_GROWTH.store(growth, Ordering::Relaxed);
    let y = pos.y.min(bottom - h).max(top);

    if x != pos.x || y != pos.y {
        let _ = window.set_position(tauri::PhysicalPosition::new(x, y));
    }
    let _ = window.set_size(tauri::PhysicalSize::new(w.max(1) as u32, h.max(1) as u32));
    growth > 0
}

#[tauri::command]
fn set_audio_active(active: bool) {
    audio::set_active(active);
}

/// Async on purpose: building a window inside a synchronous command blocks
/// the event loop on Windows and leaves the new webview blank.
#[tauri::command]
async fn toggle_fullscreen(app: AppHandle) -> Result<(), String> {
    let result = toggle_fullscreen_window(&app);
    if let Err(error) = &result {
        eprintln!("Fullscreen player: {error}");
    }
    result
}

fn toggle_fullscreen_window(app: &AppHandle) -> Result<(), String> {
    fullscreen::toggle(app)
}

#[tauri::command]
fn lastfm_disconnect(state: State<'_, AppState>) -> Result<(), String> {
    let mut settings = state.settings.write().unwrap();
    settings.lastfm.session_key.clear();
    settings.lastfm.username.clear();
    settings.lastfm.pending_token.clear();
    settings.lastfm.enabled = false;
    settings.save()
}

fn show_window(app: &AppHandle, label: &str) {
    if let Some(window) = app.get_webview_window(label) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Opening settings drops the mini player out of "always on top" so the
/// settings window can never end up trapped underneath it.
/// The player keeps its window level; Settings rises above it while in use
/// (see the Focused handler in `main`).
fn open_settings_window(app: &AppHandle) {
    show_window(app, "settings");
    if let Some(settings) = app.get_webview_window("settings") {
        let _ = settings.set_always_on_top(true);
    }
}

/// Park the mini player against the top-right corner of the work area, the way
/// a menu bar popover sits against the menu bar on macOS.
fn place_main_window(window: &tauri::WebviewWindow) {
    let Ok(size) = window.outer_size() else {
        return;
    };
    let Ok(Some(monitor)) = window.current_monitor() else {
        return;
    };
    let area = monitor.work_area();
    let x = area.position.x + area.size.width as i32 - size.width as i32 - 20;
    let y = area.position.y + 20;
    let _ = window.set_position(tauri::PhysicalPosition::new(x, y));
}

fn open_url(url: &str) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = url;
    }
}

fn tray_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let thai = app.state::<AppState>().settings_snapshot().language == "th";
    let t = |th: &'static str, en: &'static str| if thai { th } else { en };
    let show = MenuItem::with_id(app, "show", t("แสดง Musique", "Show Musique"), true, None::<&str>)?;
    let lyrics = MenuItem::with_id(app, "lyrics", t("แสดง / ซ่อนเนื้อเพลง", "Show / hide lyrics"), true, None::<&str>)?;
    let fullscreen = MenuItem::with_id(app, "fullscreen", t("เล่นแบบเต็มจอ", "Fullscreen player"), true, None::<&str>)?;
    let style_menu = Submenu::with_items(
        app,
        t("รูปแบบ player", "Player style"),
        true,
        &[
            &MenuItem::with_id(app, "style:classic", "Classic", true, None::<&str>)?,
            &MenuItem::with_id(app, "style:card", t("การ์ดปก", "Artwork card"), true, None::<&str>)?,
            &MenuItem::with_id(app, "style:compact", t("แถบกระจก", "Glass bar"), true, None::<&str>)?,
        ],
    )?;
    let settings = MenuItem::with_id(app, "settings", t("ตั้งค่า…", "Settings…"), true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", t("ออกจาก Musique", "Quit Musique"), true, None::<&str>)?;

    Menu::with_items(
        app,
        &[
            &show,
            &lyrics,
            &fullscreen,
            &style_menu,
            &PredefinedMenuItem::separator(app)?,
            &settings,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )
}

fn rebuild_tray_menu(app: &AppHandle) -> tauri::Result<()> {
    if let Some(tray) = app.tray_by_id("musique-tray") {
        tray.set_menu(Some(tray_menu(app)?))?;
    }
    Ok(())
}

fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let menu = tray_menu(app)?;

    let mut builder = TrayIconBuilder::with_id("musique-tray")
        .tooltip("Musique")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show_window(app, "main"),
            "lyrics" => {
                show_window(app, "main");
                let _ = app.emit("toggle-lyrics", ());
            }
            "fullscreen" => {
                let _ = toggle_fullscreen_window(app);
            }
            id if id.starts_with("style:") => {
                show_window(app, "main");
                let _ = apply_desktop_style(app, &id["style:".len()..]);
            }
            "settings" => open_settings_window(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                rect,
                ..
            } = event
            {
                // Like the macOS menu bar item: a popover above the icon.
                let app = tray.app_handle();
                let r = rect;
                let pos = r.position.to_physical::<f64>(1.0);
                let size = r.size.to_physical::<f64>(1.0);
                popover::toggle(app, (pos.x + size.width / 2.0) as i32, pos.y as i32);
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }
    builder.build(app)?;
    Ok(())
}

fn main() {
    tauri::Builder::default()
        .manage(AppState::new())
        .invoke_handler(tauri::generate_handler![
            get_settings,
            update_settings,
            get_now_playing,
            get_lyrics,
            get_artwork,
            get_status,
            get_sources,
            select_source,
            player_action,
            seek,
            open_settings,
            open_external,
            hide_window,
            quit_app,
            set_lyrics_visible,
            set_desktop_style,
            set_fullscreen_lyrics,
            resize_main,
            toggle_fullscreen,
            set_audio_active,
            get_app_info,
            history_recent,
            rules_list,
            rules_add,
            rules_delete,
            rules_export,
            rules_import,
            edit_current_track,
            test_notification,
            web_scrobbler_urls,
            toggle_main_window,
            set_taskbar_audio,
            taskbar::taskbar_resize,
            taskbar::taskbar_theme,
            taskbar::taskbar_clicked,
            updater::check_for_updates,
            updater::install_update,
            lastfm_start_auth,
            lastfm_finish_auth,
            lastfm_disconnect,
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            setup_tray(&handle)?;

            smtc::start(handle.clone());
            webscrobbler::start(handle.clone());
            scrobbler::start(handle.clone());
            audio::start(handle.clone());
            activity::start(handle.clone());
            debug_server::start(handle.clone());
            updater::start(handle.clone());
            fullscreen::start_idle_watch(handle.clone());
            taskbar::start(handle.clone());
            popover::create(&handle);

            let state = handle.state::<AppState>();
            // The registry is the truth for launch at login (the user can
            // switch it off in Task Manager).
            {
                let mut s = state.settings.write().unwrap();
                let actual = startup::is_enabled();
                if s.general.launch_at_login != actual {
                    s.general.launch_at_login = actual;
                    let _ = s.save();
                }
            }
            let settings = state.settings_snapshot();
            apply_window_settings(&handle, &settings);
            if let Some(window) = handle.get_webview_window("main") {
                place_main_window(&window);
                if std::env::args().any(|a| a == "--settings") {
                    open_settings_window(&handle);
                }
                if settings.general.start_minimized || startup::launched_hidden() {
                    let _ = window.hide();
                } else {
                    let _ = window.show();
                }
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            // The popover goes away when focus moves elsewhere, as on macOS.
            if window.label() == popover::LABEL {
                if let tauri::WindowEvent::Focused(false) = event {
                    popover::hide(window.app_handle());
                }
            }
            // Settings sits above an always-on-top player only while it's the
            // window in use, so a forgotten Settings window can't pin the
            // player underneath everything else.
            if window.label() == "settings" {
                if let tauri::WindowEvent::Focused(focused) = event {
                    let _ = window.set_always_on_top(*focused);
                }
            }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" || window.label() == "settings" {
                    api.prevent_close();
                    let _ = window.hide();
                }
                if window.label() == "settings" {
                    let _ = window.set_always_on_top(false);
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running Musique");
}
