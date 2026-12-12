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
            <button className="btn" type="button" onClick={() => void invoke("spotify_help")}>
              How to get one
            </button>
          </form>
        )}
      </div>
      {connected && (
        <label className="field">
          <span>
            Songs for Spotify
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
