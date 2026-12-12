//! Which app plays each audio process's sound, for the app picker and the taps.
//!
//! Core Audio lists a "process object" for each process that has used audio. Browsers and
//! web views play from helper processes: Chrome from "Google Chrome Helper" (a child of
//! Chrome), Safari from `com.apple.WebKit.GPU`, an XPC service whose parent is launchd, so
//! the parent process doesn't lead to Safari. macOS itself tracks which app is
//! *responsible* for each process (TCC asks for permissions in that app's name), and
//! `responsibility_get_pid_responsible_for_pid` reads it. That's the owner Tune uses.
//!
//! An app's id is its lowercase bundle id ("com.google.chrome"). A process whose owner
//! isn't an app (a daemon, or a command-line tool that disclaimed its terminal) has the
//! lowercase name of its owner's executable as its id ("afplay").

use std::collections::HashMap;

use objc2_core_audio::{
    kAudioHardwarePropertyProcessObjectList, kAudioProcessPropertyIsRunningOutput,
    kAudioProcessPropertyPID, AudioObjectID,
};

use super::ca;
use crate::audio::{AppInfo, Selection};

extern "C" {
    /// The process that macOS holds responsible for `pid`: the app for its helpers and XPC
    /// services, the terminal app for a command run in it, else `pid` itself. Private, but
    /// exported by libSystem since macOS 10.14 and used by Chromium, LLDB and others. -1 if
    /// `pid` doesn't exist.
    fn responsibility_get_pid_responsible_for_pid(pid: libc::pid_t) -> libc::pid_t;
}

/// More levels than a real process tree has. It also ends a loop of reused process IDs.
const DEPTH: usize = 32;

/// One Core Audio process object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioProc {
    pub object: AudioObjectID,
    pub pid: i32,
    /// It plays sound now.
    pub output: bool,
}

/// What Tune knows about a process.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Info {
    pub parent: i32,
    pub responsible: i32,
    /// Lowercase executable file name.
    pub exe: String,
    /// Set if the process is an app: its lowercase bundle id and its name.
    pub app: Option<(String, String)>,
    /// Lowercase bundle ids of the `.app` folders that hold the executable, outermost
    /// first. "Discord Helper" is in `Discord.app/Contents/Frameworks/Discord Helper.app`,
    /// so it has Discord's id and its own.
    pub bundles: Vec<String>,
}

impl Info {
    /// Every id the user could have ticked for this process.
    fn ids(&self) -> impl Iterator<Item = &str> {
        let app = self.app.as_ref().map(|(bundle, _)| bundle.as_str());
        app.into_iter()
            .chain(self.bundles.iter().map(String::as_str))
            .chain([self.exe.as_str()])
    }
}

/// The processes that matter this round, by process ID.
pub type Table = HashMap<i32, Info>;

/// The audio of one app: every process object it owns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppAudio {
    /// As `AppInfo::exe`.
    pub id: String,
    /// The app's own name, or the executable name of a daemon or a tool.
    pub name: String,
    /// The owner is an app, not a daemon or a command-line tool.
    pub is_app: bool,
    pub playing: bool,
    /// Sorted, so two lists compare equal when the processes are the same.
    pub objects: Vec<AudioObjectID>,
    /// The processes that play through `objects`.
    pub pids: Vec<i32>,
}

/// The process that owns `pid`'s sound.
pub fn owner(table: &Table, pid: i32) -> i32 {
    match table.get(&pid) {
        Some(info) if info.responsible > 0 && table.contains_key(&info.responsible) => {
            info.responsible
        }
        _ => pid,
    }
}

/// The processes above `pid`, nearest first, as far as the table knows them.
fn ancestors(table: &Table, pid: i32) -> impl Iterator<Item = i32> + '_ {
    std::iter::successors(Some(pid), |&c| {
        let parent = table.get(&c)?.parent;
        (parent > 0 && parent != c && table.contains_key(&parent)).then_some(parent)
    })
    .skip(1)
    .take(DEPTH)
}

/// The sound of `pid` is Tune's own: the app window plays song clips (DESIGN.md §5.1,
/// M5.5) from Tune's WebKit processes. `own` is Tune's process ID. Tune's processes are
/// the ones macOS holds Tune responsible for: its WebKit XPC services, and any child it
/// starts. (Unlike Windows, the parent process doesn't matter: a child that disclaims
/// Tune is a program of its own, which is how the hardware test starts its players.)
/// When Tune runs from a terminal (`tauri dev`), the terminal is responsible for Tune, and
/// WebKit may give its processes Tune's responsible process instead of Tune; a WebKit
/// process that shares Tune's responsible process is Tune's too.
pub fn is_tune(table: &Table, pid: i32, own: i32) -> bool {
    if pid == own || owner(table, pid) == own {
        return true;
    }
    let tune_owner = owner(table, own);
    let webkit = table
        .get(&pid)
        .is_some_and(|i| i.exe.starts_with("com.apple.webkit."));
    tune_owner != own && webkit && owner(table, pid) == tune_owner
}

/// `pid`'s sound may be an excluded app's: the process itself, the app responsible for
/// it, or a process above it has an excluded id. Discord started from Terminal belongs to
/// Terminal, but it is still Discord.
pub fn touches(table: &Table, pid: i32, excluded: &[String]) -> bool {
    let hit = |q: i32| {
        table
            .get(&q)
            .is_some_and(|i| i.ids().any(|id| excluded.iter().any(|e| e == id)))
    };
    hit(pid) || hit(owner(table, pid)) || ancestors(table, pid).any(hit)
}

/// Groups the audio processes by owning app, without Tune's own. In A–Z order of id.
pub fn group(table: &Table, procs: &[AudioProc], own: i32) -> Vec<AppAudio> {
    let mut apps: Vec<AppAudio> = Vec::new();
    for p in procs {
        if is_tune(table, p.pid, own) {
            continue;
        }
        let o = owner(table, p.pid);
        let info = table.get(&o);
        let (id, name, is_app) = match info.and_then(|i| i.app.clone()) {
            Some((bundle, name)) => (bundle, name, true),
            None => match info {
                Some(i) if !i.exe.is_empty() => (i.exe.clone(), i.exe.clone(), false),
                // The process ended while we looked. It has no sound to capture.
                _ => continue,
            },
        };
        match apps.iter_mut().find(|a| a.id == id) {
            Some(a) => {
                a.playing |= p.output;
                a.objects.push(p.object);
                a.pids.push(p.pid);
            }
            None => apps.push(AppAudio {
                id,
                name,
                is_app,
                playing: p.output,
                objects: vec![p.object],
                pids: vec![p.pid],
            }),
        }
    }
    for a in &mut apps {
        a.objects.sort_unstable();
        a.objects.dedup();
    }
    apps.sort_by(|a, b| a.id.cmp(&b.id));
    apps
}

/// The apps to tap.
///
/// "Only these apps" takes what the user ticked, with every process macOS files under it.
/// As on Windows, where a stream takes a whole process tree, that includes a program the
/// app started: ticking Terminal captures a player run in it, even Discord started from
/// it.
///
/// "All apps except" (hard constraint 2) takes apps only, never a daemon or a tool:
/// FaceTime plays its calls from `avconferenced`, a daemon with no app, and a call app
/// could do the same. And it leaves out a whole app if any of its processes `touches` an
/// excluded app, rather than only that process: one tap holds all of an app's processes,
/// and the safe side is to tap none of them.
pub fn targets(table: &Table, apps: Vec<AppAudio>, selection: &Selection) -> Vec<AppAudio> {
    apps.into_iter()
        .filter(|a| match selection {
            Selection::Only(_) => selection.wants(&a.id),
            Selection::Except(excluded) => {
                a.is_app
                    && selection.wants(&a.id)
                    && !a.pids.iter().any(|&p| touches(table, p, excluded))
            }
        })
        .collect()
}

/// Every Core Audio process object, now.
pub fn audio_procs() -> ca::Result<Vec<AudioProc>> {
    let objects: Vec<AudioObjectID> =
        ca::get_list(ca::SYSTEM, kAudioHardwarePropertyProcessObjectList)?;
    Ok(objects
        .into_iter()
        .filter_map(|object| {
            // A process that ends between the list and here fails: leave it out.
            let pid: i32 = ca::get(object, kAudioProcessPropertyPID).ok()?;
            let output: u32 = ca::get(object, kAudioProcessPropertyIsRunningOutput).ok()?;
            Some(AudioProc {
                object,
                pid,
                output: output != 0,
            })
        })
        .collect())
}

/// Looks up the processes that `group`, `is_tune` and `touches` need: each of `pids`, the
/// process responsible for it, and the processes above it. A process that has ended, or
/// that Tune may not read, is left out.
pub fn load(pids: impl IntoIterator<Item = i32>) -> Table {
    let mut table = Table::new();
    let mut todo: Vec<i32> = pids.into_iter().collect();
    while let Some(pid) = todo.pop() {
        if pid <= 0 || table.contains_key(&pid) {
            continue;
        }
        let Some(path) = path(pid) else { continue };
        // SAFETY: a plain query; it returns -1 for a process that doesn't exist.
        let responsible = unsafe { responsibility_get_pid_responsible_for_pid(pid) };
        let parent = parent(pid).unwrap_or(0);
        // Both lead up to launchd, and `table` stops a loop, so this ends.
        todo.push(responsible);
        todo.push(parent);
        let exe = path.rsplit('/').next().unwrap_or_default().to_lowercase();
        let bundles = app_dirs(&path).into_iter().filter_map(bundle_id).collect();
        table.insert(
            pid,
            Info {
                parent,
                responsible,
                exe,
                app: app(pid),
                bundles,
            },
        );
    }
    table
}

/// The app list for the picker: each app with an audio process, and whether it plays.
/// A daemon, a tool or an app with no Dock icon shows only while it plays: macOS has a
/// dozen silent ones (`corespeechd`, `loginwindow`…) that nobody wants to pick.
pub fn list_apps() -> ca::Result<Vec<AppInfo>> {
    let procs = audio_procs()?;
    let own = std::process::id() as i32;
    let table = load(procs.iter().map(|p| p.pid).chain([own]));
    Ok(group(&table, &procs, own)
        .into_iter()
        .filter(|a| a.playing || a.pids.iter().any(|&p| in_dock(owner(&table, p))))
        .map(|a| AppInfo {
            exe: a.id,
            name: Some(a.name),
            playing: a.playing,
        })
        .collect())
}

/// The `.app` folders on an executable's path, outermost first.
fn app_dirs(path: &str) -> Vec<&str> {
    path.match_indices('/')
        .map(|(i, _)| &path[..i])
        .filter(|dir| dir.to_lowercase().ends_with(".app"))
        .collect()
}

/// The lowercase bundle id of the `.app` folder at `dir`.
fn bundle_id(dir: &str) -> Option<String> {
    use objc2_foundation::{NSBundle, NSString};
    objc2::rc::autoreleasepool(|_| {
        let bundle = NSBundle::bundleWithPath(&NSString::from_str(dir))?;
        Some(bundle.bundleIdentifier()?.to_string().to_lowercase())
    })
}

/// The full path of the process's executable.
fn path(pid: i32) -> Option<String> {
    let mut buf = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: proc_pidpath writes at most `buf.len()` bytes and returns the length.
    let len = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if len <= 0 {
        return None;
    }
    Some(String::from_utf8_lossy(&buf[..len as usize]).into_owned())
}

/// The parent process ID. The short info also works for other users' processes.
fn parent(pid: i32) -> Option<i32> {
    // SAFETY: proc_bsdshortinfo is plain integers and byte arrays; all zeroes is valid.
    let mut info: libc::proc_bsdshortinfo = unsafe { std::mem::zeroed() };
    let size = size_of::<libc::proc_bsdshortinfo>() as i32;
    // SAFETY: proc_pidinfo writes at most `size` bytes into `info`.
    let got = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDT_SHORTBSDINFO,
            0,
            (&raw mut info).cast(),
            size,
        )
    };
    (got == size).then_some(info.pbsi_ppid as i32)
}

/// `pid` is an app with a Dock icon. The parts of macOS that use audio (the login window,
/// Control Centre, Siri) are apps too, but have none, and neither has a menu bar app.
fn in_dock(pid: i32) -> bool {
    use objc2_app_kit::{NSApplicationActivationPolicy, NSRunningApplication};
    objc2::rc::autoreleasepool(|_| {
        NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
            .is_some_and(|app| app.activationPolicy() == NSApplicationActivationPolicy::Regular)
    })
}

/// The app's lowercase bundle id and name, if `pid` is an app that LaunchServices knows.
fn app(pid: i32) -> Option<(String, String)> {
    use objc2_app_kit::NSRunningApplication;
    objc2::rc::autoreleasepool(|_| {
        let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
        let bundle = app.bundleIdentifier()?.to_string().to_lowercase();
        let name = app
            .localizedName()
            .map_or_else(|| bundle.clone(), |n| n.to_string());
        Some((bundle, name))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(parent: i32, responsible: i32, exe: &str) -> Info {
        Info {
            parent,
            responsible,
            exe: exe.into(),
            ..Info::default()
        }
    }

    fn app(parent: i32, responsible: i32, exe: &str, bundle: &str, name: &str) -> Info {
        Info {
            app: Some((bundle.into(), name.into())),
            bundles: vec![bundle.into()],
            ..info(parent, responsible, exe)
        }
    }

    /// A Mac with Chrome, Safari, a FaceTime call, a terminal that runs `afplay`, a
    /// disclaimed `afplay`, and Tune with its own WebKit process.
    fn table() -> Table {
        Table::from([
            (1, info(0, 1, "launchd")),
            (
                10,
                app(1, 10, "google chrome", "com.google.chrome", "Google Chrome"),
            ),
            (11, info(10, 10, "google chrome helper")),
            (12, info(10, 10, "google chrome helper (renderer)")),
            (20, app(1, 20, "safari", "com.apple.safari", "Safari")),
            (21, info(1, 20, "com.apple.webkit.gpu")),
            (30, info(1, 30, "avconferenced")),
            (31, app(1, 31, "facetime", "com.apple.facetime", "FaceTime")),
            (40, app(1, 40, "terminal", "com.apple.terminal", "Terminal")),
            (41, info(40, 40, "zsh")),
            (42, info(41, 40, "afplay")),
            (43, info(41, 43, "afplay")),
            (70, app(1, 70, "tune", "com.tune.app", "Tune")),
            (71, info(1, 70, "com.apple.webkit.gpu")),
            (72, info(70, 70, "tune-helper")),
        ])
    }

    /// Discord started from Terminal: Terminal is responsible for it and for its helper.
    /// Discord itself isn't a running app to LaunchServices, but its executable sits in
    /// Discord.app, and its helper in a helper app inside Discord.app.
    fn with_discord_from_terminal() -> Table {
        let mut t = table();
        let discord = Info {
            bundles: vec!["com.hnc.discord".into()],
            ..info(41, 40, "discord")
        };
        let helper = Info {
            bundles: vec!["com.hnc.discord".into(), "com.hnc.discord.helper".into()],
            ..info(50, 40, "discord helper")
        };
        t.insert(50, discord);
        t.insert(51, helper);
        t
    }

    fn proc(object: u32, pid: i32, output: bool) -> AudioProc {
        AudioProc {
            object,
            pid,
            output,
        }
    }

    fn ids(apps: &[AppAudio]) -> Vec<&str> {
        apps.iter().map(|a| a.id.as_str()).collect()
    }

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn helpers_belong_to_the_app_responsible_for_them() {
        let t = table();
        assert_eq!(owner(&t, 11), 10); // Chrome's helper: its parent
        assert_eq!(owner(&t, 21), 20); // Safari's GPU process: parent is launchd
        assert_eq!(owner(&t, 42), 40); // a command in Terminal belongs to Terminal
        assert_eq!(owner(&t, 43), 43); // unless it disclaimed it
        assert_eq!(owner(&t, 99), 99); // gone
    }

    #[test]
    fn group_makes_one_app_of_all_its_processes() {
        let t = table();
        let procs = [
            proc(100, 11, false),
            proc(101, 12, true),
            proc(102, 10, false),
            proc(200, 21, false),
            proc(300, 30, true),
            proc(420, 42, false),
            proc(430, 43, true),
            proc(999, 99, true), // ended while we looked
        ];
        let apps = group(&t, &procs, 70);
        assert_eq!(
            ids(&apps),
            [
                "afplay",
                "avconferenced",
                "com.apple.safari",
                "com.apple.terminal",
                "com.google.chrome"
            ]
        );
        let chrome = &apps[4];
        assert_eq!(chrome.objects, [100, 101, 102]);
        assert!(chrome.playing && chrome.is_app);
        assert_eq!(chrome.name, "Google Chrome");
        assert!(!apps[2].playing);
        // A tool's name is its executable, so the app window doesn't cut "python3.12" at
        // the dot.
        let afplay = &apps[0];
        assert!(!afplay.is_app && afplay.name == "afplay" && afplay.objects == [430]);
    }

    #[test]
    fn tune_never_lists_or_captures_itself() {
        let t = table();
        let procs = [
            proc(700, 70, true),
            proc(710, 71, true),
            proc(720, 72, true),
            proc(100, 11, true),
        ];
        assert_eq!(ids(&group(&t, &procs, 70)), ["com.google.chrome"]);
        // Tune's tree, as a different process: Tune's processes are apps like any other.
        assert_eq!(group(&t, &procs, 5).len(), 2);
    }

    #[test]
    fn tune_run_from_a_terminal_still_leaves_out_its_webkit_process() {
        // `tauri dev`: Terminal is responsible for Tune, and for Tune's GPU process too.
        let mut t = table();
        t.insert(80, info(41, 40, "tune"));
        t.insert(81, info(1, 40, "com.apple.webkit.gpu"));
        let procs = [
            proc(810, 81, true),
            proc(420, 42, true),
            proc(200, 21, true),
        ];
        let apps = group(&t, &procs, 80);
        assert_eq!(ids(&apps), ["com.apple.safari", "com.apple.terminal"]);
        assert_eq!(apps[1].objects, [420]);
    }

    #[test]
    fn only_takes_the_ticked_apps_and_except_takes_apps_only() {
        let t = table();
        let procs = [
            proc(100, 11, true),
            proc(200, 21, true),
            proc(300, 30, true),
            proc(430, 43, true),
        ];
        let only = Selection::Only(strings(&["com.google.chrome", "afplay"]));
        assert_eq!(
            ids(&targets(&t, group(&t, &procs, 70), &only)),
            ["afplay", "com.google.chrome"]
        );
        // FaceTime's call plays from avconferenced, which no exclusion names: still out.
        let except = Selection::Except(strings(&["com.apple.facetime"]));
        assert_eq!(
            ids(&targets(&t, group(&t, &procs, 70), &except)),
            ["com.apple.safari", "com.google.chrome"]
        );
        let except = Selection::Except(strings(&["com.apple.safari"]));
        assert_eq!(
            ids(&targets(&t, group(&t, &procs, 70), &except)),
            ["com.google.chrome"]
        );
    }

    #[test]
    fn except_leaves_out_an_excluded_app_that_another_app_started() {
        let t = with_discord_from_terminal();
        // Discord's helper plays; afplay in the same terminal plays too.
        let procs = [
            proc(510, 51, true),
            proc(420, 42, true),
            proc(100, 11, true),
        ];
        let apps = group(&t, &procs, 70);
        assert_eq!(ids(&apps), ["com.apple.terminal", "com.google.chrome"]);
        assert_eq!(apps[0].objects, [420, 510]);

        // Excluded by the bundle id of the app it sits in: all of Terminal stays out,
        // afplay too (the safe side).
        let except = Selection::Except(strings(&["com.hnc.discord"]));
        assert_eq!(
            ids(&targets(&t, apps.clone(), &except)),
            ["com.google.chrome"]
        );
        // By the helper's own bundle id, or by an executable name.
        for excluded in ["com.hnc.discord.helper", "discord helper", "discord"] {
            let except = Selection::Except(strings(&[excluded]));
            assert_eq!(
                ids(&targets(&t, apps.clone(), &except)),
                ["com.google.chrome"],
                "{excluded}"
            );
        }
        // Nothing of Discord excluded: Terminal is an app like any other.
        let except = Selection::Except(strings(&["us.zoom.xos"]));
        assert_eq!(
            ids(&targets(&t, apps.clone(), &except)),
            ["com.apple.terminal", "com.google.chrome"]
        );
        // "Only these apps" with Terminal ticked takes Discord with it, as a Windows
        // stream takes a whole process tree.
        let only = Selection::Only(strings(&["com.apple.terminal"]));
        assert_eq!(ids(&targets(&t, apps, &only)), ["com.apple.terminal"]);
    }

    #[test]
    fn except_leaves_out_a_process_below_an_excluded_app() {
        // Zoom (excluded) started a player that disclaimed it: the player is its own
        // owner, but Zoom is above it.
        let mut t = table();
        t.insert(60, app(1, 60, "zoom.us", "us.zoom.xos", "Zoom"));
        t.insert(61, app(60, 61, "player", "com.example.player", "Player"));
        let procs = [proc(610, 61, true), proc(100, 11, true)];
        let apps = group(&t, &procs, 70);
        let except = Selection::Except(strings(&["us.zoom.xos"]));
        assert_eq!(
            ids(&targets(&t, apps.clone(), &except)),
            ["com.google.chrome"]
        );
        let except = Selection::Except(strings(&[]));
        assert_eq!(
            ids(&targets(&t, apps, &except)),
            ["com.example.player", "com.google.chrome"]
        );
    }

    #[test]
    fn app_dirs_finds_each_app_folder_on_the_path() {
        let path = "/Applications/Discord.app/Contents/Frameworks/Discord Helper.app/Contents/MacOS/Discord Helper";
        assert_eq!(
            app_dirs(path),
            [
                "/Applications/Discord.app",
                "/Applications/Discord.app/Contents/Frameworks/Discord Helper.app"
            ]
        );
        assert!(app_dirs("/usr/bin/afplay").is_empty());
    }

    /// Prints the real audio processes and their owners. Not a check: run it by hand with
    /// `cargo test probe_audio_processes -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn probe_audio_processes() {
        let procs = audio_procs().unwrap();
        let own = std::process::id() as i32;
        let t = load(procs.iter().map(|p| p.pid).chain([own]));
        for p in &procs {
            let o = owner(&t, p.pid);
            eprintln!(
                "obj {} pid {} out {} {:?} -> owner {o} {:?} tune {}",
                p.object,
                p.pid,
                p.output,
                t.get(&p.pid),
                t.get(&o).map(|i| (&i.exe, &i.app)),
                is_tune(&t, p.pid, own),
            );
        }
        for a in group(&t, &procs, own) {
            eprintln!("{a:?}");
        }
    }
}
