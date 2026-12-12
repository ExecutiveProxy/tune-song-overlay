//! The corner overlay window (DESIGN.md §5.5).
//!
//! This module holds the state that the rest of the app sets: paused, hidden, the corner and
//! the boxes that take clicks. Each platform module makes the window, keeps it in the corner
//! and shows or hides it, without ever taking focus (hard constraint 6).

#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
use self::macos as platform;
#[cfg(windows)]
use self::windows as platform;

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Mutex;

use tauri::{App, AppHandle, Emitter, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use crate::settings::Corner;

const LABEL: &str = "overlay";
/// Logical px. Room for the song card, and for the ring with its button; the unused area is
/// transparent and click-through.
const SIZE: (i32, i32) = (320, 96);

// ponytail: global flag until the engine owns the running/paused state (M4).
static PAUSED: AtomicBool = AtomicBool::new(false);
/// The whole window is hidden: only before the first-run screen is done.
static HIDDEN: AtomicBool = AtomicBool::new(false);
/// The corner of the work area that the overlay sits in: bit 0 is left, bit 1 is top.
static CORNER: AtomicU8 = AtomicU8::new(0);
/// The boxes that take clicks, in CSS px from the window's top-left corner: [left, top,
/// right, bottom]. The card, or the ring and its button. Clicks go through the rest.
static BOXES: Mutex<Vec<[f32; 4]>> = Mutex::new(Vec::new());

/// Makes the overlay window and starts the thread that keeps it in its corner.
///
/// Call this before `App::run`, not from a `setup` hook or with an `AppHandle`. Only then
/// does Tauri make the window directly and return a WebView2 failure. On the other paths it
/// only logs the failure, `build()` returns `Ok`, and the first `hwnd()` fails with "the
/// underlying handle is not available".
pub fn create(app: &App) -> anyhow::Result<()> {
    platform::create(app)
}

fn build(app: &App) -> tauri::Result<WebviewWindow> {
    WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("overlay.html".into()))
        .title("Tune")
        .inner_size(SIZE.0.into(), SIZE.1.into())
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        // Makes tao's own cached styles include WS_EX_NOACTIVATE too.
        .focusable(false)
        // macOS: the first click on the card reaches the page, although the window is never
        // key. Other platforms ignore it.
        .accept_first_mouse(true)
        // The platform code positions it, then shows it without activating it.
        .visible(false)
        .build()
}

pub fn is_paused() -> bool {
    PAUSED.load(Ordering::Relaxed)
}

/// Shows the pause sign or the ring. The ring means that capture runs (hard constraint 5), so
/// the caller stops capture before a pause and starts it after a resume.
pub fn set_paused(app: &AppHandle, paused: bool) {
    PAUSED.store(paused, Ordering::Relaxed);
    let _ = app.emit("state-changed", if paused { "paused" } else { "listening" });
}

/// Hides the whole overlay until the first-run screen is done. Capture must not run then.
pub fn set_hidden(app: &AppHandle, hidden: bool) {
    HIDDEN.store(hidden, Ordering::Relaxed);
    platform::show(app, !hidden);
}

/// How loud the music is now, 0 to 3: the size of the dot in the ring.
pub fn set_level(app: &AppHandle, level: u8) {
    let _ = app.emit_to(LABEL, "level-changed", level);
}

/// The watcher moves the window on its next tick.
pub fn set_corner(corner: Corner) {
    let bits = match corner {
        Corner::BottomRight => 0,
        Corner::BottomLeft => 1,
        Corner::TopRight => 2,
        Corner::TopLeft => 3,
    };
    CORNER.store(bits, Ordering::Relaxed);
}

/// The overlay says which boxes take clicks.
pub fn set_boxes(boxes: Vec<[f32; 4]>) {
    *BOXES.lock().unwrap_or_else(|e| e.into_inner()) = boxes;
}

/// The index of the box that the cursor is over. `x` and `y` are in CSS px from the window's
/// top-left corner. The page gets it as `overlay-hover`.
fn box_at((x, y): (f32, f32)) -> Option<usize> {
    let boxes = BOXES.lock().unwrap_or_else(|e| e.into_inner());
    find_box(&boxes, x, y)
}

fn find_box(boxes: &[[f32; 4]], x: f32, y: f32) -> Option<usize> {
    boxes
        .iter()
        .position(|b| (b[0]..b[2]).contains(&x) && (b[1]..b[3]).contains(&y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cursor_is_over_the_ring_its_button_or_neither() {
        // The ring in the bottom-right corner, with the button left of it.
        let boxes = [[263.0, 39.0, 308.0, 84.0], [212.0, 39.0, 263.0, 84.0]];
        assert_eq!(find_box(&boxes, 285.0, 60.0), Some(0));
        assert_eq!(find_box(&boxes, 263.0, 39.0), Some(0));
        assert_eq!(find_box(&boxes, 262.9, 60.0), Some(1));
        assert_eq!(find_box(&boxes, 200.0, 60.0), None);
        // In the gap between the ring and the edge of the screen.
        assert_eq!(find_box(&boxes, 310.0, 60.0), None);
        assert_eq!(find_box(&boxes, 285.0, 84.0), None);
        assert_eq!(find_box(&[], 285.0, 60.0), None);
    }
}
