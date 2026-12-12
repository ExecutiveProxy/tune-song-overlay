import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { Save, Settings } from "./App";
import { appName, hue } from "./names";

/** `exe` is the app's id: the executable name on Windows, the bundle id on macOS. `name` is
 * the name to show, or null if `appName` must find one. */
type AppRow = { exe: string; name: string | null; playing: boolean; call: boolean };

const MODES = [
  ["only", "Only these apps", "Listen to the apps you tick, nothing else"],
  ["except", "All apps except", "Listen to everything apart from the apps you tick"],
] as const;

export function Apps({
  settings,
  save,
  bare = false,
}: {
  settings: Settings;
  save: Save;
  /** Only the list, with no mode buttons and no hint (the first-run screen). */
  bare?: boolean;
}) {
  const [apps, setApps] = useState<AppRow[]>([]);

  // Rust gives the apps that play audio now and the ticked apps that are installed.
  useEffect(() => {
    let live = true;
    const load = () =>
      void invoke<AppRow[]>("list_apps").then((now) => {
        if (!live) return;
        // A row stays while the tab is open, so an app that the user unticks is still
        // there to tick again.
        setApps((old) => {
          const gone = old.filter((o) => !now.some((n) => n.exe === o.exe));
          const rows = [...now, ...gone.map((o) => ({ ...o, playing: false }))];
          return rows.sort((a, b) => a.exe.localeCompare(b.exe));
        });
      });
    load();
    const timer = setInterval(load, 2000);
    return () => {
      live = false;
      clearInterval(timer);
    };
  }, []);

  const { mode } = settings;
  const ticked = settings[mode];
  // Not `ticked.length`: an app that is ticked but not installed has no row.
  const n = apps.filter((app) => ticked.includes(app.exe)).length;
  return (
    <div className="apps">
      {!bare && (
        <div className="modes" role="group" aria-label="Listening mode">
          {MODES.map(([id, title, text]) => (
            <button
              key={id}
              className="mode"
              aria-pressed={mode === id}
              onClick={() => save({ mode: id })}
            >
              <b>{title}</b>
              <span>{text}</span>
            </button>
          ))}
        </div>
      )}
      <ul className="applist">
        {apps.map((app) => (
          <li key={app.exe} className="app">
            <label>
              <input
                type="checkbox"
                checked={ticked.includes(app.exe)}
                onChange={(e) =>
                  save({
                    [mode]: e.target.checked
                      ? [...ticked, app.exe]
                      : ticked.filter((exe) => exe !== app.exe),
                  })
                }
              />
              <span className="ico" style={{ background: `hsl(${hue(app.exe)} 55% 45%)` }}>
                {appName(app.exe, app.name).charAt(0)}
              </span>
              <span className="name">
                {appName(app.exe, app.name)}
                <span className="exe">{app.exe}</span>
              </span>
            </label>
            {app.call && (
              <span className="callflag">
                Call app{mode === "except" && " · excluded by default"}
              </span>
            )}
            {app.playing && <span className="live">Playing now</span>}
          </li>
        ))}
      </ul>
      {!bare && (
        <p className="hint">
          {mode === "only"
            ? `Listening to ${n} app${n === 1 ? "" : "s"}. Anything not ticked is never captured.`
            : `Listening to every app except the ${n} ticked. Call apps are ticked by default so calls are never captured.`}
        </p>
      )}
    </div>
  );
}
