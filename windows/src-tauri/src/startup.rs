//! Launch at login through the per-user `Run` key, the same place Task
//! Manager's Startup tab reads, so the user can see and toggle it there too.

use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE};
use winreg::RegKey;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "Musique";

fn command_line() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    // Quoted: the install path usually has spaces. `--hidden` starts in the
    // tray, since nobody wants a player popping up at every sign-in.
    Ok(format!("\"{}\" --hidden", exe.display()))
}

pub fn is_enabled() -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN_KEY, KEY_READ)
        .and_then(|key| key.get_value::<String, _>(VALUE_NAME))
        .is_ok()
}

pub fn set_enabled(enabled: bool) -> Result<(), String> {
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey_with_flags(RUN_KEY, KEY_READ | KEY_WRITE)
        .map_err(|e| format!("Cannot open the startup list: {e}"))?;
    if enabled {
        key.set_value(VALUE_NAME, &command_line()?)
            .map_err(|e| format!("Cannot add Musique to startup: {e}"))
    } else {
        match key.delete_value(VALUE_NAME) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("Cannot remove Musique from startup: {e}")),
        }
    }
}

/// True when Windows started us from the Run key.
pub fn launched_hidden() -> bool {
    std::env::args().any(|a| a == "--hidden")
}
