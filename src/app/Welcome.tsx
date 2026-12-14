import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { Save, Settings } from "./App";
import { Apps } from "./Apps";
import { Clock, Speaker, TuneRing, Waves } from "./icons";
import { AUTOSTART, COMPUTER } from "./platform";
import { useAutostart } from "./Settings";

const FACTS = [
  [
    Speaker,
    "Only the apps you tick",
    "Tune hears the sound that those apps play. It never opens the microphone.",
  ],
  [
    Waves,
    "Only a fingerprint goes out",
    `Tune sends a small fingerprint of the music to Shazam. The audio stays on this ${COMPUTER}.`,
  ],
  [Clock, "No audio on disk", "The last 12 seconds stay in memory, then they are gone."],
  [
    TuneRing,
    "The ring shows when Tune listens",
    "It sits in the corner of your screen. Click it to pause. A pause sign: no capture.",
  ],
] as const;

/** The first-run screen (M6). It shows instead of the tabs until Rust says `welcomed`. */
export function Welcome({
  settings,
  save,
  done,
}: {
  settings: Settings;
  save: Save;
  /** Gets the settings from `finish_welcome`. */
  done: (settings: Settings) => void;
}) {
  const [step, setStep] = useState<1 | 2>(1);
  // Why `finish_welcome` failed.
  const [error, setError] = useState("");
  // `finish_welcome` is running, so a second click does not call it again.
  const [busy, setBusy] = useState(false);
  const autostart = useAutostart();
  // A keyboard or screen-reader user lands on the new step, not on a button that is gone.
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => heading.current?.focus(), [step]);

  const start = () => {
    setError("");
    setBusy(true);
    void invoke<Settings>("finish_welcome").then(done, (e) => {
      setError(`${e}`);
      setBusy(false);
    });
  };

  return (
    <main className="welcome">
      {step === 1 ? (
        <>
          <div className="hello">
            <TuneRing />
            <h1 ref={heading} tabIndex={-1}>
              What Tune listens to
            </h1>
          </div>
          <ul className="facts">
            {FACTS.map(([Icon, title, text]) => (
              <li key={title}>
                <span aria-hidden="true">
                  <Icon />
                </span>
                <div>
                  <b>{title}</b>
                  <p>{text}</p>
                </div>
              </li>
            ))}
          </ul>
        </>
      ) : (
        <>
          <div>
            <h1 ref={heading} tabIndex={-1}>
              Pick your apps
            </h1>
            <p className="lead">
              Tune never captures an app with {settings.mode === "only" ? "no tick" : "a tick"}.
            </p>
          </div>
          <Apps settings={settings} save={save} bare />
          {autostart.on !== null && (
            <label className="autostart">
              <input
                type="checkbox"
                checked={autostart.on}
                onChange={(e) => autostart.set(e.target.checked)}
              />
              <b>{AUTOSTART}</b>
              <small role="status">
                {autostart.error || "Tune automatically starts when you turn on your device"}
              </small>
            </label>
          )}
        </>
      )}
      <footer>
        {error && <p role="alert">{error}</p>}
        <span role="img" aria-label={`Step ${step} of 2`}>
          {step}/2
        </span>
        {step === 1 ? (
          <button className="btn primary" onClick={() => setStep(2)}>
            Next
          </button>
        ) : (
          <div>
            <button className="btn" onClick={() => setStep(1)}>
              Back
            </button>
            <button className="btn primary" onClick={start} disabled={busy}>
              Start listening
            </button>
          </div>
        )}
      </footer>
    </main>
  );
}
