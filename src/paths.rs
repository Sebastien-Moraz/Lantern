//! App directories, following the XDG standard.

use std::path::PathBuf;

const APP: &str = "lantern";
/// Name of the directories before the app was called Lantern.
const OLD_APP: &str = "gpui-player";

/// `$var/lantern`, or `~/<fallback>/lantern` if the variable is not set.
fn xdg(var: &str, fallback: &str) -> Option<PathBuf> {
    let base = std::env::var_os(var)
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(fallback)))?;
    let dir = base.join(APP);
    // directory under the old name: we take it over as is (session, preferences, cache)
    let old = base.join(OLD_APP);
    if !dir.exists() && old.is_dir() {
        let _ = std::fs::rename(&old, &dir);
    }
    Some(dir)
}

/// Cache (catalog images): `~/.cache/lantern`.
pub fn cache_dir() -> Option<PathBuf> {
    xdg("XDG_CACHE_HOME", ".cache")
}

/// Persistent state (recents, chosen shaders): `~/.local/state/lantern`.
pub fn state_dir() -> Option<PathBuf> {
    xdg("XDG_STATE_HOME", ".local/state")
}

/// Data (extracted shaders): `~/.local/share/lantern`.
pub fn data_dir() -> Option<PathBuf> {
    xdg("XDG_DATA_HOME", ".local/share")
}

/// The user's data directory, shared by all apps (`~/.local/share`):
/// launchers and icons are stored there.
pub fn user_data_home() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
}
