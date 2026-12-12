import { useEffect, useState } from "react";
import { flushSync } from "react-dom";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Apps } from "./Apps";
import { Search } from "./icons";
import { SettingsTab } from "./Settings";
import { SongList } from "./SongList";
import { usePreview } from "./usePreview";
import { Welcome } from "./Welcome";

export type Song = {
  key: string;
  title: string;
  artist: string;
  album: string | null;
  /** The path of the cached cover. */
  art: string | null;
  source_app: string | null;
  first_found_at: number;
  last_found_at: number;
  times_found: number;
  favourite: boolean;
  /** The URL of Apple's clip of the song. */
  preview: string | null;
  /** Tune looked for the song on Spotify and found no match. */
  not_on_spotify: boolean;
};
/** `settings.json`, as Rust keeps it. */
export type Settings = {
  mode: "only" | "except";
  only: string[];
  except: string[];
  sensitivity: number;
  card_secs: number;
  corner: "bottom-right" | "bottom-left" | "top-right" | "top-left";
  /** Hotkeys as text, for example "Ctrl+Alt+I". */
  key_identify: string;
  key_heart: string;
  key_pause: string;
  spotify_client_id: string;
  /** Each song goes to the Spotify playlist, not only the favourites. */
  spotify_all: boolean;
  /** The first-run screen is done. Only `finish_welcome` sets it. */
  welcomed: boolean;
};
/** Rejects with Rust's reason if Tune did not take the change. */
export type Save = (change: Partial<Settings>) => Promise<void>;
type Songs = { songs: Song[]; total: number; favourites: number };
type Tab = "history" | "favourites" | "apps" | "settings";

const SORTS = [
  ["last", "Last found"],
  ["first", "First found"],
  ["most", "Most found"],
  ["title", "Title A–Z"],
  ["artist", "Artist A–Z"],
];

export function App() {
  const [tab, setTab] = useState<Tab>("history");
  const [search, setSearch] = useState("");
  // The search that runs: 150 ms after the typing stops (DESIGN.md §5.6).
  const [query, setQuery] = useState("");
  // ponytail: the webview keeps the sort choice (localStorage), not settings.json.
  const [sort, setSort] = useState(() => localStorage.getItem("sort") ?? "last");
  const [list, setList] = useState<Songs>({ songs: [], total: 0, favourites: 0 });
  // The key of a song that Tune found a moment ago. Its row flashes.
  const [fresh, setFresh] = useState<string | null>(null);
  const [settings, setSettings] = useState<Settings | null>(null);

  useEffect(() => {
    const timer = setTimeout(() => setQuery(search.trim()), 150);
    return () => clearTimeout(timer);
  }, [search]);

  useEffect(() => {
    // An answer for an older search or sort must not replace a newer one.
    let live = true;
    const load = () =>
      void invoke<Songs>("list_songs", { query, sort }).then((songs) => live && setList(songs));
    load();
    const changed = listen<string | null>("songs-changed", (e) => {
      if (e.payload) setFresh(e.payload);
      load();
    });
    return () => {
      live = false;
      void changed.then((unlisten) => unlisten());
    };
  }, [query, sort]);

  useEffect(() => {
    if (!fresh) return;
    const timer = setTimeout(() => setFresh(null), 1500);
    return () => clearTimeout(timer);
  }, [fresh]);

  useEffect(() => {
    void invoke<Settings>("get_settings").then(setSettings);
  }, []);

  const save: Save = (change) => {
    if (!settings) return Promise.resolve();
    const next = { ...settings, ...change };
    setSettings(next);
    return invoke("set_settings", { settings: next }).then(
      () => undefined,
      (error) => {
        // Rust kept the old settings (a hotkey that is not free), so the window does too.
        setSettings(settings);
        throw error;
      },
    );
  };

  const favourites = list.songs.filter((song) => song.favourite);
  // The songs on the screen: none on the Apps and Settings tabs.
  const shown = tab === "history" ? list.songs : tab === "favourites" ? favourites : [];
  const preview = usePreview(shown);
  const count = (shown: number, all: number) => (query ? `${shown}/${all}` : all);
  const none = query ? `No songs match “${query}”.` : null;
  const tabs: [Tab, string, (string | number)?][] = [
    ["history", "History", count(list.songs.length, list.total)],
    ["favourites", "Favourites", count(favourites.length, list.favourites)],
    ["apps", "Apps"],
    ["settings", "Settings"],
  ];

  // This screen stays until Rust says `welcomed`.
  if (settings && !settings.welcomed)
    return (
      <Welcome
        settings={settings}
        save={save}
        done={(next) => {
          // The focused button goes with this screen, so focus moves to the History tab.
          flushSync(() => {
            setSettings(next);
            setTab("history");
          });
          document.querySelector<HTMLElement>('.tab[aria-selected="true"]')?.focus();
        }}
      />
    );

  return (
    <>
      <header>
        <div className="tabs" role="tablist">
          {tabs.map(([id, label, n]) => (
            <button
              key={id}
              className="tab"
              role="tab"
              aria-selected={tab === id}
              onClick={() => setTab(id)}
            >
              {label} {n !== undefined && <span className="count">{n}</span>}
            </button>
          ))}
        </div>
        {(tab === "history" || tab === "favourites") && (
          <div className="toolbar">
            <div className="search">
              <Search />
              <input
                type="search"
                aria-label="Search songs"
                placeholder="Search title, artist, album or app"
                autoComplete="off"
                value={search}
                onChange={(e) => setSearch(e.target.value)}
              />
            </div>
            <label className="sort">
              Sort
              <select
                value={sort}
                onChange={(e) => {
                  setSort(e.target.value);
                  localStorage.setItem("sort", e.target.value);
                }}
              >
                {SORTS.map(([id, label]) => (
                  <option key={id} value={id}>
                    {label}
                  </option>
                ))}
              </select>
            </label>
          </div>
        )}
      </header>
      <main role="tabpanel">
        {tab === "history" && (
          <>
            <div className="panel-head">
              <span>Every song found, one row each</span>
              <span>Kept forever</span>
            </div>
            <SongList
              songs={list.songs}
              query={query}
              first={sort === "first"}
              fresh={fresh}
              preview={preview}
              empty={none ?? "No songs found yet."}
            />
          </>
        )}
        {tab === "favourites" && (
          <>
            <div className="panel-head">
              <span>Songs you've hearted</span>
              <span>Kept until you un-heart them</span>
            </div>
            <SongList
              songs={favourites}
              query={query}
              first={sort === "first"}
              fresh={fresh}
              preview={preview}
              empty={none ?? "No favourites yet. Click ♡ on a song card to save it here."}
            />
          </>
        )}
        {tab === "apps" && settings && <Apps settings={settings} save={save} />}
        {tab === "settings" && settings && <SettingsTab settings={settings} save={save} />}
      </main>
    </>
  );
}
