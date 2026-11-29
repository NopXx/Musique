//! The macOS menu bar popover on Windows: the classic mini player popping up
//! above the taskbar item (or the tray icon) that was clicked, and going away
//! when focus moves elsewhere. Separate from the desktop player window.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "popover";
const WIDTH: f64 = 320.0;
const HEIGHT: f64 = 505.0;

/// When focus loss last hid it. The click that takes focus away from the
/// popover is often the very click on its own anchor; that click must not
/// open it straight back up.
static HIDDEN_AT: Mutex<Option<Instant>> = Mutex::new(None);

/// Built hidden at startup: creating a webview window later, from inside an
/// event handler, can stall the event loop on Windows.
pub fn create(app: &AppHandle) {
    let built = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("index.html".into()))
        .title("Musique")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .visible(false)
        .inner_size(WIDTH, HEIGHT)
        .build();
    if let Err(e) = built {
        eprintln!("popover: {e}");
    }
}

pub fn hide(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        if window.is_visible().unwrap_or(false) {
            let _ = window.hide();
            *HIDDEN_AT.lock().unwrap() = Some(Instant::now());
        }
    }
}

/// `center_x` and `anchor_top` are physical screen pixels: the middle of the
/// clicked item and the top edge it sits on (the taskbar's top).
pub fn toggle(app: &AppHandle, center_x: i32, anchor_top: i32) {
    let Some(window) = app.get_webview_window(LABEL) else { return };
    if window.is_visible().unwrap_or(false) {
        hide(app);
        return;
    }
    if HIDDEN_AT.lock().unwrap().map(|t| t.elapsed() < Duration::from_millis(350)).unwrap_or(false) {
        return;
    }

    let monitor = app
        .monitor_from_point(center_x as f64, (anchor_top - 1) as f64)
        .ok()
        .flatten()
        .or_else(|| app.primary_monitor().ok().flatten());
    let scale = monitor.as_ref().map(|m| m.scale_factor()).unwrap_or(1.0);
    let w = (WIDTH * scale).round() as i32;
    let h = (HEIGHT * scale).round() as i32;
    let gap = (10.0 * scale).round() as i32;

    let (mut x, mut y) = (center_x - w / 2, anchor_top - h - gap);
    if let Some(m) = monitor {
        let area = m.work_area();
        let (left, top) = (area.position.x, area.position.y);
        let (right, bottom) = (left + area.size.width as i32, top + area.size.height as i32);
        x = x.clamp(left + gap, (right - w - gap).max(left));
        // A taskbar at the top of the screen: open below it instead.
        if y < top {
            y = (anchor_top + gap * 5).min(bottom - h);
        }
    }

    let _ = window.set_size(tauri::PhysicalSize::new(w as u32, h as u32));
    let _ = window.set_position(tauri::PhysicalPosition::new(x, y));
    let _ = window.show();
    let _ = window.set_focus();
}
