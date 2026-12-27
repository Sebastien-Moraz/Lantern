//! Downloads: films and episodes kept on this computer, playable without the server.
//!
//! Everything is in `~/.local/share/lantern/offline`: `index.json` (what is there, and how far
//! it was watched) and, for each title, the original file `<id>.<ext>`, its external
//! subtitles `<id>.sub.<index>.<format>` and its poster `<id>.jpg`. A download under way is
//! written to `<id>.part`, renamed once complete. No token is ever written there.
//!
//! What is watched from here is always recorded on disk first, marked `dirty` until the
//! server knows: `sync` sends it once the server can be reached again. (A mark set by hand
//! is shown at once and written just after, see `record_played`.)
//!
//! Two locks: `Inner::disk` for whoever changes the index, held during the writing, and the
//! one of the state, which the interface takes at every rendering: never held for the disk.
//!
//! The functions doing requests (`sync`) are blocking; the downloads have their own threads.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::i18n::tr;
use crate::jellyfin::{Client, Item, MediaSegment, MediaSource, MediaStream, PlaybackReport, Session, TICKS_PER_SEC};

/// Downloads under way at the same time; the others wait for their turn.
const PARALLEL: usize = 2;
/// Part of a title after which it counts as watched (Jellyfin's default).
const PLAYED_FROM: f64 = 0.9;
/// A `.part` file untouched for this long belongs to no running download.
const ABANDONED: Duration = Duration::from_secs(60);
/// Titles asked of the server at once.
const SYNC_BATCH: usize = 100;
const POSTER_WIDTH: u32 = 400;

/// Which file of which account.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Key {
    pub server: String,
    pub user_id: String,
    pub item_id: String,
    pub source_id: String,
}

impl Key {
    pub fn new(session: &Session, item_id: &str, source_id: &str) -> Self {
        Self {
            server: session.server.clone(),
            user_id: session.user_id.clone(),
            item_id: item_id.into(),
            source_id: source_id.into(),
        }
    }
}

/// A title kept on this computer.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Download {
    /// Its record, without anything secret (see `without_secrets`).
    pub item: Item,
    pub source_id: String,
    pub server: String,
    pub user_id: String,
    pub file_path: PathBuf,
    /// External subtitles: Jellyfin index, format, file.
    pub subtitles: Vec<(i32, String, PathBuf)>,
    pub poster_path: Option<PathBuf>,
    /// Everything it takes on the disk.
    pub size_bytes: u64,
    /// Unix time.
    pub downloaded_at: u64,
    /// Intro, credits, recap.
    pub segments: Vec<MediaSegment>,
    /// From an anime library (choice of the shaders).
    pub anime: bool,
    pub local_position_ticks: i64,
    pub local_played: bool,
    /// Watched here, and the server does not know yet.
    pub dirty: bool,
    /// Unix time of the last change of the three above made here.
    pub watched_at: u64,
    /// The files were deleted before the server knew how far it was watched: the entry only
    /// stays until then, and shows nowhere.
    pub deleted: bool,
}

/// How far a title was watched here, as recorded at some moment.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Progress {
    pub position_ticks: i64,
    pub played: bool,
    pub watched_at: u64,
}

impl Download {
    pub fn key(&self) -> Key {
        Key {
            server: self.server.clone(),
            user_id: self.user_id.clone(),
            item_id: self.item.id.clone(),
            source_id: self.source_id.clone(),
        }
    }

    fn is(&self, key: &Key) -> bool {
        self.item.id == key.item_id
            && self.source_id == key.source_id
            && self.user_id == key.user_id
            && self.server == key.server
    }

    fn of(&self, session: &Session) -> bool {
        self.server == session.server && self.user_id == session.user_id
    }

    pub fn source(&self) -> Option<&MediaSource> {
        self.item.media_sources.iter().find(|s| s.id == self.source_id)
    }

    fn progress(&self) -> Progress {
        Progress { position_ticks: self.local_position_ticks, played: self.local_played, watched_at: self.watched_at }
    }

    /// Its record, watched as far as it was here.
    pub fn watched_item(&self) -> Item {
        let mut item = self.item.clone();
        self.show_progress(&mut item);
        item
    }

    fn show_progress(&self, item: &mut Item) {
        let percentage = item.run_time_ticks.filter(|t| *t > 0 && self.local_position_ticks > 0);
        let data = item.user_data.get_or_insert_default();
        data.playback_position_ticks = self.local_position_ticks;
        data.played = self.local_played;
        data.played_percentage = percentage.map(|t| self.local_position_ticks as f64 * 100. / t as f64);
    }

    fn files(&self) -> impl Iterator<Item = &PathBuf> {
        std::iter::once(&self.file_path).chain(self.subtitles.iter().map(|s| &s.2)).chain(&self.poster_path)
    }
}

/// A download under way, waiting for its turn, or failed.
pub struct Active {
    pub key: Key,
    pub item: Item,
    received: AtomicU64,
    /// 0: not known.
    total: AtomicU64,
    waiting: AtomicBool,
    cancel: Arc<AtomicBool>,
    error: Mutex<Option<String>>,
}

impl Active {
    /// Bytes received, total (0 if it is not known).
    pub fn bytes(&self) -> (u64, u64) {
        (self.received.load(Ordering::Relaxed), self.total.load(Ordering::Relaxed))
    }

    /// 0..1.
    pub fn fraction(&self) -> f32 {
        let (received, total) = self.bytes();
        if total == 0 { 0. } else { (received as f64 / total as f64) as f32 }
    }

    pub fn waiting(&self) -> bool {
        self.waiting.load(Ordering::Relaxed)
    }

    pub fn error(&self) -> Option<String> {
        lock(&self.error).clone()
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

#[derive(Default)]
struct State {
    downloads: Vec<Download>,
    active: Vec<Arc<Active>>,
    /// File names taken by the running threads, those of cancelled downloads included.
    stems: HashSet<String>,
    running: usize,
    /// Title being played: its progress is not to be sent by `sync`.
    playing: Option<String>,
    /// Marks already in `downloads`, still to be written in the index.
    pending: Vec<Mark>,
    /// Being deleted (`delete_soon`): no longer shown.
    deleting: HashSet<Key>,
    /// Their file is gone from the disk (see `check_files`).
    missing: HashSet<Key>,
}

impl State {
    fn active_of(&self, session: &Session) -> Vec<Arc<Active>> {
        let of = |a: &&Arc<Active>| a.key.server == session.server && a.key.user_id == session.user_id;
        self.active.iter().filter(of).cloned().collect()
    }

    /// Downloads of the account that are to be shown.
    fn shown<'a>(&'a self, session: &'a Session) -> impl Iterator<Item = &'a Download> {
        self.downloads.iter().filter(move |d| d.of(session) && self.is_shown(d))
    }

    fn is_shown(&self, d: &Download) -> bool {
        !d.deleted && (self.deleting.is_empty() || !self.deleting.contains(&d.key()))
    }

    /// Is this download there, as far as is known, file included?
    fn holds(&self, key: &Key) -> bool {
        !self.missing.contains(key) && self.downloads.iter().any(|d| d.is(key) && self.is_shown(d))
    }
}

/// How far a title was watched, to be put in the list.
#[derive(Clone)]
struct Mark {
    session: (String, String),
    item_id: String,
    progress: Progress,
}

impl Mark {
    fn concerns(&self, d: &Download) -> bool {
        d.server == self.session.0 && d.user_id == self.session.1 && d.item.id == self.item_id
    }

    fn apply(&self, list: &mut [Download]) {
        for d in list.iter_mut().filter(|d| self.concerns(d)) {
            (d.local_position_ticks, d.local_played, d.watched_at) =
                (self.progress.position_ticks, self.progress.played, self.progress.watched_at);
            d.dirty = true;
        }
    }
}

/// What the page of the downloads shows for an account.
#[derive(Default)]
pub struct Snapshot {
    /// Under way (or failed), in the order they were asked for.
    pub active: Vec<Arc<Active>>,
    /// On this computer, the latest first; whether the file is still there.
    pub done: Vec<(Download, bool)>,
    /// Space taken on the disk: by the downloads of the account, by those of the others.
    pub mine: u64,
    pub others: u64,
}

struct Inner {
    dir: PathBuf,
    /// Held while the index is changed on disk; always taken before the state.
    disk: Mutex<()>,
    state: Mutex<State>,
    /// A download may have its turn, or was given up while waiting for it.
    turn: Condvar,
}

/// The downloads of this computer (all accounts).
#[derive(Clone)]
pub struct Offline(Arc<Inner>);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn index_file(dir: &Path) -> PathBuf {
    dir.join("index.json")
}

/// Why the list could not be read.
enum Unread {
    /// There is none.
    Missing,
    /// The disk did not answer: the file may be perfectly good.
    Disk(std::io::Error),
    /// It does not hold a list.
    Invalid,
}

fn read_index(dir: &Path) -> Result<Vec<Download>, Unread> {
    let bytes = std::fs::read(index_file(dir)).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => Unread::Missing,
        _ => Unread::Disk(e),
    })?;
    serde_json::from_slice(&bytes).map_err(|_| Unread::Invalid)
}

fn list_error(e: std::io::Error) -> String {
    trf!("liste des téléchargements : {e}", "list of downloads: {e}")
}

/// Written next to the index, then put in its place: never half an index.
fn write_index(dir: &Path, downloads: &[Download]) -> Result<(), String> {
    let bytes = serde_json::to_vec(downloads).map_err(|e| list_error(e.into()))?;
    crate::prefs::write_atomic(&index_file(dir), &bytes).map_err(list_error)
}

/// Text received from the server, safe in a file name.
fn safe(text: &str) -> String {
    text.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(64).collect()
}

/// Extension of the file: that of its path on the server, otherwise its container.
fn extension(source: &MediaSource) -> String {
    let name = source.path.as_deref().and_then(|p| p.rsplit(['/', '\\']).next());
    let from_path = name.and_then(|n| n.rsplit_once('.')).map(|(_, e)| safe(e)).filter(|e| (1..=5).contains(&e.len()));
    let container = || source.container.as_deref().and_then(|c| c.split(',').next()).map(safe);
    let ext = from_path.or_else(container).unwrap_or_default().to_lowercase();
    // (names used for something else here)
    if ext.is_empty() || ["part", "jpg", "json"].contains(&ext.as_str()) { "mkv".into() } else { ext }
}

/// File format of an external subtitle, from its codec.
pub fn subtitle_format(codec: Option<&str>) -> &'static str {
    match codec.unwrap_or("") {
        "ass" | "ssa" => "ass",
        "webvtt" | "vtt" => "vtt",
        _ => "srt",
    }
}

/// The record to keep: the addresses the server makes for a playback hold the token, those of
/// a remote file may hold a password. Nor does it need everyone who worked on the title.
fn without_secrets(mut item: Item) -> Item {
    for source in &mut item.media_sources {
        source.transcoding_url = None;
        source.path = source.path.take().filter(|p| !p.contains("://"));
        for stream in &mut source.media_streams {
            stream.delivery_url = None;
        }
    }
    item.people = item.cast().into_iter().cloned().collect();
    item
}

fn is_external_subtitle(s: &MediaStream) -> bool {
    s.kind == "Subtitle" && s.is_external
}

/// Position to keep and watched mark, for a playback stopped at `position` seconds.
fn progress_at(position: f64, duration: f64) -> (i64, bool) {
    if duration > 0. && position >= duration * PLAYED_FROM {
        (0, true)
    } else {
        ((position * TICKS_PER_SEC) as i64, false)
    }
}

/// Unix time of a date of the server ("2026-01-31T18:05:09.123Z", or with an offset).
fn unix_time(date: &str) -> Option<u64> {
    u64::try_from(crate::jellyfin::syncplay::parse_utc(date)?.div_euclid(1000)).ok()
}

/// Names (up to their first dot) of the files of `dir`: a new download must not write over
/// one, even if the list does not know it (that of another window, a list put aside).
fn files_of(dir: &Path) -> HashSet<String> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    entries.filter_map(|e| Some(e.file_name().to_str()?.split('.').next()?.to_string())).collect()
}

/// Deletes the files written so far, unless the download succeeds.
#[derive(Default)]
struct Written {
    files: Vec<PathBuf>,
    keep: bool,
}

impl Drop for Written {
    fn drop(&mut self) {
        if !self.keep {
            for f in &self.files {
                let _ = std::fs::remove_file(f);
            }
        }
    }
}

impl Offline {
    /// The downloads of the user.
    pub fn open_default() -> Self {
        Self::open(crate::paths::data_dir().unwrap_or_else(std::env::temp_dir).join("offline"))
    }

    pub fn open(dir: PathBuf) -> Self {
        // left by a download the end of the app cut short (a recent one may be under way in
        // another window)
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let age = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
            if path.extension().is_some_and(|e| e == "part") && age.is_some_and(|a| a > ABANDONED) {
                let _ = std::fs::remove_file(path);
            }
        }
        let downloads = match read_index(&dir) {
            Ok(list) => list,
            Err(Unread::Missing) => Vec::new(),
            // (left where it is: `change` reads it again, and writes nothing until it can)
            Err(Unread::Disk(e)) => {
                eprintln!("List of downloads not read: {e}");
                Vec::new()
            }
            Err(Unread::Invalid) => {
                // unreadable: put aside rather than overwritten
                let _ = std::fs::rename(index_file(&dir), dir.join("index.json.bad"));
                Vec::new()
            }
        };
        let state = Mutex::new(State { downloads, ..Default::default() });
        Self(Arc::new(Inner { dir, disk: Mutex::new(()), state, turn: Condvar::new() }))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.0.state)
    }

    /// Changes the list, on disk first (read again: another window may have changed it).
    /// Not to be called with the state locked, nor by the interface.
    fn change<R>(&self, change: impl FnOnce(&mut Vec<Download>) -> R) -> Result<R, String> {
        let _disk = lock(&self.0.disk);
        let mut downloads = match read_index(&self.0.dir) {
            Ok(list) => list,
            // (written over what could not be read, the list would lose what it holds)
            Err(Unread::Disk(e)) => return Err(list_error(e)),
            Err(Unread::Missing | Unread::Invalid) => self.state().downloads.clone(),
        };
        // (what was marked before comes first)
        let pending = self.state().pending.clone();
        pending.iter().for_each(|m| m.apply(&mut downloads));
        let r = change(&mut downloads);
        write_index(&self.0.dir, &downloads)?;
        let mut state = self.state();
        // (only taken out here, `disk` being held: those are still the first ones)
        state.pending.drain(..pending.len());
        // marked during the writing: their turn comes next
        state.pending.iter().for_each(|m| m.apply(&mut downloads));
        state.downloads = downloads;
        Ok(r)
    }

    /// Writes the marks not in the index yet.
    fn flush(&self) {
        if self.state().pending.is_empty() {
            return;
        }
        if let Err(e) = self.change(|_| ()) {
            eprintln!("Offline progress not saved: {e}");
        }
    }

    /// Looks for the files on the disk: a download whose file was deleted by something else
    /// is no longer offered as being there. `true` if something changed. Blocking.
    pub fn check_files(&self) -> bool {
        let files: Vec<PathBuf> = self.state().downloads.iter().map(|d| d.file_path.clone()).collect();
        let gone: HashSet<PathBuf> = files.into_iter().filter(|f| !f.is_file()).collect();
        let mut state = self.state();
        // (one that finished meanwhile was not looked at: it is there)
        let missing = state.downloads.iter().filter(|d| gone.contains(&d.file_path)).map(Download::key).collect();
        let changed = state.missing != missing;
        state.missing = missing;
        changed
    }

    // ------------------------------------------------------------ what is there

    /// Everything the page of the downloads shows.
    pub fn snapshot(&self, session: &Session) -> Snapshot {
        let state = self.state();
        let size = |d: &Download| d.size_bytes;
        let all: u64 = state.downloads.iter().filter(|d| state.is_shown(d)).map(size).sum();
        let mine = state.shown(session).map(size).sum();
        let there = |d: &Download| state.missing.is_empty() || !state.missing.contains(&d.key());
        let mut done: Vec<_> = state.shown(session).map(|d| (d.clone(), there(d))).collect();
        done.sort_by_key(|(d, _)| std::cmp::Reverse(d.downloaded_at));
        Snapshot { active: state.active_of(session), done, mine, others: all - mine }
    }

    pub fn count(&self, session: &Session) -> usize {
        self.state().shown(session).count()
    }

    /// Downloads of the account under way (or failed), in the order they were asked for.
    pub fn active(&self, session: &Session) -> Vec<Arc<Active>> {
        self.state().active_of(session)
    }

    pub fn active_one(&self, key: &Key) -> Option<Arc<Active>> {
        self.state().active.iter().find(|a| a.key == *key).cloned()
    }

    /// At least one download is running or waiting.
    pub fn busy(&self) -> bool {
        self.state().active.iter().any(|a| a.error().is_none())
    }

    /// The download of a title: the version `source`, any without it.
    pub fn find(&self, session: &Session, item_id: &str, source: Option<&str>) -> Option<Download> {
        let wanted = |d: &&Download| d.item.id == item_id && source.is_none_or(|s| s == d.source_id);
        self.state().shown(session).find(wanted).cloned()
    }

    /// Version of the title that was downloaded, if there is one.
    pub fn version(&self, session: &Session, item_id: &str) -> Option<String> {
        self.state().shown(session).find(|d| d.item.id == item_id).map(|d| d.source_id.clone())
    }

    /// Poster kept with the download of a title.
    pub fn poster(&self, session: &Session, item_id: &str) -> Option<PathBuf> {
        self.state().shown(session).find(|d| d.item.id == item_id)?.poster_path.clone()
    }

    /// Is this version there? (Its file is not looked for on the disk here: see `check_files`.)
    pub fn has(&self, key: &Key) -> bool {
        self.state().holds(key)
    }

    /// The downloaded episode that directly follows `episode` in its series.
    pub fn next_episode(&self, session: &Session, episode: &Item) -> Option<Item> {
        let (series, season, number) =
            (episode.series_id.as_ref()?, episode.parent_index_number?, episode.index_number?);
        let at = |season, number| {
            let state = self.state();
            let follows = |d: &&Download| {
                d.item.series_id.as_ref() == Some(series)
                    && d.item.parent_index_number == Some(season)
                    && d.item.index_number == Some(number)
            };
            state.shown(session).find(follows).map(Download::watched_item)
        };
        at(season, number + 1).or_else(|| {
            // the next season only after the last episode, which only the server knows: not
            // if a later episode of this one is there
            let state = self.state();
            let later = state.shown(session).any(|d| {
                d.item.series_id.as_ref() == Some(series)
                    && d.item.parent_index_number == Some(season)
                    && d.item.index_number > Some(number)
            });
            drop(state);
            if later { None } else { at(season + 1, 1) }
        })
    }

    // ------------------------------------------------------------ downloading

    /// Downloads the version `source_id` of `item` in the background.
    pub fn start(&self, client: &Client, item: &Item, source_id: &str) {
        let key = Key::new(client.session(), &item.id, source_id);
        let size = item.media_sources.iter().find(|s| s.id == source_id).and_then(|s| s.size);
        let active = Arc::new(Active {
            key: key.clone(),
            item: item.clone(),
            received: AtomicU64::new(0),
            total: AtomicU64::new(size.unwrap_or(0)),
            waiting: AtomicBool::new(true),
            cancel: Default::default(),
            error: Default::default(),
        });
        {
            let mut state = self.state();
            let running = state.active.iter().any(|a| a.key == key && a.error().is_none());
            // (one whose file is gone is downloaded again)
            if running || state.holds(&key) {
                return;
            }
            state.active.retain(|a| a.key != key); // (the failed one)
            state.active.push(active.clone());
        }
        let (this, client, a) = (self.clone(), client.clone(), active.clone());
        let thread = std::thread::Builder::new().name("download".into()).spawn(move || this.run(&client, &a));
        if let Err(e) = thread {
            *lock(&active.error) = Some(e.to_string());
        }
    }

    /// Gives a download up (or forgets a failed one). Its thread deletes what it wrote.
    pub fn cancel(&self, key: &Key) {
        self.state().active.retain(|a| {
            if a.key == *key {
                a.cancel.store(true, Ordering::Relaxed);
            }
            a.key != *key
        });
        // (one that waits for its turn stops at once)
        self.0.turn.notify_all();
    }

    /// Gives up the downloads of the account (its token is no longer valid).
    pub fn cancel_account(&self, session: &Session) {
        for a in self.active(session) {
            self.cancel(&a.key);
        }
    }

    /// The app ends, and the threads with it: nothing unfinished stays behind.
    pub fn shutdown(&self) {
        self.give_up_downloads();
        // asked for, perhaps not done yet
        let left: Vec<Key> = self.state().deleting.iter().cloned().collect();
        for key in left {
            if let Err(e) = self.delete(&key) {
                eprintln!("Download not deleted: {e}");
            }
        }
        self.flush();
    }

    fn give_up_downloads(&self) {
        let mut state = self.state();
        for a in state.active.drain(..) {
            a.cancel.store(true, Ordering::Relaxed);
        }
        self.0.turn.notify_all();
        for stem in &state.stems {
            let _ = std::fs::remove_file(self.0.dir.join(format!("{stem}.part")));
        }
    }

    /// Thread of a download, from the wait for its turn to its place in the list.
    fn run(&self, client: &Client, active: &Active) {
        let stem = {
            let mut state = self.state();
            while state.running >= PARALLEL && !active.cancelled() {
                state = self.0.turn.wait(state).unwrap_or_else(|e| e.into_inner());
            }
            if active.cancelled() {
                return;
            }
            state.running += 1;
            // (the same title may be there for another account, or in another version)
            let id = safe(&active.key.item_id);
            let on_disk = files_of(&self.0.dir);
            let taken = |stem: &String| {
                state.stems.contains(stem)
                    || on_disk.contains(stem)
                    || state.downloads.iter().any(|d| d.file_path.file_stem().is_some_and(|s| s == stem.as_str()))
            };
            let names = std::iter::once(id.clone()).chain((2..).map(|n| format!("{id}-{n}")));
            let stem = names.into_iter().find(|s| !taken(s)).unwrap_or(id);
            state.stems.insert(stem.clone());
            stem
        };
        active.waiting.store(false, Ordering::Relaxed);
        let result = self.download(client, active, &stem);
        let mut state = self.state();
        state.running -= 1;
        state.stems.remove(&stem);
        self.0.turn.notify_all();
        if let Err(e) = result {
            *lock(&active.error) = Some(e);
        }
    }

    fn download(&self, client: &Client, active: &Active, stem: &str) -> Result<(), String> {
        let Key { server, user_id, item_id, source_id } = &active.key;
        let dir = &self.0.dir;
        std::fs::create_dir_all(dir).map_err(|e| trf!("dossier des téléchargements : {e}", "downloads folder: {e}"))?;
        // the whole record: chapters, tracks, how far it was watched
        let item = client.item(item_id)?;
        let source = item
            .media_sources
            .iter()
            .find(|s| s.id == *source_id)
            .ok_or(tr("cette version n'existe plus", "this version no longer exists"))?;
        let mut written = Written::default();
        let mut write = |name: String, bytes: &[u8]| {
            let path = dir.join(name);
            written.files.push(path.clone());
            std::fs::write(&path, bytes).map_err(|e| trf!("écriture impossible : {e}", "could not write: {e}"))?;
            Ok::<_, String>((path, bytes.len() as u64))
        };

        let mut size_bytes = 0;
        let mut subtitles = Vec::new();
        for s in source.media_streams.iter().filter(|s| is_external_subtitle(s)) {
            let format = subtitle_format(s.codec.as_deref());
            // (one that the server cannot provide does not prevent watching)
            match client.subtitle(item_id, source_id, s.index, format) {
                Ok(bytes) => {
                    let (path, size) = write(format!("{stem}.sub.{}.{format}", s.index), &bytes)?;
                    size_bytes += size;
                    subtitles.push((s.index, format.to_string(), path));
                }
                Err(e) => eprintln!("Subtitle {} not downloaded: {e}", s.index),
            }
        }
        let mut poster_path = None;
        if let Some(bytes) = poster_url(client, &item).and_then(|url| client.get_bytes(&url).ok()) {
            let (path, size) = write(format!("{stem}.jpg"), &bytes)?;
            size_bytes += size;
            poster_path = Some(path);
        }
        // (a version is an item of its own for the server: its cut has its own timings)
        let timed = if item.media_sources.len() > 1 { source_id } else { item_id };
        let segments = client.media_segments(timed).unwrap_or_default();
        let anime = client.in_anime_library(item_id);

        let part = dir.join(format!("{stem}.part"));
        written.files.push(part.clone());
        let mut file =
            std::fs::File::create(&part).map_err(|e| trf!("écriture impossible : {e}", "could not write: {e}"))?;
        let progress = |received: u64, total: Option<u64>| {
            active.received.store(received, Ordering::Relaxed);
            if let Some(t) = total {
                active.total.store(t, Ordering::Relaxed);
            }
        };
        size_bytes += client.download(item_id, source_id, &mut file, &progress, &active.cancel)?;
        file.sync_all().map_err(|e| trf!("écriture impossible : {e}", "could not write: {e}"))?;
        drop(file);

        let data = item.user_data.clone().unwrap_or_default();
        let mut download = Download {
            source_id: source_id.clone(),
            server: server.clone(),
            user_id: user_id.clone(),
            file_path: dir.join(format!("{stem}.{}", extension(source))),
            subtitles,
            poster_path,
            size_bytes,
            downloaded_at: now(),
            segments,
            anime,
            local_position_ticks: data.playback_position_ticks,
            local_played: data.played,
            item: without_secrets(item),
            ..Default::default()
        };
        if active.cancelled() {
            return Err(tr("téléchargement annulé", "download canceled").into());
        }
        // (put there since the name was chosen: not ours to replace)
        if download.file_path.exists() {
            return Err(tr("ce fichier existe déjà", "this file already exists").into());
        }
        std::fs::rename(&part, &download.file_path)
            .map_err(|e| trf!("écriture impossible : {e}", "could not write: {e}"))?;
        written.files.push(download.file_path.clone());
        let old = self.change(|list| {
            // watched here before, and deleted since: the server still has to be told
            let known = list.iter().find(|d| d.dirty && d.of(client.session()) && d.item.id == *item_id);
            if let Some(d) = known {
                download.dirty = true;
                (download.local_position_ticks, download.local_played, download.watched_at) =
                    (d.local_position_ticks, d.local_played, d.watched_at);
            }
            let old: Vec<Download> = list.extract_if(.., |d| d.is(&active.key)).collect();
            list.push(download);
            old
        })?;
        written.keep = true;
        // what is left of the one it replaces (its file was gone): nothing else knows them
        for f in old.iter().flat_map(Download::files).filter(|f| !written.files.contains(f)) {
            let _ = std::fs::remove_file(f);
        }
        let mut state = self.state();
        state.missing.remove(&active.key);
        if active.cancelled() {
            // given up while it was put in the list
            drop(state);
            self.delete(&active.key)?;
            return Err(tr("téléchargement annulé", "download canceled").into());
        }
        state.active.retain(|a| a.key != active.key);
        Ok(())
    }

    /// The download is no longer shown, before `delete` is called in the background.
    pub fn delete_soon(&self, key: &Key) {
        self.state().deleting.insert(key.clone());
    }

    /// Deletes a download and all its files. If that fails, it is shown again. Blocking.
    pub fn delete(&self, key: &Key) -> Result<(), String> {
        let result = self.delete_files(key);
        self.state().deleting.remove(key);
        result
    }

    fn delete_files(&self, key: &Key) -> Result<(), String> {
        let Some(d) = self.state().downloads.iter().find(|d| d.is(key)).cloned() else { return Ok(()) };
        for f in d.files() {
            match std::fs::remove_file(f) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    return Err(trf!("suppression impossible : {e}", "could not delete: {e}"));
                }
                _ => {}
            }
        }
        self.change(|list| {
            // (by its file too: it may have been downloaded again meanwhile)
            for d in list.iter_mut().filter(|o| o.is(key) && o.file_path == d.file_path) {
                d.deleted = true;
            }
            list.retain(|d| !d.deleted || d.dirty);
        })
    }

    // ------------------------------------------------------------ what was watched

    /// Title being played from here (`None`: no longer).
    pub fn set_playing(&self, item_id: Option<&str>) {
        self.state().playing = item_id.map(str::to_string);
    }

    /// A playback of a downloaded title is at `position` (seconds, as `duration`). Written on
    /// disk at once, to be sent to the server until `mark_synced` is given what is returned.
    pub fn record(&self, session: &Session, item_id: &str, position: f64, duration: f64) -> Option<Progress> {
        // (not started: this says nothing, and must not erase what was known)
        if position < 1. {
            return None;
        }
        let (ticks, played) = progress_at(position, duration);
        self.set_progress(session, item_id, ticks, played)
    }

    /// Marks a downloaded title as watched or not, from the start. Shown at once, written on
    /// disk just after, by another thread (`shutdown` waits for it).
    pub fn record_played(&self, session: &Session, item_id: &str, played: bool) -> Option<Progress> {
        let mark = self.mark(session, item_id, 0, played)?;
        {
            let mut state = self.state();
            mark.apply(&mut state.downloads);
            state.pending.push(mark.clone());
        }
        let this = self.clone();
        if std::thread::Builder::new().name("offline-index".into()).spawn(move || this.flush()).is_err() {
            self.flush();
        }
        Some(mark.progress)
    }

    /// The mark to put on a title, if it is among the downloads.
    fn mark(&self, session: &Session, item_id: &str, ticks: i64, played: bool) -> Option<Mark> {
        let mark = Mark {
            session: (session.server.clone(), session.user_id.clone()),
            item_id: item_id.into(),
            progress: Progress { position_ticks: ticks, played, watched_at: now() },
        };
        self.state().downloads.iter().any(|d| mark.concerns(d)).then_some(mark)
    }

    fn set_progress(&self, session: &Session, item_id: &str, ticks: i64, played: bool) -> Option<Progress> {
        let mark = self.mark(session, item_id, ticks, played)?;
        if let Err(e) = self.change(|list| mark.apply(list)) {
            eprintln!("Offline progress not saved: {e}");
        }
        Some(mark.progress)
    }

    /// The server knows `progress`; what was watched since still has to be sent.
    pub fn mark_synced(&self, session: &Session, item_id: &str, progress: &Progress) {
        self.settle(session, item_id, progress, None);
    }

    /// `progress` is settled with the server, whose own state replaces it if it is given.
    fn settle(&self, session: &Session, item_id: &str, progress: &Progress, server: Option<(i64, bool)>) {
        let concerned = |d: &Download| {
            d.of(session)
                && d.item.id == item_id
                && d.progress() == *progress
                && (d.dirty || server.is_some_and(|s| s != (d.local_position_ticks, d.local_played)))
        };
        if !self.state().downloads.iter().any(concerned) {
            return;
        }
        let r = self.change(|list| {
            for d in list.iter_mut().filter(|d| concerned(d)) {
                d.dirty = false;
                if let Some((ticks, played)) = server {
                    (d.local_position_ticks, d.local_played) = (ticks, played);
                }
            }
            list.retain(|d| !d.deleted || d.dirty);
        });
        if let Err(e) = r {
            eprintln!("Offline progress not saved: {e}");
        }
    }

    /// Something watched here is still to be sent for this account.
    pub fn has_unsent(&self, session: &Session) -> bool {
        self.state().downloads.iter().any(|d| d.of(session) && d.dirty)
    }

    /// Shows in `item` what was watched here and the server does not know yet.
    pub fn overlay(&self, session: &Session, item: &mut Item) {
        let state = self.state();
        if let Some(d) = state.downloads.iter().find(|d| d.dirty && d.of(session) && d.item.id == item.id) {
            d.show_progress(item);
        }
    }

    /// Sends the server what was watched without it, and learns what was watched elsewhere.
    /// Of the two, the last playback wins. Fails if the server cannot be reached: everything
    /// not sent is kept for the next time.
    pub fn sync(&self, client: &Client) -> Result<(), String> {
        let session = client.session();
        let mut known: Vec<(String, String, Progress, bool)> = Vec::new();
        {
            let state = self.state();
            for d in state.downloads.iter().filter(|d| d.of(session) && state.playing.as_ref() != Some(&d.item.id)) {
                if !known.iter().any(|k| k.0 == d.item.id) {
                    known.push((d.item.id.clone(), d.source_id.clone(), d.progress(), d.dirty));
                }
            }
        }
        let mut failed = Ok(());
        for batch in known.chunks(SYNC_BATCH) {
            let ids: Vec<String> = batch.iter().map(|k| k.0.clone()).collect();
            let items = client.items(&ids)?;
            for (id, source_id, progress, dirty) in batch {
                // (gone from the library, perhaps only for a moment)
                let Some(item) = items.iter().find(|i| i.id == *id) else { continue };
                let data = item.user_data.clone().unwrap_or_default();
                let elsewhere = data.last_played_date.as_deref().and_then(unix_time);
                if *dirty && elsewhere.is_none_or(|t| t <= progress.watched_at) {
                    match send(client, id, source_id, progress) {
                        Ok(()) => self.mark_synced(session, id, progress),
                        Err(e) => failed = Err(e), // (perhaps only this one)
                    }
                } else {
                    self.settle(session, id, progress, Some((data.playback_position_ticks, data.played)));
                }
            }
        }
        failed
    }
}

/// Tells the server how far a title was watched.
fn send(client: &Client, item_id: &str, source_id: &str, progress: &Progress) -> Result<(), String> {
    if progress.played || progress.position_ticks == 0 {
        return client.set_played(item_id, progress.played);
    }
    client.report_stopped(&PlaybackReport {
        item_id: item_id.into(),
        media_source_id: source_id.into(),
        play_session_id: Client::new_play_session_id(),
        position_ticks: progress.position_ticks,
        can_seek: true,
        play_method: "DirectPlay".into(),
        ..Default::default()
    })
}

/// Poster of a title, that of its series for an episode.
fn poster_url(client: &Client, item: &Item) -> Option<String> {
    let of_series = item.series_id.as_deref().filter(|_| item.kind == "Episode");
    match of_series {
        Some(series) => {
            Some(client.image_url(series, "Primary", item.series_primary_image_tag.as_deref(), POSTER_WIDTH))
        }
        None => Some(client.image_url(&item.id, "Primary", Some(item.image_tags.get("Primary")?), POSTER_WIDTH)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};

    /// Folder of a test, deleted at its end.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("lantern-offline-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn files(&self) -> Vec<String> {
            let mut names: Vec<_> = std::fs::read_dir(&self.0)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const SIZE: usize = 300_000;

    fn film() -> Vec<u8> {
        (0..SIZE).map(|i| (i % 251) as u8).collect()
    }

    /// Pretend server of the film "film", in two versions "v1" and "v2".
    #[derive(Default)]
    struct Server {
        /// Requests received: "GET /path?query", with "@start" for a range, then the body.
        asked: Mutex<Vec<String>>,
        /// The film is cut there by the first request of it.
        cut_at: Option<usize>,
        /// The film stops there, the connection staying open.
        stall_at: Option<usize>,
        /// The film is refused.
        refuse: bool,
        /// `UserData` of the film.
        user_data: &'static str,
    }

    impl Server {
        fn start(self) -> (Arc<Self>, Client) {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let session = Session {
                server: format!("http://{}", listener.local_addr().unwrap()),
                user_id: "user".into(),
                token: "top-secret".into(),
                ..Default::default()
            };
            let this = Arc::new(self);
            let server = this.clone();
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let server = server.clone();
                    std::thread::spawn(move || server.answer(stream.unwrap()));
                }
            });
            (this, Client::new(session))
        }

        fn asked(&self, what: &str) -> Vec<String> {
            lock(&self.asked).iter().filter(|a| a.contains(what)).cloned().collect()
        }

        fn answer(&self, stream: TcpStream) {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let head: Vec<String> =
                reader.by_ref().lines().map_while(Result::ok).take_while(|l| !l.is_empty()).collect();
            let Some(request) = head.first() else { return };
            let header = |name: &str| {
                head.iter().find_map(|l| l.to_lowercase().strip_prefix(name).map(|v| v.trim().to_string()))
            };
            let mut body = vec![0; header("content-length:").map_or(0, |l| l.parse().unwrap())];
            reader.read_exact(&mut body).unwrap();
            let start = header("range:").map(|r| r["bytes=".len()..].trim_end_matches('-').parse::<usize>().unwrap());
            let target = request.rsplit_once(' ').unwrap().0;
            let films = {
                let mut asked = lock(&self.asked);
                let at = start.map_or(String::new(), |s| format!("@{s}"));
                asked.push(format!("{target}{at} {}", String::from_utf8_lossy(&body)));
                asked.iter().filter(|a| a.contains("/stream?")).count()
            };
            if target.contains("/stream?") {
                return self.send_film(stream, start, films);
            }
            let item = format!(
                r#"{{"Id":"film","Name":"Film","Type":"Movie","RunTimeTicks":10000000000,"UserData":{},
                "ImageTags":{{"Primary":"t"}},"MediaSources":[
                {{"Id":"v1","Container":"mkv","Size":{SIZE},"TranscodingUrl":"/x?api_key=top-secret","MediaStreams":[
                  {{"Type":"Subtitle","Index":3,"IsExternal":true,"Codec":"ass","DeliveryUrl":"/s?api_key=top-secret"}},
                  {{"Type":"Subtitle","Index":4,"Codec":"subrip"}}]}},
                {{"Id":"v2","Path":"/films/Film.MP4"}}]}}"#,
                if self.user_data.is_empty() { "{}" } else { self.user_data }
            );
            let body = match target {
                t if t.starts_with("GET /Items/film?") => item,
                t if t.starts_with("GET /Items?") => format!(r#"{{"Items":[{item}]}}"#),
                t if t.contains("/Subtitles/3/0/Stream.ass") => "subtitle".into(),
                t if t.contains("/Images/Primary") => "poster".into(),
                t if t.contains("/MediaSegments/") => {
                    r#"{"Items":[{"Type":"Intro","StartTicks":1,"EndTicks":2}]}"#.into()
                }
                t if t.contains("/Ancestors") => "[]".into(),
                _ => String::new(),
            };
            let mut stream = stream;
            let _ =
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }

        fn send_film(&self, mut stream: TcpStream, start: Option<usize>, count: usize) {
            if self.refuse {
                let _ = write!(stream, "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                return;
            }
            let film = film();
            let from = start.unwrap_or(0);
            let head = match start {
                Some(s) => format!("206 Partial Content\r\nContent-Range: bytes {s}-{}/{SIZE}", SIZE - 1),
                None => "200 OK".into(),
            };
            let _ = write!(stream, "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", SIZE - from);
            let end = self.stall_at.or(self.cut_at.filter(|_| count == 1)).unwrap_or(SIZE);
            let _ = stream.write_all(&film[from..end]);
            if self.stall_at.is_some() {
                // until the client leaves
                let _ = stream.read(&mut [0]);
            }
        }
    }

    #[track_caller]
    fn wait_until(what: impl Fn() -> bool) {
        let start = std::time::Instant::now();
        while !what() {
            assert!(start.elapsed() < Duration::from_secs(20), "waited too long");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn film_item() -> Item {
        Item { id: "film".into(), name: "Film".into(), ..Default::default() }
    }

    /// Entry of the list, with its files, without any server.
    fn add(offline: &Offline, session: &Session, item: Item, size: u64) -> Key {
        let dir = &offline.0.dir;
        let file = |name: String| {
            std::fs::write(dir.join(&name), "x").unwrap();
            dir.join(name)
        };
        let d = Download {
            source_id: "v1".into(),
            server: session.server.clone(),
            user_id: session.user_id.clone(),
            file_path: file(format!("{}.mkv", item.id)),
            subtitles: vec![(3, "ass".into(), file(format!("{}.sub.3.ass", item.id)))],
            poster_path: Some(file(format!("{}.jpg", item.id))),
            size_bytes: size,
            item,
            ..Default::default()
        };
        let key = d.key();
        offline.change(|list| list.push(d)).unwrap();
        key
    }

    fn account(user: &str) -> Session {
        Session { server: "http://127.0.0.1:9".into(), user_id: user.into(), ..Default::default() }
    }

    #[test]
    fn a_download_is_complete_listed_and_holds_no_token() {
        let folder = Folder::new("complete");
        let (server, client) =
            Server { user_data: r#"{"PlaybackPositionTicks":50000000}"#, ..Default::default() }.start();
        let offline = Offline::open(folder.0.clone());
        offline.start(&client, &film_item(), "v1");
        wait_until(|| !offline.busy());
        assert_eq!(folder.files(), ["film.jpg", "film.mkv", "film.sub.3.ass", "index.json"]);
        assert_eq!(std::fs::read(folder.0.join("film.mkv")).unwrap(), film());
        assert!(!std::fs::read_to_string(folder.0.join("index.json")).unwrap().contains("top-secret"));
        assert!(server.asked("api_key").is_empty());

        // still there after a restart
        let d = Offline::open(folder.0.clone()).find(client.session(), "film", Some("v1")).unwrap();
        assert_eq!((d.item.name.as_str(), d.source().unwrap().media_streams.len()), ("Film", 2));
        assert_eq!(d.subtitles, [(3, "ass".to_string(), folder.0.join("film.sub.3.ass"))]);
        assert_eq!(d.size_bytes, SIZE as u64 + 8 + 6);
        assert_eq!((d.local_position_ticks, d.dirty, d.segments.len()), (50_000_000, false, 1));
        assert_eq!(d.watched_item().progress(), Some(0.005));
    }

    #[test]
    fn a_download_goes_on_where_the_connection_was_cut() {
        let folder = Folder::new("cut");
        let (server, client) = Server { cut_at: Some(100_000), ..Default::default() }.start();
        let offline = Offline::open(folder.0.clone());
        offline.start(&client, &film_item(), "v1");
        wait_until(|| !offline.busy());
        assert_eq!(std::fs::read(folder.0.join("film.mkv")).unwrap(), film());
        let asked = server.asked("/stream?");
        assert_eq!(asked.len(), 2);
        assert!(asked[1].contains("@100000"), "{asked:?}");
    }

    #[test]
    fn two_versions_have_their_own_files() {
        let folder = Folder::new("versions");
        let (_, client) = Server::default().start();
        let offline = Offline::open(folder.0.clone());
        offline.start(&client, &film_item(), "v1");
        wait_until(|| !offline.busy());
        offline.start(&client, &film_item(), "v2");
        wait_until(|| !offline.busy());
        let file = |v| offline.find(client.session(), "film", Some(v)).unwrap().file_path;
        assert_eq!((file("v1"), file("v2")), (folder.0.join("film.mkv"), folder.0.join("film-2.mp4")));
    }

    #[test]
    fn a_cancelled_download_leaves_nothing() {
        let folder = Folder::new("cancel");
        let (_, client) = Server { stall_at: Some(100_000), ..Default::default() }.start();
        let offline = Offline::open(folder.0.clone());
        offline.start(&client, &film_item(), "v1");
        let key = Key::new(client.session(), "film", "v1");
        let active = offline.active_one(&key).unwrap();
        wait_until(|| active.bytes().0 >= 100_000);
        assert!(folder.files().contains(&"film.part".to_string()));
        assert_eq!(active.bytes().1, SIZE as u64);
        offline.cancel(&key);
        assert!(offline.active(client.session()).is_empty() && !offline.busy());
        // (the thread notices it with the next bytes, or within a few seconds: here, the end
        // of the app)
        offline.shutdown();
        assert!(!folder.files().contains(&"film.part".to_string()));
        assert_eq!(offline.count(client.session()), 0);
    }

    #[test]
    fn a_cancelled_thread_deletes_what_it_wrote() {
        let folder = Folder::new("cancelled-thread");
        let (server, client) = Server::default().start();
        let offline = Offline::open(folder.0.clone());
        let key = Key::new(client.session(), "film", "v1");
        let active = Active {
            key,
            item: film_item(),
            received: Default::default(),
            total: Default::default(),
            waiting: Default::default(),
            cancel: Arc::new(AtomicBool::new(true)),
            error: Default::default(),
        };
        assert!(offline.download(&client, &active, "film").is_err());
        assert!(folder.files().is_empty(), "{:?}", folder.files());
        assert!(server.asked("/stream?").is_empty());
    }

    #[test]
    fn a_failed_download_leaves_no_file_and_can_be_forgotten() {
        let folder = Folder::new("failed");
        let (_, client) = Server { refuse: true, ..Default::default() }.start();
        let offline = Offline::open(folder.0.clone());
        offline.start(&client, &film_item(), "v1");
        wait_until(|| !offline.busy());
        let failed = &offline.active(client.session())[0];
        assert!(failed.error().unwrap().contains("403"));
        assert!(folder.files().is_empty(), "{:?}", folder.files());
        offline.cancel(&failed.key);
        assert!(offline.active(client.session()).is_empty());
    }

    #[test]
    fn abandoned_parts_are_deleted_at_startup() {
        let folder = Folder::new("parts");
        for (name, age) in [("old.part", 3600), ("recent.part", 0), ("old.mkv", 3600)] {
            let file = std::fs::File::create(folder.0.join(name)).unwrap();
            file.set_modified(SystemTime::now() - Duration::from_secs(age)).unwrap();
        }
        Offline::open(folder.0.clone());
        assert_eq!(folder.files(), ["old.mkv", "recent.part"]);
    }

    #[test]
    fn an_unreadable_index_is_put_aside() {
        let folder = Folder::new("unreadable");
        std::fs::write(folder.0.join("index.json"), "[{").unwrap();
        assert_eq!(Offline::open(folder.0.clone()).count(&account("a")), 0);
        assert_eq!(folder.files(), ["index.json.bad"]);
    }

    #[test]
    fn an_index_the_disk_does_not_give_is_left_alone() {
        let folder = Folder::new("disk-error");
        // (a folder in its place: reading it fails, whoever runs the test)
        std::fs::create_dir(folder.0.join("index.json")).unwrap();
        let offline = Offline::open(folder.0.clone());
        assert_eq!(folder.files(), ["index.json"]);
        assert!(offline.change(|list| list.clear()).is_err());
        // back again: nothing was lost
        std::fs::remove_dir(folder.0.join("index.json")).unwrap();
        let kept = Download { item: film_item(), source_id: "v1".into(), ..Default::default() };
        write_index(&folder.0, &[kept]).unwrap();
        offline.change(|_| ()).unwrap();
        assert_eq!(offline.state().downloads.len(), 1);
        assert_eq!(folder.files(), ["index.json"]);
    }

    #[test]
    fn a_download_never_replaces_a_file_the_list_does_not_know() {
        let folder = Folder::new("unknown-file");
        std::fs::write(folder.0.join("film.mkv"), "precious").unwrap();
        let (_, client) = Server::default().start();
        let offline = Offline::open(folder.0.clone());
        offline.start(&client, &film_item(), "v1");
        wait_until(|| !offline.busy());
        assert_eq!(std::fs::read(folder.0.join("film.mkv")).unwrap(), b"precious");
        let d = offline.find(client.session(), "film", Some("v1")).unwrap();
        assert_eq!(d.file_path, folder.0.join("film-2.mkv"));
    }

    #[test]
    fn a_stalled_download_stops_soon_after_it_is_cancelled() {
        let folder = Folder::new("stalled");
        let (_, client) = Server { stall_at: Some(100_000), ..Default::default() }.start();
        let offline = Offline::open(folder.0.clone());
        // two run, the third waits for its turn
        let keys = ["a", "b", "c"].map(|id| Key::new(client.session(), "film", id));
        let turn = |key: &Key| Active {
            key: Key { source_id: "v1".into(), ..key.clone() },
            item: film_item(),
            received: Default::default(),
            total: Default::default(),
            waiting: AtomicBool::new(true),
            cancel: Default::default(),
            error: Default::default(),
        };
        let all: Vec<_> = keys.iter().map(|k| Arc::new(turn(k))).collect();
        let threads: Vec<_> = all
            .iter()
            .map(|a| {
                let (offline, client, a) = (offline.clone(), client.clone(), a.clone());
                std::thread::spawn(move || offline.run(&client, &a))
            })
            .collect();
        wait_until(|| all.iter().filter(|a| a.bytes().0 >= 100_000).count() == PARALLEL);
        assert_eq!(all.iter().filter(|a| a.waiting()).count(), 1);
        let start = std::time::Instant::now();
        all.iter().for_each(|a| a.cancel.store(true, Ordering::Relaxed));
        offline.0.turn.notify_all();
        threads.into_iter().for_each(|t| t.join().unwrap());
        assert!(start.elapsed() < Duration::from_secs(9), "{:?}", start.elapsed());
        assert!(folder.files().is_empty(), "{:?}", folder.files());
    }

    #[test]
    fn deleting_removes_every_file_and_frees_the_space() {
        let folder = Folder::new("delete");
        let offline = Offline::open(folder.0.clone());
        let (a, b) = (account("a"), account("b"));
        let key = add(&offline, &a, film_item(), 1000);
        add(&offline, &a, Item { id: "other".into(), ..Default::default() }, 200);
        add(&offline, &b, Item { id: "theirs".into(), ..Default::default() }, 30);
        let usage = || (offline.snapshot(&a).mine, offline.snapshot(&a).others);
        assert_eq!(usage(), (1200, 30));
        offline.delete(&key).unwrap();
        assert_eq!(usage(), (200, 30));
        assert!(!folder.files().iter().any(|f| f.starts_with("film")));
        assert_eq!(Offline::open(folder.0.clone()).count(&a), 1);
    }

    #[test]
    fn a_mark_set_by_hand_is_shown_at_once_and_written_just_after() {
        let folder = Folder::new("mark");
        let offline = Offline::open(folder.0.clone());
        let a = account("a");
        add(&offline, &a, film_item(), 1);
        let on_disk = || read_index(&folder.0).ok().unwrap()[0].local_played;
        {
            // the index is being written by someone else: nothing waits for it
            let _disk = lock(&offline.0.disk);
            assert!(offline.record_played(&a, "film", true).is_some());
            assert!(offline.record_played(&a, "unknown", true).is_none());
            let d = &offline.snapshot(&a).done[0].0;
            assert!(d.local_played && d.dirty);
            assert!(!on_disk());
        }
        wait_until(on_disk);
        // the last one wins, and the end of the app waits for it
        offline.record_played(&a, "film", true).unwrap();
        let last = offline.record_played(&a, "film", false).unwrap();
        offline.shutdown();
        assert!(!on_disk() && offline.state().pending.is_empty());
        offline.mark_synced(&a, "film", &last);
        assert!(!Offline::open(folder.0.clone()).has_unsent(&a));
    }

    #[test]
    fn a_change_does_not_lose_the_marks_still_to_be_written() {
        let folder = Folder::new("pending");
        let offline = Offline::open(folder.0.clone());
        let a = account("a");
        add(&offline, &a, film_item(), 1);
        let mark = |played| offline.mark(&a, "film", 0, played).unwrap();
        // (made before the state is locked: `mark` looks at it too)
        let (first, second) = (mark(true), mark(false));
        offline.state().pending.push(first);
        // another one comes while the index is being written
        offline
            .change(|list| {
                assert!(list[0].local_played);
                offline.state().pending.push(second);
            })
            .unwrap();
        assert!(read_index(&folder.0).ok().unwrap()[0].local_played);
        assert!(!offline.find(&a, "film", None).unwrap().local_played);
        assert_eq!(offline.state().pending.len(), 1);
        offline.flush();
        assert!(!read_index(&folder.0).ok().unwrap()[0].local_played);
    }

    #[test]
    fn a_download_being_deleted_is_hidden_and_the_end_of_the_app_finishes_it() {
        let folder = Folder::new("delete-soon");
        let offline = Offline::open(folder.0.clone());
        let a = account("a");
        let key = add(&offline, &a, film_item(), 10);
        offline.delete_soon(&key);
        assert!(!offline.has(&key) && offline.version(&a, "film").is_none() && offline.poster(&a, "film").is_none());
        let seen = offline.snapshot(&a);
        assert!(seen.done.is_empty() && seen.mine == 0);
        assert_eq!(offline.count(&a), 0);
        assert!(folder.files().contains(&"film.mkv".to_string()));
        offline.shutdown();
        assert_eq!(folder.files(), ["index.json"]);
        assert!(offline.state().deleting.is_empty());
    }

    #[test]
    fn a_file_deleted_by_something_else_can_be_downloaded_again() {
        let folder = Folder::new("gone");
        let (_, client) = Server::default().start();
        let offline = Offline::open(folder.0.clone());
        let session = client.session().clone();
        let key = add(&offline, &session, film_item(), 10);
        assert!(!offline.check_files());
        assert!(offline.has(&key) && offline.snapshot(&session).done[0].1);
        std::fs::remove_file(folder.0.join("film.mkv")).unwrap();
        assert!(offline.check_files());
        assert!(!offline.has(&key) && !offline.snapshot(&session).done[0].1);

        offline.start(&client, &film_item(), "v1");
        wait_until(|| !offline.busy());
        assert!(offline.has(&key));
        let done = offline.snapshot(&session).done;
        assert_eq!((done.len(), done[0].1), (1, true));
        assert!(done[0].0.file_path.is_file());
        // nothing is left of the old one: the film, its poster, its subtitle, the index
        assert_eq!(folder.files().len(), 4, "{:?}", folder.files());
    }

    #[test]
    fn progress_is_kept_until_the_server_knows() {
        let folder = Folder::new("dirty");
        let offline = Offline::open(folder.0.clone());
        let a = account("a");
        add(&offline, &a, Item { run_time_ticks: Some(10_000_000_000), ..film_item() }, 1);
        assert!(offline.record(&a, "film", 0., 1000.).is_none()); // not started
        assert!(offline.record(&a, "unknown", 10., 1000.).is_none());
        assert!(offline.record(&account("b"), "film", 10., 1000.).is_none());
        let first = offline.record(&a, "film", 100., 1000.).unwrap();
        let second = offline.record(&a, "film", 250., 1000.).unwrap();

        // the answer to an older progress does not settle the last one
        offline.mark_synced(&a, "film", &first);
        let again = Offline::open(folder.0.clone());
        assert!(again.has_unsent(&a) && !again.has_unsent(&account("b")));
        let mut item = film_item();
        item.run_time_ticks = Some(10_000_000_000);
        again.overlay(&a, &mut item);
        assert_eq!((item.resume_secs(), item.progress(), item.played()), (250., Some(0.25), false));
        offline.mark_synced(&a, "film", &second);
        assert!(!offline.has_unsent(&a));

        // the end counts as watched, from the start next time
        offline.record(&a, "film", 950., 1000.).unwrap();
        let item = offline.find(&a, "film", None).unwrap().watched_item();
        assert_eq!((item.resume_secs(), item.played()), (0., true));
    }

    #[test]
    fn sync_sends_what_was_watched_offline() {
        let folder = Folder::new("sync");
        let (server, client) =
            Server { user_data: r#"{"LastPlayedDate":"2020-01-01T00:00:00.0000000Z"}"#, ..Default::default() }.start();
        let session = client.session().clone();
        let offline = Offline::open(folder.0.clone());
        let key = add(&offline, &session, film_item(), 1);
        offline.record(&session, "film", 100., 1000.).unwrap();
        // deleted meanwhile: nowhere to be seen, but still to be told
        offline.delete(&key).unwrap();
        assert_eq!((offline.count(&session), offline.has_unsent(&session)), (0, true));

        offline.set_playing(Some("film"));
        offline.sync(&client).unwrap();
        assert!(offline.has_unsent(&session), "being played");
        offline.set_playing(None);
        offline.sync(&client).unwrap();
        let sent = server.asked("/Sessions/Playing/Stopped");
        assert_eq!(sent.len(), 1);
        assert!(sent[0].contains(r#""PositionTicks": 1000000000"#), "{}", sent[0]);
        assert!(!offline.has_unsent(&session));
        assert!(read_index(&folder.0).is_ok_and(|l| l.is_empty()));

        // watched to the end
        add(&offline, &session, film_item(), 1);
        offline.record(&session, "film", 990., 1000.).unwrap();
        offline.sync(&client).unwrap();
        assert_eq!(server.asked("POST /UserPlayedItems/film").len(), 1);
        assert!(!offline.has_unsent(&session));
    }

    #[test]
    fn a_later_playback_elsewhere_wins() {
        let folder = Folder::new("elsewhere");
        let (server, client) = Server {
            user_data: r#"{"PlaybackPositionTicks":70,"LastPlayedDate":"2100-01-01T00:00:00Z"}"#,
            ..Default::default()
        }
        .start();
        let session = client.session().clone();
        let offline = Offline::open(folder.0.clone());
        add(&offline, &session, film_item(), 1);
        offline.record(&session, "film", 100., 1000.).unwrap();
        offline.sync(&client).unwrap();
        assert!(server.asked("POST").is_empty());
        let d = offline.find(&session, "film", None).unwrap();
        assert_eq!((d.local_position_ticks, d.dirty), (70, false));
    }

    #[test]
    fn without_the_server_nothing_is_lost() {
        let folder = Folder::new("unreachable");
        // (a port nobody listens to any more)
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let session = Session { server: format!("http://127.0.0.1:{port}"), ..account("a") };
        let offline = Offline::open(folder.0.clone());
        add(&offline, &session, film_item(), 1);
        offline.record(&session, "film", 100., 1000.).unwrap();
        assert!(offline.sync(&Client::new(session.clone())).is_err());
        assert!(Offline::open(folder.0.clone()).has_unsent(&session));
    }

    #[test]
    fn the_next_episode_is_the_one_that_directly_follows() {
        let folder = Folder::new("next");
        let offline = Offline::open(folder.0.clone());
        let a = account("a");
        let episode = |season, number| Item {
            id: format!("s{season}e{number}"),
            series_id: Some("series".into()),
            parent_index_number: Some(season),
            index_number: Some(number),
            ..Default::default()
        };
        for (s, e) in [(1, 1), (1, 2), (1, 4), (2, 1)] {
            add(&offline, &a, episode(s, e), 1);
        }
        let next = |s, e| offline.next_episode(&a, &episode(s, e)).map(|i| i.id);
        assert_eq!(next(1, 1).as_deref(), Some("s1e2"));
        assert_eq!(next(1, 2), None); // the third one is missing
        assert_eq!(next(1, 4).as_deref(), Some("s2e1"));
        assert_eq!(next(2, 1), None);
        // a deleted episode, kept only until the server is told, no longer counts
        offline.record(&a, "s1e4", 100., 1000.).unwrap();
        offline.delete(&Key::new(&a, "s1e4", "v1")).unwrap();
        assert!(offline.state().downloads.iter().any(|d| d.item.id == "s1e4" && d.deleted));
        assert_eq!(next(1, 2).as_deref(), Some("s2e1"));
    }

    #[test]
    fn file_names_come_out_safe() {
        assert_eq!(safe("../../a-b1"), "a-b1");
        let ext = |path: Option<&str>, container: Option<&str>| {
            let own = |s: Option<&str>| s.map(str::to_string);
            extension(&MediaSource { path: own(path), container: own(container), ..Default::default() })
        };
        assert_eq!(ext(Some("/films/A.B.MKV"), None), "mkv");
        assert_eq!(ext(Some("D:\\films.old\\film"), Some("mov,mp4,m4a")), "mov");
        assert_eq!(ext(None, Some("../x")), "x");
        assert_eq!(ext(Some("film.part"), None), "mkv");
    }

    #[test]
    fn dates_of_the_server_are_read() {
        assert_eq!(unix_time("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(unix_time("2024-02-29T12:30:05.1234567Z"), Some(1_709_209_805));
        assert_eq!(unix_time("2024-02-29T14:30:05.1234567+02:00"), Some(1_709_209_805));
        assert_eq!(unix_time("2024-02-29T07:30:05-0500"), Some(1_709_209_805));
        assert_eq!(unix_time("nonsense"), None);
        assert_eq!(unix_time("1969-12-31T23:59:59Z"), None);
    }
}
