//! Language of the interface.
//!
//! Every text shown to the user gives its wording in all the languages where it is used:
//! `tr("Lire", "Play")`, `trf!("Dans {left} s", "In {left} s")` when it holds values,
//! [`Text`] in a constant.
//!
//! To add a language: a variant of [`UiLang`], its entry in [`UiLang::ALL`], a parameter of
//! [`pick`], [`tr`] and [`trf!`], a field of [`Text`]. The compiler then points at every
//! text left to translate (none of the `match` on `UiLang` has a default case).
//!
//! What only goes to the terminal is in English and does not come through here.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum UiLang {
    #[default]
    French,
    English,
}

impl UiLang {
    pub const ALL: [UiLang; 2] = [UiLang::French, UiLang::English];

    /// Name of the language, in that language.
    pub fn label(self) -> &'static str {
        match self {
            UiLang::French => "Français",
            UiLang::English => "English",
        }
    }
}

/// Language in use (the "Langue de l'interface" preference).
#[cfg(not(test))]
pub fn lang() -> UiLang {
    crate::prefs::ui_lang()
}

/// (the tests do not depend on the preferences of the computer they run on)
#[cfg(test)]
pub fn lang() -> UiLang {
    tests::LANG.get()
}

/// The wording in the language `lang`.
pub const fn pick(lang: UiLang, fr: &'static str, en: &'static str) -> &'static str {
    match lang {
        UiLang::French => fr,
        UiLang::English => en,
    }
}

/// The wording in the language of the interface.
pub fn tr(fr: &'static str, en: &'static str) -> &'static str {
    pick(lang(), fr, en)
}

/// `format!` in the language of the interface: one format string per language, then the
/// arguments they share.
macro_rules! trf {
    ($fr:literal, $en:literal $(, $($arg:tt)*)?) => {
        match $crate::i18n::lang() {
            $crate::i18n::UiLang::French => format!($fr $(, $($arg)*)?),
            $crate::i18n::UiLang::English => format!($en $(, $($arg)*)?),
        }
    };
}

/// A translated text in a constant.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Text {
    pub fr: &'static str,
    pub en: &'static str,
}

impl Text {
    pub const fn new(fr: &'static str, en: &'static str) -> Self {
        Self { fr, en }
    }

    /// A name written the same way in every language.
    pub const fn same(name: &'static str) -> Self {
        Self::new(name, name)
    }

    pub fn get(self) -> &'static str {
        tr(self.fr, self.en)
    }

    /// Is `text` this one, in any language?
    pub fn is(self, text: &str) -> bool {
        self.any(|t| t == text)
    }

    /// Does the wording of any language satisfy `test`?
    pub fn any(self, test: impl Fn(&str) -> bool) -> bool {
        UiLang::ALL.iter().any(|l| test(pick(*l, self.fr, self.en)))
    }
}

/// "1 saison", "3 saisons": `n` followed by the (singular, plural) noun.
pub fn count(n: u64, fr: (&'static str, &'static str), en: (&'static str, &'static str)) -> String {
    let noun = match lang() {
        // (zero is singular)
        UiLang::French => {
            if n > 1 {
                fr.1
            } else {
                fr.0
            }
        }
        UiLang::English => {
            if n == 1 {
                en.0
            } else {
                en.1
            }
        }
    };
    format!("{n} {noun}")
}

/// A number written by `format!`, with the decimal separator of the language.
pub fn decimal(number: String) -> String {
    match lang() {
        UiLang::French => number.replace('.', ","),
        UiLang::English => number,
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        pub static LANG: Cell<UiLang> = const { Cell::new(UiLang::French) };
    }

    /// Runs `f` with the interface in `lang` (this thread only).
    pub fn with_lang<T>(lang: UiLang, f: impl FnOnce() -> T) -> T {
        let before = LANG.replace(lang);
        let out = f();
        LANG.set(before);
        out
    }

    #[test]
    fn texts_follow_the_language() {
        let text = Text::new("Lire", "Play");
        let left = 5;
        let shown = || (tr("Oui", "Yes"), text.get(), trf!("Dans {left} s, {}", "In {left} s, {}", "x"));
        assert_eq!(shown(), ("Oui", "Lire", "Dans 5 s, x".to_string()));
        with_lang(UiLang::English, || assert_eq!(shown(), ("Yes", "Play", "In 5 s, x".to_string())));
        assert!(text.is("Lire") && text.is("Play") && !text.is("Stop"));
    }

    #[test]
    fn plurals_and_decimals() {
        let seasons = |n| count(n, ("saison", "saisons"), ("season", "seasons"));
        assert_eq!([0, 1, 2].map(seasons), ["0 saison", "1 saison", "2 saisons"]);
        assert_eq!(decimal("1.5".into()), "1,5");
        with_lang(UiLang::English, || {
            assert_eq!([0, 1, 2].map(seasons), ["0 seasons", "1 season", "2 seasons"]);
            assert_eq!(decimal("1.5".into()), "1.5");
        });
    }

    #[test]
    fn every_language_is_offered_and_french_is_the_default() {
        assert_eq!(UiLang::default(), UiLang::French);
        let names: std::collections::BTreeSet<_> = UiLang::ALL.iter().map(|l| l.label()).collect();
        assert_eq!(names.len(), UiLang::ALL.len());
        for l in UiLang::ALL {
            let json = serde_json::to_string(&l).unwrap();
            assert_eq!(serde_json::from_str::<UiLang>(&json).unwrap(), l);
        }
    }
}
