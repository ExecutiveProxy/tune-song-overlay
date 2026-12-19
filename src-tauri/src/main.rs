// No console window in release builds. Only Windows has a subsystem; other targets ignore it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod classify;
mod commands;
mod engine;
mod history;
mod level;
mod overlay;
mod platform;
mod recognise;
mod settings;
mod spotify;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Context;
use serde_json::json;
use tauri::window::Color;
use tauri::{App, AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use audio::{AudioSource, History, PlatformSource};
use classify::Yamnet;
use engine::Engine;
use history::Songs;
use level::Level;
use recognise::shazam::Shazam;
use recognise::{Recogniser, Track};
use settings::Settings;

/// Seconds of audio in a query (DESIGN.md §6).
const QUERY_SECS: usize = 8;

/// The classifier scores one patch this often (DESIGN.md §5.3).
const FRAME: Duration = Duration::from_millis(480);
/// Frames in the mean score: about 3 s, so a short sting or sound effect isn't "music".
const SMOOTH: usize = 6;
/// The dot in the ring gets a new size this often, while there is music. The mixer adds sound
/// to the history at the same pace.
const LEVEL_TICK: Duration = Duration::from_millis(50);
/// A cover is a small JPEG. More than this is not a cover.
const MAX_ART: usize = 2 * 1024 * 1024;
/// The app window's title bar and its ground, as in `app.css`.
const ORANGE: Color = Color(0xFF, 0x82, 0x05, 0xFF);
const CREAM: Color = Color(0xFF, 0xF6, 0xDF, 0xFF);
/// The label of the app window (History, Favourites, Apps, Settings).
const APP_WINDOW: &str = "main";

/// One identify at a time. A second press while Shazam answers does nothing.
static IDENTIFYING: AtomicBool = AtomicBool::new(false);
/// The classifier hears music now.
static MUSIC: AtomicBool = AtomicBool::new(false);
/// A manual identify waits for its card. The open query shows it, also if the engine
/// started that query.
static SHOW_CARD: AtomicBool = AtomicBool::new(false);
/// The last song that got a card. Ctrl+Alt+H flips its heart. In memory only, so the
/// hotkey does nothing between a start and the first song.
static LAST: Mutex<Option<Track>> = Mutex::new(None);

/// The Windows tray menu's Pause / Resume item. Kept in step with `set_paused`.
#[cfg(windows)]
struct PauseItem(tauri::menu::MenuItem<tauri::Wry>);

/// Capture state shared by the hotkeys and the commands.
struct Capture {
    source: Mutex<PlatformSource>,
    history: Arc<History>,
}

/// The song database, settings and cover art. A portable copy keeps WebView2 here too.
struct DataDir {
    path: PathBuf,
    portable: bool,
}

impl DataDir {
    fn resolve(app: &App) -> anyhow::Result<Self> {
        #[cfg(windows)]
        if let Some(path) = portable_dir(&std::env::current_exe()?)? {
            return Ok(Self {
                path,
                portable: true,
            });
        }
        Ok(Self {
            path: app.path().data_dir()?.join("Tune"),
            portable: false,
        })
    }
}

#[cfg(windows)]
fn portable_dir(exe: &std::path::Path) -> std::io::Result<Option<PathBuf>> {
    match std::fs::metadata(exe.with_file_name("portable")) {
        Ok(marker) => Ok(marker.is_file().then(|| exe.with_file_name("data"))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn main() {
    if let Some(msg) = audio::unsupported() {
        fail(&msg);
    }

    let app = tauri::Builder::default()
        // First, so a second Tune exits before it makes anything. It shows the first one.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            show_app(app)
        }))
        .invoke_handler(tauri::generate_handler![
            commands::toggle_favourite,
            commands::set_boxes,
            commands::toggle_pause,
            commands::open_app,
            commands::quit,
            commands::list_songs,
            commands::remove_song,
            commands::export_csv,
            commands::open_search,
            commands::list_apps,
            commands::get_settings,
            commands::set_settings,
            commands::dead_hotkeys,
            commands::finish_welcome,
            commands::get_autostart,
            commands::set_autostart,
            commands::spotify_status,
            commands::connect_spotify,
            commands::disconnect_spotify,
            commands::open_spotify_dashboard
        ])
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == APP_WINDOW {
                    // Tune goes on without its window. The Dock icon (macOS) or the system tray
                    // icon (Windows) brings the window back, and Settings (and the tray menu on
                    // Windows) has Quit.
                    api.prevent_close();
                    if let Some(window) = window.get_webview_window(APP_WINDOW) {
                        platform::put_away(&window);
                    }
                    // The page stops its song clip: a hidden window must not play.
                    let _ = window.emit("app-hidden", ());
                } else {
                    // Capture must not run with no indicator (hard constraint 5). If
                    // something closes the overlay (`taskkill` does), Tune stops.
                    window.app_handle().exit(0);
                }
            }
        })
        .build(tauri::generate_context!())
        .map_err(anyhow::Error::from)
        .and_then(|app| start(&app).map(|()| app));
    match app {
        Ok(app) => app.run(|_app, _event| {
            // macOS does not start a second Tune. A click on the Dock icon, or opening Tune
            // again, sends this to the one that runs.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = _event {
                show_app(_app);
            }
        }),
        Err(e) => fail(&format!("Tune failed to start: {e:#}")),
    }
}

/// Runs before the event loop starts, not in a `setup` hook. Tauri panics on a `setup`
/// error, and a window made there can't report a WebView2 failure (see `overlay::create`).
fn start(app: &App) -> anyhow::Result<()> {
    // Song details only, never audio (hard constraint 4).
    let data = DataDir::resolve(app)?;
    let dir = &data.path;
    if !data.portable {
        app.handle()
            .plugin(tauri_plugin_autostart::Builder::new().build())?;
    }
    let art = dir.join("art");
    std::fs::create_dir_all(&art).with_context(|| format!("couldn't create {}", art.display()))?;
    let songs = Songs::open(&dir.join("tune.db"))?;
    let missing_art = songs.missing_art()?;
    app.manage(songs);
    let settings = Settings::load(&dir.join("settings.json"));
    overlay::set_corner(settings.corner);
    let welcomed = settings.welcomed;
    app.manage(Mutex::new(settings));
    // The app window can show the cover files in `art` and no other file.
    app.asset_protocol_scope().allow_directory(&art, false)?;
    app.manage(data);
    let history = Arc::new(History::new());
    app.manage(Capture {
        source: Mutex::new(PlatformSource::new(history.clone())),
        history,
    });
    app.manage(Shazam::new()?);
    // For the cover downloads.
    app.manage(
        reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()?,
    );
    app.manage(Mutex::new(Engine::default()));
    let yamnet = Yamnet::new()?;
    if !welcomed {
        // Hidden before the overlay exists, so its watcher never shows it.
        overlay::set_hidden(app.handle(), true);
    }
    overlay::create(app)?;
    app_window(app)?;
    #[cfg(windows)]
    tray(app)?;
    // Another app can own a hotkey. The ring still pauses Tune, so that isn't fatal.
    if let Err(e) = hotkeys(app) {
        eprintln!("hotkeys: couldn't register: {e:#}");
    }
    log_apps(app.handle());
    spotify::start(app.handle())?;
    // The first run starts paused, on the first-run screen. Its button starts capture.
    set_paused(app.handle(), !welcomed);
    if !welcomed {
        show_app(app.handle());
    }
    let handle = app.handle().clone();
    thread::Builder::new()
        .name("classify".into())
        .spawn(move || classify(&handle, yamnet))
        .context("couldn't start the classifier thread")?;
    let handle = app.handle().clone();
    thread::Builder::new()
        .name("level".into())
        .spawn(move || follow_level(&handle))
        .context("couldn't start the level thread")?;
    // Covers for the songs from before the cover cache (M5), and for a download that failed.
    let handle = app.handle().clone();
    tauri::async_runtime::spawn(async move {
        for (key, url) in missing_art {
            cache_art(&handle, &key, &url).await;
        }
    });
    Ok(())
}

/// Both windows share the same WebView2 profile, including on an overlay retry.
fn webview<'a>(app: &'a App, label: &str, page: &str) -> WebviewWindowBuilder<'a, tauri::Wry, App> {
    let window = WebviewWindowBuilder::new(app, label, WebviewUrl::App(page.into()));
    let data = app.state::<DataDir>();
    if data.portable {
        window.data_directory(data.path.join("webview"))
    } else {
        window
    }
}

/// The app window. It starts hidden, and a close puts it away again. The ring's button, the
/// Dock icon (macOS) and the system tray icon (Windows) open it.
fn app_window(app: &App) -> tauri::Result<()> {
    let window = webview(app, APP_WINDOW, "app.html");
    // The title bar lets the window's colour through, and the page covers the rest of it. On
    // Windows `start_away` gives the title bar its colour.
    #[cfg(target_os = "macos")]
    let window = window.title_bar_style(tauri::TitleBarStyle::Transparent);
    // wry moves the keyboard focus into each new webview, also in a hidden window. Leaving
    // focus off prevents startup from taking the keyboard from the user's app.
    #[cfg(windows)]
    let window = window.focused(false);
    let ground = if cfg!(target_os = "macos") {
        ORANGE
    } else {
        CREAM
    };
    let window = window
        .title("Tune")
        .inner_size(760.0, 640.0)
        .min_inner_size(420.0, 360.0)
        .theme(Some(tauri::Theme::Light))
        // Also so that the window isn't white before the page loads.
        .background_color(ground)
        .visible(false)
        .build()?;
    platform::start_away(&window);
    Ok(())
}

/// Shows the app window, on the tab it was on.
fn show_app(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(APP_WINDOW) {
        platform::bring_up(&window);
    }
}

fn settings(app: &AppHandle) -> Settings {
    let settings = app.state::<Mutex<Settings>>();
    let settings = settings.lock().unwrap_or_else(|e| e.into_inner());
    settings.clone()
}

/// Saves new settings and puts them to work. Returns them as saved, each value in its range.
fn apply_settings(app: &AppHandle, new: Settings) -> anyhow::Result<Settings> {
    let current = settings(app);
    let new = new.edited(&current);
    // Before the save: a hotkey that is not free must leave the settings as they were.
    rebind(app, &current, &new)?;
    let old = {
        let state = app.state::<Mutex<Settings>>();
        let mut current = state.lock().unwrap_or_else(|e| e.into_inner());
        new.save(&app.state::<DataDir>().path.join("settings.json"))?;
        std::mem::replace(&mut *current, new.clone())
    };
    overlay::set_corner(new.corner);
    if new.selection() != old.selection() && !overlay::is_paused() {
        // Starts capture again, with the new apps.
        set_paused(app, false);
    }
    if new.spotify_all != old.spotify_all {
        spotify::wake(app);
    }
    // The overlay reads the corner and the card time.
    let _ = app.emit("settings-changed", &new);
    Ok(new)
}

/// Ends the first run: saves `welcomed` and starts capture. After that it changes nothing.
fn finish_welcome(app: &AppHandle) -> anyhow::Result<Settings> {
    let new = {
        let state = app.state::<Mutex<Settings>>();
        let mut current = state.lock().unwrap_or_else(|e| e.into_inner());
        if current.welcomed {
            return Ok(current.clone());
        }
        let new = Settings {
            welcomed: true,
            ..current.clone()
        };
        new.save(&app.state::<DataDir>().path.join("settings.json"))?;
        *current = new.clone();
        new
    };
    overlay::set_hidden(app, false);
    set_paused(app, false);
    let _ = app.emit("settings-changed", &new);
    Ok(new)
}

/// Registers each hotkey that changed, then lets the old one go. If a new hotkey is not
/// free, all hotkeys stay as they were.
fn rebind(app: &AppHandle, old: &Settings, new: &Settings) -> anyhow::Result<()> {
    use tauri_plugin_global_shortcut::GlobalShortcutExt;

    let shortcuts = app.global_shortcut();
    let changed: Vec<_> = old
        .keys()
        .into_iter()
        .zip(new.keys())
        .filter_map(|(old, text)| {
            let (old, new) = (settings::hotkey(old), settings::hotkey(text)?);
            (old != Some(new)).then_some((old, new, text))
        })
        .collect();
    for (i, (_, key, text)) in changed.iter().enumerate() {
        if let Err(e) = shortcuts.register(*key) {
            eprintln!("hotkeys: couldn't register {text}: {e}");
            for (_, done, _) in &changed[..i] {
                let _ = shortcuts.unregister(*done);
            }
            anyhow::bail!("{text} belongs to a different app or to a different Tune hotkey");
        }
    }
    for (old, _, _) in changed {
        // An old hotkey that a different app owns was never registered. That is not an error.
        if let Some(old) = old {
            let _ = shortcuts.unregister(old);
        }
    }
    Ok(())
}

/// The classifier worker: scores the newest audio twice a second, and starts an identify
/// when the engine says so. All of it runs on this machine.
fn classify(app: &AppHandle, mut yamnet: Yamnet) {
    let history = app.state::<Capture>().history.clone();
    let mut scores = [0.0f32; SMOOTH];
    loop {
        thread::sleep(FRAME);
        if overlay::is_paused() {
            // Capture is off. Start from "no music" after a resume.
            scores = [0.0; SMOOTH];
        } else {
            let audio = history.last(1);
            // Silence isn't music. No model run, so Tune uses almost no CPU when no app plays.
            let score = if audio.iter().all(|&s| s == 0.0) {
                0.0
            } else {
                yamnet.music(&audio).unwrap_or_else(|e| {
                    eprintln!("classify: {e:#}");
                    0.0
                })
            };
            scores.rotate_left(1);
            scores[SMOOTH - 1] = score;
        }
        let mean = scores.iter().sum::<f32>() / SMOOTH as f32;
        let music = mean >= 1.0 - settings(app).sensitivity;
        if MUSIC.swap(music, Ordering::Relaxed) != music {
            #[cfg(debug_assertions)]
            eprintln!("classify: music {music} (score {mean:.2})");
            emit_state(app);
        }
        let engine = app.state::<Mutex<Engine>>();
        let ask = engine
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .tick(now_ms(), music);
        if ask {
            identify_now(app, false);
        }
    }
}

/// Sends the loudness of the music to the overlay, for the dot in the ring. It runs only
/// while there is music, and sends only a change.
fn follow_level(app: &AppHandle) {
    let history = app.state::<Capture>().history.clone();
    let mut level = Level::default();
    let mut sent = None;
    loop {
        if overlay::is_paused() || !MUSIC.load(Ordering::Relaxed) {
            (level, sent) = (Level::default(), None);
            thread::sleep(FRAME);
            continue;
        }
        let size = level.tick(&history.newest(LEVEL_TICK));
        if sent != Some(size) {
            sent = Some(size);
            overlay::set_level(app, size);
        }
        thread::sleep(LEVEL_TICK);
    }
}

/// Tells the overlay which indicator to show (DESIGN.md §3.1). `overlay::set_paused`
/// sends "paused".
fn emit_state(app: &AppHandle) {
    if overlay::is_paused() {
        return;
    }
    let state = if IDENTIFYING.load(Ordering::Relaxed) {
        "identifying"
    } else if MUSIC.load(Ordering::Relaxed) {
        "music"
    } else {
        "listening"
    };
    let _ = app.emit("state-changed", state);
}

/// Unix time in ms, as the `songs` table keeps it.
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Shows an error box (there's no console in release) and exits.
fn fail(msg: &str) -> ! {
    eprintln!("{msg}");
    platform::error_box(msg);
    std::process::exit(1);
}

/// Pause stops capture before the ring becomes a pause sign; resume shows the ring before
/// capture starts. So the ring is visible whenever capture runs (hard constraint 5).
fn set_paused(app: &AppHandle, paused: bool) {
    let cap = app.state::<Capture>();
    let mut source = cap.source.lock().unwrap_or_else(|e| e.into_inner());
    if paused {
        source.stop();
        overlay::set_paused(app, true);
    } else {
        overlay::set_paused(app, false);
        if let Err(e) = source.start(&settings(app).selection()) {
            eprintln!("capture: couldn't start: {e}");
        }
        emit_state(app);
    }
    drop(source);
    #[cfg(windows)]
    if let Some(item) = app.try_state::<PauseItem>() {
        let _ = item.0.set_text(pause_label(overlay::is_paused()));
    }
}

/// A click on the ring, the pause hotkey, and the Windows tray menu.
fn toggle_pause(app: &AppHandle) {
    // Before the first-run screen is done, capture never starts: show that screen instead.
    if !settings(app).welcomed {
        show_app(app);
        return;
    }
    set_paused(app, !overlay::is_paused());
}

fn log_apps(app: &AppHandle) {
    let cap = app.state::<Capture>();
    let source = cap.source.lock().unwrap_or_else(|e| e.into_inner());
    match source.list_apps() {
        Ok(apps) => {
            let list: Vec<String> = apps
                .iter()
                .map(|a| format!("{}{}", a.exe, if a.playing { " (playing)" } else { "" }))
                .collect();
            eprintln!("audio apps: {}", list.join(", "));
            eprintln!("capturing: {:?}", settings(app).selection());
        }
        Err(e) => eprintln!("audio apps: couldn't list: {e}"),
    }
}

/// The first selected app that plays audio now: the best guess at where a song comes from.
/// ponytail: the mixer adds the streams together, so two apps that play at the same time
/// can't be told apart. Per-stream levels would fix that.
fn playing_app(app: &AppHandle) -> Option<String> {
    let selection = settings(app).selection();
    let cap = app.state::<Capture>();
    let source = cap.source.lock().unwrap_or_else(|e| e.into_inner());
    let apps = source.list_apps().ok()?;
    apps.into_iter()
        .find(|a| a.playing && selection.wants(&a.exe))
        .map(|a| a.exe)
}

/// Fingerprints the last 8 s, asks Shazam and shows a new find as a card. Only the
/// fingerprint leaves the machine (hard constraint 3). `manual` is the hotkey or the Windows
/// tray menu: it always shows the card. The engine's own queries show a song once in 10
/// minutes (DESIGN.md §3.3).
fn identify_now(app: &AppHandle, manual: bool) {
    if manual {
        SHOW_CARD.store(true, Ordering::Relaxed);
    }
    if IDENTIFYING.swap(true, Ordering::Relaxed) {
        return;
    }
    let cap = app.state::<Capture>();
    let samples = cap.history.last(QUERY_SECS);
    let source_app = playing_app(app);
    let shazam = app.state::<Shazam>().inner().clone();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let track = identify(&app, &shazam, &samples).await;
        let manual = SHOW_CARD.swap(false, Ordering::Relaxed);
        // A pause while Shazam answered: nothing may show up now, so drop the answer.
        let paused = overlay::is_paused();
        // The engine gets the answer before the next query can start.
        let key = track.as_ref().map(|t| t.key.as_str());
        let engine = app.state::<Mutex<Engine>>();
        let new = !paused
            && engine
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .answer(now_ms(), key);
        IDENTIFYING.store(false, Ordering::Relaxed);
        emit_state(&app);
        let Some(track) = track.filter(|_| !paused) else {
            return;
        };
        if manual || new {
            found(&app, &track, source_app.as_deref());
        } else {
            eprintln!("identify: \"{}\" again, no card", track.title);
        }
    });
}

async fn identify(app: &AppHandle, shazam: &Shazam, samples: &[f32]) -> Option<Track> {
    // Pause clears the history, so a paused app also ends here.
    let Some(fingerprint) = Shazam::fingerprint(samples) else {
        eprintln!("identify: no sound from the selected apps");
        return None;
    };
    emit_state(app);
    match shazam.recognise(&fingerprint).await {
        Ok(Some(track)) => return Some(track),
        Ok(None) => eprintln!("identify: no match"),
        Err(e) => eprintln!("identify: failed: {e:#}"),
    }
    None
}

/// Saves the sighting and shows the card. The history decides if the sighting counts
/// (DESIGN.md §3.3).
fn found(app: &AppHandle, track: &Track, source_app: Option<&str>) {
    eprintln!(
        "identify: \"{}\" by {} (key: {}, from: {})",
        track.title,
        track.artist,
        track.key,
        source_app.unwrap_or("-"),
    );
    let songs = app.state::<Songs>();
    // A history failure must not hide the song.
    let favourite = songs
        .found(track, source_app, now_ms())
        .unwrap_or_else(|e| {
            eprintln!("history: couldn't save the song: {e}");
            false
        });
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(track.clone());
    show_card(app, track, favourite, true);
    // The app window loads its list again, and the row of this song flashes.
    let _ = app.emit("songs-changed", &track.key);
    spotify::wake(app);
    if let Some(url) = track.art_url.clone() {
        let (app, key) = (app.clone(), track.key.clone());
        tauri::async_runtime::spawn(async move { cache_art(&app, &key, &url).await });
    }
}

/// `found` is false for a card that the user asked to see again. It opens at once; a found song
/// first turns the ring into a note.
fn show_card(app: &AppHandle, track: &Track, favourite: bool, found: bool) {
    let card = json!({
        "key": track.key,
        "title": track.title,
        "artist": track.artist,
        "favourite": favourite,
        "found": found,
    });
    let _ = app.emit("track-identified", card);
}

/// Ctrl+Alt+H: flips the heart of the last song, and shows its card again so the new
/// heart is visible (DESIGN.md §3.2).
fn heart_last(app: &AppHandle) {
    let Some(track) = LAST.lock().unwrap_or_else(|e| e.into_inner()).clone() else {
        eprintln!("heart: no song found yet");
        return;
    };
    match app.state::<Songs>().toggle_favourite(&track.key, now_ms()) {
        Ok(favourite) => {
            show_card(app, &track, favourite, false);
            let _ = app.emit("songs-changed", ());
            spotify::wake(app);
        }
        // The user removed the song from the history.
        Err(e) => eprintln!("heart: \"{}\": {e}", track.title),
    }
}

/// Saves a song's cover in `art` and puts the path in the song's row (DESIGN.md §5.6).
/// The URL comes from Shazam's reply, and the request carries no audio.
async fn cache_art(app: &AppHandle, key: &str, url: &str) {
    match download_art(app, key, url).await {
        Ok(()) => {
            let _ = app.emit("songs-changed", ());
        }
        Err(e) => eprintln!("art: no cover for {key}: {e:#}"),
    }
}

async fn download_art(app: &AppHandle, key: &str, url: &str) -> anyhow::Result<()> {
    let path = app.state::<Songs>().art_path(key);
    if !path.exists() {
        anyhow::ensure!(url.starts_with("https://"), "the URL is not https");
        let http = app.state::<reqwest::Client>().inner().clone();
        let reply = http.get(url).send().await?.error_for_status()?;
        let kind = reply.headers().get(reqwest::header::CONTENT_TYPE);
        let image = kind.is_some_and(|k| k.as_bytes().starts_with(b"image/"));
        anyhow::ensure!(image, "the reply is not an image");
        let bytes = reply.bytes().await?;
        anyhow::ensure!(bytes.len() <= MAX_ART, "the image is too large");
        std::fs::write(&path, &bytes)?;
    }
    app.state::<Songs>().set_art(key, &path.to_string_lossy())?;
    Ok(())
}

/// The Windows system tray icon and menu. macOS uses its Dock icon instead.
#[cfg(windows)]
fn tray(app: &App) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let item = |id: &str, text: &str| MenuItem::with_id(app, id, text, true, None::<&str>);
    let pause = item("pause", pause_label(false))?;
    let menu = Menu::with_items(
        app,
        &[
            &item("open", "Open")?,
            &PredefinedMenuItem::separator(app)?,
            &item("identify", "Identify now")?,
            &pause,
            &PredefinedMenuItem::separator(app)?,
            &item("quit", "Quit")?,
        ],
    )?;
    app.manage(PauseItem(pause));

    let mut builder = TrayIconBuilder::with_id("tune")
        .tooltip("Tune")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show_app(app),
            "identify" => identify_now(app, true),
            "pause" => toggle_pause(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_app(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

#[cfg(windows)]
fn pause_label(paused: bool) -> &'static str {
    if paused {
        "Resume"
    } else {
        "Pause"
    }
}

/// Three hotkeys from the settings: identify the song now, flip the heart of the last song,
/// and pause. Debug builds only: Ctrl+Alt+D writes the last 10 s of captured audio to a
/// WAV in the temp folder, and Ctrl+Alt+T shows a test card.
fn hotkeys(app: &App) -> anyhow::Result<()> {
    use tauri_plugin_global_shortcut::{Builder, GlobalShortcutExt, ShortcutState};
    #[cfg(debug_assertions)]
    use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut};

    #[cfg(debug_assertions)]
    let key = |code| Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), code);
    #[cfg(debug_assertions)]
    let (dump, test_card) = (key(Code::KeyD), key(Code::KeyT));

    app.handle().plugin(
        Builder::new()
            .with_handler(move |app, shortcut, event| {
                if event.state() != ShortcutState::Pressed {
                    return;
                }
                // The user can change the three hotkeys, so each press reads them again.
                let now = settings(app);
                let [identify, heart, pause] = now.keys().map(settings::hotkey);
                let pressed = Some(*shortcut);
                if pressed == identify {
                    identify_now(app, true);
                }
                if pressed == heart {
                    heart_last(app);
                }
                if pressed == pause {
                    toggle_pause(app);
                }
                #[cfg(debug_assertions)]
                if shortcut == &dump {
                    dump_wav(app);
                }
                #[cfg(debug_assertions)]
                if shortcut == &test_card {
                    found(app, &test_track(), None);
                }
            })
            .build(),
    )?;
    let now = settings(app.handle());
    #[allow(unused_mut)]
    let mut keys: Vec<_> = now
        .keys()
        .into_iter()
        .filter_map(settings::hotkey)
        .collect();
    #[cfg(debug_assertions)]
    keys.extend([dump, test_card]);
    // One at a time: a hotkey that another app owns must not take the others with it.
    for key in keys {
        if let Err(e) = app.global_shortcut().register(key) {
            eprintln!("hotkeys: couldn't register {key}: {e}");
        }
    }
    Ok(())
}

/// A card with no song and no Shazam request, to check the card over any window. It goes
/// through the real history, so the heart works and one "Test card" row stays in `songs`.
#[cfg(debug_assertions)]
fn test_track() -> Track {
    Track {
        key: "tune-test-card".into(),
        title: "Test card".into(),
        artist: "Tune debug build".into(),
        album: None,
        art_url: None,
        preview_url: None,
    }
}

#[cfg(debug_assertions)]
fn dump_wav(app: &AppHandle) {
    let samples = app.state::<Capture>().history.last(10);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!("tune-{stamp}.wav"));
    match audio::dump::write_wav(&path, &samples) {
        Ok(()) => eprintln!("dump: wrote {}", path.display()),
        Err(e) => eprintln!("dump: failed: {e}"),
    }
    log_apps(app);
}

#[cfg(all(test, windows))]
#[test]
fn only_a_portable_file_beside_the_exe_selects_local_data() {
    let dir = std::env::temp_dir().join(format!("tune-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    let exe = dir.join("Tune.exe");
    let marker = dir.join("portable");
    assert_eq!(portable_dir(&exe).unwrap(), None);
    std::fs::create_dir(&marker).unwrap();
    assert_eq!(portable_dir(&exe).unwrap(), None);
    std::fs::remove_dir(&marker).unwrap();
    std::fs::write(&marker, []).unwrap();
    assert_eq!(portable_dir(&exe).unwrap(), Some(dir.join("data")));
    std::fs::remove_file(marker).unwrap();
    std::fs::remove_dir(dir).unwrap();
}
