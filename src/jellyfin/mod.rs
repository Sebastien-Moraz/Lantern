//! Jellyfin client: sign-in (Quick Connect or password), catalogue, images,
//! playback (direct stream) and playback tracking (resume, "watched").
//!
//! All functions are blocking: call them from a background thread.
//! The session (server, user, token) is kept in
//! `~/.local/state/lantern/jellyfin.json`, readable only by the user.

pub mod accounts;
pub mod blurhash;
pub mod discovery;
pub mod images;
pub mod live;
pub mod models;
pub mod pending;
pub mod quotes;
pub mod syncplay;
pub mod tracks;

use crate::i18n::{Text, tr};
use std::collections::{HashMap, HashSet};
use std::sync::{
    Arc, Mutex, MutexGuard,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;

pub use images::ImageCache;
pub use models::*;

const CLIENT_NAME: &str = "Lantern";
const CLIENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Fields requested for lists (posters, progress): without the overviews, which the
/// grids do not show (a library of 1,000 films weighs far less).
const LIST_FIELDS: &str = "PrimaryImageAspectRatio,ChildCount";
/// For the HDR filter: the files too, far heavier.
const HDR_FIELDS: &str = "PrimaryImageAspectRatio,ChildCount,MediaSources";
/// Titles asked for at once with `HDR_FIELDS`.
const HDR_BATCH: u32 = 200;
/// Titles asked for at once when the HDR ones are already known.
const LIST_BATCH: u32 = 500;
/// Batches of a library asked for at the same time.
const BATCH_THREADS: usize = 4;
/// For "Resume" and "Next up" (the first item serves as the home page's header).
const RESUME_FIELDS: &str = "PrimaryImageAspectRatio,ChildCount,Genres";
/// Episodes show their overview in the list.
const EPISODE_FIELDS: &str = "PrimaryImageAspectRatio,ChildCount,Overview";
/// Fields requested for a detail page.
const DETAIL_FIELDS: &str = "PrimaryImageAspectRatio,ChildCount,RecursiveItemCount,Overview,Genres,MediaSources,OfficialRating,Trickplay,Path,People,RemoteTrailers,Chapters";

/// What is remembered between two launches.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Session {
    pub server: String,
    pub server_name: String,
    pub user_id: String,
    pub user_name: String,
    pub token: String,
    pub device_id: String,
    /// Version of the user's avatar, if the server told there is one.
    pub primary_image_tag: Option<String>,
}

impl Session {
    fn file() -> Option<std::path::PathBuf> {
        Some(crate::paths::state_dir()?.join("jellyfin.json"))
    }

    /// Saved session (even without a token: keeps the server and the device identifier).
    pub fn load() -> Session {
        let mut s: Session = Self::file()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        if s.device_id.is_empty() {
            s.device_id = random_id();
        }
        s
    }

    pub fn save(&self) {
        let Some(f) = Self::file() else { return };
        let Ok(text) = serde_json::to_string_pretty(self) else { return };
        // the token gives access to the account: file readable by the user only
        if let Err(e) = crate::prefs::write_atomic(&f, text.as_bytes()) {
            eprintln!("Session not saved: {e}");
        }
    }

    pub fn logged_in(&self) -> bool {
        !self.token.is_empty() && !self.server.is_empty()
    }

    /// URL of the user's avatar, on the account's own server (which answers 404 when the
    /// user has none). `None` without a user.
    pub fn user_image_url(&self, max_width: u32) -> Option<String> {
        if self.server.is_empty() || self.user_id.is_empty() {
            return None;
        }
        let (server, id) = (&self.server, &self.user_id);
        let mut url = format!("{server}/Users/{id}/Images/Primary?maxWidth={max_width}&quality=90&format=Jpg");
        if let Some(tag) = &self.primary_image_tag {
            url.push_str("&tag=");
            url.push_str(tag);
        }
        Some(url)
    }
}

/// Random identifier (128 bits in hexadecimal).
fn random_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    // the hash maps' seed: random on every system (Windows has no /dev/urandom)
    let part = || std::collections::hash_map::RandomState::new().build_hasher().finish();
    format!("{:016x}{:016x}", part(), part())
}

/// Item types listed in a library.
fn library_types(library: &Item) -> &'static str {
    match library.collection_type.as_deref() {
        Some("movies") => "Movie",
        Some("tvshows") => "Series",
        Some("boxsets") => "BoxSet",
        Some("playlists") => "Playlist",
        _ => "Movie,Series,Video,Folder,BoxSet",
    }
}

/// Collections queried at the same time when looking for those of a film.
const COLLECTION_THREADS: usize = 6;

/// Keeps each title once: the grids tell titles apart by their id.
fn without_duplicates(items: &mut Vec<Item>) {
    let mut seen = HashSet::new();
    items.retain(|i| seen.insert(i.id.clone()));
}

/// The titles `start..start + limit` of a list known whole.
fn page_of(all: &[Item], start: u32, limit: u32) -> ItemsResult {
    let items = all.iter().skip(start as usize).take(limit as usize).cloned().collect();
    ItemsResult { items, total_record_count: all.len() as u32 }
}

/// Runs `job` on each of the `items`, by at most `threads` at the same time; the results are in
/// their order, `None` for those left out once `stop` is raised.
fn parallel<T: Sync, R: Send>(
    threads: usize,
    items: &[T],
    stop: &AtomicBool,
    job: impl Fn(&T) -> R + Sync,
) -> Vec<Option<R>> {
    let next = AtomicUsize::new(0);
    let results: Vec<Mutex<Option<R>>> = items.iter().map(|_| Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..threads.min(items.len()) {
            s.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(i) else { return };
                    *lock(&results[i]) = Some(job(item));
                }
            });
        }
    });
    results.into_iter().map(|r| r.into_inner().unwrap_or_else(|e| e.into_inner())).collect()
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Collections by the id of each title they hold, from those of a server and their contents.
fn index_collections(collections: &[Item], contents: &HashMap<String, Vec<String>>) -> HashMap<String, Vec<Item>> {
    let mut index: HashMap<String, Vec<Item>> = HashMap::new();
    for collection in collections {
        let titles: HashSet<&String> = contents.get(&collection.id).into_iter().flatten().collect();
        for title in titles {
            index.entry(title.clone()).or_default().push(collection.clone());
        }
    }
    index
}

/// Areas of a file of `size` bytes to read before it is played from `at` seconds: header,
/// index (at the end of an MKV), and around the resume point. In order, without overlap.
fn warm_zones(size: u64, duration: f64, at: f64) -> Vec<(u64, u64)> {
    const M: u64 = 1 << 20;
    let Some(last) = size.checked_sub(1) else { return Vec::new() };
    let tail = (size / 1000).clamp(2 * M, 4 * M);
    let mut zones = vec![(0, (M - 1).min(last))];
    if at > 0. && duration > 0. {
        // The position in the file is estimated at the average bitrate, but the bitrate varies
        // along the film: margin of a few seconds of video.
        let pos = (size as f64 * (at / duration).clamp(0., 1.)) as u64;
        let margin = ((size as f64 / duration * 5.) as u64).clamp(4 * M, 8 * M);
        zones.push((pos.saturating_sub(margin), (pos + margin).min(last)));
    }
    zones.push((size.saturating_sub(tail), last));
    zones.sort_unstable();
    let mut merged: Vec<(u64, u64)> = Vec::new();
    for (a, b) in zones {
        match merged.last_mut() {
            Some(zone) if a <= zone.1 + 1 => zone.1 = zone.1.max(b),
            _ => merged.push((a, b)),
        }
    }
    merged
}

/// Can the titles of a library be filtered by resolution? The server only looks at the
/// files of the titles themselves: a series or a collection has none, nothing would be left.
pub fn has_resolution_filter(library: &Item) -> bool {
    library_types(library).contains("Movie")
}

/// Machine name, shown in Jellyfin (devices, sessions). Never empty:
/// Jellyfin rejects requests without a device name (`/etc/hostname` may be empty).
fn device_name() -> &'static str {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        #[cfg(not(windows))]
        let (name, default) = (std::fs::read_to_string("/proc/sys/kernel/hostname").ok(), "Linux");
        #[cfg(windows)]
        let (name, default) = (std::env::var("COMPUTERNAME").ok(), "Windows");
        name.map(|h| h.trim().to_string()).filter(|h| !h.is_empty()).unwrap_or_else(|| default.into())
    })
}

/// Entered address → base URL: adds `http://` if missing, removes the trailing `/`.
pub fn normalize_server(input: &str) -> String {
    let s = input.trim().trim_end_matches('/');
    if s.contains("://") { s.to_string() } else { format!("http://{s}") }
}

struct Inner {
    agent: ureq::Agent,
    session: Session,
    known: Mutex<Known>,
}

/// What was learnt of the catalogue at the cost of many requests: kept until the library
/// changes (`Client::forget_catalogue`), and as long as the client, so for one account.
#[derive(Default)]
struct Known {
    /// Number of times it was forgotten: what was asked for before is not kept.
    generation: u64,
    /// Collections by the id of each title they hold.
    collections: Option<Arc<HashMap<String, Vec<Item>>>>,
    /// Ids of the titles of each collection, while `collections` is being put together: a
    /// search given up halfway is not lost.
    contents: HashMap<String, Vec<String>>,
    /// Is a title in HDR? By library.
    hdr: HashMap<String, Arc<HashMap<String, bool>>>,
    /// The playlist on display, whole.
    playlist: Option<(String, Arc<Vec<Item>>)>,
}

/// HTTP client shareable between threads (connections are reused).
#[derive(Clone)]
pub struct Client(Arc<Inner>);

pub type Result<T> = std::result::Result<T, String>;

/// Text of 401 errors: the session is no longer valid (token revoked or expired).
const UNAUTHORIZED: Text = Text::new("session expirée ou révoquée", "session expired or revoked");
/// Text of the other HTTP errors, before their code.
const HTTP_ERROR: Text = Text::new("erreur HTTP", "HTTP error");

/// Longest wait for the next bytes of a download before looking at whether it was given up.
const DOWNLOAD_READ: Duration = Duration::from_secs(5);
/// A connection silent for that long is given up: the download goes on from where it was with
/// another request.
const DOWNLOAD_IDLE: Duration = Duration::from_secs(60);
/// Requests in a row that may bring nothing before a download is given up (about a minute).
const DOWNLOAD_ATTEMPTS: u32 = 9;

/// Why a request of a download ended before the end of the file.
enum Interrupted {
    /// Network or server trouble: worth another request.
    Cut(String),
    Fatal(String),
}

/// Is it only that nothing arrived during `DOWNLOAD_READ`? The answer can still be read.
fn is_read_timeout(e: &std::io::Error) -> bool {
    use std::io::ErrorKind;
    matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted)
        || matches!(
            e.get_ref().and_then(|e| e.downcast_ref::<ureq::Error>()),
            Some(ureq::Error::Timeout(ureq::Timeout::PerRead))
        )
}

/// Error of a request given up; never shown, its page is gone.
fn given_up() -> String {
    tr("requête interrompue", "request interrupted").into()
}

/// Start and total size told by a `Content-Range` header ("bytes 100-199/200").
fn content_range(header: &str) -> Option<(u64, u64)> {
    let (range, total) = header.trim().strip_prefix("bytes ")?.split_once('/')?;
    Some((range.split_once('-')?.0.parse().ok()?, total.parse().ok()?))
}

/// Does the error indicate a session that is no longer valid?
pub fn is_unauthorized(e: &str) -> bool {
    UNAUTHORIZED.any(|text| e.contains(text))
}

/// Does the error say that the account lacks a right (403)?
pub fn is_forbidden(e: &str) -> bool {
    HTTP_ERROR.any(|text| e.contains(&format!("{text} 403")))
}

impl Client {
    pub fn new(session: Session) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(5)))
            .timeout_global(Some(Duration::from_secs(30)))
            .http_status_as_error(false)
            .user_agent(format!("{CLIENT_NAME}/{CLIENT_VERSION}"))
            .build()
            .into();
        Self(Arc::new(Inner { agent, session, known: Mutex::default() }))
    }

    /// The very same client (not another one signed in the same way).
    pub fn is(&self, other: &Client) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub fn session(&self) -> &Session {
        &self.0.session
    }

    /// The same client, signed in with this authentication result.
    pub fn with_auth(&self, auth: &AuthResult, server_name: &str) -> Self {
        let mut s = self.0.session.clone();
        s.user_id = auth.user.id.clone();
        s.user_name = auth.user.name.clone();
        s.primary_image_tag = auth.user.primary_image_tag.clone();
        s.token = auth.access_token.clone();
        s.server_name = server_name.to_string();
        Self::new(s)
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.0.session.server)
    }

    /// Jellyfin identification header (client, device, token).
    fn auth_header(&self) -> String {
        authorization(&self.0.session)
    }

    /// HTTP error → message, with the start of the server's response.
    fn check(resp: &mut ureq::http::Response<ureq::Body>, what: &str) -> Result<()> {
        let code = resp.status().as_u16();
        if (200..300).contains(&code) {
            return Ok(());
        }
        // (the start is enough: an error page may be of any size)
        let mut body = Vec::new();
        let _ = std::io::Read::read_to_end(&mut std::io::Read::take(resp.body_mut().as_reader(), 4 << 10), &mut body);
        let detail: String = String::from_utf8_lossy(&body).chars().take(200).collect();
        Err(match code {
            401 => trf!("{what} : {}", "{what}: {}", UNAUTHORIZED.get()),
            _ if detail.trim().is_empty() => trf!("{what} : {} {code}", "{what}: {} {code}", HTTP_ERROR.get()),
            _ => {
                trf!("{what} : {} {code} — {}", "{what}: {} {code} — {}", HTTP_ERROR.get(), detail.trim())
            }
        })
    }

    fn get_json<T: serde::de::DeserializeOwned>(&self, path: &str, query: &[(&str, &str)]) -> Result<T> {
        self.get_json_up_to(10 << 20, path, query)
    }

    /// `limit`: largest answer accepted, in bytes.
    fn get_json_up_to<T: serde::de::DeserializeOwned>(
        &self,
        limit: u64,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<T> {
        let mut req = self.0.agent.get(self.url(path)).header("Authorization", self.auth_header());
        for (k, v) in query {
            req = req.query(*k, *v);
        }
        let mut resp = req.call().map_err(|e| trf!("{path} : {e}", "{path}: {e}"))?;
        Self::check(&mut resp, path)?;
        let body = resp.body_mut().with_config().limit(limit);
        body.read_json().map_err(|e| trf!("{path} : réponse illisible ({e})", "{path}: unreadable answer ({e})"))
    }

    fn post_json<T: serde::de::DeserializeOwned>(&self, path: &str, body: &serde_json::Value) -> Result<T> {
        let mut resp = self
            .0
            .agent
            .post(self.url(path))
            .header("Authorization", self.auth_header())
            .send_json(body)
            .map_err(|e| trf!("{path} : {e}", "{path}: {e}"))?;
        Self::check(&mut resp, path)?;
        resp.body_mut()
            .read_json()
            .map_err(|e| trf!("{path} : réponse illisible ({e})", "{path}: unreadable answer ({e})"))
    }

    /// POST with no response expected.
    fn post(&self, path: &str, body: Option<&serde_json::Value>) -> Result<()> {
        let req = self.0.agent.post(self.url(path)).header("Authorization", self.auth_header());
        let mut resp = match body {
            Some(b) => req.send_json(b),
            None => req.send_empty(),
        }
        .map_err(|e| trf!("{path} : {e}", "{path}: {e}"))?;
        Self::check(&mut resp, path)
    }

    /// DELETE with no response expected; `what` names it in an error.
    fn delete(&self, path: &str, what: &str) -> Result<()> {
        let req = self.0.agent.delete(self.url(path)).header("Authorization", self.auth_header());
        let mut resp = req.call().map_err(|e| e.to_string())?;
        Self::check(&mut resp, what)
    }

    /// Raw bytes (images).
    pub fn get_bytes(&self, url: &str) -> Result<Vec<u8>> {
        let mut req = self.0.agent.get(url);
        // the token only goes to its own server (avatars come from other accounts' too)
        if url.strip_prefix(&self.0.session.server).is_some_and(|rest| rest.starts_with('/')) {
            req = req.header("Authorization", self.auth_header());
        }
        let mut resp = req.call().map_err(|e| e.to_string())?;
        Self::check(&mut resp, "image")?;
        resp.body_mut().with_config().limit(20 << 20).read_to_vec().map_err(|e| e.to_string())
    }

    // ------------------------------------------------------------ sign-in

    pub fn public_info(&self) -> Result<PublicInfo> {
        self.get_json("/System/Info/Public", &[])
    }

    pub fn quick_connect_enabled(&self) -> bool {
        self.get_json::<bool>("/QuickConnect/Enabled", &[]).unwrap_or(false)
    }

    /// Starts Quick Connect: the code is to be approved in Jellyfin
    /// (Settings → Quick Connect) from a device that is already signed in.
    pub fn quick_connect_start(&self) -> Result<QuickConnect> {
        self.post_json("/QuickConnect/Initiate", &json!({}))
    }

    /// `true` once the code has been approved.
    pub fn quick_connect_check(&self, secret: &str) -> Result<bool> {
        Ok(self.get_json::<QuickConnect>("/QuickConnect/Connect", &[("secret", secret)])?.authenticated)
    }

    pub fn quick_connect_finish(&self, secret: &str) -> Result<AuthResult> {
        self.post_json("/Users/AuthenticateWithQuickConnect", &json!({ "Secret": secret }))
    }

    pub fn login_password(&self, user: &str, password: &str) -> Result<AuthResult> {
        self.post_json("/Users/AuthenticateByName", &json!({ "Username": user, "Pw": password }))
    }

    /// Server-side logout (the token is no longer valid).
    pub fn logout(&self) {
        let _ = self.post("/Sessions/Logout", None);
    }

    // ------------------------------------------------------------ catalogue

    fn known(&self) -> MutexGuard<'_, Known> {
        lock(&self.0.known)
    }

    /// Titles were added, removed or modified on the server: what was kept is asked for again.
    pub fn forget_catalogue(&self) {
        let mut known = self.known();
        *known = Known { generation: known.generation + 1, ..Default::default() };
    }

    /// Keeps something learnt since `generation`, unless the library changed meanwhile.
    fn learn(&self, generation: u64, change: impl FnOnce(&mut Known)) {
        let mut known = self.known();
        if known.generation == generation {
            change(&mut known);
        }
    }

    fn user(&self) -> &str {
        &self.0.session.user_id
    }

    /// The user's libraries (Films, Series…).
    pub fn views(&self) -> Result<Vec<Item>> {
        Ok(self.get_json::<ItemsResult>("/UserViews", &[("userId", self.user())])?.items)
    }

    /// Currently being watched ("Resume").
    pub fn resume(&self, limit: u32) -> Result<Vec<Item>> {
        let limit = limit.to_string();
        let q = [("userId", self.user()), ("limit", &limit), ("fields", RESUME_FIELDS), ("mediaTypes", "Video")];
        Ok(self.get_json::<ItemsResult>("/UserItems/Resume", &q)?.items)
    }

    /// Next episodes of the series in progress ("Next up").
    pub fn next_up(&self, limit: u32) -> Result<Vec<Item>> {
        let limit = limit.to_string();
        let q = [("userId", self.user()), ("limit", &limit), ("fields", RESUME_FIELDS), ("enableResumable", "false")];
        Ok(self.get_json::<ItemsResult>("/Shows/NextUp", &q)?.items)
    }

    /// Latest additions to a library.
    pub fn latest(&self, library_id: &str, limit: u32) -> Result<Vec<Item>> {
        let limit = limit.to_string();
        let q = [("userId", self.user()), ("parentId", library_id), ("limit", &limit), ("fields", LIST_FIELDS)];
        self.get_json("/Items/Latest", &q)
    }

    /// The user's favorite films and series, by name.
    pub fn favorites(&self, limit: u32) -> Result<Vec<Item>> {
        let limit = limit.to_string();
        let q = [
            ("userId", self.user()),
            ("isFavorite", "true"),
            ("includeItemTypes", "Movie,Series"),
            ("recursive", "true"),
            ("sortBy", "SortName"),
            ("sortOrder", "Ascending"),
            ("limit", &limit),
            ("fields", LIST_FIELDS),
        ];
        Ok(self.get_json::<ItemsResult>("/Items", &q)?.items)
    }

    /// The titles of a playlist, whole: the server gives them in one go. Kept for the next
    /// pages; asked for again by the first one (`start` 0).
    fn playlist(&self, id: &str, start: u32) -> Result<Arc<Vec<Item>>> {
        let generation = {
            let known = self.known();
            match &known.playlist {
                Some((kept, all)) if start > 0 && kept == id => return Ok(all.clone()),
                _ => known.generation,
            }
        };
        let q = [("userId", self.user()), ("fields", LIST_FIELDS)];
        let mut all = self.get_json::<ItemsResult>(&format!("/Playlists/{id}/Items"), &q)?.items;
        without_duplicates(&mut all);
        let all = Arc::new(all);
        self.learn(generation, |known| known.playlist = Some((id.to_string(), all.clone())));
        Ok(all)
    }

    /// The playlist on display is asked for again at its next page (watched marks changed).
    pub fn forget_playlist(&self) {
        self.known().playlist = None;
    }

    /// Contents of a library, with the sort and the filters of `query`. A playlist keeps its
    /// own order, without sort nor filters.
    pub fn library(&self, library: &Item, query: &LibraryQuery, start: u32, limit: u32) -> Result<ItemsResult> {
        self.library_until(library, query, start, limit, &AtomicBool::new(false))
    }

    /// `library`, given up as soon as `stop` is set.
    pub fn library_until(
        &self,
        library: &Item,
        query: &LibraryQuery,
        start: u32,
        limit: u32,
        stop: &AtomicBool,
    ) -> Result<ItemsResult> {
        if library.kind == "Playlist" {
            return Ok(page_of(&self.playlist(&library.id, start)?, start, limit));
        }
        let (sort_by, natural_ascending) = match query.sort {
            Sort::Name => ("SortName", true),
            Sort::DateAdded => ("DateCreated,SortName", false),
            Sort::Year => ("ProductionYear,PremiereDate,SortName", false),
            Sort::Rating => ("CommunityRating,SortName", false),
            Sort::Runtime => ("Runtime,SortName", false),
            // (HDR titles come in batches: shuffled once they are all there)
            Sort::Random if query.only_hdr => ("SortName", true),
            Sort::Random => ("Random", true),
        };
        let ascending = natural_ascending != query.reversed;
        let mut q = vec![
            ("userId", self.user()),
            ("parentId", library.id.as_str()),
            ("includeItemTypes", library_types(library)),
            // a collection links to its titles: they are its children, not its descendants
            ("recursive", if library.kind == "BoxSet" { "false" } else { "true" }),
            ("sortBy", sort_by),
            ("sortOrder", if ascending { "Ascending" } else { "Descending" }),
        ];
        if query.unplayed_only {
            q.push(("isPlayed", "false"));
        }
        if query.favorites_only {
            q.push(("isFavorite", "true"));
        }
        if query.only_4k {
            q.push(("is4K", "true"));
        }
        let min_rating = query.min_rating.map(|r| r.to_string());
        if let Some(rating) = &min_rating {
            q.push(("minCommunityRating", rating));
        }
        let years = query.years().iter().map(i32::to_string).collect::<Vec<_>>().join(",");
        if !years.is_empty() {
            q.push(("years", &years));
        }
        // Any of the genres (Jellyfin reads "|" as "or"), any of their tags for those rebuilt
        // from tags. (With both kinds, the server wants one of the genres and one of the tags.)
        let (mut genres, mut tags) = (Vec::new(), Vec::new());
        for g in &query.genres {
            match tag_genre(g).filter(|_| library_types(library) == "Series") {
                Some(t) => tags.extend_from_slice(t),
                None => genres.push(g.as_str()),
            }
        }
        let (genres, tags) = (genres.join("|"), tags.join("|"));
        if !genres.is_empty() {
            q.push(("genres", &genres));
        }
        if !tags.is_empty() {
            q.push(("tags", &tags));
        }
        if query.only_hdr {
            let mut found = self.hdr_titles(&library.id, &q, stop)?;
            if query.sort == Sort::Random {
                use std::hash::BuildHasher;
                let seed = std::collections::hash_map::RandomState::new();
                found.sort_by_cached_key(|i| seed.hash_one(&i.id));
            }
            return Ok(page_of(&found, start, limit));
        }
        let (start, limit) = (start.to_string(), limit.to_string());
        q.extend([
            ("enableTotalRecordCount", "true"),
            ("fields", LIST_FIELDS),
            ("startIndex", start.as_str()),
            ("limit", limit.as_str()),
        ]);
        self.get_json("/Items", &q)
    }

    /// All the titles of the `/Items` request `query`, in order. The first batch tells how
    /// many there are, the others are then asked for a few at a time.
    fn all_titles(
        &self,
        query: &[(&str, &str)],
        fields: &str,
        batch: u32,
        max_bytes: u64,
        stop: &AtomicBool,
        sort_out: impl Fn(Vec<Item>) -> Vec<Item> + Sync,
    ) -> Result<Vec<Item>> {
        let limit = batch.to_string();
        let ask = |start: u32| -> Result<ItemsResult> {
            if stop.load(Ordering::Relaxed) {
                return Err(given_up());
            }
            let first = if start == 0 { "true" } else { "false" };
            let start = start.to_string();
            let mut q = query.to_vec();
            q.extend([
                ("enableTotalRecordCount", first),
                ("fields", fields),
                ("startIndex", start.as_str()),
                ("limit", limit.as_str()),
            ]);
            self.get_json_up_to(max_bytes, "/Items", &q)
        };
        let ItemsResult { items, total_record_count } = ask(0)?;
        // (a server may give fewer titles at once than asked)
        let starts: Vec<u32> = match items.len() {
            0 => Vec::new(),
            step => (step as u32..total_record_count).step_by(step).collect(),
        };
        let mut all = sort_out(items);
        for page in parallel(BATCH_THREADS, &starts, stop, |start| ask(*start).map(|r| sort_out(r.items))) {
            all.extend(page.ok_or_else(given_up)??);
        }
        // (a title added meanwhile shifts the next ones)
        without_duplicates(&mut all);
        Ok(all)
    }

    /// The HDR titles among all those of the `/Items` request `query`. That request has no HDR
    /// filter (checked in Jellyfin 10.10: `isHd` and `is4K` only, an unknown parameter is
    /// ignored): the files of every title are looked at here, batch by batch. Once this is
    /// known, a mere list is asked for, as long as it holds no title never seen.
    fn hdr_titles(&self, library: &str, query: &[(&str, &str)], stop: &AtomicBool) -> Result<Vec<Item>> {
        let (generation, known) = {
            let known = self.known();
            (known.generation, known.hdr.get(library).cloned())
        };
        if let Some(known) = &known {
            let mut all = self.all_titles(query, LIST_FIELDS, LIST_BATCH, 10 << 20, stop, |items| items)?;
            if all.iter().all(|i| known.contains_key(&i.id)) {
                all.retain(|i| known[&i.id]);
                return Ok(all);
            }
        }
        let seen = Mutex::new(known.map(Arc::unwrap_or_clone).unwrap_or_default());
        let found = self.all_titles(query, HDR_FIELDS, HDR_BATCH, 64 << 20, stop, |items| {
            lock(&seen).extend(items.iter().map(|i| (i.id.clone(), i.is_hdr())));
            // (as light as in any list once sorted out)
            items.into_iter().filter(Item::is_hdr).map(|i| Item { media_sources: Vec::new(), ..i }).collect()
        })?;
        let seen = Arc::new(seen.into_inner().unwrap_or_else(|e| e.into_inner()));
        self.learn(generation, |known| {
            known.hdr.insert(library.to_string(), seen);
        });
        Ok(found)
    }

    /// The titles `ids`, as a library lists them.
    pub fn items(&self, ids: &[String]) -> Result<Vec<Item>> {
        let ids = ids.join(",");
        let q = [("userId", self.user()), ("ids", &ids), ("fields", LIST_FIELDS)];
        Ok(self.get_json::<ItemsResult>("/Items", &q)?.items)
    }

    /// Number of titles in a library (films or series).
    pub fn library_count(&self, library: &Item) -> Result<u32> {
        let q = [
            ("userId", self.user()),
            ("parentId", library.id.as_str()),
            ("includeItemTypes", library_types(library)),
            ("recursive", "true"),
            ("limit", "0"),
            ("enableTotalRecordCount", "true"),
        ];
        Ok(self.get_json::<ItemsResult>("/Items", &q)?.total_record_count)
    }

    /// Genres and years present in a library (filters offered). For series, adds the genres
    /// rebuilt from tags (see [`TAG_GENRES`]) that at least one series carries.
    pub fn library_filters(&self, library: &Item) -> Result<QueryFilters> {
        if library.kind == "Playlist" {
            return Ok(QueryFilters::default()); // (no filters on a playlist)
        }
        let types = library_types(library);
        let q = [("userId", self.user()), ("parentId", library.id.as_str()), ("includeItemTypes", types)];
        let QueryFilters { mut genres, tags, years } = self.get_json("/Items/Filters", &q)?;
        if types == "Series" {
            for (name, wanted) in TAG_GENRES {
                let present = tags.iter().any(|t| wanted.iter().any(|w| t.eq_ignore_ascii_case(w)));
                if present && !genres.iter().any(|g| name.is(g)) {
                    genres.push(name.fr.to_string());
                }
            }
            // alphabetical, accents ignored ("École" between "Drame" and "Fantasy")
            genres.sort_by_key(|g| genre_label(g).to_lowercase().replace(['é', 'è', 'ê'], "e"));
        }
        Ok(QueryFilters { genres, tags, years })
    }

    /// Collections (sagas) the film `item_id` belongs to. Jellyfin has no request for that,
    /// and a collection is not an ancestor of its films (it only links to them): the
    /// contents of each collection are looked through, once for all the films.
    /// `stop`: gives up as soon as it is set; the next search goes on from there.
    pub fn collections_of(&self, item_id: &str, stop: &AtomicBool) -> Result<Vec<Item>> {
        let generation = {
            let known = self.known();
            if let Some(index) = &known.collections {
                return Ok(index.get(item_id).cloned().unwrap_or_default());
            }
            known.generation
        };
        let q = [
            ("userId", self.user()),
            ("includeItemTypes", "BoxSet"),
            ("recursive", "true"),
            ("sortBy", "SortName"),
            ("fields", LIST_FIELDS),
        ];
        let all = self.get_json::<ItemsResult>("/Items", &q)?.items;
        let mut contents = self.known().contents.clone();
        let missing: Vec<&Item> = all.iter().filter(|c| !contents.contains_key(&c.id)).collect();
        let asked = parallel(COLLECTION_THREADS, &missing, stop, |collection| {
            let q = [
                ("userId", self.user()),
                ("parentId", collection.id.as_str()),
                ("enableImages", "false"),
                ("enableUserData", "false"),
                ("enableTotalRecordCount", "false"),
            ];
            let items = self.get_json::<ItemsResult>("/Items", &q).ok()?.items;
            let ids: Vec<String> = items.into_iter().map(|i| i.id).collect();
            self.learn(generation, |known| {
                known.contents.insert(collection.id.clone(), ids.clone());
            });
            Some(ids)
        });
        if stop.load(Ordering::Relaxed) {
            return Err(given_up());
        }
        let mut whole = true;
        for (collection, ids) in missing.iter().zip(asked) {
            match ids.flatten() {
                Some(ids) => drop(contents.insert(collection.id.clone(), ids)),
                // (asked for again next time)
                None => whole = false,
            }
        }
        let index = index_collections(&all, &contents);
        let found = index.get(item_id).cloned().unwrap_or_default();
        if whole {
            self.learn(generation, |known| {
                known.collections = Some(Arc::new(index));
                known.contents.clear();
            });
        }
        Ok(found)
    }

    /// Is the item in an anime library (name containing "anim")?
    pub fn in_anime_library(&self, item_id: &str) -> bool {
        self.get_json::<Vec<Item>>(&format!("/Items/{item_id}/Ancestors"), &[("userId", self.user())])
            .map(|a| a.iter().any(|i| i.name.to_lowercase().contains("anim")))
            .unwrap_or(false)
    }

    /// Episode that follows `episode` in the series (next season included).
    pub fn next_episode(&self, episode: &Item) -> Result<Option<Item>> {
        let Some(series) = episode.series_id.as_deref() else { return Ok(None) };
        let q = [("userId", self.user()), ("adjacentTo", episode.id.as_str()), ("fields", LIST_FIELDS)];
        let items = self.get_json::<ItemsResult>(&format!("/Shows/{series}/Episodes"), &q)?.items;
        let pos = items.iter().position(|i| i.id == episode.id);
        Ok(pos.and_then(|p| items.into_iter().nth(p + 1)))
    }

    /// Next episode to watch in a series ("Resume S01E06").
    pub fn series_next_up(&self, series_id: &str) -> Result<Option<Item>> {
        let q = [("userId", self.user()), ("seriesId", series_id), ("limit", "1"), ("fields", LIST_FIELDS)];
        Ok(self.get_json::<ItemsResult>("/Shows/NextUp", &q)?.items.into_iter().next())
    }

    /// Intro, credits, recap… detected by the server, sorted by start.
    pub fn media_segments(&self, item_id: &str) -> Result<Vec<MediaSegment>> {
        let q = [("includeSegmentTypes", "Intro"), ("includeSegmentTypes", "Outro"), ("includeSegmentTypes", "Recap")];
        let mut v = self.get_json::<MediaSegments>(&format!("/MediaSegments/{item_id}"), &q)?.items;
        v.sort_by_key(|s| s.start_ticks);
        Ok(v)
    }

    /// Preview sheet no. `index` (JPEG).
    pub fn trickplay_sheet(&self, item_id: &str, source_id: &str, width: u32, index: u32) -> Result<Vec<u8>> {
        self.get_bytes(&self.url(&format!("/Videos/{item_id}/Trickplay/{width}/{index}.jpg?mediaSourceId={source_id}")))
    }

    /// Full record of an item (with its files and tracks).
    pub fn item(&self, id: &str) -> Result<Item> {
        self.get_json(&format!("/Items/{id}"), &[("userId", self.user()), ("fields", DETAIL_FIELDS)])
    }

    /// The files of a title, with little more (see `warm_up`).
    pub fn files(&self, id: &str) -> Result<Option<Item>> {
        let q = [
            ("userId", self.user()),
            ("ids", id),
            ("fields", "MediaSources"),
            ("enableImages", "false"),
            ("enableUserData", "false"),
            ("enableTotalRecordCount", "false"),
        ];
        Ok(self.get_json::<ItemsResult>("/Items", &q)?.items.into_iter().next())
    }

    pub fn seasons(&self, series_id: &str) -> Result<Vec<Item>> {
        let q = [("userId", self.user()), ("fields", LIST_FIELDS)];
        Ok(self.get_json::<ItemsResult>(&format!("/Shows/{series_id}/Seasons"), &q)?.items)
    }

    pub fn episodes(&self, series_id: &str, season_id: &str) -> Result<Vec<Item>> {
        let q = [("userId", self.user()), ("seasonId", season_id), ("fields", EPISODE_FIELDS)];
        Ok(self.get_json::<ItemsResult>(&format!("/Shows/{series_id}/Episodes"), &q)?.items)
    }

    /// Search for films, series and episodes.
    pub fn search(&self, term: &str, limit: u32) -> Result<Vec<Item>> {
        let limit = limit.to_string();
        let q = [
            ("userId", self.user()),
            ("searchTerm", term),
            ("includeItemTypes", "Movie,Series,Episode"),
            ("recursive", "true"),
            ("limit", &limit),
            ("fields", LIST_FIELDS),
        ];
        Ok(self.get_json::<ItemsResult>("/Items", &q)?.items)
    }

    /// Search for actors, directors… by name.
    pub fn search_people(&self, term: &str, limit: u32) -> Result<Vec<Person>> {
        let limit = limit.to_string();
        let q = [("searchTerm", term), ("limit", &limit), ("userId", self.user())];
        let items = self.get_json::<ItemsResult>("/Persons", &q)?.items;
        Ok(items.into_iter().map(Person::from_item).collect())
    }

    /// Titles close to `item_id`.
    pub fn similar(&self, item_id: &str, limit: u32) -> Result<Vec<Item>> {
        let limit = limit.to_string();
        let q = [("userId", self.user()), ("limit", &limit), ("fields", LIST_FIELDS)];
        Ok(self.get_json::<ItemsResult>(&format!("/Items/{item_id}/Similar"), &q)?.items)
    }

    /// Films and series of the catalogue a person took part in, newest first.
    pub fn person_items(&self, person_id: &str) -> Result<Vec<Item>> {
        let q = [
            ("userId", self.user()),
            ("personIds", person_id),
            ("includeItemTypes", "Movie,Series"),
            ("recursive", "true"),
            ("sortBy", "ProductionYear,SortName"),
            ("sortOrder", "Descending"),
            ("fields", LIST_FIELDS),
        ];
        Ok(self.get_json::<ItemsResult>("/Items", &q)?.items)
    }

    pub fn set_played(&self, item_id: &str, played: bool) -> Result<()> {
        let path = format!("/UserPlayedItems/{item_id}?userId={}", self.user());
        if played { self.post(&path, None) } else { self.delete(&path, tr("non vu", "unwatched")) }
    }

    /// Adds an item to the user's favorites, or removes it.
    pub fn set_favorite(&self, item_id: &str, favorite: bool) -> Result<()> {
        let path = format!("/UserFavoriteItems/{item_id}?userId={}", self.user());
        if favorite { self.post(&path, None) } else { self.delete(&path, tr("favori", "favorite")) }
    }

    /// The signed-in user, as the server knows it now.
    pub fn current_user(&self) -> Result<models::User> {
        self.get_json(&format!("/Users/{}", self.user()), &[])
    }

    // ------------------------------------------------------------ images

    /// URL of an image (`kind`: "Primary", "Backdrop", "Thumb"…), in JPEG format,
    /// scaled down to `max_width` pixels wide.
    pub fn image_url(&self, item_id: &str, kind: &str, tag: Option<&str>, max_width: u32) -> String {
        let mut u = self.url(&format!("/Items/{item_id}/Images/{kind}?maxWidth={max_width}&quality=90&format=Jpg"));
        if let Some(t) = tag {
            u.push_str(&format!("&tag={t}"));
        }
        u
    }

    /// URL of an item's logo (stylised title), as PNG: it is transparent.
    pub fn logo_url(&self, item_id: &str, tag: &str, max_width: u32) -> String {
        self.url(&format!("/Items/{item_id}/Images/Logo?maxWidth={max_width}&format=Png&tag={tag}"))
    }

    // ------------------------------------------------------------ playback

    /// URL of the direct stream (original file, no transcoding): played by mpv.
    /// The token is in the URL: mpv does not forward our headers.
    pub fn stream_url(&self, item_id: &str, media_source_id: &str, play_session_id: &str) -> String {
        let s = &self.0.session;
        self.url(&format!(
            "/Videos/{item_id}/stream?static=true&mediaSourceId={media_source_id}&playSessionId={play_session_id}\
             &deviceId={}&api_key={}",
            s.device_id, s.token
        ))
    }

    /// Makes the server read, ahead of time, the areas of the file mpv will need to
    /// start: the beginning (header), the end (MKV index) and the resume position.
    /// The first read of a file on the server's disk takes 5 to 6 s (measured);
    /// once these areas have been read, mpv starts in 0.1 to 0.4 s. The areas are
    /// requested at the same time. Blocking: call in the background.
    /// `source`: version to read (see `Item::source`); `stop`: gives up as soon as it is set.
    pub fn warm_up(&self, item: &Item, source: Option<&str>, at: f64, stop: &AtomicBool) {
        let Some(src) = item.source(source) else { return };
        let Some(size) = src.size.filter(|s| *s > 0) else { return };
        let zones = warm_zones(size, item.runtime_secs().unwrap_or(0.), at);
        let url = self.url(&format!("/Videos/{}/stream?static=true&mediaSourceId={}", item.id, src.id));
        let auth = self.auth_header();
        std::thread::scope(|s| {
            for (a, b) in zones {
                let (url, auth) = (&url, &auth);
                s.spawn(move || {
                    let stopped = || stop.load(Ordering::Relaxed);
                    if stopped() {
                        return;
                    }
                    let req =
                        self.0.agent.get(url).header("Authorization", auth).header("Range", format!("bytes={a}-{b}"));
                    if let Ok(mut resp) = req.call() {
                        // (a server that ignores the range sends the whole file)
                        let reader = resp.body_mut().with_config().limit(u64::MAX).reader();
                        let mut reader = std::io::Read::take(reader, b - a + 1);
                        let mut buf = vec![0; 256 << 10];
                        while !stopped() && std::io::Read::read(&mut reader, &mut buf).is_ok_and(|n| n > 0) {}
                    }
                });
            }
        });
    }

    /// Downloads the original file of a version into `out` (empty) and returns its size. Goes on
    /// where it was after a cut. `progress` is told the bytes received and the total, `stop`
    /// gives up. Blocking, for as long as it takes.
    pub fn download(
        &self,
        item_id: &str,
        source_id: &str,
        out: &mut std::fs::File,
        progress: &dyn Fn(u64, Option<u64>),
        stop: &AtomicBool,
    ) -> Result<u64> {
        let url = self.url(&format!("/Videos/{item_id}/stream?static=true&mediaSourceId={source_id}"));
        let (mut done, mut total, mut failures) = (0, None, 0);
        loop {
            let before = done;
            match self.download_from(&url, out, &mut done, &mut total, progress, stop) {
                Ok(()) => return Ok(done),
                Err(Interrupted::Fatal(e)) => return Err(e),
                Err(Interrupted::Cut(e)) => {
                    failures = if done > before { 0 } else { failures + 1 };
                    if failures >= DOWNLOAD_ATTEMPTS {
                        return Err(e);
                    }
                    let until = std::time::Instant::now() + Duration::from_millis(100 << failures);
                    while std::time::Instant::now() < until && !stop.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            }
        }
    }

    /// One request of `download`, from the byte `done` on. `Ok` once the file is complete.
    fn download_from(
        &self,
        url: &str,
        out: &mut std::fs::File,
        done: &mut u64,
        total: &mut Option<u64>,
        progress: &dyn Fn(u64, Option<u64>),
        stop: &AtomicBool,
    ) -> std::result::Result<(), Interrupted> {
        use std::io::{Read, Seek, Write};
        let stopped = || match stop.load(Ordering::Relaxed) {
            true => Err(Interrupted::Fatal(tr("téléchargement annulé", "download canceled").into())),
            false => Ok(()),
        };
        let disk = |e: std::io::Error| Interrupted::Fatal(trf!("écriture impossible : {e}", "could not write: {e}"));
        stopped()?;
        let mut req = self
            .0
            .agent
            .get(url)
            .header("Authorization", self.auth_header())
            .header("Accept-Encoding", "identity")
            .config()
            .timeout_global(None)
            .timeout_per_read(Some(DOWNLOAD_READ))
            .build();
        if *done > 0 {
            req = req.header("Range", format!("bytes={done}-"));
        }
        let mut resp = req.call().map_err(|e| Interrupted::Cut(e.to_string()))?;
        let code = resp.status().as_u16();
        Self::check(&mut resp, tr("téléchargement", "download")).map_err(|e| match code {
            400..500 => Interrupted::Fatal(e),
            _ => Interrupted::Cut(e),
        })?;
        let header = |name: &str| resp.headers().get(name).and_then(|v| v.to_str().ok());
        let size = if code == 206 {
            let range = header("Content-Range").and_then(content_range).filter(|(start, _)| *start == *done);
            Some(
                range
                    .ok_or_else(|| {
                        Interrupted::Fatal(
                            tr("réponse inattendue du serveur", "unexpected answer from the server").into(),
                        )
                    })?
                    .1,
            )
        } else {
            // the whole file (also from a server that ignores the range): from the start
            *done = 0;
            out.set_len(0).and_then(|_| out.rewind()).map_err(disk)?;
            header("Content-Length").and_then(|v| v.parse().ok())
        };
        if total.is_some() && size.is_some() && *total != size {
            return Err(Interrupted::Fatal(
                tr("le fichier a changé sur le serveur", "the file has changed on the server").into(),
            ));
        }
        *total = size.or(*total);
        progress(*done, *total);
        let mut reader = resp.body_mut().with_config().limit(u64::MAX).reader();
        let mut buf = vec![0; 256 << 10];
        let mut heard = std::time::Instant::now();
        loop {
            stopped()?;
            let n = match reader.read(&mut buf) {
                Ok(n) => n,
                Err(e) if is_read_timeout(&e) && heard.elapsed() < DOWNLOAD_IDLE => continue,
                Err(e) => return Err(Interrupted::Cut(e.to_string())),
            };
            heard = std::time::Instant::now();
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n]).map_err(disk)?;
            *done += n as u64;
            progress(*done, *total);
        }
        match *total {
            Some(t) if *done < t => {
                Err(Interrupted::Cut(tr("connexion au serveur interrompue", "connection to the server lost").into()))
            }
            Some(t) if *done > t => {
                Err(Interrupted::Fatal(tr("réponse inattendue du serveur", "unexpected answer from the server").into()))
            }
            _ => Ok(()),
        }
    }

    /// Server path of an external subtitle, as a file of the format `format`.
    pub fn subtitle_path(item_id: &str, source_id: &str, index: i32, format: &str) -> String {
        format!("/Videos/{item_id}/{source_id}/Subtitles/{index}/0/Stream.{format}")
    }

    /// The external subtitle `index`, as a file of the format `format`.
    pub fn subtitle(&self, item_id: &str, source_id: &str, index: i32, format: &str) -> Result<Vec<u8>> {
        self.get_bytes(&self.url(&Self::subtitle_path(item_id, source_id, index, format)))
    }

    /// Full URL (for mpv) of a server path, with the token if it is not already there.
    pub fn absolute_url(&self, path: &str) -> String {
        let lower = path.to_ascii_lowercase();
        if lower.contains("apikey=") || lower.contains("api_key=") {
            return self.url(path);
        }
        let sep = if path.contains('?') { '&' } else { '?' };
        format!("{}{sep}api_key={}", self.url(path), self.0.session.token)
    }

    /// Asks the server for a transcoded stream (HLS, H.264, SDR) limited to `quality`, starting
    /// at `start` seconds. Text subtitles are delivered as separate files; the subtitle `burn`
    /// (an image subtitle) is drawn into the picture by the server. An HDR film
    /// is converted to SDR by the server ("tone mapping", to be enabled in Jellyfin); the
    /// original quality, however, keeps HDR (converted by mpv at display time).
    pub fn transcode_info(
        &self,
        item_id: &str,
        media_source_id: &str,
        quality: Quality,
        start: f64,
        audio: Option<i32>,
        burn: Option<i32>,
    ) -> Result<(MediaSource, String)> {
        let body = transcode_body(self.user(), media_source_id, quality, start, audio, burn);
        let path = format!("/Items/{item_id}/PlaybackInfo?userId={}", self.user());
        let info: PlaybackInfo = self.post_json(&path, &body)?;
        let source = info.media_sources.into_iter().next().ok_or(tr("aucune source", "no source"))?;
        if source.transcoding_url.is_none() {
            return Err(
                tr("le serveur refuse de transcoder ce fichier", "the server refuses to transcode this file").into()
            );
        }
        Ok((source, info.play_session_id.unwrap_or_default()))
    }

    /// Stops the transcoding in progress on the server (frees the server's CPU).
    pub fn stop_transcoding(&self, play_session_id: &str) {
        let path =
            format!("/Videos/ActiveEncodings?deviceId={}&playSessionId={play_session_id}", self.0.session.device_id);
        let _ = self.0.agent.delete(self.url(&path)).header("Authorization", self.auth_header()).call();
    }

    pub fn report_start(&self, r: &PlaybackReport) -> Result<()> {
        self.post("/Sessions/Playing", Some(&serde_json::to_value(r).unwrap()))
    }
    pub fn report_progress(&self, r: &PlaybackReport) -> Result<()> {
        self.post("/Sessions/Playing/Progress", Some(&serde_json::to_value(r).unwrap()))
    }
    pub fn report_stopped(&self, r: &PlaybackReport) -> Result<()> {
        self.post("/Sessions/Playing/Stopped", Some(&serde_json::to_value(r).unwrap()))
    }

    /// Tells the server this session can be driven from another client ("Lire sur…").
    pub fn report_capabilities(&self) -> Result<()> {
        self.post("/Sessions/Capabilities/Full", Some(&capabilities_body()))
    }

    // ------------------------------------------------------------ SyncPlay

    /// Groups open on the server.
    pub fn sync_play_groups(&self) -> Result<Vec<SyncPlayGroup>> {
        self.get_json("/SyncPlay/List", &[])
    }

    /// Sends a request about the group this session is in (or is to join, create).
    pub fn sync_play(&self, request: &syncplay::Request) -> Result<()> {
        self.post(request.path(), request.body().as_ref())
    }

    /// The server's clock (see `syncplay::clock_sample`).
    pub fn utc_time(&self) -> Result<UtcTime> {
        self.get_json("/GetUtcTime", &[])
    }

    pub fn new_play_session_id() -> String {
        random_id()
    }
}

/// Body of `Client::report_capabilities`.
fn capabilities_body() -> serde_json::Value {
    json!({
        "PlayableMediaTypes": ["Video"],
        "SupportedCommands": ["PlayState", "Play", "PlayNext", "SendString"],
        "SupportsMediaControl": true,
        "SupportsPersistentIdentifier": true,
    })
}

/// Body of the `PlaybackInfo` request for a transcoded stream (see `Client::transcode_info`).
fn transcode_body(
    user: &str,
    media_source_id: &str,
    quality: Quality,
    start: f64,
    audio: Option<i32>,
    burn: Option<i32>,
) -> serde_json::Value {
    let subtitle_profiles: Vec<_> =
        ["srt", "subrip", "ass", "ssa", "vtt"].iter().map(|f| json!({ "Format": f, "Method": "External" })).collect();
    let height = quality.height.to_string();
    let width = quality.width.to_string();
    let mut body = json!({
        "UserId": user,
        "MediaSourceId": media_source_id,
        "MaxStreamingBitrate": quality.bitrate,
        "StartTimeTicks": (start * TICKS_PER_SEC) as i64,
        "EnableDirectPlay": false,
        "EnableDirectStream": false,
        "EnableTranscoding": true,
        "AllowVideoStreamCopy": false,
        "AllowAudioStreamCopy": true,
        "DeviceProfile": {
            "MaxStreamingBitrate": quality.bitrate,
            "DirectPlayProfiles": [],
            "TranscodingProfiles": [{
                "Container": "ts", "Type": "Video", "VideoCodec": "h264", "AudioCodec": "aac,mp3,ac3,eac3",
                "Protocol": "hls", "Context": "Streaming", "MaxAudioChannels": "6",
                "BreakOnNonKeyFrames": true, "MinSegments": 1
            }],
            "CodecProfiles": [{
                "Type": "Video", "Codec": "h264",
                "Conditions": [
                    { "Condition": "LessThanEqual", "Property": "Height", "Value": height, "IsRequired": false },
                    { "Condition": "LessThanEqual", "Property": "Width", "Value": width, "IsRequired": false },
                    // transcoded stream always in SDR: the server converts HDR (tone mapping)
                    { "Condition": "EqualsAny", "Property": "VideoRangeType", "Value": "SDR", "IsRequired": false }
                ]
            }],
            "SubtitleProfiles": subtitle_profiles,
        },
    });
    if let Some(a) = audio {
        body["AudioStreamIndex"] = json!(a);
    }
    // no profile accepts image subtitles: the server has to burn this one in
    if let Some(b) = burn {
        body["SubtitleStreamIndex"] = json!(b);
    }
    body
}

// ------------------------------------------------------------ quality preference

fn quality_file() -> Option<std::path::PathBuf> {
    Some(crate::paths::state_dir()?.join("jellyfin-quality.txt"))
}

/// Quality chosen last time (`None`: original).
pub fn load_quality() -> Option<Quality> {
    let text = std::fs::read_to_string(quality_file()?).ok()?;
    let (size, bitrate) = text.trim().split_once('@')?;
    let (w, h) = size.split_once('x')?;
    Some(Quality { width: w.parse().ok()?, height: h.parse().ok()?, bitrate: bitrate.parse().ok()? })
}

pub fn save_quality(q: Option<Quality>) {
    let Some(f) = quality_file() else { return };
    let _ = std::fs::create_dir_all(f.parent().unwrap());
    let text = q.map(|q| format!("{}x{}@{}", q.width, q.height, q.bitrate)).unwrap_or_default();
    let _ = std::fs::write(f, text);
}

/// Jellyfin identification header (client, device, token) of `s`.
pub(crate) fn authorization(s: &Session) -> String {
    let device = device_name();
    let mut h = format!(
        r#"MediaBrowser Client="{CLIENT_NAME}", Device="{device}", DeviceId="{}", Version="{CLIENT_VERSION}""#,
        s.device_id
    );
    if !s.token.is_empty() {
        h.push_str(&format!(r#", Token="{}""#, s.token));
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    static GO_ON: AtomicBool = AtomicBool::new(false);

    /// First line of the request `call` sends ("GET /path HTTP/1.1"), which a pretend
    /// server answers with `body`.
    fn request_line<R>(body: &'static str, call: impl FnOnce(&Client) -> Result<R>) -> (String, R) {
        use std::io::{BufRead, BufReader, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let session = Session {
            server: format!("http://{}", server.local_addr().unwrap()),
            user_id: "user1".into(),
            ..Default::default()
        };
        let answered = std::thread::spawn(move || {
            let mut stream = server.accept().unwrap().0;
            let mut lines = BufReader::new(stream.try_clone().unwrap()).lines().map(|l| l.unwrap());
            let first = lines.next().unwrap();
            lines.find(|l| l.is_empty()); // (end of the headers)
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                .unwrap();
            first
        });
        let r = call(&Client::new(session)).unwrap();
        (answered.join().unwrap(), r)
    }

    #[test]
    fn favorites_are_set_and_removed() {
        let (line, _) = request_line("{}", |c| c.set_favorite("i", true));
        assert_eq!(line, "POST /UserFavoriteItems/i?userId=user1 HTTP/1.1");
        let (line, _) = request_line("{}", |c| c.set_favorite("i", false));
        assert_eq!(line, "DELETE /UserFavoriteItems/i?userId=user1 HTTP/1.1");
    }

    #[test]
    fn favorite_films_and_series_are_listed() {
        let body = r#"{"Items":[{"Id":"a","UserData":{"IsFavorite":true}},{"Id":"b"}]}"#;
        let (line, items) = request_line(body, |c| c.favorites(20));
        for param in ["isFavorite=true", "recursive=true", "limit=20", "userId=user1"] {
            assert!(line.contains(param), "{line}");
        }
        assert!(line.contains("includeItemTypes=Movie,Series") || line.contains("includeItemTypes=Movie%2CSeries"));
        assert_eq!(items.iter().map(|i| i.favorite()).collect::<Vec<_>>(), [true, false]);
    }

    #[test]
    fn a_library_is_filtered_on_favorites_only_when_asked() {
        let lib = Item { id: "lib".into(), ..Default::default() };
        for favorites_only in [true, false] {
            let query = LibraryQuery { favorites_only, ..Default::default() };
            let (line, _) = request_line(r#"{"Items":[]}"#, |c| c.library(&lib, &query, 0, 10));
            assert!(line.contains("parentId=lib"), "{line}");
            assert_eq!(line.contains("isFavorite=true"), favorites_only, "{line}");
        }
    }

    #[test]
    fn the_avatar_is_on_the_accounts_server_with_its_tag() {
        let mut s = Session { server: "http://host/jf".into(), user_id: "u1".into(), ..Default::default() };
        let plain = "http://host/jf/Users/u1/Images/Primary?maxWidth=96&quality=90&format=Jpg";
        assert_eq!(s.user_image_url(96).as_deref(), Some(plain));
        s.primary_image_tag = Some("abc".into());
        assert_eq!(s.user_image_url(96), Some(format!("{plain}&tag=abc")));
        s.user_id.clear();
        assert_eq!(s.user_image_url(96), None);
    }

    #[test]
    fn the_avatar_tag_is_read_from_the_sign_in() {
        let auth: AuthResult =
            serde_json::from_str(r#"{"User":{"Id":"u1","Name":"Seb","PrimaryImageTag":"abc"},"AccessToken":"t"}"#)
                .unwrap();
        assert_eq!(auth.user.primary_image_tag.as_deref(), Some("abc"));
        let s = Client::new(Session::default()).with_auth(&auth, "Server");
        assert_eq!(s.session().primary_image_tag.as_deref(), Some("abc"));
        // a session saved before avatars
        let old = r#"{"server":"s","server_name":"n","user_id":"u","user_name":"n","token":"t","device_id":"d"}"#;
        assert_eq!(serde_json::from_str::<Session>(old).unwrap().primary_image_tag, None);
    }

    #[test]
    fn capabilities_offer_remote_control_of_videos() {
        let body = capabilities_body();
        assert_eq!(body["PlayableMediaTypes"], json!(["Video"]));
        assert_eq!(body["SupportedCommands"], json!(["PlayState", "Play", "PlayNext", "SendString"]));
        assert_eq!(body["SupportsMediaControl"], true);
        assert_eq!(body["SupportsPersistentIdentifier"], true);
    }

    #[test]
    fn sync_play_groups_are_listed() {
        let body = r#"[{"GroupId":"g1","GroupName":"Soirée","State":"Playing","Participants":["Ana","Bob"],
            "LastUpdatedAt":"2026-01-01T00:00:00.0000000Z"}]"#;
        let (line, groups) = request_line(body, |c| c.sync_play_groups());
        assert_eq!(line, "GET /SyncPlay/List HTTP/1.1");
        assert_eq!((groups[0].group_id.as_str(), groups[0].participants.len()), ("g1", 2));
    }

    #[test]
    fn sync_play_requests_are_posted() {
        let (line, _) = request_line("", |c| c.sync_play(&syncplay::Request::Pause));
        assert_eq!(line, "POST /SyncPlay/Pause HTTP/1.1");
        let (line, _) = request_line("{}", |c| c.sync_play(&syncplay::Request::Join { group_id: "g".into() }));
        assert_eq!(line, "POST /SyncPlay/Join HTTP/1.1");
    }

    /// Pretend server answering `answer(target)`; returns a client and the targets asked.
    fn server(answer: fn(&str) -> &'static str) -> (Client, Arc<std::sync::Mutex<Vec<String>>>) {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut lines = BufReader::new(&stream).lines();
                let first = lines.next().unwrap().unwrap();
                while lines.next().is_some_and(|l| !l.unwrap().is_empty()) {}
                let target = first.split(' ').nth(1).unwrap().to_string();
                let body = answer(&target);
                log.lock().unwrap().push(target);
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                    .unwrap();
            }
        });
        let session = Session { server: address, user_id: "u".into(), ..Default::default() };
        (Client::new(session), asked)
    }

    fn ids(items: &[Item]) -> Vec<&str> {
        items.iter().map(|i| i.id.as_str()).collect()
    }

    #[test]
    fn a_playlist_keeps_its_order_and_lists_a_title_once() {
        let (client, asked) = server(|_| r#"{"Items":[{"Id":"c"},{"Id":"a"},{"Id":"c"},{"Id":"b"}]}"#);
        let list = Item { id: "p".into(), kind: "Playlist".into(), ..Default::default() };
        let page = client.library(&list, &LibraryQuery::default(), 1, 5).unwrap();
        assert_eq!((ids(&page.items), page.total_record_count), (vec!["a", "b"], 3));
        assert!(client.library_filters(&list).unwrap().genres.is_empty());
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 1);
        assert!(asked[0].starts_with("/Playlists/p/Items?userId=u&"), "{}", asked[0]);
    }

    #[test]
    fn the_playlists_library_lists_playlists() {
        let view = Item { collection_type: Some("playlists".into()), ..Default::default() };
        assert_eq!(library_types(&view), "Playlist");
    }

    #[test]
    fn the_collections_of_a_film_are_those_holding_it() {
        let (client, asked) = server(|target| {
            if target.contains("parentId=yes") {
                r#"{"Items":[{"Id":"other"},{"Id":"film"}]}"#
            } else if target.contains("parentId=no") {
                r#"{"Items":[{"Id":"other"}]}"#
            } else {
                r#"{"Items":[{"Id":"no","Type":"BoxSet"},{"Id":"yes","Type":"BoxSet"}]}"#
            }
        });
        assert_eq!(ids(&client.collections_of("film", &GO_ON).unwrap()), ["yes"]);
        assert_eq!(asked.lock().unwrap().len(), 3);
        for param in ["enableImages=false", "enableUserData=false", "enableTotalRecordCount=false"] {
            assert!(asked.lock().unwrap()[1..].iter().all(|t| t.contains(param)), "{param}");
        }
        // the other films need no other request, until the library changes
        assert_eq!(ids(&client.collections_of("other", &GO_ON).unwrap()), ["no", "yes"]);
        assert!(client.collections_of("alone", &GO_ON).unwrap().is_empty());
        assert_eq!(asked.lock().unwrap().len(), 3);
        client.forget_catalogue();
        assert_eq!(ids(&client.collections_of("film", &GO_ON).unwrap()), ["yes"]);
        assert_eq!(asked.lock().unwrap().len(), 6);
    }

    #[test]
    fn a_search_of_collections_given_up_is_not_kept() {
        let (client, asked) = server(|target| {
            if target.contains("parentId") { r#"{"Items":[{"Id":"film"}]}"# } else { r#"{"Items":[{"Id":"c"}]}"# }
        });
        assert!(client.collections_of("film", &AtomicBool::new(true)).is_err());
        assert_eq!(asked.lock().unwrap().len(), 1);
        assert_eq!(ids(&client.collections_of("film", &GO_ON).unwrap()), ["c"]);
        // what was learnt before a change of the library is not kept after it
        let before = client.known().generation;
        client.forget_catalogue();
        client.learn(before, |known| known.collections = Some(Arc::default()));
        assert!(client.known().collections.is_none());
    }

    #[test]
    fn the_next_pages_of_a_playlist_need_no_request() {
        let (client, asked) = server(|_| r#"{"Items":[{"Id":"a"},{"Id":"b"},{"Id":"c"}]}"#);
        let list = Item { id: "p".into(), kind: "Playlist".into(), ..Default::default() };
        let page = |start| {
            let r = client.library(&list, &LibraryQuery::default(), start, 1).unwrap();
            (r.items[0].id.clone(), r.total_record_count, asked.lock().unwrap().len())
        };
        assert_eq!(page(0), ("a".into(), 3, 1));
        assert_eq!(page(1), ("b".into(), 3, 1));
        assert_eq!(page(2), ("c".into(), 3, 1));
        assert_eq!(page(0), ("a".into(), 3, 2)); // opened again
        client.forget_playlist();
        assert_eq!(page(1), ("b".into(), 3, 3));
    }

    #[test]
    fn work_shared_between_threads_keeps_its_order_and_stops() {
        let items: Vec<usize> = (0..50).collect();
        let (running, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let double = |i: &usize| {
            most.fetch_max(running.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(1));
            running.fetch_sub(1, Ordering::SeqCst);
            i * 2
        };
        let done: Vec<usize> = parallel(4, &items, &GO_ON, double).into_iter().flatten().collect();
        assert_eq!(done, items.iter().map(|i| i * 2).collect::<Vec<_>>());
        assert!(most.load(Ordering::SeqCst) <= 4);
        let stop = AtomicBool::new(false);
        let done = parallel(1, &items, &stop, |i| {
            if *i == 9 {
                stop.store(true, Ordering::Relaxed);
            }
        });
        assert_eq!(done.iter().flatten().count(), 10);
        assert!(parallel(4, &[] as &[u8], &GO_ON, |_| ()).is_empty());
    }

    #[test]
    fn a_file_is_warmed_up_by_a_few_megabytes() {
        const M: u64 = 1 << 20;
        let total = |zones: &[(u64, u64)]| zones.iter().map(|(a, b)| b - a + 1).sum::<u64>();
        // 50 GB, 2 h, resumed halfway
        let size = 50_000 * M;
        let zones = warm_zones(size, 7200., 3600.);
        assert_eq!(zones, [(0, M - 1), (size / 2 - 8 * M, size / 2 + 8 * M), (size - 4 * M, size - 1)]);
        assert!(total(&zones) < 22 * M);
        // 1 GB: from the start, no resume point; then resumed
        let size = 1000 * M;
        assert_eq!(warm_zones(size, 3600., 0.), [(0, M - 1), (size - 2 * M, size - 1)]);
        assert_eq!(warm_zones(size, 0., 100.).len(), 2); // duration not known
        assert_eq!(total(&warm_zones(size, 3600., 1800.)), 11 * M + 1);
        // close to an end: never read twice
        assert_eq!(warm_zones(size, 3600., 1.).len(), 2);
        assert_eq!(warm_zones(size, 3600., 9999.).len(), 2);
        // tiny, empty
        assert_eq!(warm_zones(1000, 60., 30.), [(0, 999)]);
        assert!(warm_zones(0, 60., 30.).is_empty());
    }

    #[test]
    fn an_error_page_is_only_read_at_its_start() {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let server = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let mut stream = listener.accept().unwrap().0;
            BufReader::new(stream.try_clone().unwrap()).lines().find(|l| l.as_ref().is_ok_and(|l| l.is_empty()));
            // announced huge, and the rest never comes
            write!(stream, "HTTP/1.1 500 Oops\r\nContent-Length: 99999999\r\n\r\n{}", "é".repeat(4096)).unwrap();
            std::thread::sleep(Duration::from_secs(20));
        });
        let start = std::time::Instant::now();
        let e = Client::new(Session { server, ..Default::default() }).views().unwrap_err();
        assert!(e.contains("500") && e.ends_with(&"é".repeat(200)), "{e}");
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn transcode_body_names_the_burned_subtitle_only_when_there_is_one() {
        let q = QUALITIES[2];
        let body = transcode_body("user", "source", q, 1.5, Some(1), Some(4));
        assert_eq!(body["AudioStreamIndex"], 1);
        assert_eq!(body["SubtitleStreamIndex"], 4);
        assert_eq!(body["StartTimeTicks"], 15_000_000);
        assert_eq!(body["MaxStreamingBitrate"], q.bitrate);

        let body = transcode_body("user", "source", q, 0., None, None);
        assert!(body.get("AudioStreamIndex").is_none());
        assert!(body.get("SubtitleStreamIndex").is_none());
    }

    /// Runs `request` against a pretend server that gives `answer`: its result, and the
    /// path and query (decoded) it asked for.
    fn asked<R>(answer: &str, request: impl FnOnce(&Client) -> Result<R>) -> (R, String) {
        use std::io::{BufRead, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let server = format!("http://{}", listener.local_addr().unwrap());
        let answer = answer.to_string();
        let thread = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let lines = std::io::BufReader::new(stream.try_clone().unwrap()).lines();
            let head: Vec<String> = lines.map(|l| l.unwrap()).take_while(|l| !l.is_empty()).collect();
            let size = answer.len();
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n{answer}").unwrap();
            head[0].split(' ').nth(1).unwrap().to_string()
        });
        let session = Session { server, user_id: "user1".into(), token: "secret".into(), ..Default::default() };
        let result = request(&Client::new(session)).unwrap();
        let target = thread.join().unwrap();
        (result, target.replace("%2C", ",").replace("%7C", "|").replace("%20", " ").replace('+', " "))
    }

    /// Parameters sent for `query` in a library of films or series (`collection`).
    fn library_params(collection: &str, query: LibraryQuery) -> Vec<String> {
        let library = Item { id: "lib".into(), collection_type: Some(collection.into()), ..Default::default() };
        let (_, target) = asked(r#"{"Items":[]}"#, |c| c.library(&library, &query, 0, 120));
        target.strip_prefix("/Items?").unwrap().split('&').map(String::from).collect()
    }

    #[track_caller]
    fn assert_has(params: &[String], wanted: &[&str]) {
        for w in wanted {
            assert!(params.iter().any(|p| p == w), "{w} not in {params:?}");
        }
    }

    #[test]
    fn sorts_have_their_natural_direction() {
        for (sort, reversed, by, order) in [
            (Sort::Name, false, "sortBy=SortName", "sortOrder=Ascending"),
            (Sort::Rating, false, "sortBy=CommunityRating,SortName", "sortOrder=Descending"),
            (Sort::Rating, true, "sortBy=CommunityRating,SortName", "sortOrder=Ascending"),
            (Sort::Runtime, false, "sortBy=Runtime,SortName", "sortOrder=Descending"),
            (Sort::Random, false, "sortBy=Random", "sortOrder=Ascending"),
        ] {
            assert_has(&library_params("movies", LibraryQuery { sort, reversed, ..Default::default() }), &[by, order]);
        }
    }

    #[test]
    fn filters_are_only_sent_when_chosen() {
        let params = library_params("movies", LibraryQuery::default());
        let filters = ["is4K", "genres", "tags", "isPlayed", "years", "minCommunityRating"];
        assert!(!params.iter().any(|p| filters.iter().any(|k| p.starts_with(k))));
        assert_has(&params, &["fields=PrimaryImageAspectRatio,ChildCount", "startIndex=0", "limit=120"]);
        let query = LibraryQuery {
            only_4k: true,
            genres: vec!["Drame".into(), "Romance".into()], // (not from tags for films)
            min_rating: Some(7),
            decade: Some(2020),
            ..Default::default()
        };
        let years = "years=2020,2021,2022,2023,2024,2025,2026,2027,2028,2029";
        let wanted = ["is4K=true", "genres=Drame|Romance", "minCommunityRating=7", years];
        assert_has(&library_params("movies", query), &wanted);
    }

    #[test]
    fn hdr_titles_are_sorted_out_of_the_whole_library() {
        let (client, asked) = server(|target| {
            if target.contains("startIndex=0&") {
                r#"{"TotalRecordCount":4,"Items":[
                    {"Id":"a","MediaSources":[{"MediaStreams":[{"Type":"Video","VideoRangeType":"HDR10"}]}]},
                    {"Id":"b","MediaSources":[{"MediaStreams":[{"Type":"Video","VideoRangeType":"SDR"}]}]},
                    {"Id":"c"}]}"#
            } else {
                r#"{"TotalRecordCount":4,"Items":[
                    {"Id":"d","MediaSources":[{"MediaStreams":[{"Type":"Video","VideoRangeType":"DOVI"}]}]}]}"#
            }
        });
        let library = Item { id: "lib".into(), collection_type: Some("movies".into()), ..Default::default() };
        let query = LibraryQuery { only_hdr: true, ..Default::default() };
        let page = client.library(&library, &query, 0, 120).unwrap();
        assert_eq!((ids(&page.items), page.total_record_count), (vec!["a", "d"], 2));
        assert!(page.items[0].media_sources.is_empty());
        {
            let asked = asked.lock().unwrap();
            assert_eq!(asked.len(), 2);
            assert!(asked[0].contains("MediaSources") && asked[1].contains("startIndex=3"), "{asked:?}");
        }
        // random order: never shuffled by the server between two batches
        let query = LibraryQuery { sort: Sort::Random, ..query };
        let mut found = client.library(&library, &query, 0, 120).unwrap().items;
        found.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(ids(&found), ["a", "d"]);
        // the files were not asked for again, until the library changes
        let heavy = || asked.lock().unwrap().iter().filter(|t| t.contains("MediaSources")).count();
        assert_eq!(heavy(), 2);
        client.forget_catalogue();
        client.library(&library, &query, 0, 120).unwrap();
        assert_eq!(heavy(), 4);
        assert!(client.library_until(&library, &query, 0, 120, &AtomicBool::new(true)).is_err());
        assert!(!asked.lock().unwrap().iter().any(|t| t.contains("sortBy=Random")));
    }

    #[test]
    fn a_title_never_seen_has_its_files_looked_at() {
        let (client, asked) = server(|_| {
            r#"{"TotalRecordCount":2,"Items":[{"Id":"old"},
                {"Id":"new","MediaSources":[{"MediaStreams":[{"Type":"Video","VideoRangeType":"HDR10"}]}]}]}"#
        });
        let library = Item { id: "lib".into(), collection_type: Some("movies".into()), ..Default::default() };
        let old = HashMap::from([("old".to_string(), false)]);
        client.known().hdr.insert("lib".into(), Arc::new(old));
        let query = LibraryQuery { only_hdr: true, ..Default::default() };
        let titles = || ids(&client.library(&library, &query, 0, 120).unwrap().items).join(",");
        assert_eq!((titles(), asked.lock().unwrap().len()), ("new".into(), 2));
        assert_eq!((titles(), asked.lock().unwrap().len()), ("new".into(), 3));
    }

    #[test]
    fn genres_rebuilt_from_tags_are_sent_as_tags() {
        let genres = ["Drame", "Isekai", "Musique"].map(String::from).to_vec();
        let params = library_params("tvshows", LibraryQuery { genres, ..Default::default() });
        assert_has(&params, &["genres=Drame", "tags=isekai|parallel world|another world|reincarnation|music"]);
    }

    #[test]
    fn resolution_filter_only_for_films() {
        let library = |kind: &str| Item { collection_type: Some(kind.into()), ..Default::default() };
        assert!(has_resolution_filter(&library("movies")));
        assert!(!has_resolution_filter(&library("tvshows")));
        assert!(!has_resolution_filter(&library("boxsets")));
    }

    #[test]
    fn people_are_searched_by_name() {
        let answer = r#"{"Items":[{"Id":"p","Name":"Tom Hanks","Type":"Person","ImageTags":{"Primary":"t"}}]}"#;
        let (people, target) = asked(answer, |c| c.search_people("tom hanks", 20));
        assert_eq!(target, "/Persons?searchTerm=tom hanks&limit=20&userId=user1");
        assert_eq!((people[0].id.as_str(), people[0].name.as_str()), ("p", "Tom Hanks"));
        assert_eq!(people[0].primary_image_tag.as_deref(), Some("t"));
    }
}
