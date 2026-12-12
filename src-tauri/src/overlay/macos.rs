//! The overlay on macOS (DESIGN.md §5.5).
//!
//! Tauri builds the window, then `create` swaps its class to a non-activating `NSPanel`.
//! After that, every show, hide and move goes through AppKit. tao's `show()` calls
//! `makeKeyAndOrderFront`, and a click on a plain window activates its app, which can take
//! the user out of a full-screen video. A non-activating panel that can't become key, shown
//! with `orderFrontRegardless`, never activates Tune (hard constraint 6).
//!
//! AppKit runs on the main thread only. The panel lives in a main-thread `thread_local`, and
//! the watcher thread only sends `tick` to the main thread, so no AppKit object ever crosses
//! threads.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{bail, Context};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{define_class, ffi, ClassType, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSEvent, NSPanel, NSRunningApplication,
    NSScreen, NSStatusWindowLevel, NSWindow, NSWindowAnimationBehavior, NSWindowCollectionBehavior,
    NSWindowStyleMask, NSWorkspace,
};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{kCGNullWindowID, CGWindowListCopyWindowInfo, CGWindowListOption};
use objc2_foundation::{
    ns_string, NSArray, NSDictionary, NSNumber, NSPoint, NSRect, NSSize, NSString,
};
use tauri::{App, AppHandle, Emitter};

use super::{box_at, build, CORNER, HIDDEN, SIZE};

/// How often the watcher puts the window in its corner and in line with the hidden flag.
const POLL: Duration = Duration::from_millis(250);
/// The poll while the cursor moves, so the ring and the card take clicks soon after the cursor
/// gets to them. A cursor that rests needs only the slow poll, so Tune wakes the CPU less.
const CURSOR_POLL: Duration = Duration::from_millis(30);
/// The fast poll goes on this long after the last move.
const CURSOR_REST: Duration = Duration::from_secs(1);
/// Above the menu bar (24) and the Dock (20), so also above a full-screen video, but below
/// pop-up menus (101), so another app's menu still opens over the card.
const LEVEL: isize = NSStatusWindowLevel;
/// How long after the start Tune looks for tao's launch activation.
const LAUNCH_YIELD: Duration = Duration::from_secs(5);
/// A window narrower or lower than this is not the one the user works in. Some apps keep
/// helper windows and strips at the normal level (a terminal here had a 68 pt high one).
const MIN_WINDOW: f64 = 100.0;

define_class!(
    // SAFETY: NSPanel has no subclassing rules that this breaks. The class adds no ivars, so
    // its instances are the same size as NSPanel's (see `make_panel`).
    #[unsafe(super(NSPanel, NSWindow))]
    #[thread_kind = MainThreadOnly]
    #[name = "TuneOverlayPanel"]
    struct OverlayPanel;

    impl OverlayPanel {
        // Never key and never main: keys go on to the app the user works in.
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            false
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main_window(&self) -> bool {
            false
        }
    }
);

thread_local! {
    /// The overlay panel. Main thread only, like everything AppKit.
    static PANEL: RefCell<Option<Retained<NSPanel>>> = const { RefCell::new(None) };
    /// The box that the cursor was over on the last tick.
    static HOVER: Cell<Option<usize>> = const { Cell::new(None) };
    /// Where the cursor was on the last tick, and when it last moved.
    static CURSOR: Cell<Option<(NSPoint, Instant)>> = const { Cell::new(None) };
    /// The front app on the last placement, to bring the panel to the front again when it
    /// changes.
    static FRONT: Cell<i32> = const { Cell::new(0) };
    /// When the overlay was made and the app that was in front then, until Tune has given
    /// the front back after the launch activation.
    static LAUNCH: Cell<Option<(Instant, i32)>> = const { Cell::new(None) };
}

/// A tick is on its way to the main thread. A busy main thread gets no pile of ticks.
static TICK_QUEUED: AtomicBool = AtomicBool::new(false);
/// The cursor moves, so the watcher polls fast.
static CURSOR_MOVES: AtomicBool = AtomicBool::new(false);

/// See `overlay::create`.
pub fn create(app: &App) -> anyhow::Result<()> {
    let mtm = MainThreadMarker::new().context("the overlay must be made on the main thread")?;
    let win = build(app).context("couldn't make the overlay window")?;
    let ns_window = win.ns_window()?.cast::<NSWindow>();
    // SAFETY: Tauri gives the live NSWindow of the window it just made, and we are on the
    // main thread. `retain` keeps it alive for as long as we hold it.
    let window = unsafe { Retained::retain(ns_window) }.context("no NSWindow for the overlay")?;
    let panel = make_panel(window, mtm)?;
    PANEL.with_borrow_mut(|p| *p = Some(panel));
    LAUNCH.set(Some((Instant::now(), front_app())));

    let app = app.handle().clone();
    thread::Builder::new()
        .name("overlay-watch".into())
        .spawn(move || watch(&app))?;
    Ok(())
}

/// Shows or hides the window at once, without activating it. The watcher also enforces
/// this every tick.
pub fn show(app: &AppHandle, visible: bool) {
    let _ = app.run_on_main_thread(move || {
        PANEL.with_borrow(|panel| {
            if let Some(panel) = panel {
                if visible {
                    panel.orderFrontRegardless();
                } else {
                    panel.orderOut(None);
                }
            }
        });
    });
}

/// Turns tao's window into a non-activating panel that floats over every Space and every
/// full-screen app, and lets clicks through.
fn make_panel(
    window: Retained<NSWindow>,
    _mtm: MainThreadMarker,
) -> anyhow::Result<Retained<NSPanel>> {
    let from: &AnyClass = window.class();
    let to = OverlayPanel::class();
    // The object keeps the memory of tao's class. The new class must not need more.
    if to.instance_size() > from.instance_size() {
        bail!(
            "the overlay can't become a panel: {} is {} bytes, {} is {}",
            to.name().to_string_lossy(),
            to.instance_size(),
            from.name().to_string_lossy(),
            from.instance_size()
        );
    }
    let ptr = Retained::as_ptr(&window).cast_mut().cast::<AnyObject>();
    // SAFETY: OverlayPanel is NSWindow -> NSPanel -> OverlayPanel and adds no ivars, so the
    // object has every ivar the new class reads, and it fits (checked above). tao's own
    // class only added `focusable` (which we no longer read, as our class answers
    // canBecomeKeyWindow itself) and a `sendEvent:` override for dragging, which the
    // overlay doesn't use. tauri-nspanel does the same swap.
    unsafe { ffi::object_setClass(ptr, to) };
    // SAFETY: the object's class is now OverlayPanel, a subclass of NSPanel.
    let panel = unsafe { Retained::cast_unchecked::<NSPanel>(window) };

    // NSPanel's own setStyleMask turns on the window server's "don't activate" flag. A
    // click on the card then goes to the webview and Tune stays in the background.
    panel.setStyleMask(panel.styleMask() | NSWindowStyleMask::NonactivatingPanel);
    panel.setBecomesKeyOnlyIfNeeded(true);
    // A panel hides when its app deactivates by default. Tune is never the active app.
    panel.setHidesOnDeactivate(false);
    // "Hide" (Cmd+H) and "Hide others" must not hide the indicator while capture runs.
    panel.setCanHide(false);
    panel.setLevel(LEVEL);
    panel.setCollectionBehavior(behaviour());
    panel.setHasShadow(false);
    panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
    // Click-through until the cursor is over a box that takes clicks.
    panel.setIgnoresMouseEvents(true);
    Ok(panel)
}

/// On every Space, over full-screen apps, fixed in Mission Control and out of Cmd+`.
fn behaviour() -> NSWindowCollectionBehavior {
    NSWindowCollectionBehavior::CanJoinAllSpaces
        | NSWindowCollectionBehavior::FullScreenAuxiliary
        | NSWindowCollectionBehavior::Stationary
        | NSWindowCollectionBehavior::IgnoresCycle
}

fn watch(app: &AppHandle) {
    let mut placed = Instant::now() - POLL;
    loop {
        // The screen and corner only need the slow poll, also while the cursor moves.
        let place = placed.elapsed() >= POLL;
        if place {
            placed = Instant::now();
        }
        if !TICK_QUEUED.swap(true, Ordering::Relaxed) {
            let handle = app.clone();
            let sent = app.run_on_main_thread(move || {
                TICK_QUEUED.store(false, Ordering::Relaxed);
                tick(&handle, place);
            });
            if sent.is_err() {
                // The event loop is gone: Tune is quitting.
                return;
            }
        }
        let moves = CURSOR_MOVES.load(Ordering::Relaxed);
        thread::sleep(if moves { CURSOR_POLL } else { POLL });
    }
}

/// Brings the panel in line with the hidden flag, the cursor and the screen the user works
/// on. Runs on the main thread. Idempotent, so it's safe to run on every tick.
fn tick(app: &AppHandle, place: bool) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    yield_launch(mtm);
    let cursor = NSEvent::mouseLocation();
    let moved = match CURSOR.get() {
        Some((last, at)) if last == cursor => at,
        _ => Instant::now(),
    };
    CURSOR.set(Some((cursor, moved)));
    CURSOR_MOVES.store(moved.elapsed() < CURSOR_REST, Ordering::Relaxed);
    let over = PANEL.with_borrow(|panel| sync(panel.as_ref()?, cursor, place, mtm));
    if over != HOVER.replace(over) {
        // The webview gets no mouse events while the window is click-through, so it can't
        // see the cursor leave. It shows the ring's button and pauses the card's timer on
        // this event.
        let _ = app.emit("overlay-hover", over);
    }
}

/// tao activates the app when it finishes launching, and Tauri has no switch for that. With
/// no window to type in (the app window is hidden after the first run), that only takes
/// the keyboard from the app the user works in, so Tune gives it back to that app.
/// An app with a Dock icon is often in front before this code runs, so Tune may not know that
/// app. Then Tune hides: macOS picks the app before it, and the overlay stays, because it can't
/// hide. (`NSApp.deactivate()` leaves Tune in front on macOS 26.) The first run shows the app
/// window, which is key, so Tune stays in front then.
fn yield_launch(mtm: MainThreadMarker) {
    let Some((start, before)) = LAUNCH.get() else {
        return;
    };
    let ns_app = NSApplication::sharedApplication(mtm);
    if start.elapsed() > LAUNCH_YIELD {
        LAUNCH.set(None);
    } else if ns_app.isActive() {
        LAUNCH.set(None);
        if ns_app.keyWindow().is_some() {
            return;
        }
        let other = (before != std::process::id() as i32)
            .then(|| NSRunningApplication::runningApplicationWithProcessIdentifier(before))
            .flatten();
        match other {
            Some(app) => {
                app.activateWithOptions(NSApplicationActivationOptions::empty());
            }
            None => ns_app.hide(None),
        }
    }
}

/// Returns the box that the cursor is over.
fn sync(panel: &NSPanel, cursor: NSPoint, place: bool, mtm: MainThreadMarker) -> Option<usize> {
    if HIDDEN.load(Ordering::Relaxed) {
        if panel.isVisible() {
            panel.orderOut(None);
        }
        if !panel.ignoresMouseEvents() {
            panel.setIgnoresMouseEvents(true);
        }
        return None;
    }

    let over = box_at(in_window(panel.frame(), cursor));
    // A box takes clicks. The panel stays non-activating, so a click can't take focus.
    if panel.ignoresMouseEvents() == over.is_some() {
        panel.setIgnoresMouseEvents(over.is_none());
    }

    if place {
        // Re-assert in case anything reset them.
        if panel.level() != LEVEL {
            panel.setLevel(LEVEL);
        }
        if panel.collectionBehavior() != behaviour() {
            panel.setCollectionBehavior(behaviour());
        }
        let front = front_app();
        if let Some(area) = area(mtm, front) {
            let at = CORNER.load(Ordering::Relaxed);
            let origin = corner(area, at & 1 != 0, at & 2 != 0);
            if panel.frame().origin != origin {
                panel.setFrameOrigin(origin);
            }
        }
        // A new front app (e.g. a player going full screen) may have come up over us.
        if front != FRONT.replace(front) {
            panel.orderFrontRegardless();
        }
    }

    if !panel.isVisible() {
        panel.orderFrontRegardless();
    }
    over
}

/// The process id of the app that has keyboard focus, or 0.
fn front_app() -> i32 {
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .map_or(0, |app| app.processIdentifier())
}

/// The part of the screen that the overlay goes in: the screen with the front app's window,
/// less the menu bar and the Dock. In full screen, the whole screen, less the notch.
fn area(mtm: MainThreadMarker, front: i32) -> Option<NSRect> {
    let screens = NSScreen::screens(mtm);
    // The primary screen is first, at (0, 0). Window-list rects are measured from its top.
    let primary = screens.firstObject()?.frame();
    let window = front_window(front, primary.size.height);
    let screen = window
        .and_then(|w| {
            let frames: Vec<NSRect> = screens.iter().map(|s| s.frame()).collect();
            best_screen(w, &frames).and_then(|i| screens.objectAtIndex(i).into())
        })
        // No window (e.g. the Finder with only the desktop): the screen with keyboard focus.
        .or_else(|| NSScreen::mainScreen(mtm))?;
    let inset = screen.safeAreaInsets().top;
    Some(work_area(
        screen.frame(),
        screen.visibleFrame(),
        inset,
        window,
    ))
}

/// The front app's frontmost normal-level window, in AppKit coordinates. The window list
/// gives bounds and owners without Screen Recording permission (only titles need it).
fn front_window(pid: i32, primary_height: f64) -> Option<NSRect> {
    if pid == 0 {
        return None;
    }
    let list = CGWindowListCopyWindowInfo(
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements,
        kCGNullWindowID,
    )?;
    let ptr = CFRetained::into_raw(list)
        .as_ptr()
        .cast::<NSArray<NSDictionary<NSString, AnyObject>>>();
    // SAFETY: CFArray is toll-free bridged with NSArray, and each entry of the window list
    // is a dictionary with string keys. `from_raw` takes over the +1 from the Copy call.
    let list = unsafe { Retained::from_raw(ptr) }?;
    // Front to back, so the first match is the window on top.
    list.iter().find_map(|info| {
        let number = |key: &NSString| info.objectForKey(key)?.downcast::<NSNumber>().ok();
        if number(ns_string!("kCGWindowOwnerPID"))?.intValue() != pid
            || number(ns_string!("kCGWindowLayer"))?.intValue() != 0
            // An invisible window is no one's work.
            || number(ns_string!("kCGWindowAlpha")).is_some_and(|a| a.doubleValue() <= 0.0)
        {
            return None;
        }
        let bounds = info
            .objectForKey(ns_string!("kCGWindowBounds"))?
            .downcast::<NSDictionary>()
            .ok()?;
        // SAFETY: the bounds are a dictionary of X, Y, Width and Height numbers.
        let bounds =
            unsafe { Retained::cast_unchecked::<NSDictionary<NSString, NSNumber>>(bounds) };
        let get = |key: &NSString| bounds.objectForKey(key).map(|n| n.doubleValue());
        let rect = NSRect::new(
            NSPoint::new(get(ns_string!("X"))?, get(ns_string!("Y"))?),
            NSSize::new(get(ns_string!("Width"))?, get(ns_string!("Height"))?),
        );
        (rect.size.width >= MIN_WINDOW && rect.size.height >= MIN_WINDOW)
            .then(|| flip(rect, primary_height))
    })
}

/// A window-list rect (origin at the primary screen's top-left, y down) in AppKit
/// coordinates (origin at the primary screen's bottom-left, y up).
fn flip(rect: NSRect, primary_height: f64) -> NSRect {
    let y = primary_height - rect.origin.y - rect.size.height;
    NSRect::new(NSPoint::new(rect.origin.x, y), rect.size)
}

/// The index of the screen that has most of the window.
fn best_screen(window: NSRect, screens: &[NSRect]) -> Option<usize> {
    let overlap = |s: &NSRect| {
        let w = (window.origin.x + window.size.width).min(s.origin.x + s.size.width)
            - window.origin.x.max(s.origin.x);
        let h = (window.origin.y + window.size.height).min(s.origin.y + s.size.height)
            - window.origin.y.max(s.origin.y);
        w.max(0.0) * h.max(0.0)
    };
    screens
        .iter()
        .enumerate()
        .map(|(i, s)| (i, overlap(s)))
        .filter(|&(_, o)| o > 0.0)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// The visible frame (no menu bar or Dock), unless the front window fills the whole screen.
/// That is a full-screen app: the menu bar and Dock are hidden, so the corner is the
/// screen's own, less the notch (`top_inset`) at the top.
fn work_area(frame: NSRect, visible: NSRect, top_inset: f64, window: Option<NSRect>) -> NSRect {
    let full = window.is_some_and(|w| {
        (w.origin.x - frame.origin.x).abs() < 1.0
            && (w.origin.y - frame.origin.y).abs() < 1.0
            && (w.size.width - frame.size.width).abs() < 1.0
            && (w.size.height - frame.size.height).abs() < 1.0
    });
    if full {
        NSRect::new(
            frame.origin,
            NSSize::new(frame.size.width, frame.size.height - top_inset),
        )
    } else {
        visible
    }
}

/// The panel's origin (its bottom-left, in AppKit coordinates) in a corner of `area`: the
/// bottom-right one, unless `left` or `top` say otherwise. CSS px are points on macOS.
fn corner(area: NSRect, left: bool, top: bool) -> NSPoint {
    let (w, h) = (f64::from(SIZE.0), f64::from(SIZE.1));
    NSPoint::new(
        if left {
            area.origin.x
        } else {
            area.origin.x + area.size.width - w
        },
        if top {
            area.origin.y + area.size.height - h
        } else {
            area.origin.y
        },
    )
}

/// The cursor (AppKit coordinates, y up) in CSS px from the window's top-left corner, y down.
fn in_window(frame: NSRect, cursor: NSPoint) -> (f32, f32) {
    let x = cursor.x - frame.origin.x;
    let y = frame.origin.y + frame.size.height - cursor.y;
    (x as f32, y as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
        NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
    }

    #[test]
    fn corners_of_the_primary_screen() {
        // A 1512 x 982 pt screen with a 33 pt menu bar and the Dock (70 pt) at the bottom.
        let visible = rect(0.0, 70.0, 1512.0, 879.0);
        assert_eq!(corner(visible, false, false), NSPoint::new(1192.0, 70.0));
        assert_eq!(corner(visible, true, false), NSPoint::new(0.0, 70.0));
        assert_eq!(corner(visible, false, true), NSPoint::new(1192.0, 853.0));
        assert_eq!(corner(visible, true, true), NSPoint::new(0.0, 853.0));
    }

    #[test]
    fn corners_of_screens_left_of_and_above_the_primary() {
        // Left of the primary one: x is negative.
        let left = rect(-1920.0, 0.0, 1920.0, 1080.0);
        assert_eq!(corner(left, false, false), NSPoint::new(-320.0, 0.0));
        assert_eq!(corner(left, true, true), NSPoint::new(-1920.0, 984.0));
        // Above the primary one: y starts at the primary's height.
        let above = rect(0.0, 982.0, 2560.0, 1440.0);
        assert_eq!(corner(above, false, false), NSPoint::new(2240.0, 982.0));
        assert_eq!(corner(above, false, true), NSPoint::new(2240.0, 2326.0));
    }

    #[test]
    fn window_list_rects_flip_to_appkit() {
        // A window at the top-left of a 982 pt high primary screen.
        assert_eq!(
            flip(rect(0.0, 0.0, 800.0, 600.0), 982.0),
            rect(0.0, 382.0, 800.0, 600.0)
        );
        // A window on a screen above the primary one has a negative window-list y.
        assert_eq!(
            flip(rect(100.0, -1440.0, 800.0, 600.0), 982.0),
            rect(100.0, 1822.0, 800.0, 600.0)
        );
    }

    #[test]
    fn the_screen_with_most_of_the_window() {
        let screens = [
            rect(0.0, 0.0, 1512.0, 982.0),
            rect(1512.0, 0.0, 2560.0, 1440.0),
        ];
        assert_eq!(
            best_screen(rect(100.0, 100.0, 800.0, 600.0), &screens),
            Some(0)
        );
        // Mostly on the second screen.
        assert_eq!(
            best_screen(rect(1400.0, 100.0, 800.0, 600.0), &screens),
            Some(1)
        );
        // On no screen.
        assert_eq!(best_screen(rect(9000.0, 0.0, 10.0, 10.0), &screens), None);
    }

    #[test]
    fn full_screen_uses_the_whole_screen_less_the_notch() {
        let frame = rect(0.0, 0.0, 1512.0, 982.0);
        let visible = rect(0.0, 70.0, 1512.0, 879.0);
        // An ordinary window: the visible frame.
        let window = Some(rect(100.0, 100.0, 800.0, 600.0));
        assert_eq!(work_area(frame, visible, 32.0, window), visible);
        assert_eq!(work_area(frame, visible, 32.0, None), visible);
        // A full-screen window: the screen, less the 32 pt notch band at the top.
        let full = work_area(frame, visible, 32.0, Some(frame));
        assert_eq!(full, rect(0.0, 0.0, 1512.0, 950.0));
        assert_eq!(corner(full, false, false), NSPoint::new(1192.0, 0.0));
        assert_eq!(corner(full, false, true), NSPoint::new(1192.0, 854.0));
    }

    #[test]
    fn the_cursor_in_the_window() {
        // The window's top is at y = 166 on the screen.
        let frame = rect(1192.0, 70.0, 320.0, 96.0);
        assert_eq!(in_window(frame, NSPoint::new(1400.0, 100.0)), (208.0, 66.0));
        assert_eq!(in_window(frame, NSPoint::new(1192.0, 166.0)), (0.0, 0.0));
        // The same on a screen left of the primary one.
        let frame = rect(-320.0, 0.0, 320.0, 96.0);
        assert_eq!(in_window(frame, NSPoint::new(-100.0, 30.0)), (220.0, 66.0));
    }
}
