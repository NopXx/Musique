//! The fullscreen player windows, and the idle-screen mode that opens them
//! when the PC sits idle — Windows' stand-in for the macOS lock screen player,
//! since Windows doesn't let apps draw over its lock screen.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::{AppHandle, Manager, Monitor, WebviewUrl, WebviewWindowBuilder};

use crate::state::AppState;

/// Set while the windows on screen were opened by the idle timer, so input
/// closes them again the way a screen saver goes away.
static OPENED_FOR_IDLE: AtomicBool = AtomicBool::new(false);

pub fn is_open(app: &AppHandle) -> bool {
    app.webview_windows().keys().any(|label| label.starts_with("fullscreen"))
}

pub fn close_all(app: &AppHandle) {
    OPENED_FOR_IDLE.store(false, Ordering::Relaxed);
    for (label, window) in app.webview_windows() {
        if label.starts_with("fullscreen") {
            let _ = window.close();
        }
    }
}

fn open_on(app: &AppHandle, label: &str, monitor: Option<&Monitor>, focus: bool) -> Result<(), String> {
    let mut builder = WebviewWindowBuilder::new(app, label, WebviewUrl::App("index.html".into()))
        .title("Musique")
        .decorations(false)
        .resizable(false)
        .skip_taskbar(false)
        .always_on_top(true)
        .focused(focus);
    if let Some(monitor) = monitor {
        let scale = monitor.scale_factor();
        let pos = monitor.position().to_logical::<f64>(scale);
        let size = monitor.size().to_logical::<f64>(scale);
        builder = builder.position(pos.x, pos.y).inner_size(size.width, size.height);
    }
    let window = builder.fullscreen(true).build().map_err(|e| e.to_string())?;
    if focus {
        let _ = window.set_focus();
    }
    Ok(())
}

/// The monitor the mini player is on, else the primary one.
fn player_monitor(app: &AppHandle) -> Option<Monitor> {
    app.get_webview_window("main")
        .and_then(|w| w.current_monitor().ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten())
}

/// Opened by the user: one window, on the mini player's monitor.
pub fn toggle(app: &AppHandle) -> Result<(), String> {
    if is_open(app) {
        close_all(app);
        return Ok(());
    }
    open_on(app, "fullscreen", player_monitor(app).as_ref(), true)
}

/// Opened by the idle timer: the primary display, or every display.
fn open_for_idle(app: &AppHandle, all: bool) -> Result<(), String> {
    OPENED_FOR_IDLE.store(true, Ordering::Relaxed);
    if all {
        let monitors = app.available_monitors().map_err(|e| e.to_string())?;
        for (i, monitor) in monitors.iter().enumerate() {
            let label = if i == 0 { "fullscreen".to_string() } else { format!("fullscreen-{i}") };
            open_on(app, &label, Some(monitor), i == 0)?;
        }
        Ok(())
    } else {
        let primary = app.primary_monitor().ok().flatten();
        open_on(app, "fullscreen", primary.as_ref(), true)
    }
}

#[cfg(windows)]
fn idle_millis() -> u64 {
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe {
        if GetLastInputInfo(&mut info).as_bool() {
            GetTickCount().wrapping_sub(info.dwTime) as u64
        } else {
            0
        }
    }
}

#[cfg(not(windows))]
fn idle_millis() -> u64 {
    0
}

pub fn start_idle_watch(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let state = app.state::<AppState>();
            let ls = state.settings_snapshot().lockscreen;
            let playing = state.current.read().unwrap().as_ref().map(|t| t.has_track() && t.playing).unwrap_or(false);
            let idle = idle_millis();

            if OPENED_FOR_IDLE.load(Ordering::Relaxed) {
                // Back at the keyboard: put the screen away.
                if idle < 2_500 && is_open(&app) {
                    close_all(&app);
                } else if !is_open(&app) {
                    OPENED_FOR_IDLE.store(false, Ordering::Relaxed);
                }
                continue;
            }
            let threshold = ls.idle_minutes.clamp(1, 60) as u64 * 60_000;
            if ls.enabled && playing && idle >= threshold && !is_open(&app) {
                if let Err(e) = open_for_idle(&app, ls.screens == "all") {
                    eprintln!("idle screen: {e}");
                }
            }
        }
    });
}
