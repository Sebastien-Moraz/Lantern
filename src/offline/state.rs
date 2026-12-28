//! What the running app knows: downloads under way, the list, and what the page shows of them.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::progress::Mark;
use super::{Download, Key, lock};
use crate::jellyfin::{Item, Session};

/// A download under way, waiting for its turn, or failed.
pub struct Active {
    pub key: Key,
    pub item: Item,
    pub(super) received: AtomicU64,
    /// 0: not known.
    pub(super) total: AtomicU64,
    pub(super) waiting: AtomicBool,
    pub(super) cancel: Arc<AtomicBool>,
    pub(super) error: Mutex<Option<String>>,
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

    pub(super) fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

#[derive(Default)]
pub(super) struct State {
    pub(super) downloads: Vec<Download>,
    pub(super) active: Vec<Arc<Active>>,
    /// File names taken by the running threads, those of cancelled downloads included.
    pub(super) stems: HashSet<String>,
    pub(super) running: usize,
    /// Title being played: its progress is not to be sent by `sync`.
    pub(super) playing: Option<String>,
    /// Marks already in `downloads`, still to be written in the index.
    pub(super) pending: Vec<Mark>,
    /// Being deleted (`delete_soon`): no longer shown.
    pub(super) deleting: HashSet<Key>,
    /// Their file is gone from the disk (see `check_files`).
    pub(super) missing: HashSet<Key>,
}

impl State {
    pub(super) fn active_of(&self, session: &Session) -> Vec<Arc<Active>> {
        let of = |a: &&Arc<Active>| a.key.server == session.server && a.key.user_id == session.user_id;
        self.active.iter().filter(of).cloned().collect()
    }

    /// Downloads of the account that are to be shown.
    pub(super) fn shown<'a>(&'a self, session: &'a Session) -> impl Iterator<Item = &'a Download> {
        self.downloads.iter().filter(move |d| d.of(session) && self.is_shown(d))
    }

    pub(super) fn is_shown(&self, d: &Download) -> bool {
        !d.deleted && (self.deleting.is_empty() || !self.deleting.contains(&d.key()))
    }

    /// Is this download there, as far as is known, file included?
    pub(super) fn holds(&self, key: &Key) -> bool {
        !self.missing.contains(key) && self.downloads.iter().any(|d| d.is(key) && self.is_shown(d))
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
