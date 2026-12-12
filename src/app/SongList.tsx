import { useState, type ReactNode } from "react";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import type { Song } from "./App";
import { Clip, Heart, Note } from "./icons";
import { appName, band } from "./names";
import type { Preview } from "./usePreview";

const DAY = 864e5;

/** "Today", "Yesterday" or "Mon 5 Oct", and the time. */
function when(ms: number): [string, string] {
  const date = new Date(ms);
  const midnight = (d: Date) => new Date(d).setHours(0, 0, 0, 0);
  const days = Math.round((midnight(new Date()) - midnight(date)) / DAY);
  const time = date.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
  if (days <= 0) return ["Today", time];
  if (days === 1) return ["Yesterday", time];
  return [
    date.toLocaleDateString("en-GB", { weekday: "short", day: "numeric", month: "short" }),
    time,
  ];
}

/** `text`, with each place that matches the search in a `<mark>`. */
function Mark({ text, query }: { text: string; query: string }) {
  const parts: ReactNode[] = [];
  const [lower, q] = [text.toLowerCase(), query.toLowerCase()];
  let at = 0;
  for (let i = q ? lower.indexOf(q) : -1; i >= 0; i = lower.indexOf(q, at)) {
    parts.push(text.slice(at, i), <mark key={i}>{text.slice(i, i + q.length)}</mark>);
    at = i + q.length;
  }
  return [...parts, text.slice(at)];
}

type Props = {
  songs: Song[];
  query: string;
  /** Show the first found time, not the last (the "First found" sort). */
  first: boolean;
  fresh: string | null;
  preview: Preview;
  empty: string;
};

export function SongList({ songs, query, first, fresh, preview, empty }: Props) {
  // The key of the song that the user asked to remove (right-click).
  const [removing, setRemoving] = useState<string | null>(null);

  if (!songs.length) return <div className="empty">{empty}</div>;
  return (
    <ul className="list">
      {songs.map((song) => {
        const [day, time] = when(first ? song.first_found_at : song.last_found_at);
        const open = (site: string) =>
          void invoke("open_search", { site, query: `${song.artist} ${song.title}` });
        const plays = song.key === preview.playing;
        return (
          <li
            key={song.key}
            className={`row${song.key === fresh ? " new" : ""}${plays ? " playing" : ""}`}
            onContextMenu={(e) => {
              e.preventDefault();
              setRemoving(song.key);
            }}
          >
            <div className="art" style={{ background: band(song.title + song.artist) }}>
              <Note />
              {song.art && (
                <img
                  src={convertFileSrc(song.art)}
                  alt=""
                  loading="lazy"
                  onError={(e) => (e.currentTarget.hidden = true)}
                />
              )}
            </div>
            <div className="text">
              <div className="t">
                <Mark text={song.title} query={query} />
              </div>
              <div className="sub">
                <Mark text={song.artist} query={query} />
                {song.album && " · "}
                {song.album && <Mark text={song.album} query={query} />}
                {song.source_app && (
                  <span className="pill" title={song.source_app}>
                    <Mark text={appName(song.source_app)} query={query} />
                  </span>
                )}
              </div>
              <div className="links">
                <button onClick={() => open("spotify")}>Spotify</button>
                <button onClick={() => open("youtube")}>YouTube</button>
                {song.not_on_spotify && <span>Not found on Spotify</span>}
              </div>
            </div>
            <div className="when">
              <span className="wl">{first ? "First found" : "Last found"}</span>
              <b>{day}</b>
              {time}
              <span className="found">Found ×{song.times_found}</span>
            </div>
            <div className="acts">
              {song.preview && !preview.broken.has(song.key) ? (
                <button
                  className="play"
                  aria-pressed={plays}
                  aria-label={plays ? "Stop the clip" : `Play a clip of ${song.title}`}
                  onClick={() => preview.toggle(song)}
                >
                  <Clip progress={plays ? preview.progress : null} />
                </button>
              ) : (
                // A song with no clip: the empty place keeps the hearts in line.
                <span className="slot" />
              )}
              <button
                className="heart"
                aria-pressed={song.favourite}
                aria-label={song.favourite ? "Remove from Favourites" : "Add to Favourites"}
                onClick={() => void invoke("toggle_favourite", { key: song.key })}
              >
                <Heart on={song.favourite} />
              </button>
            </div>
            {removing === song.key && (
              <div className="confirm">
                <span>Remove “{song.title}” from your history?</span>
                <div className="btns">
                  <button className="btn" autoFocus onClick={() => setRemoving(null)}>
                    Cancel
                  </button>
                  <button
                    className="btn danger"
                    onClick={() => void invoke("remove_song", { key: song.key })}
                  >
                    Remove
                  </button>
                </div>
              </div>
            )}
          </li>
        );
      })}
    </ul>
  );
}
