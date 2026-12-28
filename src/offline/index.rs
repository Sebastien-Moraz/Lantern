//! The index on disk: read, written whole, and changed under its lock.

use std::path::{Path, PathBuf};

use super::{Download, Offline, lock};

pub(super) fn index_file(dir: &Path) -> PathBuf {
    dir.join("index.json")
}

/// Why the list could not be read.
pub(super) enum Unread {
    /// There is none.
    Missing,
    /// The disk did not answer: the file may be perfectly good.
    Disk(std::io::Error),
    /// It does not hold a list.
    Invalid,
}

pub(super) fn read_index(dir: &Path) -> Result<Vec<Download>, Unread> {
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
pub(super) fn write_index(dir: &Path, downloads: &[Download]) -> Result<(), String> {
    let bytes = serde_json::to_vec(downloads).map_err(|e| list_error(e.into()))?;
    crate::prefs::write_atomic(&index_file(dir), &bytes).map_err(list_error)
}

impl Offline {
    /// Changes the list, on disk first (read again: another window may have changed it).
    /// Not to be called with the state locked, nor by the interface.
    pub(super) fn change<R>(&self, change: impl FnOnce(&mut Vec<Download>) -> R) -> Result<R, String> {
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
    pub(super) fn flush(&self) {
        if self.state().pending.is_empty() {
            return;
        }
        if let Err(e) = self.change(|_| ()) {
            eprintln!("Offline progress not saved: {e}");
        }
    }
}
