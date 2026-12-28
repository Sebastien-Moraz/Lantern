//! Downloading a title with its subtitles and poster, giving up, and deleting.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::{Active, Download, Key, Offline, lock, now};
use crate::i18n::tr;
use crate::jellyfin::{Client, Item, MediaSource, MediaStream, Session};

/// Downloads under way at the same time; the others wait for their turn.
pub(super) const PARALLEL: usize = 2;
const POSTER_WIDTH: u32 = 400;

/// Text received from the server, safe in a file name.
pub(super) fn safe(text: &str) -> String {
    text.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(64).collect()
}

/// Extension of the file: that of its path on the server, otherwise its container.
pub(super) fn extension(source: &MediaSource) -> String {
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
    // ------------------------------------------------------------ downloading

    /// Downloads the version `source_id` of `item` in the background, if the user is allowed to.
    pub fn start(&self, client: &Client, item: &Item, source_id: &str) {
        if !item.can_download {
            return;
        }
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
    pub(super) fn run(&self, client: &Client, active: &Active) {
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

    pub(super) fn download(&self, client: &Client, active: &Active, stem: &str) -> Result<(), String> {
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
        size_bytes += client.download(source_id, &mut file, &progress, &active.cancel)?;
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
