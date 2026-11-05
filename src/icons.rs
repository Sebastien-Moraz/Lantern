//! Icônes SVG embarquées dans le binaire (tracés Material Icons, licence Apache-2.0).
//!
//! GPUI ne sait pas afficher les emojis comme icônes : on lui fournit des SVG via
//! un `AssetSource`. Il les rastérise en masque alpha et les colorie avec
//! `text_color`, la couleur de remplissage dans le SVG n'a donc pas d'importance.

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Play,
    Pause,
    Replay,
    Forward,
    VolumeUp,
    VolumeDown,
    VolumeOff,
    Fullscreen,
    FullscreenExit,
    Tune,
    Subtitles,
    Folder,
    Link,
    Close,
    Minimize,
    Maximize,
    Restore,
    ChevronRight,
    ChevronLeft,
    Check,
    Spinner,
    PlayCircle,
    History,
}

impl Icon {
    pub fn path(self) -> SharedString {
        format!("icons/{self:?}.svg").into()
    }

    fn svg(self) -> String {
        let body = match self {
            Icon::Play => path("M8 5v14l11-7z"),
            Icon::Pause => path("M6 19h4V5H6v14zm8-14v14h4V5h-4z"),
            Icon::Replay => path(REPLAY),
            // même flèche, en miroir
            Icon::Forward => format!(r#"<g transform="translate(24 0) scale(-1 1)">{}</g>"#, path(REPLAY)),
            Icon::VolumeUp => path(
                "M3 9v6h4l5 5V4L7 9H3zm13.5 3c0-1.77-1.02-3.29-2.5-4.03v8.05c1.48-.73 2.5-2.25 2.5-4.02zM14 3.23v2.06c2.89.86 5 3.54 5 6.71s-2.11 5.85-5 6.71v2.06c4.01-.91 7-4.49 7-8.77s-2.99-7.86-7-8.77z",
            ),
            Icon::VolumeDown => path("M18.5 12c0-1.77-1.02-3.29-2.5-4.03v8.05c1.48-.73 2.5-2.25 2.5-4.02zM5 9v6h4l5 5V4L9 9H5z"),
            Icon::VolumeOff => path(
                "M16.5 12c0-1.77-1.02-3.29-2.5-4.03v2.21l2.45 2.45c.03-.2.05-.41.05-.63zm2.5 0c0 .94-.2 1.82-.54 2.64l1.51 1.51C20.63 14.91 21 13.5 21 12c0-4.28-2.99-7.86-7-8.77v2.06c2.89.86 5 3.54 5 6.71zM4.27 3L3 4.27 7.73 9H3v6h4l5 5v-6.73l4.25 4.25c-.67.52-1.42.93-2.25 1.18v2.06c1.38-.31 2.63-.95 3.69-1.81L19.73 21 21 19.73l-9-9L4.27 3zM12 4L9.91 6.09 12 8.18V4z",
            ),
            Icon::Fullscreen => path("M7 14H5v5h5v-2H7v-3zm-2-4h2V7h3V5H5v5zm12 7h-3v2h5v-5h-2v3zM14 5v2h3v3h2V5h-5z"),
            Icon::FullscreenExit => path("M5 16h3v3h2v-5H5v2zm3-8H5v2h5V5H8v3zm6 11h2v-3h3v-2h-5v5zm2-11V5h-2v5h5V8h-3z"),
            Icon::Tune => path(
                "M3 17v2h6v-2H3zM3 5v2h10V5H3zm10 16v-2h8v-2h-8v-2h-2v6h2zM7 9v2H3v2h4v2h2V9H7zm14 4v-2H11v2h10zm-6-4h2V7h4V5h-4V3h-2v6z",
            ),
            Icon::Subtitles => path(
                "M20 4H4c-1.1 0-2 .9-2 2v12c0 1.1.9 2 2 2h16c1.1 0 2-.9 2-2V6c0-1.1-.9-2-2-2zM4 12h4v2H4v-2zm10 6H4v-2h10v2zm6 0h-4v-2h4v2zm0-4H10v-2h10v2z",
            ),
            Icon::Folder => path("M10 4H4c-1.1 0-1.99.9-1.99 2L2 18c0 1.1.9 2 2 2h16c1.1 0 2-.9 2-2V8c0-1.1-.9-2-2-2h-8l-2-2z"),
            Icon::Link => path(
                "M3.9 12c0-1.71 1.39-3.1 3.1-3.1h4V7H7c-2.76 0-5 2.24-5 5s2.24 5 5 5h4v-1.9H7c-1.71 0-3.1-1.39-3.1-3.1zM8 13h8v-2H8v2zm9-6h-4v1.9h4c1.71 0 3.1 1.39 3.1 3.1s-1.39 3.1-3.1 3.1h-4V17h4c2.76 0 5-2.24 5-5s-2.24-5-5-5z",
            ),
            Icon::Close => path(
                "M19 6.41L17.59 5 12 10.59 6.41 5 5 6.41 10.59 12 5 17.59 6.41 19 12 13.41 17.59 19 19 17.59 13.41 12z",
            ),
            Icon::Minimize => path("M6 11h12v2H6z"),
            Icon::Maximize => path("M18 4H6c-1.1 0-2 .9-2 2v12c0 1.1.9 2 2 2h12c1.1 0 2-.9 2-2V6c0-1.1-.9-2-2-2zm0 14H6V6h12v12z"),
            Icon::Restore => path(
                "M3 5H1v16c0 1.1.9 2 2 2h16v-2H3V5zm18-4H7c-1.1 0-2 .9-2 2v14c0 1.1.9 2 2 2h14c1.1 0 2-.9 2-2V3c0-1.1-.9-2-2-2zm0 16H7V3h14v14z",
            ),
            Icon::ChevronRight => path("M10 6L8.59 7.41 13.17 12l-4.58 4.59L10 18l6-6z"),
            Icon::ChevronLeft => path("M15.41 7.41L14 6l-6 6 6 6 1.41-1.41L10.83 12z"),
            Icon::Check => path("M9 16.17L4.83 12l-1.42 1.41L9 19 21 7l-1.41-1.41z"),
            Icon::Spinner => r##"<circle cx="12" cy="12" r="9" fill="none" stroke="#fff" stroke-width="2.5" stroke-linecap="round" stroke-dasharray="38 100"/>"##.into(),
            Icon::PlayCircle => path(
                "M12 2C6.48 2 2 6.48 2 12s4.48 10 10 10 10-4.48 10-10S17.52 2 12 2zm-2 14.5v-9l6 4.5-6 4.5z",
            ),
            Icon::History => path(
                "M13 3c-4.97 0-9 4.03-9 9H1l3.89 3.89.07.14L9 12H6c0-3.87 3.13-7 7-7s7 3.13 7 7-3.13 7-7 7c-1.93 0-3.68-.79-4.94-2.06l-1.42 1.42C8.27 19.99 10.51 21 13 21c4.97 0 9-4.03 9-9s-4.03-9-9-9zm-1 5v5l4.28 2.54.72-1.21-3.5-2.08V8H12z",
            ),
        };
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24">{body}</svg>"#)
    }

    pub const ALL: [Icon; 23] = [
        Icon::Play,
        Icon::Pause,
        Icon::Replay,
        Icon::Forward,
        Icon::VolumeUp,
        Icon::VolumeDown,
        Icon::VolumeOff,
        Icon::Fullscreen,
        Icon::FullscreenExit,
        Icon::Tune,
        Icon::Subtitles,
        Icon::Folder,
        Icon::Link,
        Icon::Close,
        Icon::Minimize,
        Icon::Maximize,
        Icon::Restore,
        Icon::ChevronRight,
        Icon::ChevronLeft,
        Icon::Check,
        Icon::Spinner,
        Icon::PlayCircle,
        Icon::History,
    ];
}

const REPLAY: &str =
    "M12 5V1L7 6l5 5V7c3.31 0 6 2.69 6 6s-2.69 6-6 6-6-2.69-6-6H4c0 4.42 3.58 8 8 8s8-3.58 8-8-3.58-8-8-8z";

fn path(d: &str) -> String {
    format!(r##"<path fill="#fff" d="{d}"/>"##)
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(Icon::ALL.iter().find(|i| i.path().as_ref() == path).map(|i| Cow::Owned(i.svg().into_bytes())))
    }

    fn list(&self, _path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Icon::ALL.iter().map(|i| i.path()).collect())
    }
}

/// `cargo test dump_icons -- --ignored` écrit les SVG dans target/icons pour les vérifier.
#[cfg(test)]
mod tests {
    #[test]
    #[ignore]
    fn dump_icons() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/target/icons");
        std::fs::create_dir_all(dir).unwrap();
        for i in super::Icon::ALL {
            std::fs::write(format!("{dir}/{i:?}.svg"), i.svg()).unwrap();
        }
    }
}
