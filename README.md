# Tune

![The ring in the corner of a film turns into a music note, then a card opens with the song title and artist](docs/screenshots/song-found.gif)

A small app for Windows and macOS that listens to the sound from the apps you choose and shows the song name in the corner of your screen when it recognises one, over films, series and YouTube. No account, no API key, no cost.

A small ring of pixels sits in the corner. When Tune finds a song, the ring turns into a music note and a card opens with the title and the artist. Some seconds later the card closes and the ring is back. It never takes the focus from your video.

## Install on Windows

1. Download the newest `Tune_…_Windows-setup.exe` from the [Releases page](https://github.com/nipsey-cosmo/tune-song-overlay/releases).
2. Run it. Windows shows "Windows protected your PC", because the installer has no code signature (a certificate costs money, and Tune is free). Click **More info**, then **Run anyway**.
3. Start Tune. The first start shows two short steps: what Tune listens to, and which apps to tick. Tune captures nothing before you click **Start listening**.

Tune needs Windows 10 version 2004 or later, or Windows 11. The installer is for the current user, so it needs no administrator rights.

![The first start](docs/screenshots/first-run.png)

### Run without installing

You need the [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/). Only one copy of Tune can run at a time. If Tune is running, click **Quit Tune** on the Settings tab first.

Download `Tune_…_Windows-portable.zip` from the [Releases page](https://github.com/nipsey-cosmo/tune-song-overlay/releases). Unzip it into a folder you can write to and run `Tune.exe`. Leave the empty file `portable` beside it.

The portable version keeps settings, song history and covers in `data/` beside `Tune.exe`, and WebView2 files in `data/webview/`. It hides "Start with Windows" and does not import settings or history from an installed copy. Your Spotify login stays in Windows Credential Manager.

Quit Tune before moving or updating it. To move it, take the whole folder. To update it, unzip the new version into the same folder and keep `data/`.

## Install on macOS

Tune needs macOS 14.2 or later. It was tested on Apple Silicon.

1. Download the newest `Tune_…_MacOS.dmg` from the [Releases page](https://github.com/nipsey-cosmo/tune-song-overlay/releases) and open it. Drag Tune to Applications.
2. The first time, macOS says it can't check Tune, because the app has no Apple signature (an Apple developer account costs money, and Tune is free). Right-click Tune in Applications, choose **Open**, then **Open** again. Or try to open it once, then go to **System Settings → Privacy & Security** and click **Open Anyway**.
3. Start Tune. The first start shows the same two steps as on Windows. Tune captures nothing before you click **Start listening**.
4. The first time Tune listens, macOS asks to let Tune record the sound of other apps ("System Audio Recording"). Click **Allow**. You do this once. If you said no, turn Tune on under **System Settings → Privacy & Security → Screen & System Audio Recording**, then start Tune again.

Tune never asks for the microphone, and never for Screen Recording.

## Use

Tune lives in one corner of the screen.

- **Pause or resume:** click the ring.
- **Heart a song:** click its card. The stripe at the bottom of the card shows the time that is left. It stops while the cursor is on the card.
- **Open the Tune window:** move the cursor to the ring, then click the button that slides out next to it. The Dock icon (Mac), the system tray icon (Windows) and starting Tune again open it too.
- **Quit:** use **Quit Tune** on the Settings tab, right-click the tray icon on Windows, or press Cmd+Q on a Mac. Closing the window does not stop Tune: on Windows it hides to the system tray (check the `^` overflow arrow on the taskbar if Windows 11 hides the icon).

| In the corner | Meaning |
|---|---|
| Cream ring, one orange pixel walks round | Tune listens, and hears no music |
| Ring in fire colours, a dot beats in it | Tune hears music. The dot follows its loudness |
| Colours run round the ring | Tune asks Shazam |
| Music note, then a card with title and artist | Tune found a song |
| Pause sign | Tune is paused: no capture. Click it to resume |
| Nothing | Tune does not run. No ring: no capture |

| Hotkey | Does |
|---|---|
| `Ctrl+Alt+I` | Identify the song now |
| `Ctrl+Alt+H` | Heart the last song |
| `Ctrl+Alt+M` | Pause or resume |

On a Mac keyboard, Alt is the Option key.

You can change the hotkeys on the Settings tab, under **Advanced settings**.

### The Tune window

![The History tab](docs/screenshots/history.png)

- **History:** each song found, one row for each song, with search and sort. The play button plays Apple's free clip of the song, so you can check the match.
- **Favourites:** the songs with a heart.
- **Apps:** what Tune listens to. "Only these apps" (the default) or "All apps except". The browsers and VLC start with a tick, and show only if you have them.
- **Settings:** the [Spotify](#spotify) playlist, corner, "Start with Windows" ("Start at login" on a Mac), an export of all songs to a CSV file (shown in Finder on a Mac), and **Quit Tune**. Hotkeys, card time and sensitivity are under **Advanced settings**.

## Spotify

Tune can add your favourites, or all songs, to a playlist "Tune" in your Spotify account. This is optional and off by default. It needs a client ID: a free ID that tells Spotify which app asks.

**If somebody gives you a client ID,** ask them to add your name and the email of your Spotify account under **User Management** (step 4). Then go to step 5.

**To make your own,** you need Spotify Premium:

1. Log in at [developer.spotify.com/dashboard](https://developer.spotify.com/dashboard) and click **Create app**. Any name and description will do.
2. As the **Redirect URI**, put `http://127.0.0.1:8697/callback`. Tick **Web API**, then save.
3. Copy the **Client ID** from the app's settings. You do not need the client secret.
4. To share the ID, add each person under **User Management**. Spotify permits five people and you.
5. In Tune, open **Settings**, paste the client ID and click **Connect**. Log in on the page in your browser.

Your earlier favourites go in too. If you un-heart a song, Tune takes it out of the playlist again (not with "All songs"). A song that you remove from History leaves the playlist too. If you delete the playlist, Tune makes it again with the next song. To stop that, click **Disconnect**.

You can connect Tune on more than one device to the same Spotify account. All of them use the one playlist, and a song goes in once. You can change the playlist's name, but keep its description: Tune on a new device finds the playlist by it. History and Favourites stay on each device.

A song with no clear match says "Not found on Spotify". To search again, remove its heart and add it again. Spotify ends the login after six months; click **Connect** again then.

## Privacy

- **Speaker output only.** Tune captures the sound that the ticked apps play. It never opens a microphone.
- **Your apps only.** An app with no tick is never captured. Tune never captures the whole system.
- **Local detection.** A model on your PC (YAMNet) decides if the sound is music. Sound that is not music goes nowhere.
- **Fingerprints out.** Only a small fingerprint of the music goes to Shazam, never the audio.
- **Memory only.** The audio is in a 12-second buffer in memory. Tune never writes it to disk.
- **Always visible.** The ring is on the screen whenever Tune captures.

Other requests: the cover of a found song, and Apple's clip when you click its button. If you connect Spotify, the title and artist of the songs for your playlist go to Spotify, and your login is in Windows Credential Manager (the Keychain on a Mac). Song details are in `%APPDATA%\Tune` on Windows, in `data/` beside `Tune.exe` for the portable version, or in `~/Library/Application Support/Tune` on a Mac.

## Limits

- Capture is for each app, not for each browser tab. A video call in a ticked browser is in the capture, so use a different browser or pause Tune for calls.
- Tune uses Shazam the way [SongRec](https://github.com/marin-m/SongRec) does. This is not an official API, and it can stop one day.
- Music under loud dialogue is hard to identify.

## Uninstall

On Windows, use **Settings → Apps → Installed apps**. Your song history stays in `%APPDATA%\Tune`; delete that folder if you do not want it.

On a Mac, turn off "Start at login" first, quit Tune (Cmd+Q), and drag Tune from Applications to the Bin. Your song history stays in `~/Library/Application Support/Tune`; delete that folder if you do not want it.

## Develop

Windows: needs Windows 10 (2004 or later) or 11, Rust (MSVC toolchain), Node LTS and the Visual Studio C++ Build Tools.

macOS: needs macOS 14.2 or later, the Xcode Command Line Tools (`xcode-select --install`), Rust (`rustup`, default toolchain) and Node LTS.

```bash
npm install
npm run tauri dev          # run the app
npm run tauri build        # make the installer in src-tauri/target/release/bundle/nsis
cd src-tauri && cargo test
```

On a Mac, `npm run tauri build` makes `Tune.app` and the `.dmg` in `src-tauri/target/release/bundle/macos` and `…/dmg`. Under `npm run tauri dev`, the permission prompt names your terminal, so allow the terminal under **System Settings → Privacy & Security → Screen & System Audio Recording**.

To make a release, set the new version in `package.json`, `src-tauri/Cargo.toml` and `src-tauri/tauri.conf.json`, then push a tag for it (`v0.2.0` for version 0.2.0). The `Release` workflow builds the Windows installer, portable ZIP and macOS `.dmg` on GitHub and attaches them to the release for that tag. To build a tag again, run the workflow by hand with the tag.

## Licence and credits

Tune is GPL-3.0 (see [`LICENSE`](LICENSE)).

- The Shazam signature code is adapted from [SongRec](https://github.com/marin-m/SongRec) by marin-m (GPL-3.0).
- The music detector is Google's [YAMNet](https://github.com/tensorflow/models/tree/master/research/audioset/yamnet) (Apache-2.0, see [`src-tauri/models/yamnet-LICENSE.txt`](src-tauri/models/yamnet-LICENSE.txt)), run with [ONNX Runtime](https://onnxruntime.ai) (MIT).
