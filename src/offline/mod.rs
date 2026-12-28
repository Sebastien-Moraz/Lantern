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

mod download;
mod index;
mod model;
mod progress;
mod query;
mod state;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub use download::subtitle_format;
pub use model::{Download, Key, Progress};
pub use state::{Active, Snapshot};

use index::{Unread, index_file, read_index};
use state::State;

/// A `.part` file untouched for this long belongs to no running download.
const ABANDONED: Duration = Duration::from_secs(60);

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
}
