# CLAUDE.md: Tune (`tune-song-overlay`)

Tune is a desktop app for Windows and macOS 14.2 or later (Tauri v2 + Rust + React/TS) that captures audio from **selected apps only**, detects music locally, identifies songs, and shows a discreet card in the bottom-right corner over whatever the user is watching.

**Read `docs/DESIGN.md` before starting any task.** It is the spec. `docs/pixel-ring.html` is the visual reference for the look (colours, pixels, the overlay), and `docs/mockup.html` for the layout of the app window. Match them.

## How we work

- **One milestone at a time** (M0 → M7 in `docs/DESIGN.md` §9). Finish the milestone, then stop and tell the user exactly what to test manually on Windows (on a Mac for M7), and what the "done when" check is. Don't start the next milestone until the user confirms.
- Before writing code for a milestone, post a short plan (files you'll touch, crates you'll add) and wait for a go-ahead if anything differs from the design doc.
- If the design doc is wrong or a decision is needed (e.g. `windows` vs `wasapi` crate in M1), say so, propose an option, and update `docs/DESIGN.md` once agreed. Keep the doc in sync with reality.
- Prefer small, reviewable commits with clear messages.

## Hard constraints (never break these)

1. **No microphone.** Never open an input/capture endpoint device. Only the output of selected apps: WASAPI *process loopback* on Windows, Core Audio *process taps* on macOS. On macOS, no aggregate device may hold a real device (a headset's microphone is an input of its device).
2. **Only selected apps.** Never fall back to whole-system loopback, or on macOS to a global tap.
3. **No raw audio leaves the machine.** Only fingerprints are sent to recognition services.
4. **No audio on disk** in release builds. A debug WAV dump must be behind `#[cfg(debug_assertions)]`.
5. **Ring visible whenever capture is running.** If capture is paused, a pause sign takes the place of the ring. Before the first-run screen is done, there is no overlay and no capture. The ring must never show while capture is off, and capture must never run without it.
6. **The overlay must never take focus.** On Windows it uses `WS_EX_NOACTIVATE` and is non-focusable. On macOS it is a non-activating `NSPanel` that can't become key or main, and after creation it is shown, hidden and moved through AppKit only, never through Tauri window setters. Anything that could activate the overlay window is a bug.
7. **Windows and macOS only.** Don't write Linux code. Keep platform code behind the `AudioSource` trait, in `overlay/{windows,macos}.rs` and in `platform.rs`. Code under `cfg(windows)` can't be compiled on a Mac, and code under `cfg(target_os = "macos")` can't be compiled on Windows, so change it with care and say which side you could not build.
8. **No API keys, accounts or paid services.** Recognition uses Shazam via the SongRec approach. Don't add other recognition providers without asking. One exception (Adam, 2026-12-12): the optional Spotify playlist (`spotify.rs`, DESIGN.md §5.7). It is off until the user connects their own account with their own client ID. Tune must work fully without it, no client ID or secret goes into the code, and only titles and artists go out.

## Stack and conventions

- **Rust:** stable (MSVC toolchain on Windows). `cargo fmt` and `cargo clippy -- -D warnings` must pass. Use `thiserror` for library errors and `anyhow` at the edges. No `unwrap()` outside tests, except for truly impossible cases (add a comment).
- Audio threads must never block: no locks, allocation or I/O in capture callbacks. Use the lock-free ring buffer.
- **Frontend:** React + TypeScript `strict`, Vite. Keep it plain (CSS modules or plain CSS with the tokens in `app.css` and `overlay.css`). No UI framework unless agreed.
- Tauri: commands in `commands.rs`, events named in kebab-case (`state-changed`, `track-identified`, `songs-changed`).
- **Dependencies:** don't add a crate or npm package without a one-line reason in the plan. Prefer well-maintained, widely used ones.
- **Licence:** GPL-3.0. Shazam signature code adapted from SongRec lives in `src-tauri/src/recognise/shazam/` with a header crediting https://github.com/marin-m/SongRec.
- Tests: unit tests for pure logic (engine state machine, dedupe/backoff, DB upsert, search/sort queries, resampler). Hardware and UI behaviour are verified manually by the user.

## Environment setup (M0, step 0)

### Windows

The user is on Windows 11. Check each item and install anything missing with `winget`, then verify:

| Need | Check | Install |
|---|---|---|
| Visual Studio C++ Build Tools | `where cl` from a dev shell, or `vswhere` | `winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"` |
| Rust (MSVC) | `rustc -V`, `cargo -V` | `winget install Rustlang.Rustup`, then `rustup default stable-msvc` |
| Node LTS | `node -v`, `npm -v` | `winget install OpenJS.NodeJS.LTS` |
| WebView2 | Preinstalled on Windows 11 | — |

Notes:
- The Build Tools install shows a Windows admin (UAC) prompt. Tell the user to approve it.
- After installing Rust or Node, the new commands may not be found until the terminal or session restarts. If that happens, tell the user to restart and continue.
- Use the npm-based Tauri CLI (`@tauri-apps/cli` as a dev dependency). Dev: `npm run tauri dev`. Build: `npm run tauri build`.

### macOS (M7)

macOS 14.2 or later (Apple Silicon is the tested build). Check each item and install what is missing:

| Need | Check | Install |
|---|---|---|
| Xcode Command Line Tools | `xcode-select -p` | `xcode-select --install` |
| Rust | `rustc -V`, `cargo -V` | `rustup` (https://rustup.rs), default toolchain |
| Node LTS | `node -v`, `npm -v` | Node LTS installer, or `brew install node` |

Notes:
- The npm commands are the same as on Windows. `npm run tauri build` makes the `.app` and `.dmg` in `src-tauri/target/release/bundle/` (unsigned, not notarised).
- The first capture asks for the "System Audio Recording" permission. Under `npm run tauri dev` it names the terminal, so allow the terminal in System Settings → Privacy & Security → Screen & System Audio Recording.
- WebView2 is a Windows thing. macOS uses the system WebKit.

## Useful commands

```bash
npm install
npm run tauri dev          # run the app
npm run tauri build        # NSIS installer on Windows, .app and .dmg on macOS
cd src-tauri && cargo test
cd src-tauri && cargo test -- --ignored --nocapture   # hardware tests: real capture, plays two quiet tones (Windows: needs Python. macOS: no Python, it uses afplay and osascript, and the terminal needs the System Audio Recording permission)
# Network test: one real Shazam request. The file is raw 16 kHz mono f32 samples
# (ffmpeg -i song.mp3 -ar 16000 -ac 1 -f f32le song.pcm). Skipped if TUNE_TEST_PCM is not set.
cd src-tauri && TUNE_TEST_PCM=/path/to/song.pcm cargo test shazam -- --ignored --nocapture
# Classifier check on the same file, with no network: the song must score as music.
cd src-tauri && TUNE_TEST_PCM=/path/to/song.pcm cargo test classify -- --ignored --nocapture
cd src-tauri && cargo clippy -- -D warnings
```

Releases: push a `v…` tag that matches the version in `src-tauri/tauri.conf.json`. `.github/workflows/release.yml` builds the Windows installer and the macOS `.dmg` and attaches them to the GitHub release. Run it by hand with a tag to build that tag again (`gh workflow run release.yml -f tag=v0.1.0`).
