# Tune: design doc

**Draft v0.11 · Windows and macOS · Status: M0 to M6 built on Windows; M7 (macOS 14.2 or later) built on an Apple Silicon Mac, manual test open**

| | |
|---|---|
| Owner | Adam Tweedie |
| Stack | Tauri v2 · Rust · React + TypeScript |
| Repo | `tune-song-overlay` |
| Licence | GPL-3.0 (required because Shazam signature code is adapted from SongRec) |
| Visual reference | [`docs/pixel-ring.html`](./pixel-ring.html) for the look: the overlay, the colours, and a small copy of the app window. [`docs/mockup.html`](./mockup.html) for what is on each screen of the app window and where. Open them in a browser. The colours, the corners and the overlay in `mockup.html` are the old ones. |

A small desktop app for Windows and macOS that listens to the sound coming out of the apps you choose, and quietly pops up the song name in the bottom-right corner whenever it recognises one, whether that's in a film, a series or a YouTube video.

---

## 1. Overview

Streaming apps rarely tell you what song is playing in a scene. Shazam can, but you have to reach for your phone or click a button at the right moment. Tune does this automatically, on the same screen, without getting in the way of what you're watching.

### Goals

- Identify songs playing in selected apps automatically, with no clicks needed.
- Show a small, discreet card in the bottom-right corner when a song is found, including over fullscreen video.
- Always show a small ring in the corner while capture is running.
- Let the user heart a song straight from the card to save it to Favourites.
- Keep a permanent history of every song found: one entry per song, with how many times it's been found.
- Search and sort History and Favourites.
- Be private by design: speaker output only, local music detection, no raw audio leaves the machine.
- **Zero cost, no accounts, no API keys.** It works out of the box. The Spotify playlist (§5.7) is the one option that needs an account, and it is off by default.

### Non-goals (for now)

- Linux support, and macOS before 14.2 (process taps arrived in 14.2).
- Identifying songs from the microphone or the room.
- Recognising individual browser tabs. Capture works per app, not per tab.

**Decision (M7, 2026-12-05): Tune runs on macOS too.** Adam asked for the port. It is milestone M7 (§9). Windows stays the first platform and keeps its code and its sections; the macOS parts are in "macOS (M7)" subsections of §5.1, §5.2 and §5.5, and in the notes of §3. A Mac needs macOS 14.2 or later. The Apple Silicon build is the one that was tested. The audio-capture layer was abstracted from the start, so the Mac backend sits behind the same `AudioSource` trait.

---

## 2. Privacy principles (hard constraints)

These are not negotiable. Every component must meet them.

| Rule | Meaning |
|---|---|
| **Speaker only** | Audio comes only from WASAPI *process loopback* of the selected apps' output. The app never opens an input device and never asks for microphone permission, so the Windows mic-in-use indicator never lights up. On macOS the same rule is met by Core Audio *process taps* of the selected apps (§5.1). |
| **Your apps only** | Capture is scoped per app. Calls and apps the user hasn't selected (Teams, Discord, Zoom, etc.) are never captured. |
| **Local detection** | Whether audio is music or speech is decided on-device by a bundled YAMNet model. Anything that isn't music is discarded straight away. |
| **Fingerprints out** | Only a compact audio fingerprint is sent to the recognition service, never raw audio. |
| **Memory only** | Audio exists only in a ~12 s in-memory ring buffer that is continuously overwritten. It is never written to disk in release builds. (A debug-only WAV dump for development is allowed, behind `#[cfg(debug_assertions)]`.) |
| **Always visible** | The ring is on screen whenever capture is running. A pause sign in its place, or nothing, means that nothing is being listened to. |

**Decision (M7): the rules are the same on macOS.** The only permission Tune asks for there is "System Audio Recording Only" (`NSAudioCaptureUsageDescription` in `Info.plist`). Tune never asks for the microphone, and never for Screen Recording (ScreenCaptureKit was not used, because it needs that permission). The microphone indicator in the menu bar never lights up. The "Always visible" rule holds with the overlay of §5.5.

**Decision (M5.5): a song clip is not captured audio.** A click on a row's clip control (§3.4) makes one request to Apple's CDN for that clip, as the cover download does. No captured audio leaves the PC, and nothing goes out until the user clicks. WebView2 can keep the clip in its cache on disk. "Memory only" is about the audio that Tune captures; the clip is Apple's public file. Adam accepted this reading on 2026-10-05.

**Decision (2026-12-12): the Spotify playlist sends titles and artists.** Only after the user connects (§5.7): the title and the artist of each song that goes to the playlist. Never audio, and never a fingerprint.

---

## 3. User experience

See `docs/pixel-ring.html` for the look and the overlay, and `docs/mockup.html` for the layout and behaviour of the app window.

### 3.1 Corner ring and song card

A single overlay window in the bottom-right corner of whichever monitor has the active window. It's always on top and **never takes focus**, so it can't knock a video out of fullscreen.

**Decision (2026-12-12): the pixel ring.** Adam approved the prototype in `docs/pixel-ring.html`. It replaces the 18 px ring of M3. The ring is 28 square pixels of 3 px, in a box of 45 px, and it is mostly hollow so it stays low-key over a film. The same 28 pixels travel to make each sign.

| State | Look |
|---|---|
| **Listening** | Capture running, no music detected. A cream ring. One orange pixel walks round it. |
| **Hearing music** | Classifier says music. The ring holds still in fire colours (yellow at the top to red at the bottom). A dot in the middle follows the loudness of the music, in four sizes. |
| **Identifying** | Fingerprint sent, waiting for a result. The five colours chase each other round the ring. |
| **Matched** | The ring becomes a music note for 1.1 s. Then a small dark card opens from the edge of the screen, with **only the song title and artist**, plus a heart button. No album art, no album name, no "Now playing" label. It stays ~6 s (the timer pauses while hovered), then the ring comes back. A 3 px stripe in the five colours along the bottom edge gets shorter: the countdown. |
| **Paused** | Capture stops completely and the ring becomes a pause sign. With the cursor on it, a play sign. After 5 s in a pause the sign turns grey and half see-through, so it is less in the way. The cursor on it brings the full sign back. |

Colours, in the overlay and in the app window: `#FFD800`, `#FFAF00`, `#FF8205`, `#FA500F`, `#E10500`, cream `#FFF6DF`, ink `#1E1A17`. Font: Segoe UI Variable (the system font on macOS). All motion respects `prefers-reduced-motion`.

- **A click on the ring pauses or resumes** (2026-12-12; it replaces the click-through indicator).
- **A button opens the app window.** It slides out next to the ring while the cursor is on the ring or on the button, and goes back as soon as the cursor leaves, also after a click. The rest of the overlay stays click-through.
- **The dot** (`level.rs`): each 50 ms, the loudness of the newest 50 ms, placed between the quietest and the loudest level of the last seconds. So a quiet score and a loud video beat the same. The dot grows at once and shrinks one size each 50 ms. Rust sends `level-changed` only when the size changes.
- **Before the first-run screen is done there is no overlay** (§3.7).

**As built (M7): on macOS** the corner is the corner of the screen that has the front app's window, in the visible frame (below the menu bar, above the Dock). When that window fills its screen (a full-screen video), the corner is the real corner of the screen, and a top corner sits below the notch. See §5.5.

### 3.2 Hearting a song from the card

- Clicking the card (or its heart) toggles the song in **Favourites**. The heart fills in with a tiny scale "pop", and **nothing else happens**: no toast and no "Saved" text.
- If the song is already a favourite, the card appears with the heart already filled in.
- Hovering the card pauses its fade-out timer.
- Clicking must **not** take focus from the video (`WS_EX_NOACTIVATE`; a non-activating panel on macOS), so the player stays fullscreen.
- Only the card is clickable while it is visible. Without the card, the ring and its button are (§3.1).
- Hotkey `Ctrl+Alt+H` (the same keys on a Mac keyboard: Ctrl+Option+H) hearts or un-hearts the most recent match. Songs can also be hearted later from History.
- **Decision (M5): `Ctrl+Alt+H` shows the card of that song again**, with the new heart. With no card, the user can't see what the hotkey did. "The most recent match" is the last song that got a card in this run of Tune, so the hotkey does nothing between a start and the first song. The card opens at once, with no note before it.

### 3.3 When a song is found again

- **Same track still playing, or back within 10 minutes:** nothing happens. No card and no count change.
- **Found again later:** the card shows as normal (heart pre-filled if it's a favourite). The existing row is updated: `last_found_at = now` (it moves to the top), `last_source_app` updates, and `times_found += 1`.
- **Decision (M3): a manual identify (`Ctrl+Alt+I`) always shows the card**, also inside the 10 minutes. The count rule stays: the same song again in less than 10 minutes doesn't change its row.
- The **Found ×N** count appears only in the app window, never on the overlay card.
- Nothing is ever deleted automatically. The user can remove a song manually: a right-click on its row (or the context-menu key) shows "Remove … from your history?" with Cancel and Remove.

### 3.4 App window

Tabs: **History**, **Favourites**, **Apps**, **Settings**.

**Decision (2026-12-12):** the window starts out of the way. The button next to the ring, the Dock icon (macOS), the taskbar button (Windows) and a second start of Tune show it, on the tab it was on. A close puts it away and Tune goes on. **Settings is a fourth tab**: the mockup has no settings screen.

- **History:** every song ever found, one row per song. **Favourites:** songs with a heart. Both lists use the same row design.
- **Row:** cover art · title · artist · album · source-app pill · Spotify / YouTube search links · last found (day + time) · **Found ×N** · clip control · heart toggle.
- **Song clip (M5.5):** a round button left of the heart plays Apple's free clip of that song (30 to 90 s), so the user can check that the match is correct. A ring of pixels round the stop sign shows the progress.
  - One clip plays at a time. A click on a different row starts that clip. A click on the clip that plays stops it: there is no pause, no seek and no volume control (`PREVIEW_VOLUME` in `usePreview.ts` is the one knob).
  - At the end of the clip the control goes back to idle.
  - A song with no clip has an empty place there, so the hearts stay in line. A clip that does not load loses its control until the window loads again, with no error text.
  - The clip stops when its row leaves the screen (a different tab where the song is not in the list, a search, a remove), when the window hides, and when Tune quits. A close only hides the window and the page stays "visible", so Rust sends `app-hidden`.
  - A song from before M5.5 has no clip until Tune finds it again (§5.6). Not built: a lookup for those songs, and a clip on the overlay card (the card sits over a film that plays the song).
  - The policy of the window names one media host: `media-src https://audio-ssl.itunes.apple.com` in `tauri.conf.json`. Checked in a production-style build: the clip plays, and a media file from a different host is blocked.
- **Search box** (above the lists; hidden on the Apps tab): matches title, artist, album or source app as you type, and highlights the matching text. Tab counts show matches out of the total, e.g. `3/48`.
- **Sort menu:** Last found (default) · First found · Most found · Title A–Z · Artist A–Z. When sorting by First found, rows show the first found date instead. Search and sort apply to both tabs. The sort choice is remembered between launches.
- Empty states: "No songs found yet." / "No favourites yet. Click ♡ on a song card to save it here." / "No songs match "…"."
- Export to CSV: a button on the Settings tab. It writes all songs to `tune-songs.csv` in the Downloads folder and shows the file in Explorer. No save dialog, so no dialog plugin. On macOS the file shows in Finder. M6 kept this (Adam did not answer the question; Claude took the default).

**Decision (2026-12-12): the app window has the pixel look too.** Adam asked for the whole UI to match the ring.

- The window is light: a cream ground, flat colours, square corners. The selected tab has the stripe of the song card. The old dark colours and the coral accent are gone, and there is no dark version.
- The title bar is orange. macOS: a transparent title bar over an orange window. Windows 11: `DWMWA_CAPTION_COLOR`. Windows 10 has no such colour, so its title bar stays white.
- `src/pixels.ts` has the shapes and the five colours for both windows. `src/app/icons.tsx` draws each icon from square cells: no icon files and no pixel font.
- The clip control is the ring in small: its 24 cells fill up clockwise while the clip plays, round a stop sign.
- A heart that is off is an outline, so the state is not only a colour. A song with no cover shows the note of the overlay on one of the four lighter colours; an app shows its first letter on one.

### 3.5 Apps tab: choosing what to listen to

Two modes:

- **Only these apps** (default): checkboxes. Pre-filled with apps currently playing audio (from Windows audio sessions) plus previously chosen apps. Suggested defaults: the browser, VLC, and the Netflix / Prime Video / Disney+ apps.
- **All apps except**: capture everything apart from an exclusion list. Teams, Discord, Zoom, Slack and Skype are excluded by default and flagged as call apps.

Apps are matched by executable name (e.g. `chrome.exe`). Show a "Playing now" marker for apps with an active audio session.

**As built (M7): on macOS** an app is its lowercase bundle id (e.g. `com.google.chrome`), not an executable name, and `settings.json` keeps these ids. Rust gives the display name from the running app (`NSRunningApplication`), and the app window falls back to its table and then to the last part of the id. The default ticks are Safari, Chrome, Edge, Firefox, Brave, Opera, Vivaldi and VLC. The call apps are FaceTime, Discord, Teams (new and classic), Skype, Slack and Zoom: ticked in "All apps except" by default and flagged. An app that is not a Mac app (a daemon or a command-line tool such as `afplay`) shows by its lowercase executable name, and only while it plays: macOS has a dozen silent ones that nobody wants to pick. See §5.1.

**As built (M5).** The list is the apps with an audio session now, plus each app that is ticked in one of the two modes. It reloads each 2 s while the tab is open. A change starts capture again with the new apps. Ticked by default in "Only these apps": Chrome, Edge, Firefox, Brave, Opera, Vivaldi and VLC. A streaming app (Netflix, Prime Video, Disney+) shows in the list when it plays, and the user ticks it there: their executable names are not in the code. An app shows a short name from a small table, or its file name. A call app that plays shows "Playing now", not the mockup's "In a call": Tune can't know that a call is on.

**Decision (2026-12-12): no row for an app that is not installed.** Tune ticks the default apps and the call apps by itself, so the list had rows for apps that the user never had. Such an app now has a row only if it is installed or has an audio session. Its tick stays in `settings.json`, so if the user installs it later, it shows with its tick on and needs no visit to this tab. An app that Tune does not know is still never ticked by itself in "Only these apps" (hard constraint 2); "All apps except" is the mode for that. An app that the user ticked always has a row. The hint counts the rows with a tick. `platform::installed` does the check: Launch Services on macOS; on Windows the "App Paths" registry key, the Store links in `%LOCALAPPDATA%\Microsoft\WindowsApps`, and the usual install folders. A copy on Windows in an unusual folder that is not registered shows only while it has an audio session. On macOS, an app with no Dock icon (the login window, Control Centre, Siri, a menu bar app) shows only while it plays or if the user ticked it, as a command-line tool does. Windows has the same rule, with the taskbar button in place of the Dock icon; an app that Tune ticks by itself shows there whenever it has an audio session. This changes the list only, not what Tune captures.

### 3.6 App icon and settings

- **Decision (2026-12-12): a normal app icon, and no tray icon.** Adam asked for the Dock icon instead of the menu bar icon. The app icon is the pixel ring (`icons/icon.svg`).
  - **macOS:** Tune has a Dock icon and the standard menus. A close hides the window. Quit is in the menu (Cmd+Q) and in the Dock.
  - **Windows:** Tune has a taskbar button. A hidden window has none, so the window starts minimised and a close minimises it. Claude chose this; Adam did not answer it point by point.
  - **Quit** is also a button on the Settings tab. Windows needs it, because a close does not stop Tune there.
  - The tray menu's "Identify now" is the hotkey only.
- **Settings:** card duration, corner position, sensitivity, hotkeys (`Ctrl+Alt+M` pause, `Ctrl+Alt+I` identify now, `Ctrl+Alt+H` heart last match), start with Windows.
- **As built (M7): on macOS** the switch is "Start at login". The hotkeys are the same keys (Ctrl+Alt on Windows is Ctrl+Option on a Mac keyboard).
- **As built (M5):** card time (2 to 15 s), corner (four choices) and sensitivity (0.2 to 0.8; music plays when the mean score is `1 - sensitivity` or more, so the default 0.5 is M4's threshold).
- **Decision (M5, replaced): the hotkeys are fixed.** Each hotkey registers on its own, so a hotkey that a different app owns does not stop the others. "Start with Windows" arrives in M6 with autostart.
- **As built (M6): "Start with Windows"** (on macOS "Start at login", §5.6) is a switch on the Settings tab and on the first-run screen, off by default. `tauri-plugin-autostart` writes the Run key of the current user, and that key is the only record: `settings.json` has no field for it. Tune starts with no window, so the autostart needs no argument. Adam did not answer the question about the default; Claude took "off".
- **As built (M6): one Tune at a time** (`tauri-plugin-single-instance`). A second start shows the app window of the first Tune and then stops. macOS itself does not start a second one: it sends `RunEvent::Reopen` to the first, and Tune shows the window on that too (2026-12-12). A debug build and an installed Tune have the same identifier, so `npm run tauri dev` shows the window of an installed Tune that runs: quit that Tune first.
- **Decision (2026-11-16): the user can change the three hotkeys.** `settings.json` keeps them as text (`key_identify`, `key_heart`, `key_pause`; the defaults are the keys above). In the Settings tab, a click on a hotkey and then a key press sets a new one. A hotkey needs Ctrl or Alt, and the key is a letter, a digit or an F key. Tune registers the new hotkey before it saves: if a different app owns that hotkey, the old one stays and the tab says why. The tab also marks a hotkey that did not register at the start. The two debug hotkeys stay fixed.

**Order of the tab (2026-12-12, Adam asked for it):** Spotify, corner, autostart, CSV export, Quit. The hotkeys and the two sliders (card time and sensitivity) are in "Advanced settings" at the bottom, closed at first. Its heading says so if a different app uses a hotkey.

**Spotify (2026-12-12).** Settings has a "Spotify" field: a client ID and **Connect**. Below it, "How to get a client ID" opens the steps in the tab (the same steps as in the README), with a button for Spotify's dashboard. It goes away after the login. While the browser shows Spotify's login page, the button is **Cancel**. After the login it is **Disconnect**, and "Songs to save" in the same section chooses "Favourites" (the default) or "All songs". The text of the field says why something did not work. A song that Tune did not find on Spotify says "Not found on Spotify" in its row.

### 3.7 First run (M6)

The mockup has no first-run screen. Adam picked the look on 2026-11-23: two steps, with "1/2" and "2/2" as the step labels (https://claude.ai/artifact/1UjGejGPALmnxFQrh7vmgE, option B).

- **Step 1, "What Tune listens to":** only the apps you tick and never the microphone; only a fingerprint goes to Shazam; no audio on disk (12 s in memory); the ring shows whenever Tune listens.
- **Step 2, "Pick your apps":** the list of the Apps tab ("Only these apps"), the "Start with Windows" switch, Back, and "Start listening".
- `settings.json` has `welcomed` (default `false`). While it is `false`, the app window shows this screen in place of the tabs, and the window opens at each start.
- **Decision (M6): Tune does not capture before the user clicks "Start listening".** Until then Tune is paused: no capture and no overlay (hard constraint 5 holds). The pause hotkey shows the app window and starts nothing. The `finish_welcome` command is the only way to set `welcomed`; `set_settings` keeps the old value. Adam did not answer this question; Claude took the private side.
- A PC with a `settings.json` from before M6 shows the screen one time, because the field is new.
- **Step 2 does not scroll as a whole** (Adam, 2026-11-23). The heading stays at the top, and the "Start with Windows" row and the buttons stay at the bottom. Only the app list scrolls, in its own box. Below about 410 px of window height the screen scrolls as a fallback, so each control stays in reach.
- **Installer (M6):** for the current user, in `%LOCALAPPDATA%\Tune`, with no administrator rights. It shows the GPL and installs `LICENSE` and `yamnet-LICENSE.txt`. The uninstaller removes the `Tune` value of the Run key. Its "delete app data" option removes the WebView2 data (`com.adamtweedie.tune`) but not `%APPDATA%\Tune`, so the song history stays; the README says so.
- **Installer (M7):** on macOS Tune is an `.app` in a `.dmg`, with no installer and no administrator rights. See §7.
- Since 2026-12-12 a paused Tune shows its overlay, so `taskkill /PID` with no `/F` should stop it too (not tested). Before the first-run screen is done it does not.

---

## 4. Architecture

All audio work happens in the Rust backend. The React frontend only displays results. It receives events from Rust (`state-changed`, `track-identified`, `level-changed`, `overlay-hover`, `songs-changed`, `spotify-changed`, `settings-changed`, `app-hidden`) and sends commands back (`toggle_favourite`, `set_boxes`, `toggle_pause`, `open_app`, `quit`, `list_songs`, `remove_song`, `export_csv`, `open_search`, `list_apps`, `get_settings`, `set_settings`, `dead_hotkeys`, `finish_welcome`, `get_autostart`, `set_autostart`, `spotify_status`, `connect_spotify`, `disconnect_spotify`, `open_spotify_dashboard`). Identify is on a hotkey, not a command. The frontend uses `@tauri-apps/api` for both.

```mermaid
flowchart LR
  subgraph Win[Windows]
    A1[chrome.exe] --> L1[Per-app loopback]
    A2[vlc.exe] --> L2[Per-app loopback]
  end
  L1 --> MX[Mixer]
  L2 --> MX
  MX --> RS[Resample to 16kHz mono]
  RS --> RB[(Ring buffer ~12s)]
  RB --> CL[YAMNet classifier - local]
  CL -->|music score| EN{Engine}
  EN -->|time to query| FP[Fingerprint - local]
  FP -->|fingerprint only| API[(Recognition service)]
  API --> EN
  EN -->|events| OV[Overlay window]
  EN --> DB[(SQLite)]
```

Threads: one capture thread per selected app, one DSP/classifier worker, and one Tokio task for the engine and network calls. Capture threads push into a lock-free ring buffer. Nothing downstream may block them.

---

## 5. Components

### 5.1 Audio capture: `audio/`

- Use **process loopback**: `ActivateAudioInterfaceAsync` with `AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK` and `PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE`. This captures an app and its child processes, which matters for browsers.
- "Only these apps" mode: one stream per selected app, mixed together.
- **Decision (M5): "All apps except" does not use `PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE`.** One exclude stream leaves out one process tree. With two excluded apps (Teams and Discord), each of the two streams has the other app in it, and the only way to remove both is the whole-system mix, which hard constraint 2 forbids. So this mode also uses include streams: one for the top process of each app that has an audio session and is not excluded (`except_roots` in `watcher.rs`, each 2 s). It leaves out a session below an excluded app with any name (the new Teams plays from a WebView2 child process), a tree that has an excluded app in it, and a tree that has a different target in it (Explorer). A browser that an excluded app started stays out until the browser starts again: the safe side.
- **Decision (M5.5): Tune never captures its own process tree, and never lists it.** The app window plays song clips from Tune's own WebView2 processes (checked: `tune.exe` → `msedgewebview2.exe` → the audio process). Without a rule, "All apps except" captures the clip and finds the song again, and so does "Only these apps" with `msedgewebview2.exe` ticked. `outside_tree` in `watcher.rs` takes the roots of both modes and leaves out a root in Tune's tree, and a root above Tune (a stream takes the whole tree below its root). `list_apps` leaves out a session in Tune's tree, so the Apps tab shows no row for the clip. A WebView2 of a different app stays an app like any other.
- Each stream targets the **root process** of a selected app: a process whose parent is not the same executable. The process tree mode then covers its children (browser audio plays from a child process).
- The app picker enumerates audio sessions via `IAudioSessionManager2`, on render endpoints only.
- Watch for selected apps starting and stopping, and (re)open streams accordingly. M1 polls the process list every 2 s.
- Per-app capture should survive output-device changes (headphones plugged in, Bluetooth connecting). **Verify this in M1.**
- Expose a platform-neutral `AudioSource` trait (start, stop, list apps). Streams write into a shared `History`.
- **Decision (M1): the `windows` crate directly, not `wasapi`.** Both are thin layers over the same API, so performance is the same. `wasapi` 0.24 depends on `windows` 0.62 while Tauri uses 0.61, which would compile two copies of the bindings. Its application-loopback example also reads into a growing `VecDeque`, and our capture loop must not allocate. We need the `windows` crate anyway for sessions, process lists and the overlay.
- **Gotcha:** wrap the activation `PROPVARIANT` in `ManuallyDrop`. The `windows` crate's `Drop` for it calls `PropVariantClear`, which frees the blob pointer (our stack) and corrupts the heap (`STATUS_HEAP_CORRUPTION`).
- Check the Windows build at startup (`RtlGetVersion`, build 19041 = Windows 10 2004 or later). Show a clear message if it's unsupported.

#### macOS (M7)

Code: `audio/macos/{mod,ca,processes,tap,watcher,resample}.rs`. `MacSource` implements `AudioSource`; `audio::PlatformSource` names the source of the platform.

- **Decision (M7): Core Audio process taps** (macOS 14.2 or later). Each tap is `CATapDescription` → process tap → private aggregate device → IOProc. ScreenCaptureKit was not used: it needs the Screen Recording permission, and a process tap needs only "System Audio Recording Only".
- **One tap for each selected app**, unmuted (the user still hears the app). The tap holds all the audio process objects that the app owns, as a stereo mixdown.
- **Decision (M7): the aggregate device holds only the tap, and no real device.** Apple's sample adds the default output device as a sub-device for its clock. With a headset, that device has a microphone as an input stream, so the aggregate would bring a microphone in: hard constraint 1. With no device in it, the tap is not tied to one output device either, so it should follow the app when the user switches to headphones (not tested yet, §10).
- **A tap exists only for an app that plays.** Seen on macOS 26: a tap on a silent app runs no IO cycles. Once it runs, the IO goes on through pauses. The watcher (`watcher.rs`) looks at Core Audio's process list each 2 s, starts a tap for an app that plays, and drops it after 60 s without playing, so silent apps cost nothing. It also makes a new tap when the app's set of process objects changes, when the aggregate device's sample rate changes, or when the IO stalls while the app plays (an audio server restart, say).
- **Ownership by `responsibility_get_pid_responsible_for_pid`.** Core Audio lists a process object for each process, and a browser plays from helper processes. Chrome's helper is a child of Chrome, but Safari's audio comes from `com.apple.WebKit.GPU`, an XPC service whose parent is launchd, so the parent process doesn't lead to Safari. macOS itself knows which app is responsible for each process, and this call reads it. It is private, but exported by libSystem since macOS 10.14 and used by Chromium and LLDB (risk in §10).
- **App ids.** An app is its lowercase bundle id; the display name comes from the running app. A process whose owner is not an app (a daemon, or a command-line tool) is its owner's lowercase executable name (`afplay`), and is listed only while it plays.
- **Decision (M7): "All apps except" takes apps only, and builds from included processes.** It never makes a global tap that excludes some processes, which would be the whole-system mix that hard constraint 2 forbids. FaceTime plays its call audio from `avconferenced`, a daemon that is no app and that no exclusion list names, and a call app could do the same. Each app that is not excluded gets its own tap; a daemon or a tool is left out in this mode. **After the review (M7):** a process is also out when its own bundle id, the bundle id of an `.app` folder its executable sits in, its executable name, or any process above it (parent pid) is excluded. One such process keeps its whole app group out: Discord started from Terminal keeps all of Terminal out. The safe side, as on Windows (`except_roots`). "Only these apps" with Terminal ticked captures what Terminal started, as a Windows process tree does.
- **Tune's own processes are never listed or captured** (the macOS side of the M5.5 decision). The app window plays clips from WebKit processes. Tune's processes are the ones macOS holds Tune responsible for. Under `tauri dev` the terminal is the responsible process for Tune, and a WebKit process that shares the terminal as its responsible process is counted as Tune's too (handled in `is_tune`).
- **Decision (M7): resampling is Tune's own on macOS.** A tap delivers the device's rate (44.1, 48, 96 kHz…), unlike Windows, which converts for us (§5.2). `resample.rs` is a pure-Rust polyphase windowed-sinc filter with a Kaiser window: flat to 7 kHz, nothing above 8 kHz (the output Nyquist), about 95 dB of measured alias rejection. YAMNet reads to 7.5 kHz and the Shazam signature to about 5.5 kHz. It allocates everything in `new`, so `process` can run in the IOProc with no allocation, lock or blocking.
- **Permission.** Tune checks it with TCC's `TCCAccessPreflight` (private, read only, never shows the prompt; the first tap does) and logs a line if the user said no. Capture still starts, because the taps then give silence and work once the user allows Tune and starts it again. The watcher also logs a line when a playing app's tap hears only zeros for 4 s.
- **Start check.** `tauri.macos.conf.json` sets `minimumSystemVersion` 14.2, so an older Mac gets macOS's own refusal for `Tune.app`. `unsupported()` ("Tune needs macOS 14.2 or later to capture app audio", an `osascript` alert from `platform.rs`) covers a binary that starts with no bundle; the two tap functions are looked up at run time (`dlsym`), so that binary starts on an older macOS.
- **Watcher (M7).** A tap whose IO does not run is made again after 4 s, then twice as long each time up to 120 s. An app that played in the last 60 s gets its tap back in the same scan when its processes or the output rate change.
- Hardware test (`cargo test captures -- --ignored --nocapture`): `afplay` (selected, 440 Hz) and `osascript` (not selected, 1000 Hz) play together; the capture must hold the first and not the second. It needs the System Audio Recording permission for the terminal that runs it, and no Python.

### 5.2 Format and mixing: `audio/mixer.rs`

*This section is Windows. On macOS Tune resamples itself: see "macOS (M7)" in §5.1. The mixer is shared.*

**Decision (M1): Windows does the resample, not `rubato`.** A process-loopback client has no mix format (`GetMixFormat` returns `E_NOTIMPL`), so the audio engine always converts to the format the app asks for. We ask for **16 kHz mono f32** with `AUTOCONVERTPCM | SRC_DEFAULT_QUALITY`: one resample by Windows instead of two, less CPU and one fewer crate. YAMNet and the Shazam signature both expect 16 kHz mono.

Each capture thread pushes into its own lock-free SPSC queue (`ringbuf`, 2 s). A mixer thread wakes every 50 ms and adds exactly as many samples as wall-clock time says are due. A stream that is short contributes silence, so the 12 s `History` always stays in real time, even when no selected app plays. A stream more than 0.5 s ahead loses its oldest samples, so clock drift can't build up latency.

**As built (M7): on macOS** the same mixer drains one queue for each tap (`watcher.rs` takes the place of the Windows watcher). The IOProc downmixes to mono, resamples to 16 kHz and pushes into a 2 s queue. A tap that is short contributes silence, as on Windows.

### 5.3 Music classifier: `classify.rs`

- YAMNet (521 AudioSet classes, Apache-2.0) as ONNX in `src-tauri/models/yamnet.onnx` (15 MB), compiled into the exe (`include_bytes!`) and run with the `ort` crate. Fully offline.
- **Decision (M4): the model file comes from Google's official weights**, not from another person's export. `scripts/yamnet_to_onnx.py` reads `yamnet.h5` (it checks the SHA-256) and writes the 27 convolutions out by hand with `h5py` + `onnx`. No TensorFlow and no `tf2onnx` install. The licence notice is `src-tauri/models/yamnet-LICENSE.txt`. The size is 15 MB because the weights are 32-bit floats; the 4 MB TFLite file has 8-bit weights.
- **Decision (M4): Tune makes the log-mel patch itself** (`log_mel`, with `rustfft`), so the model has only convolutions. It is a port of YAMNet's `features.py`: 25 ms periodic Hann window each 10 ms, 512-point FFT, 64 HTK mel bands from 125 to 7,500 Hz, `ln(mel + 0.001)`. A unit test holds it to reference values from a numpy port of `features.py`.
- One patch is 96 frames (0.975 s of audio). The worker scores the newest patch each 0.48 s and reads the *Music* class score (class 132).
- **Decision (M4): Music score only.** *Speech* is not a negative signal: dialogue with no music already scores near 0 for Music (speech 0.98 → music 0.00 in the check), and a second untuned number makes the gate harder to adjust. Add it if the film test shows queries in dialogue-only scenes.
- Smoothed over 3 s (the mean of 6 scores). Music counts as present when the mean is ≥ 0.5 (a constant until the sensitivity setting in M5). Debug builds log each change with the score.
- A patch that is all zeros gets no model run, so Tune uses almost no CPU when no selected app plays.
- ONNX Runtime uses one thread. More threads would spin while they wait.
- Budget: well under 1% CPU. Measured on a release build (16 logical cores): 1.0% of one core with no sound, 1.7% of one core while music plays.
- The release exe is 47 MB: 15 MB of weights plus ONNX Runtime. 16-bit weights would halve the model; look at that in M6 if the installer size matters.
- **Measured (M6):** the NSIS installer is 21.0 MB (`Tune_0.1.0_x64-setup.exe`), and the exe is 47.6 MB. Adam's decision of 2026-11-17 stands: keep the 32-bit weights, and look at 16-bit weights only if this size is a problem.
- Checks: a real song scored 0.63 to 0.97 for each patch, text-to-speech 0.00, silence 0.00. `a_real_song_is_music` repeats the first check with `TUNE_TEST_PCM`.

### 5.4 Fingerprint + recogniser: `recognise/`

- A small `Recogniser` trait: it takes a fingerprint (never raw audio) and returns `Option<Track>` (title, artist, album, cover-art URL, links, track ID). There's only one implementation (Shazam). The trait just keeps Shazam-specific code isolated so it can be swapped later if needed.
- **Shazam (no API key):** signature generation and request format adapted from [SongRec](https://github.com/marin-m/SongRec) (Rust, GPL-3.0). It's free and accurate, but it's an unofficial API and may occasionally break. Keep all Shazam-specific code inside `recognise/shazam/`, with a header comment crediting SongRec.
- Spotify / YouTube links are plain search URLs. No API is needed. `Track` doesn't carry them: the app window sends the site and "artist title" to `open_search`, and Rust makes the URL and opens it with `ShellExecuteW` (M5). So the webview can open these two sites and nothing else, and there is no opener plugin.
- **Decision (M2): the trait has two steps.** `fingerprint(samples)` runs on the machine and returns `None` for silence, so silence never makes a request. `recognise(&fingerprint)` is the only step that uses the network, and it can't be given audio. It returns `Ok(None)` for "no match" and `Err` when Shazam can't be reached or rate-limits us.
- **Signature (M2):** a port of SongRec's `algorithm.rs` and `signature_format.rs` (encode only), using `rustfft`. The Hanning window is computed instead of SongRec's 2,048-line table. Checked against SongRec's own test clip: 235 of the 255 peaks in a real Shazam signature of that clip match ours exactly, and Shazam identifies the clip from our signature.
- The algorithm looks 46 FFT passes back, so the last 0.37 s of a clip adds no peaks. SongRec has the same limit.
- **Request (M2):** the location and timezone in the request are SongRec's fixed values, never the user's. 10 s timeout. A fingerprint of 8 s is a few KB.
- `Ctrl+Alt+I` shows the result as a card (M3) and logs it. Only one identify runs at a time. A hotkey that another app already owns is logged, not fatal: the ring still works.
- **Clip URL (M5.5):** `Track` has `preview_url`. It is the `uri` of the first `track.hub.actions` item with `"type": "uri"` in Shazam's reply, so it is the clip of the exact track that Shazam found. Tune keeps it only if it starts with `https://audio-ssl.itunes.apple.com/`: the reply is network data, and the app window plays this URL. A track with no Apple Music entry has no such action. Not used: Apple's search API (it finds by text, so it can return a different version of the song), and a Shazam lookup by track key (`404` on 2026-10-05).
- Network test: `identifies_a_real_song` sends one real fingerprint. It needs `TUNE_TEST_PCM` (see CLAUDE.md) and is skipped without it.

### 5.5 Overlay: `overlay/` + `src/overlay/`

`overlay/mod.rs` holds the state that the rest of the app sets (paused, hidden, corner, click boxes) and builds the window; `overlay/windows.rs` and `overlay/macos.rs` keep it in its corner and show or hide it. The text below is about Windows until "macOS (M7)".

- A Tauri window: no decorations, transparent, always on top, hidden from the taskbar, `focusable: false`, no shadow.
- Win32 extended style `WS_EX_NOACTIVATE` (plus `WS_EX_TOOLWINDOW`), so it can never take focus, even when clicked.
- Click-through by default (`WS_EX_TRANSPARENT | WS_EX_LAYERED`). When the cursor is over a box that takes clicks (the ring, its button or the card), click-through is switched off; when it leaves, it's switched back on.
- **After creation, never call Tauri/tao window setters on the overlay** (`show`, `hide`, `set_ignore_cursor_events`, `set_position`…). tao re-applies all its cached flags on any setter call, and after the first show it uses `SW_SHOW`, which activates the window. All show/hide/move/restyle goes through Win32 (`ShowWindowAsync(SW_SHOWNOACTIVATE)`, `SetWindowPos(SWP_NOACTIVATE)`, `SetWindowLongPtrW`). tao also adds `WS_EX_APPWINDOW`, which puts the window in Alt+Tab; we strip it. (Found in M0.)
- Positioned in the bottom-right of the **work area** of the monitor containing the foreground window (`MonitorFromWindow(GetForegroundWindow())`). A watcher thread polls every 250 ms, repositions on change, and re-asserts topmost when the foreground window changes.
- The React component (`Overlay.tsx`) shows the ring, the note and the card, pauses the card's timer on hover, and calls `toggle_pause`, `open_app` and `toggle_favourite` on clicks. `ring.ts` draws the ring on a 30 x 30 canvas. It draws only when a pixel can change: 5 times a second while listening, not at all in a pause or between two sizes of the dot.
- **Hit test (M3, changed 2026-12-12):** the overlay sends the boxes that take clicks (CSS px) with `set_boxes`: the card, or the ring and (while it shows) its button. Rust, not the webview, decides "hover": a click-through window gets no mouse events, so the webview can't see the cursor leave. Rust sends `overlay-hover` with the index of the box or `null`. The watcher polls every 30 ms while the cursor moves and for 1 s after, and every 250 ms while it rests: the ring always takes clicks now, and a fast poll all day would keep the CPU awake.
- `state-changed` carries `listening`, `music`, `identifying` or `paused`. `track-identified` carries `key`, `title`, `artist`, `favourite` and `found` (false for the heart hotkey, which opens the card with no note). `level-changed` carries 0 to 3.
- The card has no background blur. A webview can only blur its own page, not the windows behind it.
- **Decision (M3): make the window before `App::run`, not in a `setup` hook.** In `setup`, Tauri makes the window through a message and only logs a WebView2 failure: `build()` returns `Ok` and the first `hwnd()` fails with "the underlying handle is not available". Before `run`, `build()` returns the real error. All of the start code now runs there, so a start error shows a message box (a `setup` error is a panic).
- **Start after a forced stop (M3):** a forced stop from a console (seen with Git Bash's `timeout`; `Stop-Process` doesn't cause it) can leave the old WebView2 browser process alive for about 50 s. In that time a new webview fails with `0x800700AA` ("The requested resource is in use"). `overlay::create` tries again each second for up to 90 s, then shows the error. Any other WebView2 error fails at once.
- Debug builds only: `Ctrl+Alt+T` shows a test card with no Shazam request. It uses the real history, so it leaves one "Test card" row.
- **Corner (M5):** the watcher puts the window in the corner from the settings, and the page gets `data-corner`, so the ring sits in that corner and the card grows from it. `settings-changed` carries the settings; the overlay reads the corner and the card time.
- **Close (M5):** there are two windows now, so a close of the overlay (`taskkill` sends one) no longer ends the app by itself. Capture must not run with no indicator (hard constraint 5), so a close of the overlay stops Tune.

#### macOS (M7)

Code: `overlay/macos.rs`. AppKit runs on the main thread only. The panel lives in a main-thread `thread_local`, and the watcher thread only asks the main thread to run a tick (`run_on_main_thread`), so no AppKit object crosses threads.

- **Decision (M7): the window becomes a non-activating panel.** After Tauri builds the window, `object_setClass` swaps its class to `TuneOverlayPanel`, an `NSPanel` subclass that cannot become key or main. `NonactivatingPanel` is in its style mask, so a click on the card goes to the webview and Tune stays in the background. The swap is safe because the new class adds no instance variables; a size check fails the start with a message if tao's class is ever smaller, instead of crashing.
- **Decision (M7): own code, not `tauri-nspanel`.** It is the same trick. Ours is about 100 lines; the crate is about 2,900.
- **Never use Tauri setters on the overlay after creation** (the macOS side of the Win32 rule above). tao's `show()` calls `makeKeyAndOrderFront`. The panel is shown with `orderFrontRegardless`, hidden with `orderOut`, and moved with `setFrameOrigin`, all through AppKit.
- **Level and Spaces.** The window level is the status window level: above the menu bar and the Dock, so above a full-screen video, and below pop-up menus, so another app's menu still opens over the card. The collection behaviour is `canJoinAllSpaces` + `fullScreenAuxiliary` + `stationary` + `ignoresCycle`: every Space, over full-screen apps, fixed in Mission Control and out of Cmd+`. The panel does not hide when the app deactivates, and "Hide" does not hide it (hard constraint 5).
- **Regular app (2026-12-12).** Tune has a Dock icon, so it is no accessory app any more (`LSUIElement` and the accessory policy are gone). The panel is non-activating, so it should still show over the full-screen Space of another app. Not tested yet: check it before a release.
- **Which screen.** The screen that holds the top normal-level window of the front app. The front app comes from `NSWorkspace.frontmostApplication`, its window from `CGWindowListCopyWindowInfo`, which gives bounds and owners with no Screen Recording permission (only titles need it). A window under 100 pt in either size is not counted. With no window, the main screen.
- **Full screen.** A front window that fills its screen means full screen. The corner is then the real corner of the screen, and a top corner sits below the notch (`safeAreaInsets`). Otherwise the corner is in the visible frame.
- **Click-through** is `ignoresMouseEvents`. The watcher reads the cursor with `NSEvent.mouseLocation`: each 30 ms while it moves, each 250 ms otherwise, as on Windows. Placement runs each 250 ms. `accept_first_mouse` is on, so the first click reaches the heart although the window is never key.
- **Launch activation.** tao activates the app when it finishes launching, and Tauri has no switch for that. In 5 s after the start, if Tune is active and has no key window, Tune hands activation back to the app that was in front. (The first-run screen is a key window, so Tune stays in front then.) With a Dock icon (2026-12-12), macOS often puts Tune in front before Tune can see which app was there. Then Tune hides itself (`NSApp.hide`): macOS picks the app before it, and the panel stays, because `canHide` is off.

### 5.6 Storage: `history.rs`

SQLite via `rusqlite` in `%APPDATA%\Tune\tune.db` (on macOS `~/Library/Application Support/Tune/tune.db`; Tauri's `data_dir` plus `Tune`, so settings and cover art are there too). Song details only, never audio. One table:

```sql
CREATE TABLE songs (
  track_key        TEXT PRIMARY KEY,   -- Shazam track ID, or normalised "artist|title"
  title            TEXT NOT NULL,
  artist           TEXT NOT NULL,
  album            TEXT,
  art_url          TEXT,
  art_path         TEXT,               -- cached cover art on disk
  links_json       TEXT,
  first_found_at   INTEGER NOT NULL,   -- unix ms
  last_found_at    INTEGER NOT NULL,   -- unix ms
  last_source_app  TEXT,               -- e.g. "chrome.exe"
  times_found      INTEGER NOT NULL DEFAULT 1,
  favourited_at    INTEGER             -- NULL = not a favourite
);
CREATE INDEX idx_songs_last  ON songs(last_found_at);
CREATE INDEX idx_songs_first ON songs(first_found_at);
CREATE INDEX idx_songs_times ON songs(times_found);

-- Migration 2 (M5.5)
ALTER TABLE songs ADD COLUMN preview_url TEXT;   -- Apple's clip of the song

-- Migration 3 (Spotify, §5.7)
ALTER TABLE songs ADD COLUMN spotify_playlist TEXT;  -- the playlist that Tune handled the song for
ALTER TABLE songs ADD COLUMN spotify_uri TEXT;       -- the track in it. NULL = no match

-- Migration 4 (Spotify, §5.7)
ALTER TABLE songs ADD COLUMN spotify_remove INTEGER NOT NULL DEFAULT 0;  -- must leave the playlist

-- Migration 5 (Spotify, §5.7): tracks of songs that the user removed from the history
CREATE TABLE spotify_gone (playlist TEXT NOT NULL, uri TEXT NOT NULL, PRIMARY KEY (playlist, uri));
```

- **Found:** a single upsert: `INSERT … ON CONFLICT(track_key) DO UPDATE SET last_found_at = excluded.last_found_at, last_source_app = excluded.last_source_app, times_found = times_found + 1 WHERE excluded.last_found_at - songs.last_found_at >= 600000`. The `WHERE` is the 10-minute rule for the count (M3), so it also holds after a restart. The engine's own duplicate check (M4) decides if the card shows.
- **Clip URL (M5.5):** a second statement after the upsert, `UPDATE songs SET preview_url = coalesce(?2, preview_url) WHERE track_key = ?1`. It is outside the 10-minute rule on purpose: each sighting gives the URL again, so a song from before M5.5 gets its clip when Tune finds it again, and a URL that Apple moved is replaced. A sighting with no URL keeps the old one. `list_songs` returns it as `preview`. The CSV has no clip column.
- `last_source_app` is the first selected app that plays audio at the time of the query. The mixer adds the streams together, so two apps that play at the same time can't be told apart.
- **List (M5):** one command, `list_songs(query, sort)`, with no `tab`. It returns the songs that match, plus the count of all songs and of all favourites. The Favourites tab is the rows with a heart, so one call gives both lists and both tab counts (`3/48`).
- **Search (M5):** `instr(lower(title), lower(?1)) OR …` on title, artist, album and `last_source_app`, called 150 ms after typing stops. `instr` has no wildcards, so `%` and `_` need no escape. As with `LIKE`, case only folds for ASCII letters. Move to FTS5 only if needed.
- **Sort:** `last_found_at DESC` / `first_found_at DESC` / `times_found DESC, last_found_at DESC` / `title COLLATE NOCASE` / `artist COLLATE NOCASE, title COLLATE NOCASE`.
- **Heart** sets `favourited_at`; un-heart clears it. `toggle_favourite(key)` returns the new state.
- **Cover art** is cached on first find to `%APPDATA%\Tune\art\`. **Decision (M3):** M3 stores `art_url` only. The download and the cache arrive in M5, with the first screen that shows cover art.
- **Cover art as built (M5):** after a find, Tune downloads `art_url` to `art\<track key>.jpg` and puts the path in `art_path`. At each start it does the same for each row that has a URL and no path (songs from before M5, or a download that failed). The request goes to the URL in Shazam's reply and carries no audio. Checks: `https` only, an `image/…` content type, 2 MB at most, and only letters and digits of the key in the file name. The app window shows the files through Tauri's asset protocol, which may read `art\` and nothing else. A song with no cover shows a pixel note (§3.4).
- **Autostart on macOS (M7):** `tauri-plugin-autostart` writes a LaunchAgent for the user. Not exercised yet (§10).
- **Remove** deletes the row and the cover file.
- **CSV:** SQLite formats the times (`strftime`, local time). A field that starts with `=`, `+`, `-` or `@` gets a `'` in front, so a spreadsheet does not run a song name as a formula.
- Use simple numbered migrations (`PRAGMA user_version`).
- **Decision (M5): settings are `%APPDATA%\Tune\settings.json` through `serde_json`, not `tauri-plugin-store`.** Rust reads each setting (apps, sensitivity, corner) and must act on each change, so the plugin saves no code and costs a crate and an npm package. A missing field gets its default, and a file that is not valid gives the defaults. The sort choice is in the webview's `localStorage`.

### 5.7 Spotify playlist (optional): `spotify.rs`

Adam asked for it on 2026-12-12. Tune adds songs to a private playlist "Tune" in the user's own Spotify account. Without a login this code sends nothing.

- **Decision: the user brings the client ID.** Spotify lets one client ID serve its owner and five more people whom the owner adds under User Management, and the owner needs Premium. More users need a registered business. So a client ID in the code would work for six people. `settings.json` keeps the ID: it is public, not a secret.
- **Login:** OAuth with PKCE, so there is no client secret. Tune opens Spotify's page in the default browser and waits 5 minutes at most on `http://127.0.0.1:8697/callback`. The listener takes only an answer with this login's `state`. If port 8697 is not free, Tune takes a different one: Spotify permits any port on this address for PKCE. Scopes: `playlist-modify-private`, `playlist-read-private` to find the old playlist, and `ugc-image-upload` for the cover.
- **The refresh token is a secret.** It is in Windows Credential Manager or the macOS Keychain (`keyring` crate), not in a file. Spotify can give a new one with each refresh, and then the old one stops, so Tune saves the new one at once. Spotify ends each login after 180 days. Then Settings says "Connect again".
- **One thread** (`spotify`) sends the songs. A found song, a heart, a login or a change of the setting wakes it. After an error the songs stay due, and it tries again after 10 minutes. After a `429` it sends nothing before the time in `Retry-After`.
- **What is due:** a favourite (or any song, with "All songs") whose `spotify_playlist` is not the playlist of this login. So each song goes in once, oldest first; the songs from before the login go in too, and a different account gets its own full playlist. A song that the user takes out of the playlist in Spotify stays out.
- **Decision (2026-12-12): an un-heart takes the song out of the playlist.** Adam asked for it. The un-heart sets `spotify_remove`, so the song also leaves after a restart or a time with no network. A new heart puts it in again. With "All songs" it stays in, with or without a heart. A change from "All songs" to "Favourites" takes out only the songs whose heart the user took away. A song that the user removes from the history leaves the playlist too, also with "All songs". Its row is gone then, so `spotify_gone` keeps the track until Spotify has taken it out.
- **The match:** a search with the title and the artist, then one with no extra text in the title ("(feat. …)", "- Remastered"). Spotify always finds something, so `pick` takes a result only if the title and one artist are the same. Case, punctuation and accents do not count: Shazam has "Rodriguez" and Spotify has "Rodríguez" (found in Adam's test). Words such as "live", "remix" and "karaoke" must be in both titles or in none. No clear match: the song gets no track, its row says so, and Tune does not try it again by itself. A click on the heart makes it due again.
- **The playlist:** a new login looks in the account's playlists for one that is in the history (`spotify_playlist`), else for one that Tune made on a different device, else it makes a new one. A new playlist gets Tune's icon as its cover (`icons/playlist.jpg`, square). Tune sets it once only, so a cover that the user sets stays. **Decision (2026-12-12): a playlist that the user deletes comes back.** Spotify takes songs for a deleted playlist with no error, so before Tune adds songs it looks if the playlist is still in the account's library (at most once a minute, because Spotify can be slow to list a new playlist). If it is gone, Tune makes a new one, and all songs are due again. To stop Tune, the user disconnects.
- **Two devices, one account (2026-12-12):** both use one playlist. Tune finds it by its description ("Songs that Tune found", `MARK`) and its owner, so the user can change the name. Before the first add of a pass, Tune reads the tracks in the playlist, so a song that both devices like goes in once. History and Favourites stay on each device. Limits: if the user changes the description, a new device makes a second playlist. If two devices add the same song in the same second, it can go in twice.
- An account that is not in User Management can log in, but each request then gets a `403`. The text in Settings says what to do.
- **Checked on 2026-12-12:** the unit tests run the login, a pass, a refused login, `403`, `429` and `503` against a small local server. Spotify's real token server gave the two errors that the code reads (`invalid_client`, `invalid_grant`). Not checked: a real login, and the macOS Keychain. The macOS build was not compiled.

---

## 6. Detection engine: `engine.rs`

A state machine that decides *when* to fingerprint.

```mermaid
stateDiagram-v2
  [*] --> Listening
  Listening --> HearingMusic: music >= threshold for 3s
  HearingMusic --> Listening: music drops
  HearingMusic --> Identifying: 8s of music buffered
  Identifying --> Matched: new track or not seen in 10 min
  Identifying --> Tracking: same track as current
  Identifying --> Backoff: no match
  Matched --> Tracking: card shown
  Tracking --> Identifying: every 30s (song changed?)
  Tracking --> Listening: music stops > 5s
  Backoff --> HearingMusic: wait 15s, 30s, 60s
  Listening --> Paused: hotkey / click on the ring
  Paused --> Listening: resume
```

| Parameter | Default | Why |
|---|---|---|
| Music threshold | 0.5, smoothed over 3 s | Ignores brief stings and sound effects |
| Query clip | 8 s | Reliable fingerprint; within SongRec's limit |
| Re-check while matched | 30 s | Notices when the song changes without spamming requests |
| No-match backoff | 15 s → 30 s → 60 s | Unknown film scores shouldn't cause dozens of calls |
| Duplicate window | Same track within 10 min | Recurring themes don't re-trigger the card |
| Card duration | 6 s, paused on hover | Enough time to heart it |
| Retention | Forever | One row per song, so it stays small |

Expect roughly 40–60 recognition calls for a 2-hour film.

**As built (M4).** `engine.rs` is pure logic with three rules, and `main.rs` gives it the time, the classifier's verdict and each answer. The diagram's states come from these rules; the engine keeps no state enum.

- **When to ask:** music has played for 8 s with no gap, no earlier query is open, and the wait from the last answer is over. A gap in the music starts the 8 s again. The 3 s mean already covers short dips.
- **The wait:** 30 s after a match. After a miss (no match, or an error): 15 s, 30 s, then 60 s for each miss after that. A match sets it back to 15 s. The wait continues through a gap in the music, so a score that comes and goes can't cause many calls.
- **A new find:** a song that Tune did not hear in the last 10 minutes. Each match of a song starts its 10 minutes again, so a song that plays for a long time, or a theme that comes back each few minutes, shows one card. Only a new find shows the card and goes to the history. The list of heard songs is in memory: after a restart a song can show again, but the history's own 10-minute rule still holds the count.
- A manual identify (`Ctrl+Alt+I`) goes through the same engine: it always shows its card, and the engine then knows the song, so no second card follows.
- The indicator shows `identifying` while a query is open, else `music` while the classifier hears music, else `listening`.
- **Decision (M4): the card shows on the first match.** Shazam gives no confidence score. A second query that checks the `offset` could confirm a match, but it costs a second request and about 10 s more for each card. The music gate removes the main cause of wrong matches (queries on speech and noise). Add the check if the film test shows wrong cards.
- Not built: a longer clip when the speech score is high (§10). The first wait of 15 s is the "retry with a fresh clip".

---

## 7. Stack

| Layer | Choice |
|---|---|
| Shell | Tauri v2 |
| Backend | Rust (stable; MSVC toolchain on Windows), Tokio |
| Audio capture | Windows: `windows` crate (process loopback, audio sessions); Windows resamples to 16 kHz mono. macOS (M7): `objc2-core-audio` and `objc2-core-audio-types` (process taps, aggregate device, IOProc), `objc2-core-foundation`, `objc2-foundation`, `objc2-app-kit` (running apps), `objc2-core-graphics` (window list), `objc2`, `libc` (process table), `thiserror`; Tune resamples (`resample.rs`) |
| Overlay (macOS, M7) | `objc2` + `objc2-app-kit`: an `NSPanel` subclass, no `tauri-nspanel`. The `objc2` family is the one Tauri compiles, so there is one copy of the bindings. |
| DSP | `ringbuf` (lock-free SPSC queues) |
| Classifier | YAMNet ONNX via `ort` (ONNX Runtime, a static library that the build downloads) |
| Recognition | SongRec-derived Shazam signature (`rustfft`, `crc32fast`, `base64`) + `reqwest` with Windows' own TLS (`native-tls`), `serde_json`, `uuid` |
| Storage | `rusqlite` (bundled); settings as JSON with `serde` + `serde_json` |
| Frontend | React + TypeScript (strict) + Vite, `@tauri-apps/api` (events and commands) |
| Tauri plugins | global-shortcut, autostart and single-instance (M6, both used from Rust only, so no npm package). The `protocol-asset` feature shows the cover files (it adds the `http-range` crate). |
| Versions | The `tauri` crate and `@tauri-apps/api` must have the same minor version, or `npm run tauri build` stops ("Found version mismatched Tauri packages"). **Decision (M6): stay on Tauri 2.11.** `tauri` 2.12 needs `windows` 0.62, and Tune's capture and overlay code uses 0.61 (one copy of the bindings, see §5.1); a try with 2.12 stopped at an `HWND` type error in `overlay.rs`. So `package.json` has `@tauri-apps/api` `~2.11.1`, and `Cargo.toml` has `tauri-plugin-single-instance` `~2.4.5` and `tauri-plugin-autostart` `~2.5.1`, the last versions for Tauri 2.11. Move to 2.12 as one change: `tauri`, the two plugins, `windows` 0.62 and `@tauri-apps/api` together. |
| Packaging | Windows: NSIS installer via the Tauri bundler. Unsigned (SmartScreen warning is acceptable for an OSS project). macOS (M7): `.app` and `.dmg` (`tauri.macos.conf.json`, `icons/icon.icns`, `Info.plist`), ad-hoc signed by the linker and not notarised, because an Apple Developer ID costs money. Gatekeeper warns on the first open; the user opens it with right-click → Open, or in System Settings → Privacy & Security. |
| Releases | **Decision (2026-12-05):** the `Release` workflow (`.github/workflows/release.yml`) builds both installers on GitHub's runners (`windows-latest`, and `macos-latest` for Apple Silicon) and attaches them to the GitHub release of a `v…` tag. The two builds can't be made on one machine, because each platform's code compiles only there. The tag must match the version in `tauri.conf.json`. The repository is public, so the runs are free. |
| Tauri features (macOS, M7) | `macos-private-api` (and `macOSPrivateApi` in `tauri.conf.json`) lets the webview window be transparent on macOS. It is in the shared feature list, not a macOS-only entry, because `macOSPrivateApi` is in the shared `tauri.conf.json`, and the Tauri build checks that the config and the crate features agree. It changes nothing on Windows. |

### Costs

| Item | Cost | Key needed? |
|---|---|---|
| Shazam recognition (via SongRec approach) | Free | No |
| YAMNet model | Free (Apache-2.0) | No |
| All Rust crates / npm packages | Free, open source | No |
| Spotify / YouTube links | Free (search URLs) | No |
| Spotify playlist (optional) | Free, but the owner of the client ID needs Spotify Premium | The user's own client ID |
| Code signing certificate (optional) | Paid | Not needed |

---

## 8. Project structure

```
tune-song-overlay/
├─ CLAUDE.md
├─ LICENSE                      # GPL-3.0
├─ README.md
├─ docs/
│  ├─ DESIGN.md                 # this file
│  ├─ mockup.html               # visual reference: app window layout
│  └─ pixel-ring.html           # visual reference: the look, and the overlay
├─ scripts/                     # one-off tooling (e.g. YAMNet → ONNX)
├─ src-tauri/
│  ├─ src/
│  │  ├─ main.rs                # start, hotkeys, classifier worker, identify
│  │  ├─ commands.rs            # Tauri commands
│  │  ├─ platform.rs            # error box, open URL, reveal file, app window (Windows and macOS)
│  │  ├─ audio/
│  │  │  ├─ mod.rs              # AudioSource trait, PlatformSource, default and call app lists
│  │  │  ├─ windows/
│  │  │  │  ├─ mod.rs           # WindowsSource, Windows build check
│  │  │  │  ├─ process_loopback.rs
│  │  │  │  ├─ sessions.rs      # list apps playing audio
│  │  │  │  └─ watcher.rs       # app start/stop + mixer tick
│  │  │  ├─ macos/              # M7
│  │  │  │  ├─ mod.rs           # MacSource, macOS version check, TCC preflight
│  │  │  │  ├─ ca.rs            # Core Audio property calls
│  │  │  │  ├─ processes.rs     # audio processes grouped by responsible app
│  │  │  │  ├─ tap.rs           # process tap + private aggregate + IOProc
│  │  │  │  ├─ watcher.rs       # tap per playing app + mixer tick
│  │  │  │  └─ resample.rs      # polyphase resampler to 16 kHz
│  │  │  ├─ mixer.rs            # mix + 12 s History
│  │  │  └─ dump.rs             # debug-only WAV dump
│  │  ├─ classify.rs            # YAMNet: log-mel patch + Music score
│  │  ├─ recognise/
│  │  │  ├─ mod.rs              # Recogniser trait, Track type
│  │  │  └─ shazam/             # signature + client (credits SongRec)
│  │  ├─ engine.rs              # when to ask Shazam, what is a new find
│  │  ├─ level.rs               # loudness of the music: the size of the dot
│  │  ├─ history.rs             # SQLite: upsert, list, search, sort, CSV
│  │  ├─ settings.rs            # settings.json
│  │  ├─ spotify.rs             # optional: login, match, playlist (§5.7)
│  │  └─ overlay/
│  │     ├─ mod.rs              # shared state (paused, hidden, corner, click boxes), window builder
│  │     ├─ windows.rs          # positioning, NOACTIVATE, click-through
│  │     └─ macos.rs            # M7: NSPanel, level, Spaces, screen, click-through
│  ├─ capabilities/overlay.json # both windows may listen for events, nothing more
│  ├─ models/                   # yamnet.onnx + yamnet-LICENSE.txt (Apache-2.0)
│  ├─ tauri.conf.json
│  ├─ tauri.macos.conf.json     # M7: app + dmg bundle, icns icon
│  ├─ Info.plist                # M7: NSAudioCaptureUsageDescription
│  └─ icons/icon.icns           # M7
├─ overlay.html, app.html       # one page for each window
└─ src/
   ├─ pixels.ts                 # shapes and colours for both windows
   ├─ overlay/                  # ring (ring.ts) + card
   └─ app/                      # App (tabs, search, sort), SongList, usePreview (song clip), Apps, Settings, platform.ts (isMac, wording for the platform), names.ts (app names), icons.tsx (pixel icons)
```

---

## 9. Milestones

Build **one milestone at a time**. Each ends with a manual check that the user runs on Windows (M7: on a Mac).

| # | Goal | Done when |
|---|---|---|
| **M0** | **Toolchain + scaffold.** Install and verify prerequisites (see CLAUDE.md). Create the Tauri v2 + React/TS project, GPL-3.0 licence, README stub, tray icon, and an overlay window showing a static Listening indicator bottom-right. | `npm run tauri dev` runs. The indicator sits bottom-right over a fullscreen video (Netflix app, Chrome, VLC) **without stealing focus or exiting fullscreen**. |
| **M1** | **Per-app capture.** List audio apps, capture selected ones (browsers + VLC until M5), mix into 16 kHz mono history. Debug-only `Ctrl+Alt+D` dumps the last 10 s to WAV in `%TEMP%`. | Chrome audio is captured. A Discord call running at the same time is **absent** from the WAV. Switching to headphones doesn't break capture. |
| **M2** | **Identify on demand.** Shazam signature + client. `Ctrl+Alt+I` identifies from the buffer and logs the result. | Pressing the hotkey during a film logs the right song. |
| **M3** | **Indicator + card.** All indicator states, card animation, clickable heart (NOACTIVATE + cursor-polling click-through), SQLite `songs` table + upsert + `toggle_favourite`. | M2's result shows as a card over fullscreen Netflix. Clicking the heart saves it **without leaving fullscreen**. |
| **M4** | **Automatic.** YAMNet ONNX classifier + engine state machine + duplicate window + backoff. | A full film plays with no manual input. No cards appear during dialogue-only scenes. |
| **M5** | **App window.** History / Favourites tabs with Found ×N, search + sort, cover art cache, Apps tab (both modes), settings, heart hotkey, remove song, CSV export. | Matches `docs/mockup.html`. |
| **M5.5** | **Song clip.** A control on each History and Favourites row plays Apple's free clip of that song. Tune never captures its own process tree. | A film plays, Tune finds a song, and a click on that row's control plays the same song. A second click stops it. With "All apps except" on, the clip makes no card and no new find. |
| **M6** | **Ship.** NSIS installer, autostart, first-run screen explaining what's captured and what's sent, README with screenshots. | A clean install on another Windows machine works. |
| **M7** | **macOS port.** Windows code behind `cfg(windows)`. macOS: Core Audio process taps of the selected apps, a non-activating `NSPanel` overlay, app names from bundle ids, a template menu bar icon, `.app` + `.dmg`. | A film plays in Safari and in Chrome, full screen, on a Mac. The indicator shows. A song gets a card. A click on the heart saves it **without leaving full screen**. A call app that is not selected (FaceTime, Teams, Zoom) is absent from the capture. The microphone indicator never lights up. |

---

## 10. Risks and open questions

| Risk | Level | Mitigation |
|---|---|---|
| Overlay steals focus / exits fullscreen | High | `WS_EX_NOACTIVATE` + non-focusable. Test in M0, and again in M3 when clicking the heart. |
| Clicking the heart hits the video instead | Medium | If cursor polling is too slow, make the card region always clickable while visible. The hotkey covers the gap. |
| Accuracy with music under dialogue | High | Prefer longer clips when the speech score is high; retry once with a fresh clip before backing off. |
| Calls inside a selected browser | Medium | Capture is per app, so a Meet tab in Chrome would be captured. Document it; consider auto-pausing when the browser uses the mic. |
| A call app that a selected browser starts | Medium | Not checked on a real PC. A stream takes the browser's whole process tree. If a link in the browser starts Zoom or Teams as a child process, the call is in that tree. "All apps except" already leaves such a tree out (M5). "Only these apps" does not: the same check there would stop the browser's capture while the call app runs. Decide before M6. |
| A hotkey belongs to a different app | Low | Seen in M5: `Ctrl+Alt+M` was taken on the dev PC. Tune logs it and a click on the ring pauses too. Since 2026-11-16 the Settings tab marks that hotkey and the user can set a different one. |
| A reused process ID makes an app look like Tune's child | Low | The own-tree rule (M5.5) and `except_roots` trust the parent process IDs. Windows uses an ID again after a process ends. If an app's parent ended and Tune then got that parent's ID, the app gets no capture until Tune or the app starts again. Fix if seen: compare the process start times. |
| Autostart path with a space | Low | Not checked on a real PC. `tauri-plugin-autostart` 2.5.1 writes the exe path to the Run key with no quotes (seen in the M6 test). A Windows user name with a space puts a space in `%LOCALAPPDATA%\Tune\tune.exe`. Windows normally finds such a path, but check it in the clean-install test. Fix if seen: write the Run key value in Tune with quotes, or move to Tauri 2.12 and the newer plugin. |
| Process loopback on older Windows 10 | Medium | Check the build at startup; show a clear message. |
| Exclusive-fullscreen apps hide the overlay | Low | Rare for video players; accept. |
| macOS private APIs change | Medium | Two are private: `responsibility_get_pid_responsible_for_pid` (which app owns a process) and TCC's `TCCAccessPreflight` (the permission check). Both are stable for years and used by other software. If the first changes, apps' helpers show as separate entries; if the second changes, the permission log line goes, and capture is the same. |
| The overlay class swap depends on tao's window class (macOS) | Medium | `object_setClass` is safe only if the new class needs no more memory than tao's. A size check fails the start with a message instead of crashing. A new tao may add behaviour the swap drops (it adds only `focusable` and a `sendEvent:` override today). Check on each Tauri upgrade. |
| A player with a higher non-native full screen covers the overlay (macOS) | Low | The overlay is at the status window level. Not seen. Accept, as for exclusive full screen on Windows. |
| Output device switches and several displays on macOS | Medium | Not tested on a real Mac yet: headphones or Bluetooth connecting while an app plays (the tap has no device, so it should survive), and the corner on a second display. The watcher makes a new tap if the rate changes or the IO stalls. Test before calling M7 done. |
| macOS autostart (LaunchAgent) | Low | Not exercised yet. |
| The permission prompt names the terminal under `tauri dev` (macOS) | Low | macOS asks for the app that is responsible for Tune, which is the terminal. Allow the terminal in System Settings → Privacy & Security → Screen & System Audio Recording for development. An installed Tune asks in its own name. |
| The app is unsigned (macOS) | Low | Gatekeeper warns on the first open; the README says how to open it. No notarisation, because a Developer ID costs money. |
| Unofficial Shazam API breaks | Low | Shazam code is isolated behind the `Recogniser` trait; track SongRec for fixes. Show a clear "recognition unavailable" state rather than failing silently. |

**Open questions**

- Should the indicator be clickable (e.g. click to pause)? Yes, since 2026-12-12: a click on the ring pauses or resumes (§3.1).
- When selected apps are running but silent, show the Listening ring? Current answer: yes, because capture is running.
- Keep each individual sighting (time + source app) per song? Current answer: not for v1.
- Should hearting add the song to a Spotify playlist? Answered 2026-12-12: yes, as an option (§5.7).
