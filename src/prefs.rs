//! Preferences (the "Préférences" page): saved in
//! `~/.local/state/lantern/prefs.json`, applied to each new playback.
//! Jellyfin quality and shaders keep their own files (which already existed).

use std::sync::RwLock;

use serde::{Deserialize, Serialize};

use crate::i18n::{self, UiLang, tr};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum AudioLang {
    #[default]
    French,
    English,
    Japanese,
    Spanish,
    German,
    Italian,
    Portuguese,
    Korean,
    /// No language in particular: the track the file puts forward.
    Original,
}

impl AudioLang {
    pub const ALL: [AudioLang; 9] = [
        AudioLang::French,
        AudioLang::English,
        AudioLang::Japanese,
        AudioLang::Spanish,
        AudioLang::German,
        AudioLang::Italian,
        AudioLang::Portuguese,
        AudioLang::Korean,
        AudioLang::Original,
    ];

    /// The languages proper (all but `Original`), offered for the subtitles.
    pub fn spoken() -> impl Iterator<Item = AudioLang> {
        Self::ALL.into_iter().filter(|l| *l != AudioLang::Original)
    }

    pub fn label(self) -> &'static str {
        match self {
            AudioLang::French => tr("Français", "French"),
            AudioLang::English => tr("Anglais", "English"),
            AudioLang::Japanese => tr("Japonais", "Japanese"),
            AudioLang::Spanish => tr("Espagnol", "Spanish"),
            AudioLang::German => tr("Allemand", "German"),
            AudioLang::Italian => tr("Italien", "Italian"),
            AudioLang::Portuguese => tr("Portugais", "Portuguese"),
            AudioLang::Korean => tr("Coréen", "Korean"),
            AudioLang::Original => tr("Originale", "Original"),
        }
    }

    /// ISO 639 codes, as mpv wants them.
    fn codes(self) -> &'static str {
        match self {
            AudioLang::French => "fr,fre,fra",
            AudioLang::English => "en,eng",
            AudioLang::Japanese => "ja,jpn",
            AudioLang::Spanish => "es,spa",
            AudioLang::German => "de,ger,deu",
            AudioLang::Italian => "it,ita",
            AudioLang::Portuguese => "pt,por",
            AudioLang::Korean => "ko,kor",
            AudioLang::Original => "",
        }
    }

    /// mpv's `alang` list: the chosen language first, then the usual ones. Empty for
    /// `Original`: mpv then takes the default track of the file.
    pub fn mpv_alang(self) -> String {
        match self {
            AudioLang::Original => String::new(),
            l => code_list(&[l, AudioLang::French, AudioLang::Japanese, AudioLang::English]),
        }
    }
}

/// Codes of these languages, each language only once.
fn code_list(langs: &[AudioLang]) -> String {
    let mut codes: Vec<&str> = Vec::new();
    for l in langs {
        if !l.codes().is_empty() && !codes.contains(&l.codes()) {
            codes.push(l.codes());
        }
    }
    codes.join(",")
}

/// When subtitles are shown.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum SubMode {
    /// Full ones, or only the translated passages if the audio is already in that language.
    #[default]
    Auto,
    /// Full ones, whatever the audio.
    Full,
    /// Only "forced" subtitles (passages in another language).
    ForcedOnly,
    Off,
}

impl SubMode {
    pub const ALL: [SubMode; 4] = [SubMode::Auto, SubMode::Full, SubMode::ForcedOnly, SubMode::Off];

    pub fn label(self) -> &'static str {
        match self {
            SubMode::Auto => tr("Automatiques", "Automatic"),
            SubMode::Full => tr("Complets", "Full"),
            SubMode::ForcedOnly => tr("Forcés seuls", "Forced only"),
            SubMode::Off => tr("Aucun", "None"),
        }
    }

    /// Does the language chosen for the subtitles matter?
    pub fn uses_lang(self) -> bool {
        match self {
            SubMode::Auto | SubMode::Full => true,
            // (the forced ones are those of the language heard)
            SubMode::ForcedOnly | SubMode::Off => false,
        }
    }
}

/// Subtitles wanted: when, and in which language.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
#[serde(from = "SavedSubPref")]
pub struct SubPref {
    pub mode: SubMode,
    pub lang: AudioLang,
}

/// What prefs.json may hold for the subtitles.
#[derive(Deserialize)]
#[serde(untagged)]
enum SavedSubPref {
    /// Versions up to 0.2.0: a single word for the mode and the language.
    Word(OldSubPref),
    Full {
        #[serde(default)]
        mode: SubMode,
        #[serde(default)]
        lang: AudioLang,
    },
}

#[derive(Deserialize)]
enum OldSubPref {
    None,
    French,
    ForcedOnly,
    English,
}

impl From<SavedSubPref> for SubPref {
    fn from(saved: SavedSubPref) -> Self {
        let (mode, lang) = match saved {
            SavedSubPref::Full { mode, lang } => (mode, lang),
            SavedSubPref::Word(OldSubPref::None) => (SubMode::Off, AudioLang::French),
            SavedSubPref::Word(OldSubPref::French) => (SubMode::Auto, AudioLang::French),
            SavedSubPref::Word(OldSubPref::ForcedOnly) => (SubMode::ForcedOnly, AudioLang::French),
            SavedSubPref::Word(OldSubPref::English) => (SubMode::Auto, AudioLang::English),
        };
        SubPref { mode, lang }
    }
}

impl SubPref {
    /// Languages of full subtitles to take when there are none in the chosen one.
    pub fn fallbacks(self) -> &'static [AudioLang] {
        match self.lang {
            AudioLang::French => &[AudioLang::English],
            AudioLang::English => &[AudioLang::French],
            _ => &[AudioLang::English, AudioLang::French],
        }
    }

    /// mpv's `slang` list.
    pub fn mpv_slang(self) -> String {
        let mut langs = vec![self.lang];
        langs.extend(self.fallbacks());
        code_list(&langs)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum StartPage {
    #[default]
    Home,
    LastLibrary,
    Local,
}

impl StartPage {
    pub const ALL: [StartPage; 3] = [StartPage::Home, StartPage::LastLibrary, StartPage::Local];

    pub fn label(self) -> &'static str {
        match self {
            StartPage::Home => tr("Accueil", "Home"),
            StartPage::LastLibrary => tr("Dernière bibliothèque", "Last library"),
            StartPage::Local => tr("Fichiers locaux", "Local files"),
        }
    }
}

/// Curve bringing HDR video down to an SDR screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum ToneMapping {
    #[default]
    Auto,
    Vibrant,
    Faithful,
    Clip,
    /// Left to mpv, peak settings included.
    Off,
}

impl ToneMapping {
    pub const ALL: [ToneMapping; 5] =
        [ToneMapping::Auto, ToneMapping::Vibrant, ToneMapping::Faithful, ToneMapping::Clip, ToneMapping::Off];

    pub fn label(self) -> &'static str {
        match self {
            ToneMapping::Auto => tr("Automatique", "Automatic"),
            ToneMapping::Vibrant => tr("Éclatant", "Vibrant"),
            ToneMapping::Faithful => tr("Fidèle", "Faithful"),
            ToneMapping::Clip => tr("Écrêtage", "Clip"),
            ToneMapping::Off => tr("Désactivé", "Off"),
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            ToneMapping::Auto => tr("Courbe équilibrée", "Balanced curve"),
            ToneMapping::Vibrant => tr("Courbe BT.2390, image plus vive", "BT.2390 curve, punchier picture"),
            ToneMapping::Faithful => {
                tr("Courbe Hable, garde les détails clairs et sombres", "Hable curve, keeps bright and dark details")
            }
            ToneMapping::Clip => tr("Coupe ce qui dépasse l'écran", "Cuts off what the screen cannot show"),
            ToneMapping::Off => tr("Réglages par défaut de mpv", "mpv's default settings"),
        }
    }

    /// mpv's `tone-mapping` values, best first: an older mpv does not know them all.
    /// `gpu_next`: mpv renders with libplacebo, the only renderer with `spline` (the other
    /// one, `vo=libmpv`, takes `spline` and `bt.2446a` and then refuses them at render time,
    /// so it gets BT.2390 directly).
    pub fn mpv_curves(self, gpu_next: bool) -> &'static [&'static str] {
        match self {
            ToneMapping::Auto if gpu_next => &["spline", "bt.2446a", "hable"],
            ToneMapping::Auto => &["bt.2390", "hable"],
            ToneMapping::Vibrant => &["bt.2390", "hable"],
            ToneMapping::Faithful => &["hable"],
            ToneMapping::Clip => &["clip"],
            ToneMapping::Off => &["auto"],
        }
    }
}

/// Peak brightness of the screen aimed at, in nits.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum TargetPeak {
    #[default]
    Auto,
    Nits100,
    Nits203,
    Nits300,
}

impl TargetPeak {
    pub const ALL: [TargetPeak; 4] = [TargetPeak::Auto, TargetPeak::Nits100, TargetPeak::Nits203, TargetPeak::Nits300];

    pub fn label(self) -> &'static str {
        match self {
            TargetPeak::Auto => tr("Automatique", "Automatic"),
            TargetPeak::Nits100 => "100 nits",
            TargetPeak::Nits203 => "203 nits",
            TargetPeak::Nits300 => "300 nits",
        }
    }

    /// mpv's `target-peak` value.
    pub fn mpv_value(self) -> &'static str {
        match self {
            TargetPeak::Auto => "auto",
            TargetPeak::Nits100 => "100",
            TargetPeak::Nits203 => "203",
            TargetPeak::Nits300 => "300",
        }
    }
}

/// The HDR → SDR settings together, as given to mpv.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Hdr {
    pub tone_mapping: ToneMapping,
    pub target_peak: TargetPeak,
    pub compute_peak: bool,
}

impl Default for Hdr {
    fn default() -> Self {
        Prefs::default().hdr()
    }
}

/// Accent colors on offer (the first one is the default).
pub const ACCENTS: [u32; 7] = [0x3FD0F2, 0xE50914, 0xFF7A3D, 0xC8F03C, 0xA78BFA, 0xFF6FB5, 0xF3F5F7];

/// Control-hiding delays on offer (ms).
pub const HIDE_DELAYS: [u32; 3] = [1500, 3000, 5000];

/// "1,5 s" / "3 s".
pub fn fmt_delay(ms: u32) -> String {
    i18n::decimal(format!("{} s", f64::from(ms) / 1000.))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Language of the interface.
    pub ui_lang: UiLang,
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
    /// Show chapter markers on the progress bar and the chapters menu.
    pub show_chapters: bool,
    /// Sound processing (also changed from the player's menu).
    pub sound: crate::audio::Sound,
    /// Keyboard shortcuts changed by the user (see `keys`).
    pub shortcuts: crate::keys::Overrides,
    /// HDR → SDR conversion (changed from the player's menu).
    pub tone_mapping: ToneMapping,
    pub hdr_target_peak: TargetPeak,
    /// Measure the brightness of each scene, rather than trust the file's.
    pub hdr_compute_peak: bool,
}

impl Prefs {
    pub fn hdr(&self) -> Hdr {
        Hdr { tone_mapping: self.tone_mapping, target_peak: self.hdr_target_peak, compute_peak: self.hdr_compute_peak }
    }
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            ui_lang: UiLang::French,
            accent: ACCENTS[0],
            audio_lang: AudioLang::French,
            subtitles: SubPref::default(),
            speed: 1.,
            resume: true,
            auto_skip_intro: false,
            autoplay_next: true,
            hide_after_ms: 1500,
            start_page: StartPage::Home,
            last_library: None,
            start_fullscreen: false,
            stats_at_launch: false,
            show_chapters: false,
            sound: Default::default(),
            shortcuts: Default::default(),
            tone_mapping: ToneMapping::Auto,
            hdr_target_peak: TargetPeak::Auto,
            hdr_compute_peak: true,
        }
    }
}

static PREFS: RwLock<Option<Prefs>> = RwLock::new(None);

fn file() -> Option<std::path::PathBuf> {
    Some(crate::paths::state_dir()?.join("prefs.json"))
}

/// Writes `path` whole or not at all: next to it first, under a name no other write uses (in
/// this window or another), then put in its place. Only the user can read the file.
pub(crate) fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // (through a link, as a plain write would: the link stays)
    let path = &std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}-{n}.tmp", std::process::id()));
    let temporary = path.with_file_name(name);
    let write = || {
        let mut file = crate::paths::create_private(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, path)
    };
    write().inspect_err(|_| {
        let _ = std::fs::remove_file(&temporary);
    })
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

/// The HDR → SDR settings alone (read at every tick of the player).
pub fn hdr() -> Hdr {
    match PREFS.read().unwrap().as_ref() {
        Some(p) => p.hdr(),
        None => get().hdr(),
    }
}

/// "Resume where I left off" alone (read for every card shown).
pub fn resume() -> bool {
    let known = PREFS.read().unwrap().as_ref().map(|p| p.resume);
    known.unwrap_or_else(|| get().resume)
}

/// "Show chapters" alone (read by the player bar and menus).
pub fn show_chapters() -> bool {
    let known = PREFS.read().unwrap().as_ref().map(|p| p.show_chapters);
    known.unwrap_or_else(|| get().show_chapters)
}

/// Audio language alone (read by the page of a title).
pub fn audio_lang() -> AudioLang {
    let known = PREFS.read().unwrap().as_ref().map(|p| p.audio_lang);
    known.unwrap_or_else(|| get().audio_lang)
}

/// Language of the interface alone (read for every text shown).
#[cfg_attr(test, allow(dead_code))]
pub fn ui_lang() -> UiLang {
    let known = PREFS.read().unwrap().as_ref().map(|p| p.ui_lang);
    known.unwrap_or_else(|| get().ui_lang)
}

/// Modifies the preferences, saves them and applies the accent color.
pub fn update(change: impl FnOnce(&mut Prefs)) -> Prefs {
    let mut p = get();
    change(&mut p);
    crate::ui::theme::set_accent(p.accent);
    if let Some(f) = file()
        && let Ok(text) = serde_json::to_string_pretty(&p)
        && let Err(e) = write_atomic(&f, text.as_bytes())
    {
        eprintln!("Preferences not saved: {e}");
    }
    *PREFS.write().unwrap() = Some(p.clone());
    p
}

/// Default values (the last library and the language of the interface are kept).
pub fn reset() -> Prefs {
    update(|p| {
        let last = p.last_library.take();
        *p = Prefs { last_library: last, ui_lang: p.ui_lang, ..Prefs::default() };
    })
}

/// "1,5×" / "1×".
pub fn fmt_speed(s: f64) -> String {
    let t = format!("{s:.2}");
    let t = t.trim_end_matches('0').trim_end_matches('.');
    format!("{}×", i18n::decimal(t.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::tests::with_lang;

    fn read(json: &str) -> Prefs {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn a_file_of_an_older_version_is_read_whole() {
        for (word, mode, lang) in [
            ("None", SubMode::Off, AudioLang::French),
            ("French", SubMode::Auto, AudioLang::French),
            ("ForcedOnly", SubMode::ForcedOnly, AudioLang::French),
            ("English", SubMode::Auto, AudioLang::English),
        ] {
            let p = read(&format!(
                r#"{{"accent": 15010068, "audio_lang": "Japanese", "subtitles": "{word}", "speed": 1.5,
                    "resume": false, "start_page": "Local", "last_library": "abc"}}"#
            ));
            assert_eq!(p.subtitles, SubPref { mode, lang }, "{word}");
            assert_eq!((p.accent, p.audio_lang, p.speed, p.resume), (15010068, AudioLang::Japanese, 1.5, false));
            assert_eq!((p.start_page, p.last_library.as_deref()), (StartPage::Local, Some("abc")));
            assert_eq!(p.ui_lang, UiLang::French);
        }
        assert_eq!(read("{}"), Prefs::default());
        for lang in ["French", "Japanese", "English"] {
            read(&format!(r#"{{"audio_lang": "{lang}"}}"#));
        }
    }

    #[test]
    fn a_file_is_replaced_whole_even_by_several_writers() {
        let dir = std::env::temp_dir().join(format!("lantern-atomic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("sub").join("file.json");
        write_atomic(&file, b"first").unwrap();
        std::thread::scope(|s| {
            for letter in *b"abcd" {
                let file = &file;
                s.spawn(move || (0..10).for_each(|_| write_atomic(file, &vec![letter; 50_000]).unwrap()));
            }
        });
        let bytes = std::fs::read(&file).unwrap();
        assert!(bytes.len() == 50_000 && bytes.iter().all(|b| *b == bytes[0]));
        // no temporary file is left
        assert_eq!(std::fs::read_dir(file.parent().unwrap()).unwrap().count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn every_choice_survives_a_round_trip() {
        for lang in AudioLang::ALL {
            for mode in SubMode::ALL {
                for ui_lang in UiLang::ALL {
                    let subtitles = SubPref { mode, lang };
                    let p = Prefs { ui_lang, audio_lang: lang, subtitles, ..Default::default() };
                    assert_eq!(read(&serde_json::to_string(&p).unwrap()), p);
                }
            }
        }
        // a part left out has its default value
        assert_eq!(read(r#"{"subtitles": {"lang": "Korean"}}"#).subtitles.mode, SubMode::Auto);
    }

    #[test]
    fn hdr_settings_have_defaults_and_survive_a_round_trip() {
        // a file written before these settings existed
        let old = read(r#"{"speed": 1.5}"#);
        assert_eq!(
            old.hdr(),
            Hdr { tone_mapping: ToneMapping::Auto, target_peak: TargetPeak::Auto, compute_peak: true }
        );
        for tone_mapping in ToneMapping::ALL {
            for hdr_target_peak in TargetPeak::ALL {
                for hdr_compute_peak in [true, false] {
                    let p = Prefs { tone_mapping, hdr_target_peak, hdr_compute_peak, ..Default::default() };
                    assert_eq!(read(&serde_json::to_string(&p).unwrap()), p);
                }
            }
        }
    }

    #[test]
    fn mpv_language_lists() {
        assert_eq!(AudioLang::French.mpv_alang(), "fr,fre,fra,ja,jpn,en,eng");
        assert_eq!(AudioLang::Japanese.mpv_alang(), "ja,jpn,fr,fre,fra,en,eng");
        assert_eq!(AudioLang::English.mpv_alang(), "en,eng,fr,fre,fra,ja,jpn");
        assert_eq!(AudioLang::German.mpv_alang(), "de,ger,deu,fr,fre,fra,ja,jpn,en,eng");
        assert_eq!(AudioLang::Original.mpv_alang(), "");
        let slang = |lang| SubPref { lang, ..Default::default() }.mpv_slang();
        assert_eq!(slang(AudioLang::French), "fr,fre,fra,en,eng");
        assert_eq!(slang(AudioLang::English), "en,eng,fr,fre,fra");
        assert_eq!(slang(AudioLang::Spanish), "es,spa,en,eng,fr,fre,fra");
    }

    #[test]
    fn labels_follow_the_language_of_the_interface() {
        assert_eq!((AudioLang::Korean.label(), SubMode::ForcedOnly.label()), ("Coréen", "Forcés seuls"));
        assert_eq!((fmt_delay(1500), fmt_delay(3000), fmt_speed(1.5)), ("1,5 s".into(), "3 s".into(), "1,5×".into()));
        with_lang(UiLang::English, || {
            assert_eq!((AudioLang::Korean.label(), SubMode::ForcedOnly.label()), ("Korean", "Forced only"));
            assert_eq!((fmt_delay(1500), fmt_speed(1.5)), ("1.5 s".into(), "1.5×".into()));
        });
        assert_eq!(AudioLang::spoken().count(), 8);
    }
}
