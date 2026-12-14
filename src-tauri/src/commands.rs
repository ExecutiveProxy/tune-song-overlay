//! Commands the frontend calls. A command with no `async` runs on the main thread, one
//! at a time and in the order of the calls.

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_autostart::AutoLaunchManager;

use crate::audio::{AppInfo, AudioSource, CALL_APPS, DEFAULT_APPS};
use crate::history::{List, Songs};
use crate::settings::Settings;
use crate::{now_ms, overlay, platform, spotify, Capture};

/// Flips the heart of a song and returns the new state.
#[tauri::command]
pub fn toggle_favourite(app: AppHandle, songs: State<Songs>, key: String) -> Result<bool, String> {
    let favourite = songs
        .toggle_favourite(&key, now_ms())
        .map_err(|e| e.to_string())?;
    let _ = app.emit("songs-changed", ());
    spotify::wake(&app);
    Ok(favourite)
}

/// The overlay says which boxes take clicks (CSS px in the window).
#[tauri::command]
pub fn set_boxes(boxes: Vec<[f32; 4]>) {
    overlay::set_boxes(boxes);
}

/// A click on the ring: pauses or resumes.
#[tauri::command]
pub fn toggle_pause(app: AppHandle) {
    crate::toggle_pause(&app);
}

/// The button next to the ring: shows the app window.
#[tauri::command]
pub fn open_app(app: AppHandle) {
    crate::show_app(&app);
}

/// The Quit button on the Settings tab.
#[tauri::command]
pub fn quit(app: AppHandle) {
    app.exit(0);
}

/// The songs for the History and Favourites tabs (DESIGN.md §5.6).
#[tauri::command(async)]
pub fn list_songs(songs: State<Songs>, query: String, sort: String) -> Result<List, String> {
    songs.list(query.trim(), &sort).map_err(|e| e.to_string())
}

/// Removes a song from the history, with its cached cover, and from the Spotify playlist.
#[tauri::command]
pub fn remove_song(app: AppHandle, songs: State<Songs>, key: String) -> Result<(), String> {
    if let Some(cover) = songs.remove(&key).map_err(|e| e.to_string())? {
        let _ = std::fs::remove_file(cover);
    }
    let _ = app.emit("songs-changed", ());
    spotify::wake(&app);
    Ok(())
}

/// Writes all songs to `tune-songs.csv` in the Downloads folder, shows the file in
/// Explorer (Finder on macOS) and returns its path.
/// ponytail: a fixed name and no save dialog. `tauri-plugin-dialog` if the user must choose.
#[tauri::command]
pub fn export_csv(app: AppHandle, songs: State<Songs>) -> Result<String, String> {
    let csv = songs.csv().map_err(|e| e.to_string())?;
    let dir = app.path().download_dir().map_err(|e| e.to_string())?;
    let path = dir.join("tune-songs.csv").display().to_string();
    // The byte order mark tells Excel that the file is UTF-8.
    std::fs::write(&path, format!("\u{FEFF}{csv}")).map_err(|e| format!("{path}: {e}"))?;
    let _ = platform::reveal(&path);
    Ok(path)
}

/// Opens a Spotify or YouTube search for a song in the default browser (DESIGN.md §5.4).
/// Rust makes the URL, so the webview can open these two sites and nothing else.
#[tauri::command]
pub fn open_search(site: String, query: String) -> Result<(), String> {
    let base = match site.as_str() {
        "spotify" => "https://open.spotify.com/search/",
        "youtube" => "https://www.youtube.com/results?search_query=",
        _ => return Err(format!("unknown site: {site}")),
    };
    platform::open_url(&search_url(base, &query))
}

/// `base` plus the query, with each byte that isn't a letter or a digit as `%XX`.
fn search_url(base: &str, query: &str) -> String {
    let mut url = String::from(base);
    // Title plus artist is much shorter. The limit keeps the URL in what a browser takes.
    for byte in query.bytes().take(300) {
        if byte.is_ascii_alphanumeric() {
            url.push(byte as char);
        } else {
            url += &format!("%{byte:02X}");
        }
    }
    url
}

/// A row of the Apps tab.
#[derive(Serialize)]
pub struct AppRow {
    /// The app's id: the executable name on Windows, the bundle id on macOS.
    exe: String,
    /// The name to show, or `null` if the app window must find one (DESIGN.md §3.5).
    name: Option<String>,
    playing: bool,
    /// An app for calls (Teams, Discord, Zoom…).
    call: bool,
}

/// The apps with an audio session now, plus each app that is ticked in one of the two
/// modes (DESIGN.md §3.5). Tune ticks some apps by itself: such an app has no row while it
/// is not installed, and keeps its tick, so it is on from the day the user installs it.
#[tauri::command(async)]
pub fn list_apps(app: AppHandle) -> Result<Vec<AppRow>, String> {
    let cap = app.state::<Capture>();
    let source = cap.source.lock().unwrap_or_else(|e| e.into_inner());
    let mut apps = source.list_apps().map_err(|e| e.to_string())?;
    drop(source);
    let settings = crate::settings(&app);
    for exe in settings.only.iter().chain(&settings.except) {
        if !apps.iter().any(|a| &a.exe == exe) && has_row(exe, platform::installed) {
            apps.push(AppInfo {
                exe: exe.clone(),
                name: None,
                playing: false,
            });
        }
    }
    apps.sort_by(|a, b| a.exe.cmp(&b.exe));
    let row = |a: AppInfo| AppRow {
        call: CALL_APPS.contains(&a.exe.as_str()),
        exe: a.exe,
        name: a.name,
        playing: a.playing,
    };
    Ok(apps.into_iter().map(row).collect())
}

/// A ticked app with no audio session gets a row. An app that the user ticked always does:
/// Tune can't tell for each app if it is installed, and a tick must not be out of sight.
fn has_row(exe: &str, installed: impl Fn(&str) -> bool) -> bool {
    let ours = DEFAULT_APPS.contains(&exe) || CALL_APPS.contains(&exe);
    !ours || installed(exe)
}

#[tauri::command]
pub fn get_settings(app: AppHandle) -> Settings {
    crate::settings(&app)
}

/// Saves the settings and puts them to work. Returns them with each value in its range.
#[tauri::command]
pub fn set_settings(app: AppHandle, settings: Settings) -> Result<Settings, String> {
    crate::apply_settings(&app, settings).map_err(|e| format!("{e:#}"))
}

/// The first-run screen's button: saves that the user has seen it and starts capture.
/// Returns the settings.
#[tauri::command]
pub fn finish_welcome(app: AppHandle) -> Result<Settings, String> {
    crate::finish_welcome(&app).map_err(|e| format!("{e:#}"))
}

/// "Start with Windows" ("Start at login" on macOS) is on. The registry Run key (the login
/// item on macOS) is the only record of it. Portable copies have no autostart switch.
#[tauri::command]
pub fn get_autostart(app: AppHandle) -> Option<bool> {
    let autostart = app.try_state::<AutoLaunchManager>()?;
    Some(autostart.is_enabled().unwrap_or(false))
}

/// Turns "Start with Windows" ("Start at login") on or off. Returns the state after the change.
#[tauri::command]
pub fn set_autostart(app: AppHandle, on: bool) -> Result<bool, String> {
    let autostart = app
        .try_state::<AutoLaunchManager>()
        .ok_or("Portable Tune cannot start at login")?;
    let done = if on {
        autostart.enable()
    } else {
        autostart.disable()
    };
    // The state after the change is what counts: the plugin also fails to turn off what is
    // off already.
    let now = autostart.is_enabled().map_err(|e| e.to_string())?;
    match done {
        Err(e) if now != on => Err(e.to_string()),
        _ => Ok(now),
    }
}

/// Tune's connection to Spotify, for the Settings tab (DESIGN.md §5.7).
#[tauri::command]
pub fn spotify_status(app: AppHandle) -> spotify::Status {
    spotify::status(&app)
}

/// Logs in to Spotify in the browser, with the client ID from the settings. It returns when
/// the user is done there, when `disconnect_spotify` stops it, or after 5 minutes.
#[tauri::command]
pub async fn connect_spotify(app: AppHandle) -> Result<(), String> {
    spotify::connect(&app).await.map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub fn disconnect_spotify(app: AppHandle) -> Result<(), String> {
    spotify::disconnect(&app).map_err(|e| format!("{e:#}"))
}

/// Opens the page where the user makes a client ID. The steps are in the Settings tab.
#[tauri::command]
pub fn open_spotify_dashboard() -> Result<(), String> {
    platform::open_url("https://developer.spotify.com/dashboard")
}

/// The hotkeys that are not registered, because a different app owns them.
#[tauri::command]
pub fn dead_hotkeys(app: AppHandle) -> Vec<String> {
    use tauri_plugin_global_shortcut::GlobalShortcutExt;

    let registered = |text: &str| {
        crate::settings::hotkey(text).is_some_and(|key| app.global_shortcut().is_registered(key))
    };
    crate::settings(&app)
        .keys()
        .into_iter()
        .filter(|text| !registered(text))
        .map(String::from)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_app_that_tune_ticked_itself_needs_to_be_installed() {
        for exe in [DEFAULT_APPS[0], CALL_APPS[0]] {
            assert!(has_row(exe, |_| true));
            assert!(!has_row(exe, |_| false));
        }
        assert!(has_row("the-users-own-player", |_| false));
    }

    #[test]
    fn a_search_url_has_no_character_that_can_change_its_meaning() {
        assert_eq!(
            search_url("https://x/", "AC/DC & Beyoncé?\"x\""),
            "https://x/AC%2FDC%20%26%20Beyonc%C3%A9%3F%22x%22"
        );
    }
}
