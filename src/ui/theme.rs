//! Tokens of the "Lantern" design: colors, font, adjustable accent.
//!
//! Single dark theme. Everything is drawn with rounded rectangles, borders,
//! two-stop linear gradients, opacity, images, monochrome
//! icons and a single font (Figtree, tabular figures).

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use gpui::{App, Font, FontFeatures, FontStyle, FontWeight, Hsla, rgb};

/// Background of windows and pages.
pub const BG: u32 = 0x0A0C0F;
/// Title bar, navigation.
pub const S0: u32 = 0x0E1115;
/// Panels, dialogs.
pub const S1: u32 = 0x12151A;
/// Fields, hover, skeletons.
pub const S2: u32 = 0x1A1E25;
/// Selection, secondary button.
pub const S3: u32 = 0x242A33;
/// 1 px rules.
pub const LINE: u32 = 0x2B313B;
pub const T1: u32 = 0xF3F5F7;
pub const T2: u32 = 0xAEB5C0;
pub const T3: u32 = 0x8891A0;
pub const OK: u32 = 0x3DD68C;
pub const WARN: u32 = 0xF5B83D;
pub const ERR: u32 = 0xFF6170;
/// Logo orange (fixed, whatever the accent color).
pub const LANTERN: u32 = 0xFF8C2B;
/// Default accent.
pub const DEFAULT_ACCENT: u32 = 0x3FD0F2;

static ACCENT: AtomicU32 = AtomicU32::new(DEFAULT_ACCENT);

pub fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

pub fn accent_hex() -> u32 {
    ACCENT.load(Ordering::Relaxed)
}

/// Accent color (the "Couleur du lecteur" preference).
pub fn accent() -> Hsla {
    c(accent_hex())
}

pub fn set_accent(hex: u32) {
    ACCENT.store(hex & 0xFF_FFFF, Ordering::Relaxed);
}

/// Text placed on the accent: dark on a light accent, white on a dark accent.
pub fn on_accent() -> Hsla {
    if accent().l > 0.55 { c(0x04181E) } else { c(0xFFFFFF) }
}

/// Same hue, lightness multiplied (hover: ×1.14, pressed: ×0.86).
pub fn brighten(color: Hsla, factor: f32) -> Hsla {
    Hsla { l: (color.l * factor).clamp(0., 1.), ..color }
}

pub const FAMILY: &str = "Figtree";

/// Interface font, tabular figures (durations do not shift as they tick).
pub fn font() -> Font {
    Font {
        family: FAMILY.into(),
        features: FontFeatures(Arc::new(vec![("tnum".into(), 1)])),
        fallbacks: None,
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
    }
}

/// Loads Figtree (embedded in the binary, OFL license: `assets/fonts/OFL.txt`).
pub fn load_fonts(cx: &App) {
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(include_bytes!("../../assets/fonts/Figtree-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Figtree-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Figtree-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Figtree-Bold.ttf")),
        Cow::Borrowed(include_bytes!("../../assets/fonts/Figtree-ExtraBold.ttf")),
    ];
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        eprintln!("Figtree font: {e}");
    }
}
