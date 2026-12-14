import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { Save, Settings } from "./App";
import { AUTOSTART } from "./platform";
import { Spotify } from "./Spotify";

const CORNERS = [
  ["bottom-right", "Bottom right"],
  ["bottom-left", "Bottom left"],
  ["top-right", "Top right"],
  ["top-left", "Top left"],
] as const;

const HOTKEYS = [
  ["key_identify", "Identify the song now"],
  ["key_heart", "Heart the last song"],
  ["key_pause", "Pause or resume"],
] as const;

/** The text of a key press ("Ctrl+Alt+M"), or null if Tune can't use it as a hotkey.
 * ponytail: letters, digits and F keys only. Add more key names if a user needs one. */
function hotkeyText(e: React.KeyboardEvent): string | null {
  const key = /^(?:Key|Digit)?([A-Z0-9]|F\d{1,2})$/.exec(e.code)?.[1];
  // Rust has the same rule: a hotkey with no Ctrl and no Alt takes a plain key from all apps.
  if (!key || !(e.ctrlKey || e.altKey)) return null;
  return [...modifiers(e), key].join("+");
}

/** The modifier keys that are down. */
function modifiers(e: React.KeyboardEvent): string[] {
  return [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift"].filter(
    (name): name is string => !!name,
  );
}

/** "Start with Windows" ("Start at login" on macOS). Rust keeps it with the system (the
 * registry, or a login item on macOS), not in settings.json, so it has its own
 * commands. The box shows Rust's answer, so on an error it keeps the old state. */
export function useAutostart() {
  // Hide the switch until Rust answers, and always for portable copies.
  const [on, setOn] = useState<boolean | null>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    void invoke<boolean | null>("get_autostart").then(setOn, (e) => {
      setOn(false);
      setError(`${e}`);
    });
  }, []);
  const set = (want: boolean) => {
    setError("");
    void invoke<boolean>("set_autostart", { on: want }).then(setOn, (e) => setError(`${e}`));
  };
  return { on, set, error };
}

/** A slider. The CSS fills its track up to `--at`. */
function Range({
  value,
  set,
  ...range
}: {
  min: number;
  max: number;
  step: number;
  value: number;
  set: (value: number) => void;
}) {
  const at = (value - range.min) / (range.max - range.min);
  return (
    <input
      type="range"
      {...range}
      value={value}
      style={{ "--at": at } as React.CSSProperties}
      onChange={(e) => set(+e.target.value)}
    />
  );
}

function Keys({ parts }: { parts: string[] }) {
  return parts.map((part, i) => (
    <span key={part}>
      {i > 0 && "+"}
      <kbd>{part}</kbd>
    </span>
  ));
}

export function SettingsTab({ settings, save }: { settings: Settings; save: Save }) {
  // The path of the CSV file, or why the export failed.
  const [exported, setExported] = useState("");
  // The hotkey that waits for a key press.
  const [recording, setRecording] = useState<string | null>(null);
  // The modifier keys that are down while a hotkey waits, so the user sees each key.
  const [held, setHeld] = useState<string[]>([]);
  // Why Tune did not take the last hotkey.
  const [refused, setRefused] = useState("");
  // The hotkeys that a different app owns.
  const [dead, setDead] = useState<string[]>([]);
  const autostart = useAutostart();
  const { key_identify, key_heart, key_pause } = settings;
  useEffect(() => {
    void invoke<string[]>("dead_hotkeys").then(setDead);
  }, [key_identify, key_heart, key_pause]);

  const record = (field: (typeof HOTKEYS)[number][0], e: React.KeyboardEvent) => {
    e.preventDefault();
    if (e.key === "Escape") return setRecording(null);
    setHeld(modifiers(e));
    const text = hotkeyText(e);
    if (!text) return;
    setRecording(null);
    setRefused("");
    if (text !== settings[field]) save({ [field]: text }).catch((error) => setRefused(`${error}`));
  };

  return (
    <div className="settings">
      <Spotify settings={settings} save={save} />
      <label className="field">
        <span>
          Corner<small>Where the ring and the card sit</small>
        </span>
        <select
          value={settings.corner}
          onChange={(e) => save({ corner: e.target.value as Settings["corner"] })}
        >
          {CORNERS.map(([id, label]) => (
            <option key={id} value={id}>
              {label}
            </option>
          ))}
        </select>
      </label>
      {autostart.on !== null && (
        <label className="field">
          <span>
            {AUTOSTART}
            <small role="status">
              {autostart.error || "Tune automatically starts when you turn on your device"}
            </small>
          </span>
          <input
            type="checkbox"
            checked={autostart.on}
            onChange={(e) => autostart.set(e.target.checked)}
          />
        </label>
      )}
      <div className="field">
        <span>
          History<small>{exported || "All songs, as a file for a spreadsheet"}</small>
        </span>
        <button
          className="btn"
          onClick={() =>
            void invoke<string>("export_csv").then(
              (path) => setExported(`Saved: ${path}`),
              (error) => setExported(`Export failed: ${error}`),
            )
          }
        >
          Export to CSV
        </button>
      </div>
      <div className="field">
        <span>
          Quit<small>Closing this window only puts it away, and Tune goes on</small>
        </span>
        <button className="btn" onClick={() => void invoke("quit")}>
          Quit Tune
        </button>
      </div>
      <details className="advanced">
        <summary>
          Advanced settings
          {dead.length > 0 && <small className="dead">A different app uses a hotkey</small>}
        </summary>
        <div className="field">
          <span>
            Hotkeys
            <small role="status">
              {refused || "Click a hotkey, then press the new keys (with Ctrl or Alt)"}
            </small>
          </span>
          <ul className="hotkeys">
            {HOTKEYS.map(([field, text]) => (
              <li key={field}>
                <button
                  className="btn hotkey"
                  aria-label={`${text}: ${settings[field]}. Change`}
                  onClick={() => {
                    setRecording(field);
                    setHeld([]);
                  }}
                  onKeyDown={(e) => recording === field && record(field, e)}
                  onKeyUp={(e) => recording === field && setHeld(modifiers(e))}
                  onBlur={() => setRecording(null)}
                >
                  {recording !== field ? (
                    <Keys parts={settings[field].split("+")} />
                  ) : held.length ? (
                    <Keys parts={[...held, "…"]} />
                  ) : (
                    "Press keys…"
                  )}
                </button>{" "}
                {text}
                {dead.includes(settings[field]) && (
                  <small className="dead">A different app uses this hotkey</small>
                )}
              </li>
            ))}
          </ul>
        </div>
        <label className="field">
          <span>
            Card time<small>How long a song card stays</small>
          </span>
          <Range
            min={2}
            max={15}
            step={1}
            value={settings.card_secs}
            set={(card_secs) => save({ card_secs })}
          />
          <output>{settings.card_secs} s</output>
        </label>
        <label className="field">
          <span>
            Sensitivity<small>Higher finds quiet music, but can take other sound for music</small>
          </span>
          <Range
            min={0.2}
            max={0.8}
            step={0.05}
            value={settings.sensitivity}
            set={(sensitivity) => save({ sensitivity })}
          />
          <output>{Math.round(settings.sensitivity * 100)}%</output>
        </label>
      </details>
    </div>
  );
}
