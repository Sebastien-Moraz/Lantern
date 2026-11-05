//! Dossiers de l'appli, selon la norme XDG.

use std::path::PathBuf;

const APP: &str = "gpui-player";

/// `$var/gpui-player`, ou `~/<fallback>/gpui-player` si la variable n'est pas définie.
fn xdg(var: &str, fallback: &str) -> Option<PathBuf> {
    let base = std::env::var_os(var)
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(fallback)))?;
    Some(base.join(APP))
}

/// État persistant (récents, shaders choisis) : `~/.local/state/gpui-player`.
pub fn state_dir() -> Option<PathBuf> {
    xdg("XDG_STATE_HOME", ".local/state")
}

/// Données (shaders extraits) : `~/.local/share/gpui-player`.
pub fn data_dir() -> Option<PathBuf> {
    xdg("XDG_DATA_HOME", ".local/share")
}
