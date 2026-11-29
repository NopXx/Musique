//! The macOS menu bar item on Windows: a small borderless window laid over an
//! empty stretch of the taskbar, showing the now-playing text or a Dynamic
//! Island. Windows 11 has no API for putting content in the taskbar (desk
//! bands are gone), so this window keeps itself sized to the taskbar, on top
//! of it, and out of the way of full-screen apps.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

use crate::state::AppState;

pub const LABEL: &str = "taskbar";

/// The width the page asked for, in logical pixels.
static WANTED_WIDTH: AtomicU32 = AtomicU32::new(160);
static LIGHT_THEME: AtomicBool = AtomicBool::new(false);
/// Where the item last went (x, y, width, height), physical pixels.
static GEOMETRY: std::sync::Mutex<(i32, i32, i32, i32)> = std::sync::Mutex::new((0, 0, 0, 0));

/// The item was clicked: open the popover above it.
#[tauri::command]
pub fn taskbar_clicked(app: AppHandle) {
    let (x, y, w, _) = *GEOMETRY.lock().unwrap();
    crate::popover::toggle(&app, x + w / 2, y);
}

/// Sets the window's width to fit its content.
#[tauri::command]
pub fn taskbar_resize(width: f64) {
    WANTED_WIDTH.store(width.clamp(40.0, 600.0).round() as u32, Ordering::Relaxed);
}

#[tauri::command]
pub fn taskbar_theme() -> &'static str {
    if LIGHT_THEME.load(Ordering::Relaxed) { "light" } else { "dark" }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

struct Taskbar {
    rect: Rect,
    /// Left edge of the notification area (tray icons, clock).
    tray_left: Option<i32>,
    auto_hide: bool,
    horizontal: bool,
    /// Icons aligned left, or the Widgets button shown on the left: the left
    /// end of the taskbar isn't free.
    left_busy: bool,
}

#[cfg(windows)]
mod win {
    use super::{Rect, Taskbar};
    use windows::core::w;
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::UI::Shell::{
        SHAppBarMessage, SHQueryUserNotificationState, ABM_GETSTATE, ABM_GETTASKBARPOS, ABS_AUTOHIDE,
        APPBARDATA, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, FindWindowW, GetWindowLongPtrW, GetWindowRect, IsWindowVisible, SetWindowLongPtrW,
        SetWindowPos, GWL_EXSTYLE, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW,
    };
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    fn rect(r: RECT) -> Rect {
        Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
    }

    fn reg_u32(path: &str, name: &str) -> Option<u32> {
        RegKey::predef(HKEY_CURRENT_USER).open_subkey(path).ok()?.get_value::<u32, _>(name).ok()
    }

    pub fn taskbar() -> Option<Taskbar> {
        unsafe {
            let mut data = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, ..Default::default() };
            if SHAppBarMessage(ABM_GETTASKBARPOS, &mut data) == 0 {
                return None;
            }
            let bar = rect(data.rc);
            let mut state = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, ..Default::default() };
            let auto_hide = (SHAppBarMessage(ABM_GETSTATE, &mut state) as u32 & ABS_AUTOHIDE) != 0;

            let tray_left = FindWindowW(w!("Shell_TrayWnd"), None)
                .ok()
                .and_then(|shell| FindWindowExW(shell, HWND::default(), w!("TrayNotifyWnd"), None).ok())
                .and_then(|notify| {
                    let mut r = RECT::default();
                    GetWindowRect(notify, &mut r).ok().map(|_| r.left)
                })
                .filter(|&x| x > bar.left && x < bar.right);

            let advanced = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
            let icons_left = reg_u32(advanced, "TaskbarAl") == Some(0);
            let widgets = reg_u32(advanced, "TaskbarDa").unwrap_or(0) == 1;

            Some(Taskbar {
                rect: bar,
                tray_left,
                auto_hide,
                horizontal: (bar.right - bar.left) > (bar.bottom - bar.top),
                left_busy: icons_left || widgets,
            })
        }
    }

    /// A full-screen game, video or presentation owns the screen.
    pub fn fullscreen_app() -> bool {
        unsafe {
            matches!(
                SHQueryUserNotificationState(),
                Ok(state) if state == QUNS_BUSY || state == QUNS_RUNNING_D3D_FULL_SCREEN || state == QUNS_PRESENTATION_MODE
            )
        }
    }

    /// An auto-hidden taskbar is visible only while it's slid in.
    pub fn taskbar_shown() -> bool {
        unsafe {
            FindWindowW(w!("Shell_TrayWnd"), None)
                .map(|shell| IsWindowVisible(shell).as_bool())
                .unwrap_or(true)
        }
    }

    pub fn light_theme() -> bool {
        reg_u32(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "SystemUsesLightTheme") == Some(1)
    }

    /// Clicking it mustn't pull focus from the app being used, and it has no
    /// place in Alt+Tab.
    pub fn make_passive(hwnd: isize) {
        unsafe {
            let hwnd = HWND(hwnd as _);
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | WS_EX_NOACTIVATE.0 as isize | WS_EX_TOOLWINDOW.0 as isize);
        }
    }

    /// The taskbar re-asserts itself as topmost whenever it's clicked; put
    /// this window back above it.
    pub fn raise(hwnd: isize) {
        unsafe {
            let _ = SetWindowPos(HWND(hwnd as _), HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
}

fn hwnd_of(window: &tauri::WebviewWindow) -> Option<isize> {
    window.hwnd().ok().map(|h| h.0 as isize)
}

fn create(app: &AppHandle) -> Option<tauri::WebviewWindow> {
    let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("taskbar.html".into()))
        .title("Musique")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .focused(false)
        .visible(false)
        .inner_size(160.0, 40.0)
        .build()
        .map_err(|e| eprintln!("taskbar window: {e}"))
        .ok()?;
    #[cfg(windows)]
    if let Some(hwnd) = hwnd_of(&window) {
        win::make_passive(hwnd);
    }
    Some(window)
}

/// Where the window goes: the free left end of the taskbar, or just left of
/// the tray icons. "auto" picks left unless something already lives there.
fn place(bar: &Taskbar, position: &str, width: i32, scale: f64) -> (i32, i32, i32, i32) {
    let r = bar.rect;
    let height = r.bottom - r.top;
    let margin = (10.0 * scale).round() as i32;
    let use_tray = match position {
        "tray" => true,
        "left" => false,
        _ => bar.left_busy,
    };
    let x = if use_tray {
        let right = bar.tray_left.unwrap_or(r.right - (320.0 * scale) as i32);
        (right - width - margin).max(r.left)
    } else {
        r.left + margin
    };
    (x, r.top, width, height)
}

pub fn start(app: AppHandle) {
    std::thread::spawn(move || {
        let mut last_geometry = (0, 0, 0, 0);
        let mut last_light = None;
        loop {
            std::thread::sleep(Duration::from_millis(500));
            let settings = app.state::<AppState>().settings_snapshot();
            let style = settings.menubar.style.as_str();
            let wanted = style == "text" || style == "dynamic_island";
            let existing = app.get_webview_window(LABEL);

            if !wanted {
                if let Some(window) = existing {
                    let _ = window.close();
                    crate::audio::set_taskbar_active(false);
                }
                continue;
            }

            #[cfg(windows)]
            {
                let light = win::light_theme();
                LIGHT_THEME.store(light, Ordering::Relaxed);
                if last_light != Some(light) {
                    last_light = Some(light);
                    let _ = app.emit_to(LABEL, "taskbar-theme", if light { "light" } else { "dark" });
                }

                let Some(window) = existing.or_else(|| create(&app)) else { continue };
                let bar = win::taskbar();
                let hide = match &bar {
                    None => true,
                    Some(b) => !b.horizontal || win::fullscreen_app() || (b.auto_hide && !win::taskbar_shown()),
                };
                if hide {
                    let _ = window.hide();
                    continue;
                }
                let bar = bar.unwrap();
                let scale = window.scale_factor().unwrap_or(1.0);
                let width = (WANTED_WIDTH.load(Ordering::Relaxed) as f64 * scale).round() as i32;
                let geometry = place(&bar, &settings.menubar.position, width, scale);
                if geometry != last_geometry {
                    last_geometry = geometry;
                    *GEOMETRY.lock().unwrap() = geometry;
                    let (x, y, w, h) = geometry;
                    let _ = window.set_position(tauri::PhysicalPosition::new(x, y));
                    let _ = window.set_size(tauri::PhysicalSize::new(w.max(1) as u32, h.max(1) as u32));
                }
                if !window.is_visible().unwrap_or(false) {
                    let _ = window.show();
                }
                if let Some(hwnd) = hwnd_of(&window) {
                    win::raise(hwnd);
                }
            }
            #[cfg(not(windows))]
            {
                let _ = (&existing, &mut last_geometry, &mut last_light);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(left_busy: bool) -> Taskbar {
        Taskbar {
            rect: Rect { left: 0, top: 1032, right: 1920, bottom: 1080 },
            tray_left: Some(1700),
            auto_hide: false,
            horizontal: true,
            left_busy,
        }
    }

    #[test]
    fn auto_uses_the_left_end_unless_it_is_taken() {
        assert_eq!(place(&bar(false), "auto", 200, 1.0), (10, 1032, 200, 48));
        assert_eq!(place(&bar(true), "auto", 200, 1.0), (1490, 1032, 200, 48));
        assert_eq!(place(&bar(false), "tray", 200, 1.0).0, 1490);
        assert_eq!(place(&bar(true), "left", 200, 1.0).0, 10);
    }
}
