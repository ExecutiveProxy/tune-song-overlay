//! Adds songs to a private "Tune" playlist in the user's own Spotify account (DESIGN.md §5.7).
//! Off until the user connects. Only titles and artists go out, never audio.
//!
//! The login is OAuth with PKCE, so there is no client secret. The client ID is the user's own:
//! Spotify lets one client ID serve its owner and five more people.

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context};
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use reqwest::{RequestBuilder, StatusCode, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};
use unicode_normalization::UnicodeNormalization;

use crate::history::Songs;
use crate::platform;

/// The user registers `http://127.0.0.1:8697/callback` with Spotify. Spotify takes any port on
/// this address for a PKCE login, so Tune can use a different port if this one is not free.
const PORT: u16 = 8697;
/// To read the playlists: a new login looks for the playlist that Tune made before. To upload
/// an image: the playlist's cover.
const SCOPES: &str = "playlist-modify-private playlist-read-private ugc-image-upload";
/// The playlist's cover: the app icon with square corners. Spotify takes a JPEG of 256 KB at
/// most, as base64.
const COVER: &[u8] = include_bytes!("../icons/playlist.jpg");
/// How long Tune waits for the user to log in.
const LOGIN_TIME: Duration = Duration::from_secs(5 * 60);
/// A song that did not get through (no network) gets its next try after this time.
const RETRY: Duration = Duration::from_secs(10 * 60);
/// Tune looks again if the playlist is still there after this time. Not at once: Spotify can need
/// a moment to list a new playlist, and then Tune would make a second one.
const CHECK: Duration = Duration::from_secs(60);
/// The playlist's description. Tune on a different device finds the playlist by it, so never
/// change it.
const MARK: &str = "Songs that Tune found";
/// The longest search text that Spotify takes.
const MAX_QUERY: usize = 250;

/// Goes up with each connect and each disconnect. A login that waits for the browser stops when
/// it changes.
static ATTEMPT: AtomicU64 = AtomicU64::new(0);

/// One connection to one account. The system's credential store keeps it as JSON.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Login {
    client_id: String,
    refresh_token: String,
    playlist: String,
    /// The token for the requests, and when it ends (after an hour).
    #[serde(skip)]
    access: Option<(String, Instant)>,
    /// Spotify told Tune to send nothing before this time.
    #[serde(skip)]
    wait_until: Option<Instant>,
    /// The playlist was in the account's library at this time.
    #[serde(skip)]
    seen: Option<Instant>,
}

pub struct Spotify {
    http: reqwest::Client,
    login: Mutex<Option<Login>>,
    /// Why the last try failed, for the Settings tab. Empty if all is well.
    error: Mutex<String>,
    wake: Sender<()>,
    /// The two servers and the credential store. The tests use their own.
    accounts: String,
    api: String,
    store: fn(Option<&Login>) -> anyhow::Result<()>,
}

/// What the Settings tab shows.
#[derive(Serialize)]
pub struct Status {
    connected: bool,
    error: String,
}

/// Starts the thread that sends the songs. It reads the login first: on macOS the Keychain can
/// ask the user a question, and that must not stop the start of Tune.
pub fn start(app: &AppHandle) -> anyhow::Result<()> {
    let (wake, woken) = mpsc::channel();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()?;
    app.manage(Spotify {
        http,
        login: Mutex::new(None),
        error: Mutex::new(String::new()),
        wake,
        accounts: "https://accounts.spotify.com".into(),
        api: "https://api.spotify.com/v1".into(),
        store: save,
    });
    let app = app.clone();
    thread::Builder::new()
        .name("spotify".into())
        .spawn(move || work(&app, &woken))
        .context("couldn't start the Spotify thread")?;
    Ok(())
}

/// There can be a new song for the playlist. Does nothing if Tune is not connected.
pub fn wake(app: &AppHandle) {
    let _ = app.state::<Spotify>().wake.send(());
}

pub fn status(app: &AppHandle) -> Status {
    let spotify = app.state::<Spotify>();
    let connected = lock(&spotify.login).is_some();
    let error = lock(&spotify.error).clone();
    Status { connected, error }
}

fn work(app: &AppHandle, woken: &Receiver<()>) {
    let spotify = app.state::<Spotify>();
    match load() {
        // The user can be quicker than the Keychain's question.
        Ok(login) if ATTEMPT.load(Ordering::Relaxed) == 0 => *lock(&spotify.login) = login,
        Ok(_) => {}
        Err(e) => eprintln!("spotify: couldn't read the login: {e:#}"),
    }
    let _ = app.emit("spotify-changed", ());
    loop {
        let songs = app.state::<Songs>();
        let all = || crate::settings(app).spotify_all;
        let changed = || drop(app.emit("songs-changed", ()));
        let attempt = ATTEMPT.load(Ordering::Relaxed);
        let error = match tauri::async_runtime::block_on(spotify.sync(&songs, all, changed)) {
            Ok(()) => String::new(),
            Err(e) => format!("{e:#}"),
        };
        // An error from before a connect or a disconnect says nothing about now.
        if ATTEMPT.load(Ordering::Relaxed) == attempt
            && std::mem::replace(&mut *lock(&spotify.error), error.clone()) != error
        {
            eprintln!(
                "spotify: {}",
                if error.is_empty() { "works" } else { &error }
            );
            let _ = app.emit("spotify-changed", ());
        }
        if let Err(RecvTimeoutError::Disconnected) = woken.recv_timeout(RETRY) {
            return;
        }
        // One pass sends all songs that are due, so more than one wake needs one pass only.
        while woken.try_recv().is_ok() {}
    }
}

/// Opens Spotify's login page in the browser, waits for the answer, and finds or makes the
/// playlist.
pub async fn connect(app: &AppHandle) -> anyhow::Result<()> {
    let client_id = crate::settings(app).spotify_client_id;
    ensure!(!client_id.is_empty(), "Paste a client ID first");
    let attempt = ATTEMPT.fetch_add(1, Ordering::Relaxed) + 1;
    let stopped = move || ATTEMPT.load(Ordering::Relaxed) != attempt;

    let spotify = app.state::<Spotify>();
    let listener = TcpListener::bind(("127.0.0.1", PORT))
        .or_else(|_| TcpListener::bind(("127.0.0.1", 0)))
        .context("no free port for the login")?;
    let redirect = format!(
        "http://127.0.0.1:{}/callback",
        listener.local_addr()?.port()
    );
    let (verifier, state) = (random(), random());
    let url = authorize_url(&spotify.accounts, &client_id, &redirect, &state, &verifier)?;

    // The shell wants the main thread to open a URL.
    let (tx, opened) = mpsc::channel();
    app.run_on_main_thread(move || drop(tx.send(platform::open_url(url.as_str()))))?;
    let code = tauri::async_runtime::spawn_blocking(move || {
        opened.recv()?.map_err(anyhow::Error::msg)?;
        wait_for_code(&listener, &state, stopped)
    })
    .await??;

    let known = app.state::<Songs>().spotify_playlists()?;
    let login = spotify
        .log_in(&client_id, &redirect, &verifier, &code, &known)
        .await?;
    ensure!(!stopped(), "Cancelled");
    {
        let mut current = lock(&spotify.login);
        (spotify.store)(Some(&login)).context("couldn't save the login")?;
        *current = Some(login);
    }
    lock(&spotify.error).clear();
    let _ = app.emit("spotify-changed", ());
    wake(app);
    Ok(())
}

/// Forgets the login, and stops a login that waits for the browser. The playlist stays.
pub fn disconnect(app: &AppHandle) -> anyhow::Result<()> {
    ATTEMPT.fetch_add(1, Ordering::Relaxed);
    let spotify = app.state::<Spotify>();
    spotify.forget()?;
    lock(&spotify.error).clear();
    let _ = app.emit("spotify-changed", ());
    Ok(())
}

impl Spotify {
    fn forget(&self) -> anyhow::Result<()> {
        let mut login = lock(&self.login);
        *login = None;
        (self.store)(None).context("couldn't remove the login")
    }

    /// Takes out each song that lost its heart or that the user removed from the history, and
    /// adds each song that is due. An error stops the pass: the rest stays due.
    async fn sync(
        &self,
        songs: &Songs,
        all: impl Fn() -> bool,
        changed: impl Fn(),
    ) -> anyhow::Result<()> {
        // What is in the playlist now. Tune reads it once in a pass, before the first add.
        let mut inside: Option<(String, HashSet<String>)> = None;
        loop {
            // Each time again: the user can disconnect, or change the setting, in the middle.
            let Some(login) = lock(&self.login).clone() else {
                // The reason stays on the screen if Spotify ended the login.
                let error = lock(&self.error).clone();
                ensure!(error.is_empty(), error);
                return Ok(());
            };
            let all = all();
            // With "All songs" a song belongs in the playlist with or without its heart.
            let remove = if all {
                None
            } else {
                songs.next_to_remove(&login.playlist)?
            };
            let gone = songs.next_gone(&login.playlist)?;
            let add = songs.next_for_spotify(&login.playlist, all)?;
            if remove.is_none() && gone.is_none() && add.is_none() {
                return Ok(());
            }
            if login.wait_until.is_some_and(|t| t > Instant::now()) {
                bail!("Spotify got too many requests. Tune tries again later");
            }
            let token = self.token(&login).await?;
            if login.seen.is_none_or(|t| t.elapsed() > CHECK) {
                // Spotify takes songs for a playlist that the user deleted, with no error. So
                // look first. For a different playlist all songs are due again.
                let known = std::slice::from_ref(&login.playlist);
                let playlist = self.playlist(&token, known).await?;
                let mut current = lock(&self.login);
                if let Some(current) = current.as_mut().filter(|l| l.playlist == login.playlist) {
                    current.seen = Some(Instant::now());
                    if current.playlist != playlist {
                        eprintln!("spotify: the playlist was gone, so Tune uses a different one");
                        current.playlist = playlist;
                        (self.store)(Some(current)).context("couldn't save the login")?;
                    }
                }
                continue;
            }
            let items = format!("{}/playlists/{}/items", self.api, login.playlist);
            if let Some((key, uri)) = remove {
                if let Some(uri) = &uri {
                    self.take_out(&token, &items, uri, &mut inside).await?;
                }
                songs.removed_from_spotify(&key)?;
                continue;
            }
            if let Some((uri, stays)) = gone {
                if !stays {
                    self.take_out(&token, &items, &uri, &mut inside).await?;
                }
                songs.forget_gone(&login.playlist, &uri)?;
                continue;
            }
            let Some((key, title, artist)) = add else {
                continue;
            };
            let uri = self.find(&token, &title, &artist).await?;
            if let Some(uri) = &uri {
                // Tune on a different device can have put the song in already. Shazam can also
                // have two keys for one song.
                let tracks = match &mut inside {
                    Some((playlist, tracks)) if *playlist == login.playlist => tracks,
                    _ => {
                        let tracks = self.tracks(&token, &login.playlist).await?;
                        &mut inside.insert((login.playlist.clone(), tracks)).1
                    }
                };
                if !tracks.contains(uri) {
                    let add = self.http.post(&items).json(&json!({ "uris": [uri] }));
                    self.send(&token, add).await?;
                    tracks.insert(uri.clone());
                }
            }
            eprintln!(
                "spotify: \"{title}\" by {artist}: {}",
                uri.as_deref().unwrap_or("no match")
            );
            songs.set_spotify(&key, &login.playlist, uri.as_deref(), all)?;
            changed();
        }
    }

    /// Takes a track out of the playlist. `items` is the URL of the playlist's tracks.
    async fn take_out(
        &self,
        token: &str,
        items: &str,
        uri: &str,
        inside: &mut Option<(String, HashSet<String>)>,
    ) -> anyhow::Result<()> {
        let body = json!({ "items": [{ "uri": uri }] });
        self.send(token, self.http.delete(items).json(&body))
            .await?;
        if let Some((_, tracks)) = inside {
            tracks.remove(uri);
        }
        eprintln!("spotify: {uri} is out of the playlist");
        Ok(())
    }

    /// The Spotify track for a song, or `None` if no result is clearly the same song.
    async fn find(&self, token: &str, title: &str, artist: &str) -> anyhow::Result<Option<String>> {
        // The extra text in a title ("(feat. …)", "- Remastered") can hide the song in the
        // search, so the second try leaves it out.
        let mut queries = vec![
            format!("{title} {artist}"),
            format!("{} {artist}", base(title)),
        ];
        queries.dedup();
        for query in queries {
            let query: String = query.chars().take(MAX_QUERY).collect();
            let url = Url::parse_with_params(
                &format!("{}/search", self.api),
                [("type", "track"), ("limit", "10"), ("q", &query)],
            )?;
            let found = self.send(token, self.http.get(url)).await?;
            if let Some(uri) = pick(title, artist, &found["tracks"]["items"]) {
                return Ok(Some(uri));
            }
        }
        Ok(None)
    }

    /// The token for the requests. Gets a new one from the login if the old one ends.
    async fn token(&self, login: &Login) -> anyhow::Result<String> {
        if let Some((token, end)) = &login.access {
            if *end > Instant::now() {
                return Ok(token.clone());
            }
        }
        let form = [
            ("grant_type", "refresh_token"),
            ("refresh_token", &login.refresh_token),
            ("client_id", &login.client_id),
        ];
        let reply = self.ask_for_token(&form).await?;
        if reply["error"] == "invalid_grant" {
            // Spotify ends each login after 180 days, and when the user removes Tune there.
            // A login that the user made a moment ago must stay.
            let same = |l: &Login| l.refresh_token == login.refresh_token;
            if lock(&self.login).as_ref().is_some_and(same) {
                self.forget()?;
            }
            bail!("Spotify ended the login. Connect again");
        }
        let access = access(&reply)?;
        let mut current = lock(&self.login);
        if let Some(current) = current
            .as_mut()
            .filter(|l| l.refresh_token == login.refresh_token)
        {
            current.access = Some(access.clone());
            // A new refresh token replaces the old one, which then stops.
            if let Some(new) = reply["refresh_token"].as_str() {
                current.refresh_token = new.into();
                (self.store)(Some(current)).context("couldn't save the login")?;
            }
        }
        Ok(access.0)
    }

    /// Changes the code from the browser into a login.
    async fn log_in(
        &self,
        client_id: &str,
        redirect: &str,
        verifier: &str,
        code: &str,
        known: &[String],
    ) -> anyhow::Result<Login> {
        let form = [
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect),
            ("client_id", client_id),
            ("code_verifier", verifier),
        ];
        let reply = self.ask_for_token(&form).await?;
        let access = access(&reply)?;
        let refresh_token = reply["refresh_token"]
            .as_str()
            .context("Spotify gave no refresh token")?;
        Ok(Login {
            client_id: client_id.into(),
            refresh_token: refresh_token.into(),
            playlist: self.playlist(&access.0, known).await?,
            access: Some(access),
            wait_until: None,
            seen: Some(Instant::now()),
        })
    }

    /// The URIs of all tracks in a playlist.
    /// ponytail: all pages, 100 tracks each, for each pass that adds a song. Keep the set
    /// between the passes (Spotify has a `snapshot_id`) if a playlist gets thousands of songs.
    async fn tracks(&self, token: &str, playlist: &str) -> anyhow::Result<HashSet<String>> {
        let mut tracks = HashSet::new();
        let mut offset = 0;
        loop {
            // `item` had the name `track` before February 2026.
            let url = format!(
                "{}/playlists/{playlist}/items?limit=100&offset={offset}\
                 &fields=next,items(item(uri),track(uri))",
                self.api
            );
            let page = self.send(token, self.http.get(url)).await?;
            let items = page["items"]
                .as_array()
                .context("Spotify gave no list of songs")?;
            let uri = |i: &Value| {
                Some(
                    i["item"]["uri"]
                        .as_str()
                        .or(i["track"]["uri"].as_str())?
                        .into(),
                )
            };
            tracks.extend(items.iter().filter_map(uri));
            if page["next"].is_null() || items.is_empty() {
                eprintln!("spotify: the playlist has {} songs", tracks.len());
                return Ok(tracks);
            }
            offset += 100;
        }
    }

    /// The playlist that Tune used before with this account, or else one that Tune made on a
    /// different device, or else a new one. `known` has the IDs from the history. A playlist
    /// that the user deleted is not in the account's list.
    async fn playlist(&self, token: &str, known: &[String]) -> anyhow::Result<String> {
        let mut offset = 0;
        let mut marked = Vec::new();
        loop {
            let url = format!("{}/me/playlists?limit=50&offset={offset}", self.api);
            let page = self.send(token, self.http.get(url)).await?;
            // Not "no playlists": a reply that Tune can't read must not make a new playlist.
            let items = page["items"]
                .as_array()
                .context("Spotify gave no list of playlists")?;
            for item in items {
                let Some(id) = item["id"].as_str().filter(|id| is_id(id)) else {
                    continue;
                };
                let mark = item["description"] == MARK;
                if known.iter().any(|k| k == id) {
                    if !mark {
                        eprintln!("spotify: the playlist has no mark for Tune on other devices");
                    }
                    return Ok(id.into());
                }
                if mark {
                    marked.push((id.to_string(), item["owner"]["id"].clone()));
                }
            }
            if page["next"].is_null() || items.is_empty() {
                break;
            }
            offset += 50;
        }
        if !marked.is_empty() {
            // The list also has the playlists of other people that the user follows.
            let me = self.http.get(format!("{}/me", self.api));
            let me = self.send(token, me).await?["id"].take();
            ensure!(me.is_string(), "Spotify did not say whose account this is");
            if let Some((id, _)) = marked.into_iter().find(|(_, owner)| *owner == me) {
                return Ok(id);
            }
        }
        let body = json!({
            "name": "Tune",
            "description": MARK,
            "public": false,
        });
        let new = self.http.post(format!("{}/me/playlists", self.api));
        let made = self.send(token, new.json(&body)).await?;
        let id = made["id"].as_str().unwrap_or_default();
        ensure!(is_id(id), "Spotify gave no playlist ID");
        // Only on a new playlist, so a cover that the user sets later stays. The playlist works
        // without one, so an error must not stop the login.
        let cover = self.http.put(format!("{}/playlists/{id}/images", self.api));
        let cover = cover
            .header(reqwest::header::CONTENT_TYPE, "image/jpeg")
            .body(STANDARD.encode(COVER));
        if let Err(e) = self.send(token, cover).await {
            eprintln!("spotify: no cover on the playlist: {e:#}");
        }
        Ok(id.into())
    }

    /// The token server's reply. A refusal is JSON too, with an `error`.
    async fn ask_for_token(&self, form: &[(&str, &str)]) -> anyhow::Result<Value> {
        let url = format!("{}/api/token", self.accounts);
        let reply = self.http.post(url).form(form).send().await;
        let reply = reply.map_err(no_answer)?;
        ensure!(
            !reply.status().is_server_error() && reply.status() != StatusCode::TOO_MANY_REQUESTS,
            "Spotify's login does not work now ({})",
            reply.status()
        );
        Ok(reply.json().await?)
    }

    /// Sends a request to the Web API and gives the JSON of the reply.
    async fn send(&self, token: &str, request: RequestBuilder) -> anyhow::Result<Value> {
        let reply = request.bearer_auth(token).send().await.map_err(no_answer)?;
        let status = reply.status();
        match status {
            s if s.is_success() => {
                // The reply to a cover has no text.
                let body = reply.bytes().await?;
                if body.is_empty() {
                    return Ok(Value::Null);
                }
                return Ok(serde_json::from_slice(&body)?);
            }
            // A search text that Spotify can't read finds nothing. An error here would hold up
            // all later songs.
            StatusCode::BAD_REQUEST if reply.url().path().ends_with("/search") => {
                return Ok(Value::Null)
            }
            StatusCode::UNAUTHORIZED => {
                // The next try gets a new token.
                if let Some(login) = lock(&self.login).as_mut() {
                    login.access = None;
                }
                bail!("Spotify did not take the login. Tune tries again later");
            }
            StatusCode::FORBIDDEN => bail!(
                "Spotify refused this account. The owner of the client ID needs Premium, and must \
                 add this account's email under User Management"
            ),
            StatusCode::TOO_MANY_REQUESTS => {
                let secs = reply.headers().get("retry-after");
                let secs = secs.and_then(|s| s.to_str().ok()?.parse().ok());
                let wait = Duration::from_secs(secs.unwrap_or(60).min(24 * 60 * 60));
                if let Some(login) = lock(&self.login).as_mut() {
                    login.wait_until = Some(Instant::now() + wait);
                }
                bail!("Spotify got too many requests. Tune tries again later");
            }
            _ => {}
        }
        let body: Value = reply.json().await.unwrap_or_default();
        let message = body["error"]["message"].as_str().unwrap_or_default();
        bail!("Spotify gave an error: {status} {message}")
    }
}

/// A Spotify ID has letters and digits only. It goes into the path of a URL.
fn is_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn no_answer(e: reqwest::Error) -> anyhow::Error {
    eprintln!("spotify: {e:?}");
    anyhow::anyhow!("No answer from Spotify. Tune tries again later")
}

/// The token in a reply, and when Tune must get a new one: a minute before its end.
fn access(reply: &Value) -> anyhow::Result<(String, Instant)> {
    let Some(token) = reply["access_token"].as_str() else {
        if reply["error"] == "invalid_client" {
            bail!("Spotify does not know this client ID");
        }
        let why = [&reply["error_description"], &reply["error"]];
        let why = why.into_iter().find_map(Value::as_str);
        bail!("Spotify refused the login: {}", why.unwrap_or("no reason"));
    };
    let secs = reply["expires_in"].as_u64().unwrap_or(3600).min(86400);
    let end = Instant::now() + Duration::from_secs(secs.saturating_sub(60));
    Ok((token.into(), end))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------- The credential store ----------

fn entry() -> keyring::Result<keyring::Entry> {
    keyring::Entry::new("Tune", "spotify")
}

fn load() -> anyhow::Result<Option<Login>> {
    match entry()?.get_password() {
        Ok(text) => Ok(Some(serde_json::from_str(&text)?)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn save(login: Option<&Login>) -> anyhow::Result<()> {
    match login {
        Some(login) => entry()?.set_password(&serde_json::to_string(login)?)?,
        None => match entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => {}
            Err(e) => return Err(e.into()),
        },
    }
    Ok(())
}

// ---------- The login in the browser ----------

/// 64 random characters (244 random bits) that can go into a URL as they are.
fn random() -> String {
    let part = || uuid::Uuid::new_v4().simple().to_string();
    part() + &part()
}

/// The PKCE challenge for a verifier (RFC 7636).
fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier))
}

fn authorize_url(
    accounts: &str,
    client_id: &str,
    redirect: &str,
    state: &str,
    verifier: &str,
) -> anyhow::Result<Url> {
    Ok(Url::parse_with_params(
        &format!("{accounts}/authorize"),
        [
            ("client_id", client_id),
            ("response_type", "code"),
            ("redirect_uri", redirect),
            ("state", state),
            ("scope", SCOPES),
            ("code_challenge_method", "S256"),
            ("code_challenge", &challenge(verifier)),
        ],
    )?)
}

/// Waits until the browser comes back from Spotify with the code.
fn wait_for_code(
    listener: &TcpListener,
    state: &str,
    stopped: impl Fn() -> bool,
) -> anyhow::Result<String> {
    listener.set_nonblocking(true)?;
    let end = Instant::now() + LOGIN_TIME;
    while Instant::now() < end {
        ensure!(!stopped(), "Cancelled");
        match listener.accept() {
            // A browser can open a connection and send nothing. That is not an answer.
            Ok((stream, _)) => {
                if let Ok(Some(answer)) = serve(stream, state) {
                    return answer;
                }
            }
            Err(_) => thread::sleep(Duration::from_millis(100)),
        }
    }
    bail!("No login in 5 minutes")
}

/// Reads one request from the browser and answers it with a small page.
fn serve(stream: TcpStream, state: &str) -> std::io::Result<Option<anyhow::Result<String>>> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut request = BufReader::new((&stream).take(16 * 1024));
    let mut first = String::new();
    request.read_line(&mut first)?;
    // Read the rest too: Windows drops the answer if a closed connection has unread data.
    let mut line = String::new();
    while request.read_line(&mut line)? > 2 {
        line.clear();
    }
    let answer = callback(&first, state);
    let (status, text) = match &answer {
        Some(Ok(_)) => ("200 OK", "Done. Go back to Tune. You can close this tab."),
        Some(Err(_)) => ("200 OK", "Tune is not connected. You can close this tab."),
        None => ("404 Not Found", "Nothing here."),
    };
    let page = format!(
        "<!doctype html><meta charset=utf-8><title>Tune</title>\
         <body style=\"font:18px system-ui;margin:4em;background:#fff6df;color:#1e1a17\">{text}"
    );
    write!(
        &stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{page}",
        page.len()
    )?;
    stream.shutdown(Shutdown::Write)?;
    Ok(answer)
}

/// The code in the first line of a request, or the reason why there is none. `None` if the
/// request is not Spotify's answer: a different path, or not this login's `state`.
fn callback(line: &str, state: &str) -> Option<anyhow::Result<String>> {
    let target = line.strip_prefix("GET ")?.split(' ').next()?;
    let url = Url::parse("http://127.0.0.1").ok()?.join(target).ok()?;
    let value = |name: &str| {
        let mut pairs = url.query_pairs();
        pairs.find_map(|(k, v)| (k == name).then(|| v.into_owned()))
    };
    if url.path() != "/callback" || value("state")? != state {
        return None;
    }
    Some(match (value("code"), value("error")) {
        (Some(code), None) => Ok(code),
        (_, Some(e)) if e == "access_denied" => Err(anyhow::anyhow!("You did not allow Tune")),
        (_, e) => Err(anyhow::anyhow!(
            "Spotify refused the login: {}",
            e.unwrap_or_default()
        )),
    })
}

// ---------- The match ----------

/// Words that make a title a different recording. Both titles must have the same ones.
const VERSIONS: [&str; 12] = [
    "live",
    "remix",
    "acoustic",
    "instrumental",
    "karaoke",
    "cover",
    "demo",
    "orchestral",
    "reprise",
    "sped",
    "slowed",
    "8d",
];

/// The first search result that is the same song. A result with the exact title goes first.
/// The search always finds something, so a result with a different title or artist is no match.
fn pick(title: &str, artist: &str, items: &Value) -> Option<String> {
    let full = words(title);
    let same: Vec<(&str, &str)> = items
        .as_array()?
        .iter()
        .filter_map(|item| {
            let (name, uri) = (item["name"].as_str()?, item["uri"].as_str()?);
            let mut artists = item["artists"].as_array()?.iter();
            let same = words(base(name)) == words(base(title))
                && versions(name) == versions(title)
                && artists.any(|a| a["name"].as_str().is_some_and(|a| same_artist(a, artist)));
            same.then_some((name, uri))
        })
        .collect();
    let exact = same.iter().find(|(name, _)| words(name) == full);
    exact.or(same.first()).map(|(_, uri)| uri.to_string())
}

/// A title with no extra text: no "(feat. …)", no "[Remastered]", no "- Radio Edit".
fn base(title: &str) -> &str {
    let mut end = title.len();
    for mark in [" (", " [", " - ", " feat. ", " ft. ", " Feat. ", " Ft. "] {
        if let Some(at) = title.find(mark) {
            end = end.min(at);
        }
    }
    let short = title[..end].trim();
    if short.is_empty() {
        title
    } else {
        short
    }
}

/// The text in lowercase words, with one space between them, no punctuation and no accents:
/// Shazam has "Rodriguez" and Spotify has "Rodríguez".
/// ponytail: a letter that is not a plain letter plus an accent ("ø", "ł", "ß") stays as it is.
/// A small table if that gives wrong misses.
fn words(text: &str) -> String {
    let plain: String = text
        .to_lowercase()
        .replace('&', " and ")
        .nfd()
        .filter(|c| !('\u{300}'..='\u{36F}').contains(c))
        .nfc()
        .filter(|c| !matches!(c, '\'' | '’' | '‘' | '`'))
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    let words = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.is_empty() {
        // A name with signs only, for example "!!!".
        text.trim().to_lowercase()
    } else {
        words
    }
}

fn versions(title: &str) -> HashSet<&'static str> {
    let title = words(title);
    let has = |word: &&str| title.split(' ').any(|w| w == *word);
    VERSIONS.into_iter().filter(has).collect()
}

/// Shazam puts all artists in one text ("Mark Ronson Feat. Bruno Mars"). Spotify has a list.
/// One of them in the other is enough, because the title must be the same too.
fn same_artist(one: &str, other: &str) -> bool {
    let (one, other) = (format!(" {} ", words(one)), format!(" {} ", words(other)));
    one.contains(&other) || other.contains(&one)
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use super::*;
    use crate::recognise::Track;

    fn item(name: &str, artists: &[&str], uri: &str) -> Value {
        let artists: Vec<_> = artists.iter().map(|a| json!({ "name": a })).collect();
        json!({ "name": name, "uri": uri, "artists": artists })
    }

    #[test]
    fn the_match_needs_the_same_title_and_artist() {
        let matches = |title: &str, artist: &str, name: &str, by: &[&str]| {
            pick(title, artist, &json!([item(name, by, "u")])).is_some()
        };
        assert!(matches(
            "Heroes",
            "David Bowie",
            "Heroes - 2017 Remaster",
            &["David Bowie"]
        ));
        assert!(matches(
            "Uptown Funk (feat. Bruno Mars)",
            "Mark Ronson",
            "Uptown Funk",
            &["Mark Ronson", "Bruno Mars"]
        ));
        assert!(matches(
            "Don’t Stop",
            "Mark Ronson Feat. Bruno Mars",
            "Don't Stop",
            &["Bruno Mars"]
        ));
        assert!(matches(
            "Mrs. Robinson",
            "Simon & Garfunkel",
            "Mrs Robinson",
            &["Simon and Garfunkel"]
        ));
        assert!(matches(
            "Hello (Live)",
            "Adele",
            "Hello - Live at the BBC",
            &["Adele"]
        ));
        assert!(matches(
            "(Sittin' On) The Dock of the Bay",
            "Otis Redding",
            "(Sittin' On) the Dock of the Bay",
            &["Otis Redding"]
        ));
        // Adam's two songs that Tune did not find (2026-12-12).
        assert!(matches(
            "Crucify Your Mind",
            "Rodriguez",
            "Crucify Your Mind",
            &["Rodríguez"]
        ));
        assert!(matches(
            "Cause",
            "Rodriguez",
            "Cause",
            &["Rodr\u{69}\u{301}guez"]
        ));
        assert!(matches("Jóga", "Björk", "Joga", &["Bjork"]));
        assert!(!matches("Cause", "Rodriguez", "Cause", &["Rodrigo"]));
        // Other scripts keep their letters.
        assert!(matches("がんばれ", "김", "がんばれ", &["김"]));
        assert!(!matches("が", "김", "か", &["김"]));
        assert!(matches(
            "Must Be the Moon",
            "!!!",
            "Must Be The Moon",
            &["!!!"]
        ));

        assert!(!matches(
            "Heroes",
            "David Bowie",
            "Heroes",
            &["Karaoke Stars"]
        ));
        assert!(!matches(
            "Heroes",
            "David Bowie",
            "Heroes (Live)",
            &["David Bowie"]
        ));
        assert!(!matches("Hello (Live)", "Adele", "Hello", &["Adele"]));
        assert!(!matches(
            "Heroes",
            "David Bowie",
            "Ashes to Ashes",
            &["David Bowie"]
        ));
        // A part of a word is not the artist.
        assert!(!matches("Run", "Air", "Run", &["Fairground"]));
        assert!(!matches("Run", "!!!", "Run", &["???"]));
        assert_eq!(pick("Heroes", "David Bowie", &Value::Null), None);
    }

    #[test]
    fn the_exact_title_goes_before_a_different_edition() {
        let items = json!([
            item("Levels - Radio Edit", &["Avicii"], "edit"),
            item("Levels", &["Avicii"], "levels"),
        ]);
        assert_eq!(pick("Levels", "Avicii", &items).as_deref(), Some("levels"));
    }

    #[test]
    fn the_challenge_is_the_one_in_the_standard() {
        // RFC 7636, appendix B.
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        // Spotify takes 43 to 128 characters.
        assert_eq!(random().len(), 64);
        assert_ne!(random(), random());
    }

    #[test]
    fn only_the_answer_to_this_login_counts() {
        let code = |line: &str| callback(line, "s1").map(|r| r.map_err(|e| e.to_string()));
        let ok = "GET /callback?code=a%2Fb&state=s1 HTTP/1.1\r\n";
        assert_eq!(code(ok), Some(Ok("a/b".into())));
        // A different page that knows the port can't put its own code in.
        assert_eq!(code("GET /callback?code=x&state=s2 HTTP/1.1"), None);
        assert_eq!(code("GET /callback?code=x HTTP/1.1"), None);
        assert_eq!(code("GET /favicon.ico HTTP/1.1"), None);
        assert_eq!(code(""), None);
        assert_eq!(
            code("GET /callback?error=access_denied&state=s1 HTTP/1.1"),
            Some(Err("You did not allow Tune".into()))
        );
        assert!(code("GET /callback?state=s1 HTTP/1.1").unwrap().is_err());
    }

    #[test]
    fn the_browser_brings_the_code_and_gets_a_page() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let browser = thread::spawn(move || {
            drop(TcpStream::connect(address).unwrap()); // opens and says nothing
            let get = |path: &str| {
                let mut stream = TcpStream::connect(address).unwrap();
                write!(stream, "GET {path} HTTP/1.1\r\nHost: x\r\nA: b\r\n\r\n").unwrap();
                let mut page = String::new();
                stream.read_to_string(&mut page).unwrap();
                page
            };
            (get("/favicon.ico"), get("/callback?code=c1&state=s1"))
        });
        assert_eq!(wait_for_code(&listener, "s1", || false).unwrap(), "c1");
        let (icon, page) = browser.join().unwrap();
        assert!(icon.starts_with("HTTP/1.1 404"), "{icon}");
        assert!(page.contains("Go back to Tune"), "{page}");

        let stopped = wait_for_code(&listener, "s1", || true).unwrap_err();
        assert_eq!(stopped.to_string(), "Cancelled");
    }

    /// What the tests put in the credential store, per thread: each test has its own thread.
    fn fake_store(login: Option<&Login>) -> anyhow::Result<()> {
        let text = login.map(|l| serde_json::to_string(l).unwrap());
        STORED.with(|s| *s.borrow_mut() = text);
        Ok(())
    }
    thread_local!(static STORED: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) });

    /// A small server in place of Spotify. `answer` gets "METHOD path?query" and the body, and
    /// gives the status, an extra header and the JSON. Returns the client and the request log.
    fn fake_spotify(
        answer: impl Fn(&str, &str) -> (u16, &'static str, Value) + Send + 'static,
    ) -> (Spotify, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let log = Arc::new(Mutex::new(Vec::new()));
        let seen = log.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let stream = stream.unwrap();
                let mut request = BufReader::new(&stream);
                let (mut first, mut line, mut length) = (String::new(), String::new(), 0);
                request.read_line(&mut first).unwrap();
                while request.read_line(&mut line).unwrap() > 2 {
                    if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap();
                    }
                    line.clear();
                }
                let mut body = vec![0; length];
                request.read_exact(&mut body).unwrap();
                let body = String::from_utf8(body).unwrap();
                let target = first.rsplit_once(' ').unwrap().0;
                let (status, header, reply) = answer(target, &body);
                seen.lock().unwrap().push(format!("{target} {body}"));
                // Spotify sends no text with some replies, and not "null".
                let reply = if reply.is_null() {
                    String::new()
                } else {
                    reply.to_string()
                };
                write!(
                    &stream,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n{header}\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                )
                .unwrap();
            }
        });
        let spotify = Spotify {
            http: reqwest::Client::new(),
            login: Mutex::new(Some(Login {
                client_id: "id".into(),
                refresh_token: "r1".into(),
                playlist: "p1".into(),
                access: None,
                wait_until: None,
                seen: None,
            })),
            error: Mutex::new(String::new()),
            wake: mpsc::channel().0,
            accounts: base.clone(),
            api: base,
            store: fake_store,
        };
        (spotify, log)
    }

    /// Two favourites (the second is not on Spotify) and one song with no heart.
    fn songs() -> Songs {
        let songs = Songs::open(Path::new(":memory:")).unwrap();
        for (at, title) in [(1, "Heroes"), (2, "Nowhere"), (3, "Plain")] {
            let track = Track {
                key: title.into(),
                title: title.into(),
                artist: "David Bowie".into(),
                album: None,
                art_url: None,
                preview_url: None,
            };
            songs.found(&track, None, at).unwrap();
        }
        songs.toggle_favourite("Heroes", 4).unwrap();
        songs.toggle_favourite("Nowhere", 5).unwrap();
        songs
    }

    fn sync(spotify: &Spotify, songs: &Songs, all: bool) -> Result<(), String> {
        tauri::async_runtime::block_on(spotify.sync(songs, || all, || ()))
            .map_err(|e| e.to_string())
    }

    fn token() -> (u16, &'static str, Value) {
        let reply = json!({ "access_token": "a1", "expires_in": 3600, "refresh_token": "r2" });
        (200, "", reply)
    }

    #[test]
    fn a_pass_adds_each_favourite_once() {
        let (spotify, log) = fake_spotify(|target, _| match target {
            "POST /api/token" => token(),
            t if t.starts_with("GET /search") => {
                let items = json!([
                    item("Heroes", &["David Bowie"], "spotify:track:h"),
                    item("Plain", &["David Bowie"], "spotify:track:p"),
                ]);
                (200, "", json!({ "tracks": { "items": items } }))
            }
            "GET /me/playlists?limit=50&offset=0" => {
                (200, "", json!({ "items": [{ "id": "p1" }], "next": null }))
            }
            t if t.starts_with("GET /playlists/p1/items?") => {
                (200, "", json!({ "items": [], "next": null }))
            }
            "POST /playlists/p1/items" => (201, "", json!({ "snapshot_id": "x" })),
            _ => (404, "", Value::Null),
        });
        let songs = songs();
        assert_eq!(sync(&spotify, &songs, false), Ok(()));
        assert_eq!(sync(&spotify, &songs, false), Ok(()));

        let log_now = log.lock().unwrap().clone();
        let count = |part: &str| log_now.iter().filter(|l| l.starts_with(part)).count();
        // One token for the whole pass, and one add: "Nowhere" has no match.
        assert_eq!(count("POST /api/token"), 1);
        assert!(log_now[0].contains("grant_type=refresh_token&refresh_token=r1&client_id=id"));
        assert_eq!(count("POST /playlists"), 1);
        let add = r#"POST /playlists/p1/items {"uris":["spotify:track:h"]}"#;
        assert!(log_now.contains(&add.to_string()), "{log_now:?}");
        // The old refresh token stops, so the new one must be in the store.
        let stored = STORED.with(|s| s.borrow().clone()).unwrap();
        assert!(stored.contains(r#""refresh_token":"r2""#), "{stored}");
        assert!(!stored.contains("a1"), "{stored}");

        // "All songs" adds the one with no heart.
        assert_eq!(sync(&spotify, &songs, true), Ok(()));
        let last = log.lock().unwrap().last().unwrap().clone();
        assert!(last.contains("spotify:track:p"), "{last}");
    }

    #[test]
    fn a_login_that_spotify_ended_goes_away_and_the_songs_stay_due() {
        let (spotify, _) = fake_spotify(|_, _| (400, "", json!({ "error": "invalid_grant" })));
        fake_store(lock(&spotify.login).as_ref()).unwrap();
        let songs = songs();
        let error = sync(&spotify, &songs, false).unwrap_err();
        assert!(error.contains("Connect again"), "{error}");
        assert!(lock(&spotify.login).is_none());
        assert_eq!(STORED.with(|s| s.borrow().clone()), None);
        assert!(songs.next_for_spotify("p1", false).unwrap().is_some());
        // The next pass keeps the reason on the screen.
        *lock(&spotify.error) = error.clone();
        assert_eq!(sync(&spotify, &songs, false), Err(error));
    }

    #[test]
    fn a_server_error_or_a_refusal_keeps_the_login() {
        let (spotify, _) = fake_spotify(|_, _| (503, "", Value::Null));
        assert!(sync(&spotify, &songs(), false).is_err());
        assert!(lock(&spotify.login).is_some());

        let (spotify, _) = fake_spotify(|target, _| match target {
            "POST /api/token" => token(),
            _ => (403, "", Value::Null),
        });
        let error = sync(&spotify, &songs(), false).unwrap_err();
        assert!(error.contains("User Management"), "{error}");
        assert!(lock(&spotify.login).is_some());
    }

    #[test]
    fn tune_sends_nothing_while_spotify_says_wait() {
        let (spotify, log) = fake_spotify(|target, _| match target {
            "POST /api/token" => token(),
            _ => (429, "Retry-After: 30\r\n", Value::Null),
        });
        let songs = songs();
        assert!(sync(&spotify, &songs, false).is_err());
        let sent = log.lock().unwrap().len();
        assert!(sync(&spotify, &songs, false).is_err());
        assert_eq!(log.lock().unwrap().len(), sent);
    }

    #[test]
    fn a_new_login_uses_its_old_playlist_or_makes_one() {
        let answer = |target: &str, _: &str| match target {
            "POST /api/token" => token(),
            "GET /me/playlists?limit=50&offset=0" => {
                (200, "", json!({ "items": [{ "id": "x" }], "next": "more" }))
            }
            "GET /me/playlists?limit=50&offset=50" => {
                (200, "", json!({ "items": [{ "id": "old" }], "next": null }))
            }
            "POST /me/playlists" => (201, "", json!({ "id": "new" })),
            "PUT /playlists/new/images" => (202, "", Value::Null),
            _ => (404, "", Value::Null),
        };
        let (spotify, log) = fake_spotify(answer);
        let log_in = |known: &[&str]| {
            let known: Vec<String> = known.iter().map(|k| k.to_string()).collect();
            let login = spotify.log_in("id", "http://127.0.0.1:1/callback", "v", "c", &known);
            tauri::async_runtime::block_on(login).unwrap()
        };
        assert_eq!(log_in(&["old"]).playlist, "old");
        // A first login, and a login after the user deleted the playlist.
        assert_eq!(log_in(&[]).playlist, "new");
        assert_eq!(log_in(&["deleted"]).playlist, "new");
        let log = log.lock().unwrap();
        assert!(log[0].contains("grant_type=authorization_code&code=c&redirect_uri=http%3A%2F%2F"));
        assert!(log[0].contains("code_verifier=v"));
        assert!(log.iter().any(|l| l.contains(r#""public":false"#)));
        // Each of the two new playlists gets the cover, and the old one keeps its own.
        let covers: Vec<_> = log.iter().filter(|l| l.contains("/images")).collect();
        assert_eq!(covers.len(), 2);
        // "/9j/" is the start of a JPEG in base64.
        assert!(covers[0].starts_with("PUT /playlists/new/images /9j/"));
        assert!(covers[0].len() < 256 * 1024);
    }

    #[test]
    fn a_playlist_that_the_user_deleted_comes_back_with_all_its_songs() {
        let (spotify, log) = fake_spotify(|target, _| match target {
            "POST /api/token" => token(),
            // Spotify does not list the new playlist at once.
            "GET /me/playlists?limit=50&offset=0" => (
                200,
                "",
                json!({ "items": [{ "id": "other" }], "next": null }),
            ),
            "POST /me/playlists" => (201, "", json!({ "id": "new" })),
            t if t.starts_with("GET /playlists/new/items?") => {
                (200, "", json!({ "items": [], "next": null }))
            }
            t if t.starts_with("GET /search") => {
                let items = json!([item("Heroes", &["David Bowie"], "spotify:track:h")]);
                (200, "", json!({ "tracks": { "items": items } }))
            }
            _ => (201, "", Value::Null),
        });
        let songs = songs();
        // "Heroes" went to the old playlist, and "Nowhere" is the new liked song.
        songs
            .set_spotify("Heroes", "p1", Some("spotify:track:h"), false)
            .unwrap();
        assert_eq!(sync(&spotify, &songs, false), Ok(()));
        // The next liked song, a moment later.
        songs.toggle_favourite("Plain", 6).unwrap();
        assert_eq!(sync(&spotify, &songs, false), Ok(()));

        let log = log.lock().unwrap();
        let count = |part: &str| log.iter().filter(|l| l.starts_with(part)).count();
        assert_eq!(count("POST /me/playlists"), 1, "{log:?}");
        assert_eq!(count("POST /playlists/p1/"), 0);
        assert_eq!(count("POST /playlists/new/items"), 1);
        let stored = STORED.with(|s| s.borrow().clone()).unwrap();
        assert!(stored.contains(r#""playlist":"new""#), "{stored}");
    }

    #[test]
    fn a_second_device_uses_the_playlist_of_the_first() {
        let (spotify, log) = fake_spotify(|target, _| match target {
            "POST /api/token" => token(),
            "GET /me" => (200, "", json!({ "id": "adam" })),
            "GET /me/playlists?limit=50&offset=0" => {
                let list = |id: &str, owner: &str, description: Value| json!({ "id": id, "owner": { "id": owner }, "description": description });
                let items = json!([
                    list("mine", "adam", json!("My own songs")),
                    list("empty", "adam", Value::Null),
                    // A friend's Tune playlist that the user follows.
                    list("friend", "eve", json!(MARK)),
                    list("shared", "adam", json!(MARK)),
                ]);
                (200, "", json!({ "items": items, "next": null }))
            }
            _ => (404, "", Value::Null),
        });
        let log_in = |known: &[String]| {
            let login = spotify.log_in("id", "http://127.0.0.1:1/callback", "v", "c", known);
            tauri::async_runtime::block_on(login).unwrap().playlist
        };
        assert_eq!(log_in(&[]), "shared");
        // The playlist that this device used before goes first.
        assert_eq!(log_in(&["empty".into()]), "empty");
        assert!(!log
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.starts_with("POST /me")));
    }

    #[test]
    fn a_song_that_a_different_device_added_does_not_go_in_twice() {
        let (spotify, log) = fake_spotify(|target, _| match target {
            "POST /api/token" => token(),
            "GET /me/playlists?limit=50&offset=0" => {
                (200, "", json!({ "items": [{ "id": "p1" }], "next": null }))
            }
            t if t.starts_with("GET /search") => {
                let items = json!([
                    item("Heroes", &["David Bowie"], "spotify:track:h"),
                    item("Plain", &["David Bowie"], "spotify:track:p"),
                ]);
                (200, "", json!({ "tracks": { "items": items } }))
            }
            // "Heroes" is on the second page. An unavailable track is `null`.
            t if t.starts_with("GET /playlists/p1/items?limit=100&offset=0&") => (
                200,
                "",
                json!({ "items": [{ "item": null }], "next": "more" }),
            ),
            t if t.starts_with("GET /playlists/p1/items?limit=100&offset=100&") => {
                let items = json!([{ "item": { "uri": "spotify:track:h" } }]);
                (200, "", json!({ "items": items, "next": null }))
            }
            "POST /playlists/p1/items" => (201, "", json!({ "snapshot_id": "x" })),
            _ => (404, "", Value::Null),
        });
        let songs = songs();
        assert_eq!(sync(&spotify, &songs, true), Ok(()));
        assert_eq!(songs.next_for_spotify("p1", true).unwrap(), None);
        let log = log.lock().unwrap();
        let adds: Vec<_> = log
            .iter()
            .filter(|l| l.starts_with("POST /playlists"))
            .collect();
        assert_eq!(
            adds,
            [r#"POST /playlists/p1/items {"uris":["spotify:track:p"]}"#]
        );
        // One read of the two pages for the whole pass.
        let reads = log
            .iter()
            .filter(|l| l.starts_with("GET /playlists"))
            .count();
        assert_eq!(reads, 2);
    }

    #[test]
    fn an_un_heart_takes_the_song_out_and_a_new_heart_puts_it_in_again() {
        let (spotify, log) = fake_spotify(|target, _| match target {
            "POST /api/token" => token(),
            "GET /me/playlists?limit=50&offset=0" => {
                (200, "", json!({ "items": [{ "id": "p1" }], "next": null }))
            }
            t if t.starts_with("GET /search") => {
                let items = json!([item("Heroes", &["David Bowie"], "spotify:track:h")]);
                (200, "", json!({ "tracks": { "items": items } }))
            }
            t if t.starts_with("GET /playlists/p1/items?") => {
                (200, "", json!({ "items": [], "next": null }))
            }
            "POST /playlists/p1/items" | "DELETE /playlists/p1/items" => {
                (200, "", json!({ "snapshot_id": "x" }))
            }
            _ => (404, "", Value::Null),
        });
        let songs = songs();
        let changes = || -> Vec<String> {
            let mut log = log.lock().unwrap();
            let all = std::mem::take(&mut *log);
            let change = |l: &String| l.starts_with("POST /playlists") || l.starts_with("DELETE");
            all.into_iter().filter(change).collect()
        };
        let add = r#"POST /playlists/p1/items {"uris":["spotify:track:h"]}"#;
        assert_eq!(sync(&spotify, &songs, false), Ok(()));
        assert_eq!(changes(), [add]);

        songs.toggle_favourite("Heroes", 10).unwrap();
        // "All songs" keeps it.
        assert_eq!(sync(&spotify, &songs, true), Ok(()));
        assert!(changes().is_empty());
        assert_eq!(sync(&spotify, &songs, false), Ok(()));
        let out = r#"DELETE /playlists/p1/items {"items":[{"uri":"spotify:track:h"}]}"#;
        assert_eq!(changes(), [out]);

        songs.toggle_favourite("Heroes", 11).unwrap();
        assert_eq!(sync(&spotify, &songs, false), Ok(()));
        assert_eq!(changes(), [add]);

        // A song that goes from the history leaves the playlist, also with "All songs".
        songs.remove("Heroes").unwrap();
        assert_eq!(sync(&spotify, &songs, true), Ok(()));
        assert_eq!(changes(), [out]);
        assert_eq!(sync(&spotify, &songs, true), Ok(()));
        assert!(changes().is_empty());
    }

    #[test]
    fn a_list_that_tune_cannot_read_makes_no_new_playlist() {
        let (spotify, log) = fake_spotify(|target, _| match target {
            "POST /api/token" => token(),
            _ => (200, "", json!({})),
        });
        assert!(sync(&spotify, &songs(), false).is_err());
        assert_eq!(lock(&spotify.login).as_ref().unwrap().playlist, "p1");
        assert!(!log
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.starts_with("POST /me")));
    }

    #[test]
    fn a_login_works_if_spotify_refuses_the_cover() {
        let (spotify, _) = fake_spotify(|target, _| match target {
            "POST /api/token" => token(),
            "GET /me/playlists?limit=50&offset=0" => {
                (200, "", json!({ "items": [], "next": null }))
            }
            "POST /me/playlists" => (201, "", json!({ "id": "new" })),
            _ => (403, "", Value::Null),
        });
        let login = spotify.log_in("id", "http://127.0.0.1:1/callback", "v", "c", &[]);
        let login = tauri::async_runtime::block_on(login).unwrap();
        assert_eq!(login.playlist, "new");
    }

    /// Writes to the real credential store of this PC, under its own name.
    #[test]
    #[ignore]
    fn the_credential_store_keeps_a_login() {
        let entry = keyring::Entry::new("Tune", "spotify-test").unwrap();
        // Longer than a refresh token of today.
        let text = "x".repeat(1000);
        entry.set_password(&text).unwrap();
        let read = entry.get_password();
        entry.delete_credential().unwrap();
        assert_eq!(read.unwrap(), text);
        assert!(matches!(entry.get_password(), Err(keyring::Error::NoEntry)));
    }
}
