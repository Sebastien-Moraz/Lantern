//! What is there: the lists and look-ups of the interface.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use super::{Active, Download, Key, Offline, Snapshot};
use crate::jellyfin::{Item, Session};

impl Offline {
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
}
