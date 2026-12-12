//! The few system calls outside audio capture and the overlay that differ between Windows
//! and macOS: an error box, opening a URL, showing a file in the file manager, showing the
//! app window or putting it away, and whether an app is installed.

pub use imp::{bring_up, error_box, installed, open_url, put_away, reveal, start_away};

#[cfg(windows)]
mod imp {
    use tauri::window::Color;
    use tauri::WebviewWindow;
    use windows::Win32::Foundation::COLORREF;
    use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CAPTION_COLOR};
    use windows::Win32::UI::WindowsAndMessaging::{
        IsIconic, SetForegroundWindow, ShowWindow, SHOW_WINDOW_CMD, SW_MINIMIZE, SW_RESTORE,
        SW_SHOW, SW_SHOWMINNOACTIVE,
    };

    // A hidden window has no taskbar button, so on Windows "away" is minimised. These three use
    // Win32 and not Tauri's setters: tao believes that the window is hidden, because it has no
    // way to start one minimised without a flash, and it hides the window again on each setter
    // call. The overlay has the same rule (DESIGN.md §5.5).

    /// Puts the new window in the taskbar, minimised, without taking the focus. Its title bar
    /// is orange.
    pub fn start_away(window: &WebviewWindow) {
        if let Ok(hwnd) = window.hwnd() {
            let Color(r, g, b, _) = crate::ORANGE;
            // COLORREF is 0x00BBGGRR.
            let colour = COLORREF(u32::from_le_bytes([r, g, b, 0]));
            // SAFETY: a plain call on our own live window handle, with a value that outlives it.
            // Windows 10 has no such colour and gives an error: the title bar stays white.
            unsafe {
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_CAPTION_COLOR,
                    (&raw const colour).cast(),
                    size_of::<COLORREF>() as u32,
                );
            }
        }
        show(window, SW_SHOWMINNOACTIVE);
    }

    /// Minimises the window to its taskbar button.
    pub fn put_away(window: &WebviewWindow) {
        show(window, SW_MINIMIZE);
    }

    /// Shows the window in front, with the focus.
    pub fn bring_up(window: &WebviewWindow) {
        let Ok(hwnd) = window.hwnd() else {
            return;
        };
        // SAFETY: plain Win32 calls on our own live window handle.
        unsafe {
            // SW_RESTORE would also make a maximised window small.
            let away = IsIconic(hwnd).as_bool();
            let _ = ShowWindow(hwnd, if away { SW_RESTORE } else { SW_SHOW });
            let _ = SetForegroundWindow(hwnd);
        }
    }

    fn show(window: &WebviewWindow, how: SHOW_WINDOW_CMD) {
        if let Ok(hwnd) = window.hwnd() {
            // SAFETY: a plain Win32 call on our own live window handle.
            unsafe {
                let _ = ShowWindow(hwnd, how);
            }
        }
    }

    /// A modal error box with no owner window. It returns when the user closes it.
    pub fn error_box(msg: &str) {
        use windows::core::HSTRING;
        use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
        // SAFETY: a plain modal message box with no owner window.
        unsafe {
            MessageBoxW(
                None,
                &HSTRING::from(msg),
                &HSTRING::from("Tune"),
                MB_OK | MB_ICONERROR,
            )
        };
    }

    /// Opens a URL in the default browser. Call it from a command with no `async`.
    pub fn open_url(url: &str) -> Result<(), String> {
        shell_open(url, "")
    }

    /// Shows a file selected in Explorer. Call it from a command with no `async`.
    pub fn reveal(path: &str) -> Result<(), String> {
        shell_open("explorer.exe", &format!("/select,\"{path}\""))
    }

    /// This app is on the PC (DESIGN.md §3.5). `exe` is one of the app ids in the code:
    /// Windows has no full list of executable names, so this looks in the places where those
    /// apps register or install themselves.
    pub fn installed(exe: &str) -> bool {
        use std::path::PathBuf;

        // An app from the Store has a link with its executable name here.
        let store = format!(r"Microsoft\WindowsApps\{exe}");
        let folders: &[(&str, &str)] = match exe {
            "brave.exe" => &[
                (
                    "ProgramFiles",
                    r"BraveSoftware\Brave-Browser\Application\brave.exe",
                ),
                (
                    "LOCALAPPDATA",
                    r"BraveSoftware\Brave-Browser\Application\brave.exe",
                ),
            ],
            "chrome.exe" => &[
                ("ProgramFiles", r"Google\Chrome\Application\chrome.exe"),
                ("ProgramFiles(x86)", r"Google\Chrome\Application\chrome.exe"),
                ("LOCALAPPDATA", r"Google\Chrome\Application\chrome.exe"),
            ],
            // Discord's own folder has the version in its name. The updater's does not.
            "discord.exe" => &[("LOCALAPPDATA", r"Discord\Update.exe")],
            "firefox.exe" => &[
                ("ProgramFiles", r"Mozilla Firefox\firefox.exe"),
                ("ProgramFiles(x86)", r"Mozilla Firefox\firefox.exe"),
                ("LOCALAPPDATA", r"Mozilla Firefox\firefox.exe"),
            ],
            "msedge.exe" => &[
                (
                    "ProgramFiles(x86)",
                    r"Microsoft\Edge\Application\msedge.exe",
                ),
                ("ProgramFiles", r"Microsoft\Edge\Application\msedge.exe"),
            ],
            // An older Opera has its executable in a version folder, next to launcher.exe.
            "opera.exe" => &[
                ("LOCALAPPDATA", r"Programs\Opera\opera.exe"),
                ("LOCALAPPDATA", r"Programs\Opera\launcher.exe"),
                ("LOCALAPPDATA", r"Programs\Opera GX\opera.exe"),
                ("LOCALAPPDATA", r"Programs\Opera GX\launcher.exe"),
                ("ProgramFiles", r"Opera\opera.exe"),
                ("ProgramFiles", r"Opera\launcher.exe"),
            ],
            "skype.exe" => &[
                (
                    "ProgramFiles(x86)",
                    r"Microsoft\Skype for Desktop\Skype.exe",
                ),
                ("ProgramFiles", r"Microsoft\Skype for Desktop\Skype.exe"),
            ],
            "slack.exe" => &[
                ("LOCALAPPDATA", r"slack\slack.exe"),
                ("ProgramFiles", r"Slack\slack.exe"),
            ],
            "teams.exe" => &[("LOCALAPPDATA", r"Microsoft\Teams\current\Teams.exe")],
            "vivaldi.exe" => &[
                ("LOCALAPPDATA", r"Vivaldi\Application\vivaldi.exe"),
                ("ProgramFiles", r"Vivaldi\Application\vivaldi.exe"),
            ],
            "vlc.exe" => &[
                ("ProgramFiles", r"VideoLAN\VLC\vlc.exe"),
                ("ProgramFiles(x86)", r"VideoLAN\VLC\vlc.exe"),
            ],
            "zoom.exe" => &[
                ("APPDATA", r"Zoom\bin\Zoom.exe"),
                ("ProgramFiles", r"Zoom\bin\Zoom.exe"),
                ("ProgramFiles(x86)", r"Zoom\bin\Zoom.exe"),
            ],
            _ => &[],
        };
        let mut paths = folders
            .iter()
            .copied()
            .chain([("LOCALAPPDATA", store.as_str())])
            .filter_map(|(var, path)| Some(PathBuf::from(std::env::var_os(var)?).join(path)))
            .chain(app_path(exe));
        // Not `exists`: it follows a Store link, and that fails.
        paths.any(|path| path.symlink_metadata().is_ok())
    }

    /// Where an app says its executable is: the "App Paths" key, which the Run box uses too.
    fn app_path(exe: &str) -> Option<std::path::PathBuf> {
        use windows::core::{HSTRING, PCWSTR};
        use windows::Win32::System::Registry::{
            RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ,
        };

        let key = HSTRING::from(format!(
            r"Software\Microsoft\Windows\CurrentVersion\App Paths\{exe}"
        ));
        [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
            .into_iter()
            .find_map(|root| {
                let mut text = [0u16; 1024];
                let mut bytes = size_of_val(&text) as u32;
                // SAFETY: the buffer and its size in bytes live until the call returns. A
                // null value name reads the key's default value.
                let result = unsafe {
                    RegGetValueW(
                        root,
                        &key,
                        PCWSTR::null(),
                        RRF_RT_REG_SZ,
                        None,
                        Some(text.as_mut_ptr().cast()),
                        Some(&mut bytes),
                    )
                };
                result.ok().ok()?;
                let len = text.iter().position(|&c| c == 0).unwrap_or(text.len());
                let path = String::from_utf16_lossy(&text[..len]);
                let path = path.trim_matches('"');
                (!path.is_empty()).then(|| path.into())
            })
    }

    /// Opens a file or a URL as Explorer does. Call it from a command with no `async`: the
    /// main thread has the COM apartment that the shell wants.
    fn shell_open(file: &str, params: &str) -> Result<(), String> {
        use windows::core::{w, HSTRING, PCWSTR};
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        // SAFETY: the strings live until the call returns.
        let result = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                &HSTRING::from(file),
                &HSTRING::from(params),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        // The shell returns a number above 32 for success.
        if result.0 as usize > 32 {
            Ok(())
        } else {
            Err(format!("couldn't open {file}"))
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::process::Command;

    use tauri::WebviewWindow;

    /// The window starts hidden. The Dock icon is there without it.
    pub fn start_away(_: &WebviewWindow) {}

    /// Hides the window, as a close does in other Mac apps that go on without a window.
    pub fn put_away(window: &WebviewWindow) {
        let _ = window.hide();
    }

    /// Shows the window in front, with the focus.
    pub fn bring_up(window: &WebviewWindow) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }

    /// A modal alert from `osascript`, so there is no AppKit code here. It returns when the
    /// user closes it. The message goes in as an argument, so it needs no escaping.
    pub fn error_box(msg: &str) {
        let shown = Command::new("/usr/bin/osascript")
            .args([
                "-e",
                "on run argv",
                "-e",
                "display alert \"Tune\" message (item 1 of argv) as critical",
                "-e",
                "end run",
                msg,
            ])
            .status();
        if let Err(e) = shown {
            eprintln!("couldn't show the error box: {e}");
        }
    }

    /// Opens a URL in the default browser.
    pub fn open_url(url: &str) -> Result<(), String> {
        open(&[url])
    }

    /// Shows a file selected in Finder.
    pub fn reveal(path: &str) -> Result<(), String> {
        open(&["-R", path])
    }

    /// This app is on the Mac (DESIGN.md §3.5). `id` is a bundle id; Launch Services does not
    /// look at its case.
    pub fn installed(id: &str) -> bool {
        use objc2_app_kit::NSWorkspace;
        use objc2_foundation::NSString;

        objc2::rc::autoreleasepool(|_| {
            NSWorkspace::sharedWorkspace()
                .URLForApplicationWithBundleIdentifier(&NSString::from_str(id))
                .is_some()
        })
    }

    fn open(args: &[&str]) -> Result<(), String> {
        let status = Command::new("/usr/bin/open")
            .args(args)
            .status()
            .map_err(|e| format!("couldn't run open: {e}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("couldn't open {}", args.join(" ")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_system_browser_and_not_an_app_that_does_not_exist() {
        let browser = if cfg!(windows) {
            "msedge.exe"
        } else {
            "com.apple.safari"
        };
        assert!(installed(browser));
        assert!(!installed("com.example.tune-no-such-app.exe"));
    }
}
