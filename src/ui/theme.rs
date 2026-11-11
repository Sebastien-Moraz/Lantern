//! Jetons du design « Lantern » : couleurs, police, accent réglable.
//!
//! Thème sombre unique. Tout se dessine avec des rectangles arrondis, des bordures,
//! des dégradés linéaires à deux arrêts, de l'opacité, des images, des icônes
//! monochromes et une seule police (Figtree, chiffres tabulaires).

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use gpui::{App, Font, FontFeatures, FontStyle, FontWeight, Hsla, rgb};

/// Fond des fenêtres et des pages.
pub const BG: u32 = 0x0A0C0F;
/// Barre de titre, navigation.
pub const S0: u32 = 0x0E1115;
/// Panneaux, dialogues.
pub const S1: u32 = 0x12151A;
/// Champs, survol, squelettes.
pub const S2: u32 = 0x1A1E25;
/// Sélection, bouton secondaire.
pub const S3: u32 = 0x242A33;
/// Filets de 1 px.
pub const LINE: u32 = 0x2B313B;
pub const T1: u32 = 0xF3F5F7;
pub const T2: u32 = 0xAEB5C0;
pub const T3: u32 = 0x8891A0;
pub const OK: u32 = 0x3DD68C;
pub const WARN: u32 = 0xF5B83D;
pub const ERR: u32 = 0xFF6170;
/// Orange du logo (fixe, quelle que soit la couleur d'accent).
pub const LANTERN: u32 = 0xFF8C2B;
/// Accent par défaut.
pub const DEFAULT_ACCENT: u32 = 0x3FD0F2;

static ACCENT: AtomicU32 = AtomicU32::new(DEFAULT_ACCENT);

pub fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

pub fn accent_hex() -> u32 {
    ACCENT.load(Ordering::Relaxed)
}

/// Couleur d'accent (préférence « Couleur du lecteur »).
pub fn accent() -> Hsla {
    c(accent_hex())
}

pub fn set_accent(hex: u32) {
    ACCENT.store(hex & 0xFF_FFFF, Ordering::Relaxed);
}

/// Texte posé sur l'accent : sombre sur un accent clair, blanc sur un accent foncé.
pub fn on_accent() -> Hsla {
    if accent().l > 0.55 { c(0x04181E) } else { c(0xFFFFFF) }
}

/// Même teinte, luminosité multipliée (survol : ×1,14, appui : ×0,86).
pub fn brighten(color: Hsla, factor: f32) -> Hsla {
    Hsla { l: (color.l * factor).clamp(0., 1.), ..color }
}

pub const FAMILY: &str = "Figtree";

/// Police de l'interface, chiffres tabulaires (les durées ne bougent pas en défilant).
pub fn font() -> Font {
    Font {
        family: FAMILY.into(),
        features: FontFeatures(Arc::new(vec![("tnum".into(), 1)])),
        fallbacks: None,
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
    }
}

/// Charge Figtree (embarquée dans le binaire, licence OFL : `assets/fonts/OFL.txt`).
pub fn load_fonts(cx: &App) {
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(include_bytes!("../../assets/fonts/Figtree-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Figtree-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Figtree-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Figtree-Bold.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Figtree-ExtraBold.ttf")),
    ];
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        eprintln!("Police Figtree : {e}");
    }
}
