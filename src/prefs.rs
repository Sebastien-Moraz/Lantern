//! Préférences (page « Préférences ») : enregistrées dans
//! `~/.local/state/gpui-player/prefs.json`, appliquées à chaque nouvelle lecture.
//! La qualité Jellyfin et les shaders gardent leur propre fichier (déjà existants).

use std::sync::RwLock;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum AudioLang {
    #[default]
    French,
    Japanese,
    English,
}

impl AudioLang {
    pub const ALL: [(AudioLang, &'static str); 3] =
        [(AudioLang::French, "Français"), (AudioLang::Japanese, "Japonais"), (AudioLang::English, "Anglais")];

    /// Liste `alang` de mpv : la langue choisie d'abord, puis les autres.
    pub fn mpv_alang(self) -> &'static str {
        match self {
            AudioLang::French => "fr,fre,fra,ja,jpn,en,eng",
            AudioLang::Japanese => "ja,jpn,fr,fre,fra,en,eng",
            AudioLang::English => "en,eng,fr,fre,fra,ja,jpn",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum SubPref {
    None,
    #[default]
    French,
    /// Seulement les sous-titres « forcés » (passages dans une autre langue).
    ForcedOnly,
    English,
}

impl SubPref {
    pub const ALL: [(SubPref, &'static str); 4] = [
        (SubPref::None, "Aucun"),
        (SubPref::French, "Français"),
        (SubPref::ForcedOnly, "Forcés seuls"),
        (SubPref::English, "Anglais"),
    ];
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum StartPage {
    #[default]
    Home,
    LastLibrary,
    Local,
}

impl StartPage {
    pub const ALL: [(StartPage, &'static str); 3] = [
        (StartPage::Home, "Accueil"),
        (StartPage::LastLibrary, "Dernière bibliothèque"),
        (StartPage::Local, "Fichiers locaux"),
    ];
}

/// Couleurs d'accent proposées (la première est celle par défaut).
pub const ACCENTS: [u32; 7] = [0x3FD0F2, 0xE50914, 0xFF7A3D, 0xC8F03C, 0xA78BFA, 0xFF6FB5, 0xF3F5F7];

/// Délais de masquage des contrôles proposés (ms).
pub const HIDE_DELAYS: [(u32, &str); 3] = [(1500, "1,5 s"), (3000, "3 s"), (5000, "5 s")];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Couleur du lecteur (barre d'avancement, bouton principal, sélection).
    pub accent: u32,
    pub audio_lang: AudioLang,
    pub subtitles: SubPref,
    pub speed: f64,
    /// Shaders seulement pour la bibliothèque des animés.
    pub anime_only_shaders: bool,
    /// Reprendre là où on s'est arrêté (sinon toujours du début).
    pub resume: bool,
    pub auto_skip_intro: bool,
    /// À la fin d'un épisode, lancer le suivant.
    pub autoplay_next: bool,
    /// Délai d'inactivité avant de masquer les contrôles (ms).
    pub hide_after_ms: u32,
    pub start_page: StartPage,
    /// Dernière bibliothèque ouverte (pour `StartPage::LastLibrary`).
    pub last_library: Option<String>,
    pub start_fullscreen: bool,
    pub stats_at_launch: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            accent: ACCENTS[0],
            audio_lang: AudioLang::French,
            subtitles: SubPref::French,
            speed: 1.,
            anime_only_shaders: false,
            resume: true,
            auto_skip_intro: false,
            autoplay_next: true,
            hide_after_ms: 1500,
            start_page: StartPage::Home,
            last_library: None,
            start_fullscreen: false,
            stats_at_launch: false,
        }
    }
}

static PREFS: RwLock<Option<Prefs>> = RwLock::new(None);

fn file() -> Option<std::path::PathBuf> {
    Some(crate::paths::state_dir()?.join("prefs.json"))
}

/// Préférences courantes (lues sur le disque au premier appel).
pub fn get() -> Prefs {
    if let Some(p) = PREFS.read().unwrap().as_ref() {
        return p.clone();
    }
    let p: Prefs = file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    *PREFS.write().unwrap() = Some(p.clone());
    p
}

/// Modifie les préférences, les enregistre et applique la couleur d'accent.
pub fn update(change: impl FnOnce(&mut Prefs)) -> Prefs {
    let mut p = get();
    change(&mut p);
    crate::ui::theme::set_accent(p.accent);
    if let Some(f) = file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        if let Ok(text) = serde_json::to_string_pretty(&p) {
            let _ = std::fs::write(f, text);
        }
    }
    *PREFS.write().unwrap() = Some(p.clone());
    p
}

/// Valeurs par défaut (la dernière bibliothèque est gardée).
pub fn reset() -> Prefs {
    update(|p| {
        let last = p.last_library.take();
        *p = Prefs { last_library: last, ..Prefs::default() };
    })
}

/// « 1,5× » / « 1× ».
pub fn fmt_speed(s: f64) -> String {
    let t = format!("{s:.2}");
    let t = t.trim_end_matches('0').trim_end_matches('.');
    format!("{}×", t.replace('.', ","))
}
