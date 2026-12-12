//! The overlay on Windows (DESIGN.md §5.5).
//!
//! Tauri builds the window; after that, every show, hide, move and restyle goes through Win32.
//! tao caches window flags and re-applies all of them on any setter call, and its `show()`
//! uses `SW_SHOW`, which activates the window. Calling Win32 directly keeps every change
//! non-activating, so the overlay can never knock a video out of fullscreen.

use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context;
use tauri::{App, AppHandle, Emitter, Manager};
use windows::Win32::Foundation::{HWND, POINT, RECT};

use super::{box_at, build, CORNER, HIDDEN, LABEL, SIZE};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect, IsWindowVisible,
    SetWindowLongPtrW, SetWindowPos, ShowWindowAsync, GWL_EXSTYLE, HWND_TOPMOST,
    SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SW_HIDE, SW_SHOWNOACTIVATE, WINDOW_EX_STYLE,
    WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

/// ponytail: polls the foreground window instead of a SetWinEventHook. A few cheap Win32
/// calls per tick; switch to the hook if this ever shows up in a profile.
const POLL: Duration = Duration::from_millis(250);
/// The poll while the cursor moves, so the ring and the card take clicks soon after the cursor
/// gets to them. A cursor that rests needs only the slow poll, so Tune wakes the CPU less.
const CURSOR_POLL: Duration = Duration::from_millis(30);
/// The fast poll goes on this long after the last move.
const CURSOR_REST: Duration = Duration::from_secs(1);
/// How long a start waits for WebView2. After a forced stop (for example `timeout` in a
/// console), the old WebView2 browser process can keep the data folder for about 50 s, and
/// no new webview can start in that time.
const WEBVIEW_WAIT: Duration = Duration::from_secs(90);
/// The error WebView2 gives in that time: ERROR_BUSY, "The requested resource is in use."
/// ponytail: matched in the error text, because wry boxes the error. If the text changes,
/// the start fails at once with the real error, as for any other WebView2 failure.
const WEBVIEW_BUSY: &str = "0x800700AA";
/// Never activates, no taskbar or Alt+Tab entry, clicks fall through to whatever is below.
/// `sync` clears WS_EX_TRANSPARENT while the cursor is over a box that takes clicks. Topmost is
/// set via SetWindowPos.
const EX_STYLE: WINDOW_EX_STYLE = WINDOW_EX_STYLE(
    WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0 | WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0,
);

/// See `overlay::create`.
pub fn create(app: &App) -> anyhow::Result<()> {
    let start = Instant::now();
    let mut told = false;
    let win = loop {
        match build(app) {
            Ok(win) => break win,
            Err(e) if e.to_string().contains(WEBVIEW_BUSY) && start.elapsed() < WEBVIEW_WAIT => {
                if !told {
                    eprintln!("overlay: an old WebView2 process is in the way. Tune waits for it.");
                    told = true;
                }
                thread::sleep(Duration::from_secs(1));
            }
            Err(e) => return Err(e).context("couldn't make the overlay window"),
        }
    };
    // HWND wraps a raw pointer and isn't Send, so hand the thread the address.
    let hwnd = win.hwnd()?.0 as isize;
    let app = app.handle().clone();
    thread::Builder::new()
        .name("overlay-watch".into())
        .spawn(move || watch(&app, HWND(hwnd as _)))?;
    Ok(())
}

/// Shows or hides the window at once, without activating it. The watcher also enforces
/// this every tick.
pub fn show(app: &AppHandle, visible: bool) {
    if let Some(hwnd) = app.get_webview_window(LABEL).and_then(|w| w.hwnd().ok()) {
        // SAFETY: plain Win32 call on our own live window handle.
        unsafe {
            let _ = ShowWindowAsync(hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }
}

fn watch(app: &AppHandle, hwnd: HWND) {
    let mut last_fg = HWND::default();
    let mut hover = None;
    let (mut last_cursor, mut moved) = (POINT::default(), Instant::now());
    loop {
        let mut cursor = POINT::default();
        // SAFETY: a read-only query. A failure (for example on the lock screen) gives no cursor.
        let cursor = unsafe { GetCursorPos(&mut cursor) }.ok().map(|()| cursor);
        if cursor.is_some_and(|c| c != last_cursor) {
            moved = Instant::now();
        }
        last_cursor = cursor.unwrap_or(last_cursor);
        // SAFETY: Win32 calls on our own window and read-only queries on others.
        let over = unsafe { sync(hwnd, &mut last_fg, cursor) };
        if over != hover {
            hover = over;
            // The webview gets no mouse events while the window is click-through, so it
            // can't see the cursor leave. It shows the ring's button and pauses the card's
            // timer on this event.
            let _ = app.emit("overlay-hover", hover);
        }
        let moves = moved.elapsed() < CURSOR_REST;
        thread::sleep(if moves { CURSOR_POLL } else { POLL });
    }
}

/// Brings the window in line with the hidden flag, the cursor and the foreground window's
/// monitor. Idempotent, so it's safe to run on every tick. Returns the box that the cursor is
/// over.
unsafe fn sync(hwnd: HWND, last_fg: &mut HWND, cursor: Option<POINT>) -> Option<usize> {
    if HIDDEN.load(Ordering::Relaxed) {
        if IsWindowVisible(hwnd).as_bool() {
            let _ = ShowWindowAsync(hwnd, SW_HIDE);
        }
        return None;
    }

    let mut win = RECT::default();
    let over = cursor
        .filter(|_| GetWindowRect(hwnd, &mut win).is_ok())
        .and_then(|cursor| box_at(in_window(win, GetDpiForWindow(hwnd), cursor)));

    // Re-assert our styles in case anything made tao rewrite GWL_EXSTYLE from its cache.
    // tao always adds WS_EX_APPWINDOW, which would put the overlay in Alt+Tab, where
    // selecting it would activate it. Strip it.
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    let mut want = (ex | EX_STYLE.0 as isize) & !(WS_EX_APPWINDOW.0 as isize);
    if over.is_some() {
        // The box takes clicks. WS_EX_NOACTIVATE stays, so a click can't take focus.
        want &= !(WS_EX_TRANSPARENT.0 as isize);
    }
    if ex != want {
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want);
    }

    let fg = GetForegroundWindow();
    if !fg.is_invalid() && fg != hwnd {
        let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (mut dpi, mut dpi_y) = (96, 96);
        if GetMonitorInfoW(mon, &mut info).as_bool()
            && GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y).is_ok()
        {
            let at = CORNER.load(Ordering::Relaxed);
            let target = corner(info.rcWork, dpi, at & 1 != 0, at & 2 != 0);
            let mut current = RECT::default();
            let _ = GetWindowRect(hwnd, &mut current);
            // A new foreground window (e.g. a player going fullscreen) may have been raised
            // above us, so re-assert topmost even if the position hasn't changed.
            if current != target || fg != *last_fg {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    target.left,
                    target.top,
                    target.right - target.left,
                    target.bottom - target.top,
                    SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
                );
            }
        }
        *last_fg = fg;
    }

    if !IsWindowVisible(hwnd).as_bool() {
        let _ = ShowWindowAsync(hwnd, SW_SHOWNOACTIVATE);
    }
    over
}

/// The cursor (screen px) in CSS px from the window's top-left corner. `dpi` is the window's.
fn in_window(win: RECT, dpi: u32, cursor: POINT) -> (f32, f32) {
    let css = |px: i32| px as f32 * 96.0 / dpi as f32;
    (css(cursor.x - win.left), css(cursor.y - win.top))
}

/// Physical-pixel window rect in a corner of the work area: the bottom-right one, unless
/// `left` or `top` say otherwise.
fn corner(work: RECT, dpi: u32, left: bool, top: bool) -> RECT {
    let scale = |v: i32| (i64::from(v) * i64::from(dpi) / 96) as i32;
    let (width, height) = (scale(SIZE.0), scale(SIZE.1));
    let x = if left { work.left } else { work.right - width };
    let y = if top { work.top } else { work.bottom - height };
    RECT {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn corner_at_100_percent() {
        // 1080p with a 40px taskbar at the bottom.
        assert_eq!(
            corner(rect(0, 0, 1920, 1040), 96, false, false),
            rect(1600, 944, 1920, 1040)
        );
    }

    #[test]
    fn corner_scales_with_dpi_on_a_second_monitor() {
        // 150% monitor to the right of the primary one.
        assert_eq!(
            corner(rect(1920, 0, 4480, 1392), 144, false, false),
            rect(4000, 1248, 4480, 1392)
        );
    }

    #[test]
    fn corner_on_a_monitor_left_of_primary() {
        assert_eq!(
            corner(rect(-1920, 0, 0, 1040), 96, false, false),
            rect(-320, 944, 0, 1040)
        );
    }

    #[test]
    fn corner_at_the_top_left_of_a_second_monitor() {
        let work = rect(1920, 0, 4480, 1392);
        assert_eq!(corner(work, 144, true, true), rect(1920, 0, 2400, 144));
        assert_eq!(corner(work, 144, true, false), rect(1920, 1248, 2400, 1392));
        assert_eq!(corner(work, 144, false, true), rect(4000, 0, 4480, 144));
    }

    #[test]
    fn the_cursor_in_the_window() {
        let at = |x, y| POINT { x, y };
        let win = rect(1600, 944, 1920, 1040);
        assert_eq!(in_window(win, 96, at(1800, 1000)), (200.0, 56.0));
        // 150% monitor: 1.5 screen px for each CSS px.
        let win = rect(4000, 1248, 4480, 1392);
        assert_eq!(in_window(win, 144, at(4300, 1332)), (200.0, 56.0));
    }
}
