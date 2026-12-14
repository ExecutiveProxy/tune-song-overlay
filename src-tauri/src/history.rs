//! Song history in SQLite (DESIGN.md §5.6). Song details only, never audio.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use crate::recognise::Track;

/// The same song again within this time is one sighting: no change to the row (DESIGN.md §3.3).
pub const DUPLICATE_MS: i64 = 10 * 60 * 1000;

/// One entry per schema version. Add a new entry to change the schema; never edit an old one.
const MIGRATIONS: [&str; 5] = [
    "
    CREATE TABLE songs (
      track_key        TEXT PRIMARY KEY,
      title            TEXT NOT NULL,
      artist           TEXT NOT NULL,
      album            TEXT,
      art_url          TEXT,
      art_path         TEXT,
      links_json       TEXT,
      first_found_at   INTEGER NOT NULL,
      last_found_at    INTEGER NOT NULL,
      last_source_app  TEXT,
      times_found      INTEGER NOT NULL DEFAULT 1,
      favourited_at    INTEGER
    );
    CREATE INDEX idx_songs_last  ON songs(last_found_at);
    CREATE INDEX idx_songs_first ON songs(first_found_at);
    CREATE INDEX idx_songs_times ON songs(times_found);
",
    "
    ALTER TABLE songs ADD COLUMN preview_url TEXT;
",
    "
    ALTER TABLE songs ADD COLUMN spotify_playlist TEXT;
    ALTER TABLE songs ADD COLUMN spotify_uri TEXT;
",
    "
    ALTER TABLE songs ADD COLUMN spotify_remove INTEGER NOT NULL DEFAULT 0;
",
    "
    CREATE TABLE spotify_gone (
      playlist  TEXT NOT NULL,
      uri       TEXT NOT NULL,
      PRIMARY KEY (playlist, uri)
    );
",
];

pub struct Songs {
    conn: Mutex<Connection>,
    art: PathBuf,
}

impl Songs {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        Self::new(Connection::open(path)?, path.with_file_name("art"))
    }

    fn new(mut conn: Connection, art: PathBuf) -> rusqlite::Result<Self> {
        let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(version as usize) {
            let tx = conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", i as i64 + 1)?;
            tx.commit()?;
        }
        Ok(Self {
            conn: Mutex::new(conn),
            art,
        })
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A copied database can point back to the original folder. Use art_path only to
    /// tell whether the cover was cached, and always rebuild its name from the track key.
    pub fn art_path(&self, key: &str) -> PathBuf {
        let name: String = key
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        self.art.join(format!("{name}.jpg"))
    }

    /// Records a sighting and says whether the song is a favourite. A new song gets a row.
    /// A known song moves to the top and counts once more, unless the last sighting was
    /// less than 10 minutes ago.
    pub fn found(
        &self,
        track: &Track,
        source_app: Option<&str>,
        now_ms: i64,
    ) -> rusqlite::Result<bool> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO songs (track_key, title, artist, album, art_url,
                                first_found_at, last_found_at, last_source_app)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7)
             ON CONFLICT(track_key) DO UPDATE SET
               last_found_at = excluded.last_found_at,
               last_source_app = excluded.last_source_app,
               times_found = times_found + 1
             WHERE excluded.last_found_at - songs.last_found_at >= ?8",
            params![
                track.key,
                track.title,
                track.artist,
                track.album,
                track.art_url,
                now_ms,
                source_app,
                DUPLICATE_MS
            ],
        )?;
        // Not under the 10-minute rule: each sighting gives the clip URL again. So a song
        // from before M5.5 gets its clip, and a URL that Apple moved is replaced. A
        // sighting with no URL keeps the old one.
        conn.execute(
            "UPDATE songs SET preview_url = coalesce(?2, preview_url) WHERE track_key = ?1",
            params![track.key, track.preview_url],
        )?;
        conn.query_row(
            "SELECT favourited_at IS NOT NULL FROM songs WHERE track_key = ?1",
            [&track.key],
            |row| row.get(0),
        )
    }

    /// Flips the heart and returns the new state. An unknown key is an error. A song that Tune
    /// did not find on Spotify is due again, so the user can ask for a second search this way.
    /// An un-heart marks a song that is on Spotify: it must leave the playlist.
    pub fn toggle_favourite(&self, key: &str, now_ms: i64) -> rusqlite::Result<bool> {
        self.conn().query_row(
            "UPDATE songs SET favourited_at = CASE WHEN favourited_at IS NULL THEN ?2 END,
                    spotify_playlist = CASE WHEN spotify_uri IS NOT NULL THEN spotify_playlist END,
                    spotify_remove = favourited_at IS NOT NULL AND spotify_uri IS NOT NULL
             WHERE track_key = ?1
             RETURNING favourited_at IS NOT NULL",
            params![key, now_ms],
            |row| row.get(0),
        )
    }

    /// The songs that match `query` in the title, artist, album or source app, in the
    /// order of `sort` (DESIGN.md §5.6). An empty query matches all. Favourites are the
    /// rows with `favourite`, so one list serves both tabs and both tab counts.
    /// ponytail: `lower()` changes ASCII letters only, so "é" doesn't find "É". ICU or FTS5
    /// if that matters.
    pub fn list(&self, query: &str, sort: &str) -> rusqlite::Result<List> {
        // Fixed text only: `sort` comes from the webview and never goes into the SQL.
        let order = match sort {
            "first" => "first_found_at DESC",
            "most" => "times_found DESC, last_found_at DESC",
            "title" => "title COLLATE NOCASE",
            "artist" => "artist COLLATE NOCASE, title COLLATE NOCASE",
            _ => "last_found_at DESC",
        };
        let conn = self.conn();
        let songs = conn
            .prepare(&format!(
                "SELECT track_key, title, artist, album, art_path IS NOT NULL, last_source_app,
                        first_found_at, last_found_at, times_found, favourited_at IS NOT NULL,
                        preview_url, spotify_playlist IS NOT NULL AND spotify_uri IS NULL
                 FROM songs
                 WHERE ?1 = '' OR instr(lower(title), lower(?1)) OR instr(lower(artist), lower(?1))
                    OR instr(lower(album), lower(?1)) OR instr(lower(last_source_app), lower(?1))
                 ORDER BY {order}"
            ))?
            .query_map([query], |r| {
                let key: String = r.get(0)?;
                let art = r.get::<_, bool>(4)?.then(|| self.art_path(&key));
                Ok(Song {
                    key,
                    title: r.get(1)?,
                    artist: r.get(2)?,
                    album: r.get(3)?,
                    art,
                    source_app: r.get(5)?,
                    first_found_at: r.get(6)?,
                    last_found_at: r.get(7)?,
                    times_found: r.get(8)?,
                    favourite: r.get(9)?,
                    preview: r.get(10)?,
                    not_on_spotify: r.get(11)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let (total, favourites) = conn.query_row(
            "SELECT count(*), count(favourited_at) FROM songs",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(List {
            songs,
            total,
            favourites,
        })
    }

    /// Removes a song and returns the path of its cached cover, if it has one. `spotify_gone`
    /// keeps its Spotify track until the track is out of the playlist too.
    pub fn remove(&self, key: &str) -> rusqlite::Result<Option<PathBuf>> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO spotify_gone
             SELECT spotify_playlist, spotify_uri FROM songs
             WHERE track_key = ?1 AND spotify_playlist IS NOT NULL AND spotify_uri IS NOT NULL",
            [key],
        )?;
        let cached: bool = tx.query_row(
            "DELETE FROM songs WHERE track_key = ?1 RETURNING art_path IS NOT NULL",
            [key],
            |row| row.get(0),
        )?;
        tx.commit()?;
        Ok(cached.then(|| self.art_path(key)))
    }

    pub fn set_art(&self, key: &str, path: &str) -> rusqlite::Result<()> {
        self.conn().execute(
            "UPDATE songs SET art_path = ?2 WHERE track_key = ?1",
            [key, path],
        )?;
        Ok(())
    }

    /// (key, cover URL) of each song that has a cover URL and no cached cover.
    pub fn missing_art(&self) -> rusqlite::Result<Vec<(String, String)>> {
        self.conn()
            .prepare("SELECT track_key, art_url FROM songs WHERE art_path IS NULL AND art_url IS NOT NULL")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect()
    }

    /// The next song that Tune did not handle yet for this Spotify playlist, oldest first:
    /// (key, title, artist). Only favourites, or all songs. A new playlist has a new ID, so
    /// each song is due again for it.
    pub fn next_for_spotify(
        &self,
        playlist: &str,
        all: bool,
    ) -> rusqlite::Result<Option<(String, String, String)>> {
        self.conn()
            .query_row(
                "SELECT track_key, title, artist FROM songs
                 WHERE (?2 OR favourited_at IS NOT NULL) AND spotify_playlist IS NOT ?1
                 ORDER BY ifnull(favourited_at, first_found_at) LIMIT 1",
                params![playlist, all],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
    }

    /// Tune handled this song for this playlist. No `uri`: Spotify has no match. `all` as in
    /// `next_for_spotify`: without it, a song that lost its heart in the meantime must leave.
    pub fn set_spotify(
        &self,
        key: &str,
        playlist: &str,
        uri: Option<&str>,
        all: bool,
    ) -> rusqlite::Result<()> {
        let conn = self.conn();
        let rows = conn.execute(
            "UPDATE songs SET spotify_playlist = ?2, spotify_uri = ?3,
                    spotify_remove = ?3 IS NOT NULL AND NOT ?4 AND favourited_at IS NULL
             WHERE track_key = ?1",
            params![key, playlist, uri, all],
        )?;
        if let (0, Some(uri)) = (rows, uri) {
            // The user removed the song from the history while Tune added it.
            conn.execute(
                "INSERT OR IGNORE INTO spotify_gone VALUES (?1, ?2)",
                [playlist, uri],
            )?;
        }
        Ok(())
    }

    /// The next song that must leave this playlist, because the user took its heart away:
    /// (key, URI). No URI: a different favourite is the same track, so the track stays.
    pub fn next_to_remove(
        &self,
        playlist: &str,
    ) -> rusqlite::Result<Option<(String, Option<String>)>> {
        self.conn()
            .query_row(
                "SELECT track_key, CASE WHEN NOT EXISTS (
                            SELECT 1 FROM songs AS other
                            WHERE other.spotify_uri = songs.spotify_uri
                              AND other.favourited_at IS NOT NULL
                        ) THEN spotify_uri END
                 FROM songs WHERE spotify_remove AND spotify_playlist = ?1 LIMIT 1",
                [playlist],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
    }

    /// The next track of a song that the user removed from the history: its URI, and if it
    /// stays in this playlist because a different song of the history is the same track.
    pub fn next_gone(&self, playlist: &str) -> rusqlite::Result<Option<(String, bool)>> {
        self.conn()
            .query_row(
                "SELECT uri, EXISTS (
                            SELECT 1 FROM songs
                            WHERE spotify_uri = uri AND spotify_playlist = playlist
                              AND NOT spotify_remove
                        )
                 FROM spotify_gone WHERE playlist = ?1 LIMIT 1",
                [playlist],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
    }

    /// Tune handled this track of `next_gone`.
    pub fn forget_gone(&self, playlist: &str, uri: &str) -> rusqlite::Result<()> {
        self.conn().execute(
            "DELETE FROM spotify_gone WHERE playlist = ?1 AND uri = ?2",
            [playlist, uri],
        )?;
        Ok(())
    }

    /// The song is not in the playlist any more. A new heart makes it due again.
    pub fn removed_from_spotify(&self, key: &str) -> rusqlite::Result<()> {
        self.conn().execute(
            "UPDATE songs SET spotify_playlist = NULL, spotify_uri = NULL, spotify_remove = 0
             WHERE track_key = ?1",
            [key],
        )?;
        Ok(())
    }

    /// The IDs of the Spotify playlists that Tune used, so a new login finds its own again.
    pub fn spotify_playlists(&self) -> rusqlite::Result<Vec<String>> {
        self.conn()
            .prepare(
                "SELECT DISTINCT spotify_playlist FROM songs WHERE spotify_playlist IS NOT NULL",
            )?
            .query_map([], |r| r.get(0))?
            .collect()
    }

    /// All songs as CSV, newest first. SQLite formats the times in the local timezone.
    pub fn csv(&self) -> rusqlite::Result<String> {
        const COLUMNS: usize = 8;
        let mut csv = String::from(
            "Title,Artist,Album,Source app,First found,Last found,Times found,Favourite\r\n",
        );
        let conn = self.conn();
        let mut songs = conn.prepare(
            "SELECT title, artist, ifnull(album, ''), ifnull(last_source_app, ''),
                    strftime('%Y-%m-%d %H:%M', first_found_at / 1000, 'unixepoch', 'localtime'),
                    strftime('%Y-%m-%d %H:%M', last_found_at / 1000, 'unixepoch', 'localtime'),
                    CAST(times_found AS TEXT),
                    CASE WHEN favourited_at IS NULL THEN 'no' ELSE 'yes' END
             FROM songs ORDER BY last_found_at DESC",
        )?;
        let mut rows = songs.query([])?;
        while let Some(row) = rows.next()? {
            for i in 0..COLUMNS {
                csv += &csv_field(&row.get::<_, String>(i)?);
                csv += if i + 1 < COLUMNS { "," } else { "\r\n" };
            }
        }
        Ok(csv)
    }
}

/// One song, as the app window shows it.
#[derive(Debug, Serialize)]
pub struct Song {
    pub key: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    /// The path of the cached cover.
    pub art: Option<PathBuf>,
    pub source_app: Option<String>,
    pub first_found_at: i64,
    pub last_found_at: i64,
    pub times_found: i64,
    pub favourite: bool,
    /// The URL of Apple's clip of the song.
    pub preview: Option<String>,
    /// Tune looked for the song on Spotify and found no match.
    pub not_on_spotify: bool,
}

#[derive(Debug, Serialize)]
pub struct List {
    pub songs: Vec<Song>,
    /// All songs and all favourites, whatever the query.
    pub total: i64,
    pub favourites: i64,
}

/// Quotes a field if CSV needs it. A spreadsheet reads a cell that starts with `=`, `+`,
/// `-` or `@` as a formula, and the song names come from Shazam, so such a cell gets a `'`
/// in front.
fn csv_field(field: &str) -> String {
    let mut out = String::new();
    if field.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        out.push('\'');
    }
    out += field;
    if out.contains([',', '"', '\n', '\r']) {
        out = format!("\"{}\"", out.replace('"', "\"\""));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60 * 1000;

    fn songs() -> Songs {
        Songs::new(Connection::open_in_memory().unwrap(), "art".into()).unwrap()
    }

    fn track() -> Track {
        Track {
            key: "40333609".into(),
            title: "Sneaky Snitch".into(),
            artist: "Kevin MacLeod".into(),
            album: None,
            art_url: Some("https://example.com/art.jpg".into()),
            preview_url: None,
        }
    }

    fn with_clip(url: &str) -> Track {
        Track {
            preview_url: Some(url.into()),
            ..track()
        }
    }

    fn clip(songs: &Songs) -> Option<String> {
        songs.list("", "last").unwrap().songs[0].preview.clone()
    }

    /// (first_found_at, last_found_at, last_source_app, times_found)
    fn row(songs: &Songs) -> (i64, i64, Option<String>, i64) {
        songs
            .conn()
            .query_row(
                "SELECT first_found_at, last_found_at, last_source_app, times_found FROM songs",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap()
    }

    #[test]
    fn a_song_found_again_counts_only_after_ten_minutes() {
        let songs = songs();
        songs.found(&track(), Some("chrome.exe"), 0).unwrap();
        assert_eq!(row(&songs), (0, 0, Some("chrome.exe".into()), 1));

        // Still inside the window: the row doesn't change.
        songs
            .found(&track(), Some("vlc.exe"), 10 * MIN - 1)
            .unwrap();
        assert_eq!(row(&songs), (0, 0, Some("chrome.exe".into()), 1));

        songs.found(&track(), Some("vlc.exe"), 10 * MIN).unwrap();
        assert_eq!(row(&songs), (0, 10 * MIN, Some("vlc.exe".into()), 2));
    }

    #[test]
    fn the_heart_toggles_and_a_later_sighting_keeps_it() {
        let songs = songs();
        assert!(!songs.found(&track(), None, 0).unwrap());
        assert!(songs.toggle_favourite("40333609", 1).unwrap());
        assert!(songs.found(&track(), None, 20 * MIN).unwrap());
        assert!(!songs.toggle_favourite("40333609", 2).unwrap());
        assert!(songs.toggle_favourite("unknown", 3).is_err());
    }

    /// Three songs: "Dreams" (found at 1 min), "Heroes" (2 min, then again at 20 min, from
    /// VLC) and "=Tiny, \"Dancer\"" (3 min, a favourite).
    fn three_songs() -> Songs {
        let songs = songs();
        let song = |key: &str, title: &str, artist: &str, album: Option<&str>| Track {
            key: key.into(),
            title: title.into(),
            artist: artist.into(),
            album: album.map(String::from),
            art_url: None,
            preview_url: None,
        };
        let dreams = song("1", "Dreams", "Fleetwood Mac", Some("Rumours"));
        let heroes = song("2", "Heroes", "David Bowie", None);
        let tiny = song("3", "=Tiny, \"Dancer\"", "elton john", Some("Madman"));
        songs.found(&dreams, Some("chrome.exe"), MIN).unwrap();
        songs.found(&heroes, Some("chrome.exe"), 2 * MIN).unwrap();
        songs.found(&tiny, None, 3 * MIN).unwrap();
        songs.found(&heroes, Some("vlc.exe"), 20 * MIN).unwrap();
        songs.toggle_favourite("3", 4 * MIN).unwrap();
        songs
    }

    fn keys(songs: &Songs, query: &str, sort: &str) -> String {
        let list = songs.list(query, sort).unwrap();
        assert_eq!((list.total, list.favourites), (3, 1));
        let keys: Vec<&str> = list.songs.iter().map(|s| s.key.as_str()).collect();
        keys.join("")
    }

    #[test]
    fn the_list_sorts_in_each_order() {
        let songs = three_songs();
        assert_eq!(keys(&songs, "", "last"), "231");
        assert_eq!(keys(&songs, "", "first"), "321");
        assert_eq!(keys(&songs, "", "most"), "231");
        assert_eq!(keys(&songs, "", "title"), "312");
        // No case in the order: "elton john" is after "David Bowie", before "Fleetwood Mac".
        assert_eq!(keys(&songs, "", "artist"), "231");
        // An unknown sort is "last", and its text never gets to the SQL.
        assert_eq!(keys(&songs, "", "title; DROP TABLE songs"), "231");
    }

    #[test]
    fn the_search_looks_in_title_artist_album_and_app() {
        let songs = three_songs();
        assert_eq!(keys(&songs, "DREAM", "last"), "1");
        assert_eq!(keys(&songs, "bowie", "last"), "2");
        assert_eq!(keys(&songs, "madman", "last"), "3");
        assert_eq!(keys(&songs, "chrome", "last"), "1");
        assert_eq!(keys(&songs, "e", "title"), "312");
        assert_eq!(keys(&songs, "zzz", "last"), "");
        // `%` and `_` are plain characters, not wildcards.
        assert_eq!(keys(&songs, "%", "last"), "");
        let list = songs.list("tiny", "last").unwrap();
        assert!(list.songs[0].favourite);
        assert_eq!(list.songs[0].source_app, None);
    }

    #[test]
    fn remove_deletes_one_song_and_gives_its_cover_path() {
        let songs = three_songs();
        songs.set_art("1", r"C:\art\1.jpg").unwrap();
        assert_eq!(
            songs.remove("1").unwrap(),
            Some(Path::new("art").join("1.jpg"))
        );
        assert_eq!(songs.remove("2").unwrap(), None);
        assert!(songs.remove("2").is_err());
        assert_eq!(songs.list("", "last").unwrap().total, 1);
    }

    #[test]
    fn a_copied_library_shows_and_removes_only_its_own_cover() {
        let songs = Songs::new(Connection::open_in_memory().unwrap(), "copy/art".into()).unwrap();
        let mut song = track();
        song.key = "../a:b".into();
        songs.found(&song, None, 0).unwrap();
        songs
            .set_art(&song.key, r"C:\original\art\___a_b.jpg")
            .unwrap();
        let cover = Path::new("copy/art").join("___a_b.jpg");
        let list = songs.list("", "last").unwrap();
        assert_eq!(list.songs[0].art.as_ref(), Some(&cover));
        assert_eq!(songs.remove(&song.key).unwrap(), Some(cover));
    }

    #[test]
    fn a_song_with_a_cover_url_and_no_file_needs_its_cover() {
        let songs = songs();
        songs.found(&track(), None, 0).unwrap();
        let missing = songs.missing_art().unwrap();
        let cover = "https://example.com/art.jpg".to_string();
        assert_eq!(missing, vec![("40333609".to_string(), cover)]);
        songs.set_art("40333609", "art.jpg").unwrap();
        assert!(songs.missing_art().unwrap().is_empty());
        assert_eq!(
            songs.list("", "last").unwrap().songs[0].art.as_deref(),
            Some(Path::new("art/40333609.jpg"))
        );
    }

    #[test]
    fn the_csv_quotes_fields_and_stops_formulas() {
        assert_eq!(csv_field("Heroes"), "Heroes");
        assert_eq!(csv_field("a, b"), "\"a, b\"");
        assert_eq!(csv_field("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(csv_field("=1+1"), "'=1+1");
        assert_eq!(csv_field("@ MEH"), "'@ MEH");

        let csv = three_songs().csv().unwrap();
        let lines: Vec<&str> = csv.split("\r\n").collect();
        assert_eq!(lines.len(), 5); // the header, three songs, and the end of the last line
        assert!(lines[0].starts_with("Title,Artist,Album,"));
        // Newest first. The times are local, so the test reads the other columns only.
        assert!(lines[1].starts_with("Heroes,David Bowie,,vlc.exe,19"));
        assert!(lines[1].ends_with(",2,no"));
        assert!(lines[2].starts_with("\"'=Tiny, \"\"Dancer\"\"\",elton john,Madman,,"));
        assert!(lines[2].ends_with(",1,yes"));
    }

    #[test]
    fn each_sighting_renews_the_clip_and_the_count_keeps_its_ten_minutes() {
        let songs = songs();
        songs.found(&with_clip("https://a/1.m4a"), None, 0).unwrap();
        assert_eq!(clip(&songs).as_deref(), Some("https://a/1.m4a"));

        // Inside the 10 minutes: the new URL goes in, and the row doesn't change.
        songs
            .found(&with_clip("https://a/2.m4a"), None, MIN)
            .unwrap();
        assert_eq!(clip(&songs).as_deref(), Some("https://a/2.m4a"));
        assert_eq!(row(&songs), (0, 0, None, 1));

        // A sighting with no clip keeps the old URL.
        songs.found(&track(), None, 20 * MIN).unwrap();
        assert_eq!(clip(&songs).as_deref(), Some("https://a/2.m4a"));
        assert_eq!(row(&songs).3, 2);
    }

    #[test]
    fn a_database_from_before_the_clips_gets_the_column() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(MIGRATIONS[0]).unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
        conn.execute(
            "INSERT INTO songs (track_key, title, artist, first_found_at, last_found_at)
             VALUES ('40333609', 'Sneaky Snitch', 'Kevin MacLeod', 0, 0)",
            [],
        )
        .unwrap();

        let songs = Songs::new(conn, "art".into()).unwrap();
        assert_eq!(clip(&songs), None);
        // The old row gets its clip when Tune finds the song again.
        songs
            .found(&with_clip("https://a/1.m4a"), None, MIN)
            .unwrap();
        assert_eq!(clip(&songs).as_deref(), Some("https://a/1.m4a"));
        assert_eq!(row(&songs).3, 1);
    }

    #[test]
    fn each_song_goes_to_a_spotify_playlist_once() {
        let songs = three_songs(); // "3" is the one favourite
        let next = |playlist, all| {
            let song = songs.next_for_spotify(playlist, all).unwrap();
            song.map(|(key, _, _)| key)
        };
        assert_eq!(next("p1", false).as_deref(), Some("3"));
        songs.set_spotify("3", "p1", Some("uri:3"), false).unwrap();
        assert_eq!(next("p1", false), None);
        // A heart that goes and comes back does not add the song again.
        songs.toggle_favourite("3", 5 * MIN).unwrap();
        songs.toggle_favourite("3", 6 * MIN).unwrap();
        assert_eq!(next("p1", false), None);
        assert_eq!(songs.next_to_remove("p1").unwrap(), None);

        // All songs: oldest first, and a song with no match is done too.
        assert_eq!(next("p1", true).as_deref(), Some("1"));
        songs.set_spotify("1", "p1", None, true).unwrap();
        assert_eq!(next("p1", true).as_deref(), Some("2"));
        let list = songs.list("", "title").unwrap().songs;
        let missing: Vec<_> = list.iter().map(|s| s.not_on_spotify).collect();
        assert_eq!(missing, [false, true, false]); // 3, 1, 2

        // A heart on a song with no match asks for a second search.
        songs.set_spotify("2", "p1", Some("uri:2"), true).unwrap();
        assert_eq!(next("p1", true), None);
        songs.toggle_favourite("1", 7 * MIN).unwrap();
        assert_eq!(next("p1", false).as_deref(), Some("1"));
        assert!(!songs.list("dreams", "last").unwrap().songs[0].not_on_spotify);

        // A different playlist (a different account) gets all of it.
        assert_eq!(next("p2", false).as_deref(), Some("3"));
        assert_eq!(songs.spotify_playlists().unwrap(), ["p1"]);
    }

    #[test]
    fn a_song_that_loses_its_heart_must_leave_the_playlist() {
        let songs = three_songs(); // "3" is the one favourite
        let remove = || songs.next_to_remove("p1").unwrap();
        songs.set_spotify("3", "p1", Some("uri:3"), false).unwrap();
        assert_eq!(remove(), None);
        songs.toggle_favourite("3", 5 * MIN).unwrap();
        assert_eq!(remove(), Some(("3".into(), Some("uri:3".into()))));
        assert_eq!(songs.next_to_remove("p2").unwrap(), None);
        songs.removed_from_spotify("3").unwrap();
        assert_eq!(remove(), None);
        // A new heart puts it in again.
        songs.toggle_favourite("3", 6 * MIN).unwrap();
        let next = songs.next_for_spotify("p1", false).unwrap().unwrap();
        assert_eq!(next.0, "3");

        // The user took the heart away while Tune added the song.
        songs.toggle_favourite("3", 7 * MIN).unwrap();
        songs.set_spotify("3", "p1", Some("uri:3"), false).unwrap();
        assert!(remove().is_some());
        songs.removed_from_spotify("3").unwrap();

        // "All songs" put in two songs with no heart. They stay, also after a change to
        // "Favourites": the user took no heart away.
        songs.set_spotify("1", "p1", Some("uri:x"), true).unwrap();
        songs.set_spotify("2", "p1", Some("uri:x"), true).unwrap();
        assert_eq!(remove(), None);
        // Two Shazam keys for one track: it stays while one of them has a heart.
        songs.toggle_favourite("1", 8 * MIN).unwrap();
        songs.toggle_favourite("2", 8 * MIN).unwrap();
        songs.toggle_favourite("2", 9 * MIN).unwrap();
        assert_eq!(remove(), Some(("2".into(), None)));
    }

    #[test]
    fn a_song_that_goes_from_the_history_must_leave_the_playlist() {
        let songs = three_songs();
        let gone = || songs.next_gone("p1").unwrap();
        // Not in a playlist, and not on Spotify: nothing to take out.
        songs.remove("2").unwrap();
        songs.set_spotify("1", "p1", None, true).unwrap();
        songs.remove("1").unwrap();
        assert_eq!(gone(), None);

        songs.set_spotify("3", "p1", Some("uri:3"), false).unwrap();
        songs.remove("3").unwrap();
        assert_eq!(gone(), Some(("uri:3".into(), false)));
        assert_eq!(songs.next_gone("p2").unwrap(), None);
        songs.forget_gone("p1", "uri:3").unwrap();
        assert_eq!(gone(), None);

        // The user removed the song while Tune added it.
        songs.set_spotify("3", "p1", Some("uri:3"), false).unwrap();
        assert_eq!(gone(), Some(("uri:3".into(), false)));
        // A different Shazam key for the same track is in the playlist: the track stays.
        songs.found(&track(), None, 0).unwrap();
        songs
            .set_spotify("40333609", "p1", Some("uri:3"), true)
            .unwrap();
        assert_eq!(gone(), Some(("uri:3".into(), true)));
    }

    #[test]
    fn a_second_open_keeps_the_songs() {
        let path = std::env::temp_dir().join(format!("tune-test-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        Songs::open(&path)
            .unwrap()
            .found(&track(), None, 0)
            .unwrap();
        // The migration must not run again on a database that already has the table.
        let songs = Songs::open(&path).unwrap();
        assert_eq!(row(&songs).3, 1);
        drop(songs);
        std::fs::remove_file(&path).unwrap();
    }
}
