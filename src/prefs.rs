//! Preferences (the "Préférences" page): saved in
//! `~/.local/state/lantern/prefs.json`, applied to each new playback.
//! Jellyfin quality and shaders keep their own files (which already existed).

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

    /// mpv's `alang` list: the chosen language first, then the others.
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
    /// Only "forced" subtitles (passages in another language).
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

/// Accent colors on offer (the first one is the default).
pub const ACCENTS: [u32; 7] = [0x3FD0F2, 0xE50914, 0xFF7A3D, 0xC8F03C, 0xA78BFA, 0xFF6FB5, 0xF3F5F7];

/// Control-hiding delays on offer (ms).
pub const HIDE_DELAYS: [(u32, &str); 3] = [(1500, "1,5 s"), (3000, "3 s"), (5000, "5 s")];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Player color (progress bar, main button, selection).
    pub accent: u32,
    pub audio_lang: AudioLang,
    pub subtitles: SubPref,
    pub speed: f64,
    /// Resume where we left off (otherwise always from the start).
    pub resume: bool,
    pub auto_skip_intro: bool,
    /// At the end of an episode, start the next one.
    pub autoplay_next: bool,
    /// Idle delay before hiding the controls (ms).
    pub hide_after_ms: u32,
    pub start_page: StartPage,
    /// Last library opened (for `StartPage::LastLibrary`).
    pub last_library: Option<String>,
    pub start_fullscreen: bool,
    pub stats_at_launch: bool,
    /// Sound processing (also changed from the player's menu).
    pub sound: crate::audio::Sound,
    /// Keyboard shortcuts changed by the user (see `keys`).
    pub shortcuts: crate::keys::Overrides,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            accent: ACCENTS[0],
            audio_lang: AudioLang::French,
            subtitles: SubPref::French,
            speed: 1.,
            resume: true,
            auto_skip_intro: false,
            autoplay_next: true,
            hide_after_ms: 1500,
            start_page: StartPage::Home,
            last_library: None,
            start_fullscreen: false,
            stats_at_launch: false,
            sound: Default::default(),
            shortcuts: Default::default(),
        }
    }
}

static PREFS: RwLock<Option<Prefs>> = RwLock::new(None);

fn file() -> Option<std::path::PathBuf> {
    Some(crate::paths::state_dir()?.join("prefs.json"))
}

/// Current preferences (read from disk on the first call).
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

/// The "Son" setting alone (read at every tick of the player: no copy of the rest).
pub fn sound() -> crate::audio::Sound {
    match PREFS.read().unwrap().as_ref() {
        Some(p) => p.sound,
        None => get().sound,
    }
}

/// Modifies the preferences, saves them and applies the accent color.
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

/// Default values (the last library is kept).
pub fn reset() -> Prefs {
    update(|p| {
        let last = p.last_library.take();
        *p = Prefs { last_library: last, ..Prefs::default() };
    })
}

/// "1,5×" / "1×".
pub fn fmt_speed(s: f64) -> String {
    let t = format!("{s:.2}");
    let t = t.trim_end_matches('0').trim_end_matches('.');
    format!("{}×", t.replace('.', ","))
}
