//! App directories: the XDG standard on Linux, the user profile on Windows.

use std::path::PathBuf;
use std::sync::OnceLock;

const APP: &str = "lantern";
/// Name of the directories before the app was called Lantern.
#[cfg(not(windows))]
const OLD_APP: &str = "gpui-player";

/// `$var/lantern`, or `~/<fallback>/lantern` if the variable is not set.
#[cfg(not(windows))]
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

/// Windows: `%APPDATA%\Lantern` (state, data) and `%LOCALAPPDATA%\Lantern` (cache).
/// The XDG variable still wins when it is set (tests).
#[cfg(windows)]
fn xdg(var: &str, _fallback: &str) -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os(var) {
        return Some(PathBuf::from(dir).join(APP));
    }
    let base = if var == "XDG_CACHE_HOME" { "LOCALAPPDATA" } else { "APPDATA" };
    Some(PathBuf::from(std::env::var_os(base)?).join("Lantern"))
}

// (looked up once: some are asked for on every frame, by the shaders menu)

/// Cache (catalog images): `~/.cache/lantern`.
pub fn cache_dir() -> Option<PathBuf> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| xdg("XDG_CACHE_HOME", ".cache")).clone()
}

/// Persistent state (recents, chosen shaders): `~/.local/state/lantern`.
pub fn state_dir() -> Option<PathBuf> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| xdg("XDG_STATE_HOME", ".local/state")).clone()
}

/// Data (extracted shaders): `~/.local/share/lantern`.
pub fn data_dir() -> Option<PathBuf> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| xdg("XDG_DATA_HOME", ".local/share")).clone()
}

/// The user's data directory, shared by all apps (`~/.local/share`):
/// launchers and icons are stored there.
#[cfg(target_os = "linux")]
pub fn user_data_home() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
}

/// Creates (or truncates) a file that only the user can read: it holds the account token.
pub fn create_private(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    // (Windows: the profile folder is already private to the user)
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}
