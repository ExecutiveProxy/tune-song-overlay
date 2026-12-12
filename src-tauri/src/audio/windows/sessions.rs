//! Lists apps that have audio sessions, for the app picker (DESIGN.md §3.5).

use windows::core::{w, Interface, Result, BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::Media::Audio::{
    eRender, AudioSessionStateActive, IAudioSessionControl2, IAudioSessionManager2,
    IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindow, GetWindowLongPtrW, GetWindowThreadProcessId,
    IsWindowVisible, GWL_EXSTYLE, GW_OWNER, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

use super::watcher::{processes, within};
use crate::audio::{AppInfo, CALL_APPS, DEFAULT_APPS};

/// The app list for the picker: each app with an audio session, and whether it plays. A
/// program with no taskbar button shows only while it plays, as on macOS: Windows has silent
/// ones (`textinputhost.exe`, a driver's helper) that nobody wants to pick.
pub fn list_apps() -> Result<Vec<AppInfo>> {
    let procs = processes()?;
    let own = std::process::id();
    let mut apps: Vec<AppInfo> = Vec::new();
    for (pid, playing) in pids()? {
        // Tune's own WebView2 plays the song clips (M5.5). It is not an app to pick.
        let Some(p) = procs
            .iter()
            .find(|p| p.pid == pid && !within(&procs, p, own))
        else {
            continue;
        };
        match apps.iter_mut().find(|a| a.exe == p.exe) {
            Some(app) => app.playing |= playing,
            None => apps.push(AppInfo {
                exe: p.exe.clone(),
                name: None,
                playing,
            }),
        }
    }
    let windows = taskbar_pids();
    apps.retain(|app| {
        let in_taskbar = || {
            let mut own = procs.iter().filter(|p| p.exe == app.exe);
            own.any(|p| windows.contains(&p.pid))
        };
        shows(app, in_taskbar)
    });
    apps.sort_by(|a, b| a.exe.cmp(&b.exe));
    Ok(apps)
}

/// An app that Tune ticks by itself always shows while it has a session: a call app often
/// waits in the tray with no window, and a tick must not be out of sight.
fn shows(app: &AppInfo, in_taskbar: impl FnOnce() -> bool) -> bool {
    let exe = app.exe.as_str();
    app.playing || DEFAULT_APPS.contains(&exe) || CALL_APPS.contains(&exe) || in_taskbar()
}

/// The processes that have a window with a taskbar button, on any virtual desktop.
/// ponytail: the window of a UWP app belongs to ApplicationFrameHost, so a silent UWP app is
/// not found here, and shows when it plays. Read the frame's child window if a user needs it.
fn taskbar_pids() -> Vec<u32> {
    unsafe extern "system" fn add(hwnd: HWND, pids: LPARAM) -> BOOL {
        // SAFETY: `pids` is the Vec below, which outlives EnumWindows. The rest only reads
        // from a window; a window that is gone gives zeros.
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let mut class = [0u16; 64];
            GetClassNameW(hwnd, &mut class);
            // The system makes these for UWP apps and its own panels, behind the real frame.
            let core =
                PCWSTR(class.as_ptr()).as_wide() == w!("Windows.UI.Core.CoreWindow").as_wide();
            if IsWindowVisible(hwnd).as_bool()
                && GetWindow(hwnd, GW_OWNER).is_err()
                && ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) == 0
                && !core
            {
                let mut pid = 0;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                (*(pids.0 as *mut Vec<u32>)).push(pid);
            }
        }
        true.into()
    }
    let mut pids: Vec<u32> = Vec::new();
    // SAFETY: the callback runs only during this call, on this thread.
    let _ = unsafe { EnumWindows(Some(add), LPARAM(&raw mut pids as isize)) };
    pids
}

/// Each process that has an audio session, and whether the session plays now. A process
/// with two sessions is in the list twice.
pub fn pids() -> Result<Vec<(u32, bool)>> {
    let mut pids = Vec::new();
    // SAFETY: COM calls with objects created here.
    unsafe {
        // Fails harmlessly if this thread is already in another apartment (e.g. the UI thread).
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        // Output (render) endpoints only. Tune never touches an input device (hard constraint 1).
        let devices = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        for i in 0..devices.GetCount()? {
            let manager: IAudioSessionManager2 = devices.Item(i)?.Activate(CLSCTX_ALL, None)?;
            let sessions = manager.GetSessionEnumerator()?;
            for j in 0..sessions.GetCount()? {
                let session = sessions.GetSession(j)?;
                let Ok(pid) = session.cast::<IAudioSessionControl2>()?.GetProcessId() else {
                    continue;
                };
                // pid 0 is the system sounds session.
                if pid != 0 {
                    pids.push((pid, session.GetState()? == AudioSessionStateActive));
                }
            }
        }
    }
    Ok(pids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_silent_program_with_no_taskbar_button_does_not_show() {
        let app = |exe: &str, playing| AppInfo {
            exe: exe.into(),
            name: None,
            playing,
        };
        assert!(!shows(&app("textinputhost.exe", false), || false));
        assert!(shows(&app("textinputhost.exe", true), || false));
        assert!(shows(&app("spotify.exe", false), || true));
        // Tune ticks these, so they show without a window.
        assert!(shows(&app(DEFAULT_APPS[0], false), || false));
        assert!(shows(&app(CALL_APPS[0], false), || false));
    }
}
