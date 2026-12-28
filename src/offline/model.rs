//! What is kept of a download, as the index holds it.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::jellyfin::{Item, MediaSegment, MediaSource, Session};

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

    pub(super) fn is(&self, key: &Key) -> bool {
        self.item.id == key.item_id
            && self.source_id == key.source_id
            && self.user_id == key.user_id
            && self.server == key.server
    }

    pub(super) fn of(&self, session: &Session) -> bool {
        self.server == session.server && self.user_id == session.user_id
    }

    pub fn source(&self) -> Option<&MediaSource> {
        self.item.media_sources.iter().find(|s| s.id == self.source_id)
    }

    pub(super) fn progress(&self) -> Progress {
        Progress { position_ticks: self.local_position_ticks, played: self.local_played, watched_at: self.watched_at }
    }

    /// Its record, watched as far as it was here.
    pub fn watched_item(&self) -> Item {
        let mut item = self.item.clone();
        self.show_progress(&mut item);
        item
    }

    pub(super) fn show_progress(&self, item: &mut Item) {
        let percentage = item.run_time_ticks.filter(|t| *t > 0 && self.local_position_ticks > 0);
        let data = item.user_data.get_or_insert_default();
        data.playback_position_ticks = self.local_position_ticks;
        data.played = self.local_played;
        data.played_percentage = percentage.map(|t| self.local_position_ticks as f64 * 100. / t as f64);
    }

    pub(super) fn files(&self) -> impl Iterator<Item = &PathBuf> {
        std::iter::once(&self.file_path).chain(self.subtitles.iter().map(|s| &s.2)).chain(&self.poster_path)
    }
}
