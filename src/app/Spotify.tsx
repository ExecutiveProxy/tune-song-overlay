import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Save, Settings } from "./App";

type Status = { connected: boolean; error: string };

/** The connection to the user's Spotify account (DESIGN.md §5.7). Rust does all of the login. */
export function Spotify({ settings, save }: { settings: Settings; save: Save }) {
  const [status, setStatus] = useState<Status>({ connected: false, error: "" });
  const [id, setId] = useState(settings.spotify_client_id);
  // The browser shows Spotify's login page, and Rust waits for the answer.
  const [waiting, setWaiting] = useState(false);
  // Why the last click did not work.
  const [failed, setFailed] = useState("");

  useEffect(() => {
    const load = () => void invoke<Status>("spotify_status").then(setStatus);
    load();
    const changed = listen("spotify-changed", load);
    return () => void changed.then((unlisten) => unlisten());
  }, []);

  const connect = async () => {
    setFailed("");
    setWaiting(true);
    try {
      await save({ spotify_client_id: id.trim() });
      await invoke("connect_spotify");
    } catch (error) {
      setFailed(`${error}`);
    }
    setWaiting(false);
  };
  // This also stops a login that waits.
  const disconnect = () => {
    setFailed("");
    invoke("disconnect_spotify").catch((error) => setFailed(`${error}`));
  };

  const { connected } = status;
  const text = waiting
    ? "Log in on the page in your browser"
    : failed ||
      status.error ||
      (connected
        ? "Connected. Songs go to your private playlist “Tune”"
        : "Puts your songs in a private playlist. Needs a free client ID");
  return (
    <>
      <div className="field">
        <span>
          Spotify<small role="status">{text}</small>
        </span>
        {connected || waiting ? (
          <button className="btn" onClick={disconnect}>
            {waiting ? "Cancel" : "Disconnect"}
          </button>
        ) : (
          <form
            className="spotify"
            onSubmit={(e) => {
              e.preventDefault();
              void connect();
            }}
          >
            <input
              aria-label="Spotify client ID"
              placeholder="Client ID"
              autoComplete="off"
              spellCheck={false}
              value={id}
              onChange={(e) => setId(e.target.value)}
            />
            <button className="btn" disabled={!id.trim()}>
              Connect
            </button>
          </form>
        )}
      </div>
      {!connected && (
        <details className="help">
          <summary>How to get a client ID</summary>
          <p>To make your own, you need Spotify Premium:</p>
          <ol>
            <li>
              Log in to the Spotify dashboard and click <b>Create app</b>. Any name and description
              will do.
              <button className="btn" onClick={() => void invoke("open_spotify_dashboard")}>
                Open the dashboard
              </button>
            </li>
            <li>
              As the <b>Redirect URI</b>, put <code>http://127.0.0.1:8697/callback</code>
            </li>
            <li>
              Tick <b>Web API</b>, then save.
            </li>
            <li>
              Copy the <b>Client ID</b> from the app’s settings. You do not need the client secret.
            </li>
            <li>
              Paste it above, click <b>Connect</b>, and log in on the page in your browser.
            </li>
          </ol>
          <p>
            No Premium? A friend can give you their client ID. They must first add your name and the
            email of your Spotify account under <b>User Management</b> in their app.
          </p>
        </details>
      )}
      {connected && (
        <label className="field joined">
          <span>
            Songs to save
            <small>
              {settings.spotify_all
                ? "Each song that Tune finds goes in and stays in"
                : "If you un-heart a song, it leaves the playlist"}
            </small>
          </span>
          <select
            value={settings.spotify_all ? "all" : "liked"}
            onChange={(e) => void save({ spotify_all: e.target.value === "all" })}
          >
            <option value="liked">Favourites</option>
            <option value="all">All songs</option>
          </select>
        </label>
      )}
    </>
  );
}
