//! User settings, as JSON in `settings.json` in the data folder (DESIGN.md §3.6).

use std::path::Path;

use serde::{Deserialize, Serialize};
use tauri_plugin_global_shortcut::{Modifiers, Shortcut};

use crate::audio::{Selection, CALL_APPS, DEFAULT_APPS};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Only,
    Except,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Corner {
    BottomRight,
    BottomLeft,
    TopRight,
    TopLeft,
}

/// A missing field gets its default, so an older file still loads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub mode: Mode,
    /// Ticked in "Only these apps". Lowercase app ids: executable names on Windows, bundle
    /// ids on macOS.
    pub only: Vec<String>,
    /// Ticked in "All apps except".
    pub except: Vec<String>,
    /// 0.2 to 0.8. Music plays when the classifier's mean score is `1 - sensitivity` or more.
    pub sensitivity: f32,
    /// How long the song card stays.
    pub card_secs: u32,
    pub corner: Corner,
    /// The three hotkeys, as text that `hotkey` reads ("Ctrl+Alt+I").
    pub key_identify: String,
    pub key_heart: String,
    pub key_pause: String,
    /// The client ID of the user's Spotify app. It is public; the login itself is in the
    /// system's credential store (DESIGN.md §5.7).
    pub spotify_client_id: String,
    /// Each song goes to the Spotify playlist, not only the favourites.
    pub spotify_all: bool,
    /// The user has seen the first-run screen. Until then Tune starts paused.
    pub welcomed: bool,
}

/// A hotkey from its text. `None` if the text is not a key, or if it has no Ctrl and no
/// Alt: a global hotkey on a plain key would take that key away from all other apps.
pub fn hotkey(text: &str) -> Option<Shortcut> {
    let key: Shortcut = text.parse().ok()?;
    key.mods
        .intersects(Modifiers::CONTROL | Modifiers::ALT)
        .then_some(key)
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mode: Mode::Only,
            only: DEFAULT_APPS.map(String::from).to_vec(),
            except: CALL_APPS.map(String::from).to_vec(),
            sensitivity: 0.5,
            card_secs: 6,
            corner: Corner::BottomRight,
            key_identify: "Ctrl+Alt+I".into(),
            key_heart: "Ctrl+Alt+H".into(),
            key_pause: "Ctrl+Alt+M".into(),
            spotify_client_id: String::new(),
            spotify_all: false,
            welcomed: false,
        }
    }
}

impl Settings {
    /// The defaults if there is no file, or if the file is not valid.
    pub fn load(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        match serde_json::from_str::<Self>(&text) {
            Ok(settings) => settings.checked(),
            Err(e) => {
                eprintln!(
                    "settings: {} is not valid, so Tune uses the defaults: {e}",
                    path.display()
                );
                Self::default()
            }
        }
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        Ok(std::fs::write(path, serde_json::to_string_pretty(self)?)?)
    }

    /// Brings each value into its range. The values come from a file or from the webview.
    pub fn checked(mut self) -> Self {
        let exes = |list: &mut Vec<String>| {
            for exe in list.iter_mut() {
                *exe = exe.trim().to_lowercase();
            }
            list.retain(|exe| !exe.is_empty());
            list.sort();
            list.dedup();
            list.truncate(200);
        };
        exes(&mut self.only);
        exes(&mut self.except);
        self.sensitivity = if self.sensitivity.is_finite() {
            self.sensitivity.clamp(0.2, 0.8)
        } else {
            0.5
        };
        self.card_secs = self.card_secs.clamp(2, 30);
        self.spotify_client_id.retain(|c| c.is_ascii_alphanumeric());
        self.spotify_client_id.truncate(64);
        // ponytail: two hotkeys with the same text stay as they are. The second one does
        // not register, and the log and the Settings tab say so.
        let default = Self::default();
        for (key, default) in [
            (&mut self.key_identify, default.key_identify),
            (&mut self.key_heart, default.key_heart),
            (&mut self.key_pause, default.key_pause),
        ] {
            if hotkey(key).is_none() {
                *key = default;
            }
        }
        self
    }

    /// The settings the webview sends, each value in its range. `welcomed` stays as it is
    /// in `current`: only the first-run screen's button (`finish_welcome`) sets it.
    pub fn edited(self, current: &Settings) -> Self {
        Self {
            welcomed: current.welcomed,
            ..self
        }
        .checked()
    }

    /// The hotkeys in a fixed order: identify, heart, pause.
    pub fn keys(&self) -> [&str; 3] {
        [&self.key_identify, &self.key_heart, &self.key_pause]
    }

    pub fn selection(&self) -> Selection {
        match self.mode {
            Mode::Only => Selection::Only(self.only.clone()),
            Mode::Except => Selection::Except(self.except.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_out_of_range_come_back_into_range() {
        let s: Settings = serde_json::from_str(
            r#"{ "mode": "except", "except": [" Discord.EXE ", "", "discord.exe"],
                 "sensitivity": 7, "card_secs": 0, "corner": "top-left",
                 "spotify_client_id": " 0a1B&x=\n" }"#,
        )
        .unwrap();
        let s = s.checked();
        assert_eq!(s.selection(), Selection::Except(vec!["discord.exe".into()]));
        assert_eq!(
            (s.sensitivity, s.card_secs, s.corner),
            (0.8, 2, Corner::TopLeft)
        );
        assert_eq!(s.spotify_client_id, "0a1Bx");
        // A field that the file doesn't have keeps its default.
        assert_eq!(s.only, Settings::default().only);
        // The defaults are in range and in order already.
        assert_eq!(Settings::default().checked(), Settings::default());
    }

    #[test]
    fn a_hotkey_that_is_not_valid_gets_its_default() {
        // A file from before the hotkey fields has the default keys.
        let old: Settings = serde_json::from_str(r#"{ "card_secs": 9 }"#).unwrap();
        assert_eq!(
            old.checked().keys(),
            ["Ctrl+Alt+I", "Ctrl+Alt+H", "Ctrl+Alt+M"]
        );

        let s: Settings = serde_json::from_str(
            r#"{ "key_identify": "Ctrl+Shift+F9", "key_heart": "not a key", "key_pause": "M" }"#,
        )
        .unwrap();
        // "M" has no Ctrl and no Alt, so it would take the M key from all apps.
        assert_eq!(
            s.checked().keys(),
            ["Ctrl+Shift+F9", "Ctrl+Alt+H", "Ctrl+Alt+M"]
        );
        assert!(hotkey("Shift+M").is_none());
        // The same key in two spellings is one hotkey.
        assert_eq!(hotkey("Ctrl+Alt+M"), hotkey("alt+control+KeyM"));
    }

    #[test]
    fn only_the_first_run_screen_sets_welcomed() {
        // A new install, and a file from before the first-run screen, show that screen.
        assert!(!Settings::default().welcomed);
        let old: Settings = serde_json::from_str(r#"{ "card_secs": 9 }"#).unwrap();
        assert!(!old.welcomed);

        // The webview's value is ignored, both ways. The other values are checked.
        let sent: Settings =
            serde_json::from_str(r#"{ "welcomed": true, "card_secs": 99 }"#).unwrap();
        let s = sent.clone().edited(&Settings::default());
        assert_eq!((s.welcomed, s.card_secs), (false, 30));
        let welcomed = Settings {
            welcomed: true,
            ..Settings::default()
        };
        let sent = Settings {
            welcomed: false,
            ..sent
        };
        assert!(sent.edited(&welcomed).welcomed);
    }

    #[test]
    fn a_saved_file_loads_again_and_a_bad_file_gives_the_defaults() {
        let path = std::env::temp_dir().join(format!("tune-test-{}.json", std::process::id()));
        let saved = Settings {
            card_secs: 9,
            welcomed: true,
            ..Settings::default()
        };
        saved.save(&path).unwrap();
        assert_eq!(Settings::load(&path), saved);
        std::fs::write(&path, r#"{ "corner": "middle" }"#).unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        std::fs::remove_file(&path).unwrap();
    }
}
