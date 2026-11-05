//! Historique des médias ouverts : un chemin ou une URL par ligne dans
//! `$XDG_STATE_HOME/gpui-player/recent.txt` (par défaut `~/.local/state/…`).
//! La position de lecture, elle, est mémorisée par mpv (watch-later).

use std::path::PathBuf;

const MAX: usize = 12;

fn file() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    Some(base.join("gpui-player/recent.txt"))
}

pub fn load() -> Vec<String> {
    file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .map(|s| s.lines().filter(|l| !l.trim().is_empty()).map(String::from).take(MAX).collect())
        .unwrap_or_default()
}

/// Place `source` en tête de liste et sauvegarde. Renvoie la nouvelle liste.
pub fn push(source: &str) -> Vec<String> {
    let mut list = load();
    list.retain(|s| s != source);
    list.insert(0, source.to_string());
    list.truncate(MAX);
    if let Some(f) = file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, list.join("\n"));
    }
    list
}

pub fn remove(source: &str) -> Vec<String> {
    let mut list = load();
    list.retain(|s| s != source);
    if let Some(f) = file() {
        let _ = std::fs::write(f, list.join("\n"));
    }
    list
}

/// Nom lisible : nom de fichier sans extension, ou l'URL raccourcie.
pub fn display_name(source: &str) -> String {
    if source.contains("://") {
        return source.split("://").nth(1).unwrap_or(source).trim_end_matches('/').to_string();
    }
    let p = std::path::Path::new(source);
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| source.to_string())
}

/// Dossier parent (pour un fichier local), affiché en sous-titre.
pub fn location(source: &str) -> String {
    if source.contains("://") {
        return "En ligne".into();
    }
    let p = std::path::Path::new(source);
    let parent = p.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    match std::env::var("HOME") {
        Ok(home) if parent.starts_with(&home) => parent.replacen(&home, "~", 1),
        _ => parent,
    }
}
