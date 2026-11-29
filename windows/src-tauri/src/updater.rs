//! Update checker: looks at the latest GitHub release, tells the user about a
//! newer version once, and downloads + launches the Windows installer.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};
use tauri_winrt_notification::{Sound, Toast};

use crate::state::AppState;

const LATEST_URL: &str = "https://api.github.com/repos/NopXx/Musique/releases/latest";
const CHECK_INTERVAL: i64 = 86_400;
const MIN_DELAY: i64 = 10;

/// A newer release that has a Windows build.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Offer {
    pub version: String,
    pub notes_url: String,
    pub asset_name: String,
    pub asset_url: String,
}

#[derive(Debug, PartialEq)]
enum Outcome {
    UpToDate { latest: String, notes_url: String },
    Available(Offer),
    NoWindowsBuild { latest: String, notes_url: String },
}

/// The last offer found by any check; `install_update` installs this one.
static LAST_OFFER: Mutex<Option<Offer>> = Mutex::new(None);

// ---------------------------------------------------------------- pure logic

/// Dotted numeric comparison; missing or non-numeric parts count as 0.
fn is_newer(candidate: &str, current: &str) -> bool {
    fn parts(v: &str) -> Vec<u64> {
        strip_v(v)
            .split('.')
            .map(|p| {
                let digits: String = p.chars().take_while(|c| c.is_ascii_digit()).collect();
                digits.parse().unwrap_or(0)
            })
            .collect()
    }
    let (a, b) = (parts(candidate), parts(current));
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x > y;
        }
    }
    false
}

fn strip_v(tag: &str) -> &str {
    let t = tag.trim();
    t.strip_prefix('v').or_else(|| t.strip_prefix('V')).unwrap_or(t)
}

/// NSIS `*-setup.exe` first, else the only `.exe`, else an `.msi`.
fn pick_asset(assets: &[(String, String)]) -> Option<(String, String)> {
    let lower = |s: &str| s.to_lowercase();
    if let Some(a) = assets.iter().find(|(n, _)| lower(n).ends_with("-setup.exe")) {
        return Some(a.clone());
    }
    let exes: Vec<_> = assets.iter().filter(|(n, _)| lower(n).ends_with(".exe")).collect();
    if exes.len() == 1 {
        return Some(exes[0].clone());
    }
    assets.iter().find(|(n, _)| lower(n).ends_with(".msi")).cloned()
}

/// Interpret a `/releases/latest` body against the running version.
fn evaluate(release: &Value, current: &str) -> Result<Outcome, String> {
    let tag = release
        .get("tag_name")
        .and_then(Value::as_str)
        .filter(|t| !t.trim().is_empty())
        .ok_or("Release has no tag_name")?;
    let latest = strip_v(tag).to_string();
    let notes_url = release
        .get("html_url")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let assets: Vec<(String, String)> = release
        .get("assets")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|a| {
                    Some((
                        a.get("name")?.as_str()?.to_string(),
                        a.get("browser_download_url")?.as_str()?.to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();

    if !is_newer(&latest, current) {
        return Ok(Outcome::UpToDate { latest, notes_url });
    }
    match pick_asset(&assets) {
        Some((asset_name, asset_url)) => Ok(Outcome::Available(Offer {
            version: latest,
            notes_url,
            asset_name,
            asset_url,
        })),
        None => Ok(Outcome::NoWindowsBuild { latest, notes_url }),
    }
}

/// Seconds to wait before the next scheduled check.
fn next_delay(last_check: i64, now: i64) -> u64 {
    (last_check + CHECK_INTERVAL - now).max(MIN_DELAY) as u64
}

fn outcome_json(outcome: &Outcome, current: &str) -> Value {
    match outcome {
        Outcome::UpToDate { latest, notes_url } => json!({
            "status": "up_to_date", "current": current, "latest": latest, "notes_url": notes_url,
        }),
        Outcome::Available(o) => json!({
            "status": "available", "current": current, "latest": o.version,
            "notes_url": o.notes_url, "asset_name": o.asset_name,
        }),
        Outcome::NoWindowsBuild { latest, notes_url } => json!({
            "status": "no_windows_build", "current": current, "latest": latest, "notes_url": notes_url,
        }),
    }
}

// ---------------------------------------------------------------- effects

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn current_version(app: &AppHandle) -> String {
    app.package_info().version.to_string()
}

fn set_last_check(app: &AppHandle) {
    let state = app.state::<AppState>();
    let mut s = state.settings.write().unwrap();
    s.updates.last_check = now_unix();
    let _ = s.save();
}

async fn fetch(app: &AppHandle) -> Result<Outcome, String> {
    let current = current_version(app);
    let state = app.state::<AppState>();
    let resp = state
        .http
        .get(LATEST_URL)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", format!("Musique/{current}"))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        // GitHub allows 60 unauthenticated API calls an hour per IP address.
        let rate_limited = resp
            .headers()
            .get("x-ratelimit-remaining")
            .and_then(|v| v.to_str().ok())
            == Some("0");
        if rate_limited {
            let thai = state.settings_snapshot().language == "th";
            return Err(if thai {
                "GitHub จำกัดจำนวนการตรวจสอบชั่วคราว — ลองใหม่ภายหลัง".into()
            } else {
                "GitHub's rate limit was reached — try again later".into()
            });
        }
        return Err(format!("GitHub returned {}", resp.status()));
    }
    let body: Value = resp.json().await.map_err(|e| e.to_string())?;
    let outcome = evaluate(&body, &current)?;
    *LAST_OFFER.lock().unwrap() = match &outcome {
        Outcome::Available(o) => Some(o.clone()),
        _ => None,
    };
    Ok(outcome)
}

/// Same logic as `notify::app_id`: unpackaged dev builds borrow PowerShell's id.
fn app_id() -> &'static str {
    let dev = std::env::current_exe()
        .map(|p| {
            let p = p.to_string_lossy().to_lowercase();
            p.contains("\\target\\debug\\") || p.contains("\\target\\release\\")
        })
        .unwrap_or(true);
    if dev { Toast::POWERSHELL_APP_ID } else { "com.nopxx.musique" }
}

fn toast_text(thai: bool, latest: &str, current: &str) -> (String, String) {
    if thai {
        ("Musique มีเวอร์ชันใหม่".into(), format!("{latest} ออกแล้ว (คุณใช้ {current})"))
    } else {
        (
            "A new version of Musique is available".into(),
            format!("{latest} is out (you have {current})."),
        )
    }
}

/// Background-check reaction to a newer version: event always, toast once per version.
fn announce(app: &AppHandle, offer: &Offer) {
    let current = current_version(app);
    let _ = app.emit("update-available", outcome_json(&Outcome::Available(offer.clone()), &current));

    let state = app.state::<AppState>();
    let thai = {
        let mut s = state.settings.write().unwrap();
        if s.updates.notified_version == offer.version {
            return;
        }
        s.updates.notified_version = offer.version.clone();
        let _ = s.save();
        s.language == "th"
    };
    let (title, body) = toast_text(thai, &offer.version, &current);
    if let Err(e) = Toast::new(app_id()).title(&title).text1(&body).sound(None::<Sound>).show() {
        eprintln!("updater notification: {e:?}");
    }
}

async fn background_check(app: &AppHandle) {
    let auto = app.state::<AppState>().settings_snapshot().updates.auto_check;
    if auto {
        match fetch(app).await {
            Ok(Outcome::Available(offer)) => announce(app, &offer),
            Ok(_) => {}
            Err(e) => eprintln!("updater: {e}"),
        }
    }
    set_last_check(app);
}

/// Start the daily background schedule.
pub fn start(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            let last = app.state::<AppState>().settings_snapshot().updates.last_check;
            tokio::time::sleep(Duration::from_secs(next_delay(last, now_unix()))).await;
            background_check(&app).await;
        }
    });
}

#[tauri::command]
pub async fn check_for_updates(app: AppHandle) -> Result<Value, String> {
    let current = current_version(&app);
    let result = fetch(&app).await;
    set_last_check(&app);
    Ok(match result {
        Ok(outcome) => outcome_json(&outcome, &current),
        Err(e) => json!({ "status": "error", "current": current, "error": e }),
    })
}

fn download_dir() -> PathBuf {
    std::env::temp_dir().join("Musique-update")
}

/// Keep only the final path component so a hostile asset name can't escape the temp dir.
fn safe_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base
        .chars()
        .filter(|c| !matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "Musique-setup.exe".into()
    } else {
        cleaned
    }
}

async fn download(app: &AppHandle, offer: &Offer) -> Result<PathBuf, String> {
    use std::io::Write;

    let dir = download_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    let path = dir.join(safe_file_name(&offer.asset_name));

    let state = app.state::<AppState>();
    let mut resp = state
        .http
        .get(&offer.asset_url)
        .header("User-Agent", format!("Musique/{}", current_version(app)))
        // The shared client times out after 12 s; installers need longer.
        .timeout(Duration::from_secs(15 * 60))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("Download failed: HTTP {}", resp.status()));
    }
    let total = resp.content_length();
    let mut file = std::fs::File::create(&path).map_err(|e| e.to_string())?;
    let mut downloaded: u64 = 0;
    let mut last_emit = 0u64;
    let _ = app.emit("update-progress", json!({ "downloaded": 0, "total": total }));
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        file.write_all(&chunk).map_err(|e| e.to_string())?;
        downloaded += chunk.len() as u64;
        if downloaded - last_emit >= 256 * 1024 {
            last_emit = downloaded;
            let _ = app.emit("update-progress", json!({ "downloaded": downloaded, "total": total }));
        }
    }
    file.flush().map_err(|e| e.to_string())?;
    drop(file);
    let _ = app.emit("update-progress", json!({ "downloaded": downloaded, "total": total }));

    let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    if size == 0 {
        let _ = std::fs::remove_file(&path);
        return Err("Downloaded installer is empty".into());
    }
    if let Some(t) = total {
        if t != size {
            let _ = std::fs::remove_file(&path);
            return Err(format!("Incomplete download ({size} of {t} bytes)"));
        }
    }
    Ok(path)
}

#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    let offer = LAST_OFFER
        .lock()
        .unwrap()
        .clone()
        .ok_or("No update to install. Check for updates first.")?;
    let path = download(&app, &offer).await?;

    let is_msi = path
        .extension()
        .map(|e| e.eq_ignore_ascii_case("msi"))
        .unwrap_or(false);
    let spawned = if is_msi {
        std::process::Command::new("msiexec").arg("/i").arg(&path).spawn()
    } else {
        std::process::Command::new(&path).spawn()
    };
    spawned.map_err(|e| format!("Cannot start installer: {e}"))?;
    app.exit(0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(name: &str) -> (String, String) {
        (name.to_string(), format!("https://example.invalid/{name}"))
    }

    #[test]
    fn version_compare() {
        assert!(is_newer("1.5.2", "1.5.1"));
        assert!(is_newer("v2.0", "1.9.9"));
        assert!(is_newer("1.10.0", "1.9.0"));
        assert!(!is_newer("1.5", "1.5.0"));
        assert!(!is_newer("1.5.0", "1.5"));
        assert!(!is_newer("1.4.9", "1.5"));
        assert!(is_newer("1.5.0.1", "1.5"));
        assert!(!is_newer("0.1.0", "0.1.0"));
    }

    #[test]
    fn tag_parsing() {
        assert_eq!(strip_v("v1.5.1"), "1.5.1");
        assert_eq!(strip_v(" 1.5.1 "), "1.5.1");
        let release = json!({
            "tag_name": "v1.6.0",
            "html_url": "https://github.com/NopXx/Musique/releases/tag/v1.6.0",
            "assets": [
                { "name": "Musique-1.6.0.dmg", "browser_download_url": "https://x/dmg" },
                { "name": "Musique_1.6.0_x64-setup.exe", "browser_download_url": "https://x/exe" }
            ]
        });
        let Outcome::Available(o) = evaluate(&release, "0.1.0").unwrap() else { panic!() };
        assert_eq!(o.version, "1.6.0");
        assert_eq!(o.asset_url, "https://x/exe");
        assert!(o.notes_url.ends_with("v1.6.0"));

        assert!(matches!(evaluate(&release, "1.6.0").unwrap(), Outcome::UpToDate { .. }));
        assert!(evaluate(&json!({ "html_url": "x" }), "0.1.0").is_err());

        let mac_only = json!({ "tag_name": "v1.6.0", "html_url": "h",
            "assets": [{ "name": "Musique.dmg", "browser_download_url": "d" }] });
        assert_eq!(
            evaluate(&mac_only, "0.1.0").unwrap(),
            Outcome::NoWindowsBuild { latest: "1.6.0".into(), notes_url: "h".into() }
        );
    }

    #[test]
    fn asset_selection() {
        let nsis = a("Musique_1.6.0_x64-setup.exe");
        assert_eq!(
            pick_asset(&[a("Musique_1.6.0_x64_en-US.msi"), a("other.exe"), nsis.clone()]),
            Some(nsis)
        );
        assert_eq!(pick_asset(&[a("x.dmg"), a("Only.EXE")]), Some(a("Only.EXE")));
        let msi = a("Musique_1.6.0_x64_en-US.msi");
        assert_eq!(pick_asset(&[a("one.exe"), a("two.exe"), msi.clone()]), Some(msi.clone()));
        assert_eq!(pick_asset(&[a("x.dmg"), msi.clone()]), Some(msi));
        assert_eq!(pick_asset(&[a("x.dmg"), a("x.zip")]), None);
        assert_eq!(pick_asset(&[]), None);
    }

    #[test]
    fn schedule_delay() {
        let now = 1_000_000;
        assert_eq!(next_delay(0, now), 10); // never checked
        assert_eq!(next_delay(now, now), 86_400); // just checked
        assert_eq!(next_delay(now - 86_000, now), 400);
        assert_eq!(next_delay(now - 86_395, now), 10); // clamp to 10 s
        assert_eq!(next_delay(now + 100, now), 86_500); // clock went backwards
    }

    #[test]
    fn file_names() {
        assert_eq!(safe_file_name("Musique_1.6.0_x64-setup.exe"), "Musique_1.6.0_x64-setup.exe");
        assert_eq!(safe_file_name("..\\..\\evil.exe"), "evil.exe");
        assert_eq!(safe_file_name("a/b/c.msi"), "c.msi");
        assert_eq!(safe_file_name(".."), "Musique-setup.exe");
    }

    #[test]
    fn toast_strings() {
        let (t, b) = toast_text(false, "1.6.0", "0.1.0");
        assert_eq!(t, "A new version of Musique is available");
        assert_eq!(b, "1.6.0 is out (you have 0.1.0).");
        let (t, b) = toast_text(true, "1.6.0", "0.1.0");
        assert_eq!(t, "Musique มีเวอร์ชันใหม่");
        assert_eq!(b, "1.6.0 ออกแล้ว (คุณใช้ 0.1.0)");
    }
}
