//! Keyboard shortcuts: what can be bound, the default keys, the user's own ones
//! (`Prefs::shortcuts`) and their registration in GPUI.
//!
//! GPUI looks its keymap up at every key press: replacing the bindings (`apply`) takes
//! effect at the next one, without a restart.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use gpui::{App, KeyBinding, Keystroke, Modifiers, OperatingSystem};

use crate::i18n::{Text, tr};
use crate::player;

/// The user's keys, by `Shortcut::key`. A shortcut that is absent has its default keys;
/// an empty list leaves it without any.
pub type Overrides = BTreeMap<String, Vec<String>>;

/// Keys of every shortcut, as they work now (see `table`).
pub type Table = BTreeMap<Shortcut, Vec<String>>;

/// System whose key names are used ("super" or "win").
const OS: OperatingSystem = if cfg!(windows) { OperatingSystem::Windows } else { OperatingSystem::Linux };

/// Player shortcuts are disabled while typing in a text field.
const KEYS: Option<&str> = Some("!TextInput");

/// Fixed keys, shown in the help next to the shortcuts (`Player::on_key`, `Player::escape`).
pub const FIXED: [(Category, Text, Text); 3] = [
    (
        Category::Playback,
        Text::same("< / >"),
        Text::new("Ralentir / accélérer la lecture", "Slow down / speed up playback"),
    ),
    (Category::Navigation, Text::same("0–9"), Text::new("Aller à 0–90 % de la vidéo", "Go to 0–90% of the video")),
    (
        Category::App,
        Text::new("Échap", "Esc"),
        Text::new(
            "Fermer le menu, quitter le plein écran, revenir en arrière",
            "Close the menu, leave fullscreen, go back",
        ),
    ),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Category {
    Playback,
    Navigation,
    Audio,
    App,
}

impl Category {
    pub const ALL: [Category; 4] = [Category::Playback, Category::Navigation, Category::Audio, Category::App];

    pub fn label(self) -> &'static str {
        match self {
            Category::Playback => tr("Lecture", "Playback"),
            Category::Navigation => "Navigation",
            Category::Audio => tr("Audio & sous-titres", "Audio & subtitles"),
            Category::App => tr("Affichage & application", "Display & application"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Shortcut {
    PlayPause,
    SeekBack5,
    SeekFwd5,
    SeekBack10,
    SeekFwd10,
    PrevChapter,
    NextChapter,
    SkipSegment,
    VolumeUp,
    VolumeDown,
    ToggleMute,
    CycleSubs,
    ToggleFullscreen,
    ToggleStats,
    ShowHelp,
    CloseMedia,
    Quit,
}

impl Shortcut {
    pub const ALL: [Shortcut; 17] = [
        Shortcut::PlayPause,
        Shortcut::SeekBack5,
        Shortcut::SeekFwd5,
        Shortcut::SeekBack10,
        Shortcut::SeekFwd10,
        Shortcut::PrevChapter,
        Shortcut::NextChapter,
        Shortcut::SkipSegment,
        Shortcut::VolumeUp,
        Shortcut::VolumeDown,
        Shortcut::ToggleMute,
        Shortcut::CycleSubs,
        Shortcut::ToggleFullscreen,
        Shortcut::ToggleStats,
        Shortcut::ShowHelp,
        Shortcut::CloseMedia,
        Shortcut::Quit,
    ];

    /// (name in prefs.json: never to be changed, label, category, default keys)
    fn spec(self) -> (&'static str, &'static str, Category, &'static [&'static str]) {
        use Category::*;
        match self {
            Shortcut::PlayPause => ("play_pause", tr("Lecture / pause", "Play / pause"), Playback, &["space", "k"]),
            Shortcut::SeekBack5 => ("seek_back_5", tr("Reculer de 5 s", "Back 5 s"), Playback, &["left"]),
            Shortcut::SeekFwd5 => ("seek_fwd_5", tr("Avancer de 5 s", "Forward 5 s"), Playback, &["right"]),
            Shortcut::SeekBack10 => ("seek_back_10", tr("Reculer de 10 s", "Back 10 s"), Playback, &["j"]),
            Shortcut::SeekFwd10 => ("seek_fwd_10", tr("Avancer de 10 s", "Forward 10 s"), Playback, &["l"]),
            Shortcut::PrevChapter => {
                ("prev_chapter", tr("Chapitre précédent", "Previous chapter"), Navigation, &["pageup", "["])
            }
            Shortcut::NextChapter => {
                ("next_chapter", tr("Chapitre suivant", "Next chapter"), Navigation, &["pagedown", "]"])
            }
            Shortcut::SkipSegment => {
                ("skip_segment", tr("Passer l'intro ou le générique", "Skip intro or credits"), Navigation, &["s"])
            }
            Shortcut::VolumeUp => ("volume_up", tr("Augmenter le volume", "Volume up"), Audio, &["up"]),
            Shortcut::VolumeDown => ("volume_down", tr("Baisser le volume", "Volume down"), Audio, &["down"]),
            Shortcut::ToggleMute => ("toggle_mute", tr("Couper / rétablir le son", "Mute / unmute"), Audio, &["m"]),
            Shortcut::CycleSubs => ("cycle_subs", tr("Sous-titres suivants", "Next subtitles"), Audio, &["c"]),
            Shortcut::ToggleFullscreen => ("toggle_fullscreen", tr("Plein écran", "Fullscreen"), App, &["f", "f11"]),
            Shortcut::ToggleStats => {
                ("toggle_stats", tr("Statistiques de lecture", "Playback statistics"), App, &["i"])
            }
            Shortcut::ShowHelp => {
                ("show_help", tr("Aide des raccourcis clavier", "Keyboard shortcuts help"), App, &["?", "f1"])
            }
            Shortcut::CloseMedia => {
                ("close_media", tr("Fermer la vidéo", "Close the video"), App, &["backspace", "ctrl-w"])
            }
            Shortcut::Quit => ("quit", tr("Quitter Lantern", "Quit Lantern"), App, &["q", "ctrl-q"]),
        }
    }

    pub fn key(self) -> &'static str {
        self.spec().0
    }

    pub fn label(self) -> &'static str {
        self.spec().1
    }

    pub fn category(self) -> Category {
        self.spec().2
    }

    pub fn defaults(self) -> &'static [&'static str] {
        self.spec().3
    }

    fn binding(self, keystroke: &str) -> KeyBinding {
        let keystroke = interned(keystroke);
        match self {
            Shortcut::PlayPause => KeyBinding::new(keystroke, player::PlayPause, KEYS),
            Shortcut::SeekBack5 => KeyBinding::new(keystroke, player::SeekBack5, KEYS),
            Shortcut::SeekFwd5 => KeyBinding::new(keystroke, player::SeekFwd5, KEYS),
            Shortcut::SeekBack10 => KeyBinding::new(keystroke, player::SeekBack10, KEYS),
            Shortcut::SeekFwd10 => KeyBinding::new(keystroke, player::SeekFwd10, KEYS),
            Shortcut::PrevChapter => KeyBinding::new(keystroke, player::PreviousChapter, KEYS),
            Shortcut::NextChapter => KeyBinding::new(keystroke, player::NextChapter, KEYS),
            Shortcut::SkipSegment => KeyBinding::new(keystroke, player::SkipSegment, KEYS),
            Shortcut::VolumeUp => KeyBinding::new(keystroke, player::VolumeUp, KEYS),
            Shortcut::VolumeDown => KeyBinding::new(keystroke, player::VolumeDown, KEYS),
            Shortcut::ToggleMute => KeyBinding::new(keystroke, player::ToggleMute, KEYS),
            Shortcut::CycleSubs => KeyBinding::new(keystroke, player::CycleSubs, KEYS),
            Shortcut::ToggleFullscreen => KeyBinding::new(keystroke, player::ToggleFullscreen, KEYS),
            Shortcut::ToggleStats => KeyBinding::new(keystroke, player::ToggleStats, KEYS),
            Shortcut::ShowHelp => KeyBinding::new(keystroke, player::ShowHelp, KEYS),
            Shortcut::CloseMedia => KeyBinding::new(keystroke, player::CloseMedia, KEYS),
            Shortcut::Quit => KeyBinding::new(keystroke, player::Quit, KEYS),
        }
    }
}

/// `KeyBinding::new` only takes static strings: each key ever bound is kept once.
fn interned(key: &str) -> &'static str {
    static KEYS: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut keys = KEYS.lock().unwrap();
    if let Some(k) = keys.get(key) {
        return k;
    }
    let k: &'static str = Box::leak(key.into());
    keys.insert(k);
    k
}

/// Canonical spelling of a key read in prefs.json; `None` if it cannot be bound
/// (unreadable, or one of the fixed keys).
fn normalize(key: &str) -> Option<String> {
    if key.is_empty() || key.contains(char::is_whitespace) {
        return None;
    }
    let k = Keystroke::parse_with_os(key, OS).ok()?;
    (k.key != "escape" && !is_fixed(&k)).then(|| k.unparse(OS))
}

/// 0-9, < and >, handled by `Player::on_key`.
fn is_fixed(k: &Keystroke) -> bool {
    let m = &k.modifiers;
    let typed = k.key_char.as_deref().unwrap_or(&k.key);
    !(m.control || m.alt || m.platform)
        && typed.len() == 1
        && typed.starts_with(|c: char| c.is_ascii_digit() || c == '<' || c == '>')
}

/// Keys chosen by the user for a shortcut. `None`: the default ones (nothing chosen, or
/// nothing that can be used).
fn chosen(overrides: &Overrides, shortcut: Shortcut) -> Option<Vec<String>> {
    let list = overrides.get(shortcut.key())?;
    let keys: Vec<String> = list.iter().filter_map(|k| normalize(k)).collect();
    (list.is_empty() || !keys.is_empty()).then_some(keys)
}

/// Keys of every shortcut. A key does one thing only: the user's choices come first, the
/// default keys they use are taken away from the other shortcuts (also those a later
/// version adds).
pub fn table(overrides: &Overrides) -> Table {
    let mut taken = BTreeSet::new();
    let mut table = Table::new();
    let mut add = |shortcut, keys: Vec<String>| {
        let free = keys.into_iter().filter(|k| taken.insert(k.clone())).collect();
        table.insert(shortcut, free);
    };
    let (custom, default): (Vec<_>, Vec<_>) =
        Shortcut::ALL.into_iter().map(|s| (s, chosen(overrides, s))).partition(|(_, keys)| keys.is_some());
    for (s, keys) in custom {
        add(s, keys.unwrap_or_default());
    }
    for (s, _) in default {
        add(s, s.defaults().iter().map(|k| k.to_string()).collect());
    }
    table
}

/// Does the shortcut have other keys than its default ones?
pub fn is_customized(table: &Table, shortcut: Shortcut) -> bool {
    table[&shortcut] != shortcut.defaults()
}

/// Takes `keys` away from the choices made for the other shortcuts. One left without any
/// goes back to its default keys.
fn release(overrides: &mut Overrides, except: Shortcut, keys: &[String]) {
    for s in Shortcut::ALL.into_iter().filter(|s| *s != except) {
        let Some(list) = overrides.get_mut(s.key()) else { continue };
        let before = list.len();
        list.retain(|k| normalize(k).is_none_or(|k| !keys.contains(&k)));
        if list.is_empty() && before > 0 {
            overrides.remove(s.key());
        }
    }
}

/// `key` becomes the only key of `shortcut`. Returns the shortcut that had it, if any.
pub fn assign(overrides: &mut Overrides, shortcut: Shortcut, key: &str) -> Option<Shortcut> {
    let key = normalize(key)?;
    let owner = table(overrides).into_iter().find(|(s, keys)| *s != shortcut && keys.contains(&key)).map(|(s, _)| s);
    let keys = vec![key];
    release(overrides, shortcut, &keys);
    if keys == shortcut.defaults() {
        overrides.remove(shortcut.key());
    } else {
        overrides.insert(shortcut.key().into(), keys);
    }
    owner
}

/// Default keys of a shortcut, taken back from those that use them.
pub fn reset(overrides: &mut Overrides, shortcut: Shortcut) {
    overrides.remove(shortcut.key());
    let defaults: Vec<String> = shortcut.defaults().iter().map(|k| k.to_string()).collect();
    release(overrides, shortcut, &defaults);
}

fn bindings(overrides: &Overrides) -> Vec<KeyBinding> {
    let mut v = vec![KeyBinding::new("escape", player::Escape, KEYS)];
    for (shortcut, keys) in table(overrides) {
        v.extend(keys.iter().map(|k| shortcut.binding(k)));
    }
    v
}

/// Registers the shortcuts, in place of the previous ones (the application has no other
/// key binding).
pub fn apply(overrides: &Overrides, cx: &mut App) {
    cx.clear_key_bindings();
    cx.bind_keys(bindings(overrides));
}

/// A key pressed while choosing the one of a shortcut.
#[derive(Debug, PartialEq)]
pub enum Capture {
    Key(String),
    Cancel,
    /// Key with a fixed role (0-9, < and >).
    Reserved,
    /// Modifier alone, dead key: keep waiting.
    Ignore,
}

pub fn capture(k: &Keystroke) -> Capture {
    let m = &k.modifiers;
    if k.key == "escape" {
        return Capture::Cancel;
    }
    let modifier = matches!(
        k.key.as_str(),
        "" | "shift" | "control" | "ctrl" | "alt" | "platform" | "super" | "win" | "cmd" | "function" | "fn"
    );
    if modifier || k.key.ends_with("_lock") || k.key == "capslock" || k.key.starts_with("dead_") {
        return Capture::Ignore;
    }
    if is_fixed(k) {
        return Capture::Reserved;
    }
    // The key of a character outside the US layout is the US one ("é" is "2" on an AZERTY
    // keyboard, as is the real 2): the character typed is what tells them apart, and what
    // GPUI also compares (`Keystroke::should_match`).
    let typed = k.key_char.as_deref().filter(|c| {
        let mut chars = c.chars();
        let one = chars.next().is_some_and(|c| !c.is_whitespace() && !c.is_control()) && chars.next().is_none();
        one && c.to_lowercase() != k.key && (cfg!(windows) || !m.alt)
    });
    let key = match typed {
        Some(c) => {
            let modifiers = if cfg!(windows) {
                Modifiers::none()
            } else {
                Modifiers { control: m.control, platform: m.platform, ..Default::default() }
            };
            Keystroke { modifiers, key: c.into(), key_char: None }.unparse(OS)
        }
        None => k.unparse(OS),
    };
    normalize(&key).map_or(Capture::Ignore, Capture::Key)
}

/// Key as shown to the user: "Ctrl+W", "Espace", "Page préc.".
pub fn format(key: &str) -> String {
    let Ok(k) = Keystroke::parse_with_os(key, OS) else { return key.into() };
    let m = &k.modifiers;
    let mut out = String::new();
    for (on, name) in [
        (m.control, "Ctrl+"),
        (m.alt, "Alt+"),
        (m.shift, tr("Maj+", "Shift+")),
        (m.platform, if cfg!(windows) { "Win+" } else { "Super+" }),
        (m.function, "Fn+"),
    ] {
        if on {
            out.push_str(name);
        }
    }
    out.push_str(match k.key.as_str() {
        "space" => tr("Espace", "Space"),
        "left" => "←",
        "right" => "→",
        "up" => "↑",
        "down" => "↓",
        "pageup" => tr("Page préc.", "Page Up"),
        "pagedown" => tr("Page suiv.", "Page Down"),
        "home" => tr("Début", "Home"),
        "end" => tr("Fin", "End"),
        "insert" => tr("Inser", "Insert"),
        "delete" => tr("Suppr", "Delete"),
        "backspace" => tr("Retour arrière", "Backspace"),
        "enter" => tr("Entrée", "Enter"),
        "tab" => "Tab",
        "escape" => tr("Échap", "Esc"),
        other => {
            let mut chars = other.chars();
            out.extend(chars.next().into_iter().flat_map(char::to_uppercase));
            out.push_str(chars.as_str());
            return out;
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{UiLang, tests::with_lang};
    use crate::prefs::Prefs;
    use gpui::{KeyContext, Keymap};

    fn keys(o: &Overrides, s: Shortcut) -> Vec<String> {
        table(o).remove(&s).unwrap()
    }

    /// Name of the action a key press triggers.
    fn pressed(map: &Keymap, key: &str, contexts: &[&str]) -> Option<&'static str> {
        let contexts: Vec<KeyContext> = contexts.iter().map(|c| KeyContext::parse(c).unwrap()).collect();
        let (found, _) = map.bindings_for_input(&[Keystroke::parse_with_os(key, OS).unwrap()], &contexts);
        found.first().map(|b| b.action().name())
    }

    #[test]
    fn default_keys_are_the_documented_ones_and_do_not_clash() {
        let t = table(&Overrides::new());
        assert_eq!(t.len(), Shortcut::ALL.len());
        let mut names = BTreeSet::new();
        for s in Shortcut::ALL {
            assert!(names.insert(s.key()), "{s:?}");
            assert!(!is_customized(&t, s), "{s:?}");
            // written the way they are captured, otherwise conflicts would be missed
            for k in s.defaults() {
                assert_eq!(normalize(k).as_deref(), Some(*k));
            }
        }
        assert_eq!(t[&Shortcut::PlayPause], ["space", "k"]);
        assert_eq!(t[&Shortcut::ShowHelp], ["?", "f1"]);
    }

    #[test]
    fn old_preferences_load_and_custom_keys_survive_a_round_trip() {
        let old: Prefs = serde_json::from_str(r#"{"accent": 15010068, "speed": 1.5}"#).unwrap();
        assert_eq!((old.accent, old.speed), (15010068, 1.5));
        assert!(old.shortcuts.is_empty());

        let mut p = old;
        assign(&mut p.shortcuts, Shortcut::PlayPause, "ctrl-p");
        let back: Prefs = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back, p);
        assert_eq!(keys(&back.shortcuts, Shortcut::PlayPause), ["ctrl-p"]);
    }

    #[test]
    fn a_damaged_or_unknown_choice_is_ignored() {
        let o: Overrides = serde_json::from_str(
            r#"{"play_pause": ["a-b", "", "x y", "5", "escape"], "from_the_future": ["z"],
                "toggle_mute": ["CTRL-m", "a-b"], "quit": []}"#,
        )
        .unwrap();
        assert_eq!(keys(&o, Shortcut::PlayPause), ["space", "k"]);
        assert_eq!(keys(&o, Shortcut::ToggleMute), ["ctrl-m"]);
        assert!(keys(&o, Shortcut::Quit).is_empty());
        bindings(&o); // does not panic
    }

    #[test]
    fn a_key_only_does_one_thing() {
        let mut o = Overrides::new();
        // a default key: its shortcut keeps the other one
        assert_eq!(assign(&mut o, Shortcut::ToggleMute, "k"), Some(Shortcut::PlayPause));
        assert_eq!(keys(&o, Shortcut::ToggleMute), ["k"]);
        assert_eq!(keys(&o, Shortcut::PlayPause), ["space"]);
        // a chosen key: its shortcut goes back to its default ones
        assert_eq!(assign(&mut o, Shortcut::CycleSubs, "k"), Some(Shortcut::ToggleMute));
        assert_eq!(keys(&o, Shortcut::ToggleMute), ["m"]);
        assert_eq!(keys(&o, Shortcut::CycleSubs), ["k"]);
        // pressing its own key again takes it from nobody
        assert_eq!(assign(&mut o, Shortcut::CycleSubs, "k"), None);
        // the default key again: no longer customized
        assert_eq!(assign(&mut o, Shortcut::CycleSubs, "c"), None);
        assert!(o.is_empty());
    }

    #[test]
    fn resetting_a_shortcut_takes_its_keys_back() {
        let mut o = Overrides::new();
        assign(&mut o, Shortcut::ToggleMute, "space");
        assert!(is_customized(&table(&o), Shortcut::PlayPause));
        reset(&mut o, Shortcut::PlayPause);
        let t = table(&o);
        assert!(Shortcut::ALL.into_iter().all(|s| !is_customized(&t, s)));
    }

    #[test]
    fn keys_are_shown_in_french() {
        for (key, shown) in [
            ("space", "Espace"),
            ("left", "←"),
            ("down", "↓"),
            ("ctrl-w", "Ctrl+W"),
            ("ctrl-alt-shift-x", "Ctrl+Alt+Maj+X"),
            ("pageup", "Page préc."),
            ("backspace", "Retour arrière"),
            ("f11", "F11"),
            ("?", "?"),
            ("-", "-"),
            ("ctrl--", "Ctrl+-"),
            ("é", "É"),
        ] {
            assert_eq!(format(key), shown);
        }
    }

    #[test]
    fn keys_and_shortcuts_are_shown_in_english() {
        with_lang(UiLang::English, || {
            let shown = ["space", "ctrl-shift-x", "pageup", "escape"].map(format);
            assert_eq!(shown, ["Space", "Ctrl+Shift+X", "Page Up", "Esc"]);
            assert_eq!(Shortcut::PlayPause.label(), "Play / pause");
            assert_eq!(Category::Audio.label(), "Audio & subtitles");
        });
    }

    #[test]
    fn captured_keys() {
        let press = |s: &str| capture(&Keystroke::parse_with_os(s, OS).unwrap());
        let key = |s: &str| Capture::Key(s.into());
        assert_eq!(press("ctrl-shift-p->P"), key("ctrl-shift-p"));
        assert_eq!(press("shift-a->A"), key("shift-a"));
        assert_eq!(press("space"), key("space"));
        assert_eq!(press("-"), key("-"));
        assert_eq!(press("escape"), Capture::Cancel);
        assert_eq!(press("shift"), Capture::Ignore);
        assert_eq!(press("ctrl"), Capture::Ignore);
        assert_eq!(press("dead_circumflex"), Capture::Ignore);
        assert_eq!(press("5->5"), Capture::Reserved);
        assert_eq!(press("<"), Capture::Reserved);
        assert_eq!(press("ctrl-5"), key("ctrl-5"));
    }

    /// AZERTY: the "é" key is reported as "2", like the real 2.
    #[test]
    fn a_character_outside_the_us_layout_is_kept_and_recognized() {
        let e = Keystroke::parse("2->é").unwrap();
        assert_eq!(capture(&e), Capture::Key("é".into()));
        let mut o = Overrides::new();
        assign(&mut o, Shortcut::ToggleMute, "é");
        let map = Keymap::new(bindings(&o));
        assert_eq!(pressed(&map, "2->é", &["Player"]), Some("player::ToggleMute"));
        assert_eq!(pressed(&map, "2->2", &["Player"]), None);
    }

    #[test]
    fn shortcuts_are_off_in_a_text_field() {
        let map = Keymap::new(bindings(&Overrides::new()));
        assert_eq!(pressed(&map, "?", &["Player"]), Some("player::ShowHelp"));
        assert_eq!(pressed(&map, "escape", &["Player"]), Some("player::Escape"));
        for k in ["?", "k", "escape", "ctrl-q"] {
            assert_eq!(pressed(&map, k, &["Player", "TextInput"]), None);
        }
    }

    /// A real GPUI application (without a window): the change applies while it runs.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_new_key_works_at_once_and_the_old_one_no_longer_does() {
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = seen.clone();
        gpui_platform::headless().run(move |cx| {
            let mut o = Overrides::new();
            let look = |cx: &App| {
                let map = cx.key_bindings();
                let map = map.borrow();
                log.borrow_mut().push(["m", "ctrl-x"].map(|k| pressed(&map, k, &["Player"])));
            };
            apply(&o, cx);
            look(cx);
            assign(&mut o, Shortcut::ToggleMute, "ctrl-x");
            apply(&o, cx);
            look(cx);
            reset(&mut o, Shortcut::ToggleMute);
            apply(&o, cx);
            look(cx);
            // (from the event loop: a stop asked for before it starts is forgotten)
            cx.spawn(async move |cx| cx.update(|cx| cx.quit())).detach();
        });
        let mute = Some("player::ToggleMute");
        assert_eq!(*seen.borrow(), [[mute, None], [None, mute], [mute, None]]);
    }
}
