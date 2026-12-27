//! Interface icons (the "Lantern" set: 1.8 px strokes on a 24 grid, rounded
//! caps), embedded in the binary.
//!
//! GPUI rasterizes SVGs into an alpha mask and tints them with `text_color`: the color
//! in the SVG does not matter. It does not render SVG text: the "10" of the
//! ±10 s buttons is drawn as paths.

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Home,
    Logo,
    Search,
    Film,
    Tv,
    Star,
    Heart,
    Folder,
    Playlist,
    Play,
    Pause,
    Back10,
    Fwd10,
    Volume,
    Mute,
    Subtitles,
    Settings,
    Fullscreen,
    FullscreenExit,
    Minimize,
    Maximize,
    Close,
    ArrowLeft,
    ChevronLeft,
    ChevronRight,
    Check,
    Warning,
    ServerOff,
    Next,
    Link,
    File,
    Drop,
    Sort,
    Filter,
    Stats,
    Eye,
    Retry,
    Bolt,
    Audio,
    Headphones,
    Speed,
    Wand,
    Hd,
    Chapters,
    Keyboard,
    Users,
    Spinner,
    Download,
    Trash,
}

impl Icon {
    /// Name of the embedded file (asked for at every rendering: nothing is allocated).
    pub fn path(self) -> SharedString {
        SharedString::new_static(self.file())
    }

    const fn file(self) -> &'static str {
        match self {
            Icon::Home => "icons/Home.svg",
            Icon::Logo => "icons/Logo.svg",
            Icon::Search => "icons/Search.svg",
            Icon::Film => "icons/Film.svg",
            Icon::Tv => "icons/Tv.svg",
            Icon::Star => "icons/Star.svg",
            Icon::Heart => "icons/Heart.svg",
            Icon::Folder => "icons/Folder.svg",
            Icon::Playlist => "icons/Playlist.svg",
            Icon::Play => "icons/Play.svg",
            Icon::Pause => "icons/Pause.svg",
            Icon::Back10 => "icons/Back10.svg",
            Icon::Fwd10 => "icons/Fwd10.svg",
            Icon::Volume => "icons/Volume.svg",
            Icon::Mute => "icons/Mute.svg",
            Icon::Subtitles => "icons/Subtitles.svg",
            Icon::Settings => "icons/Settings.svg",
            Icon::Fullscreen => "icons/Fullscreen.svg",
            Icon::FullscreenExit => "icons/FullscreenExit.svg",
            Icon::Minimize => "icons/Minimize.svg",
            Icon::Maximize => "icons/Maximize.svg",
            Icon::Close => "icons/Close.svg",
            Icon::ArrowLeft => "icons/ArrowLeft.svg",
            Icon::ChevronLeft => "icons/ChevronLeft.svg",
            Icon::ChevronRight => "icons/ChevronRight.svg",
            Icon::Check => "icons/Check.svg",
            Icon::Warning => "icons/Warning.svg",
            Icon::ServerOff => "icons/ServerOff.svg",
            Icon::Next => "icons/Next.svg",
            Icon::Link => "icons/Link.svg",
            Icon::File => "icons/File.svg",
            Icon::Drop => "icons/Drop.svg",
            Icon::Sort => "icons/Sort.svg",
            Icon::Filter => "icons/Filter.svg",
            Icon::Stats => "icons/Stats.svg",
            Icon::Eye => "icons/Eye.svg",
            Icon::Retry => "icons/Retry.svg",
            Icon::Bolt => "icons/Bolt.svg",
            Icon::Audio => "icons/Audio.svg",
            Icon::Headphones => "icons/Headphones.svg",
            Icon::Speed => "icons/Speed.svg",
            Icon::Wand => "icons/Wand.svg",
            Icon::Hd => "icons/Hd.svg",
            Icon::Chapters => "icons/Chapters.svg",
            Icon::Keyboard => "icons/Keyboard.svg",
            Icon::Users => "icons/Users.svg",
            Icon::Spinner => "icons/Spinner.svg",
            Icon::Download => "icons/Download.svg",
            Icon::Trash => "icons/Trash.svg",
        }
    }

    fn svg(self) -> String {
        let body = match self {
            Icon::Home => r##"<path d="M4 11l8-7 8 7v8a1 1 0 0 1-1 1h-4v-6H9v6H5a1 1 0 0 1-1-1z"/>"##,
            Icon::Logo => {
                r##"<path d="M9.5 6a2.5 2.5 0 0 1 5 0"/><rect x="6" y="6" width="12" height="12" rx="2.5"/><path d="M8.5 20h7"/><path d="M10.4 9.4v5.2l4.5-2.6z" fill="#fff" stroke="none"/>"##
            }
            Icon::Search => r##"<circle cx="11" cy="11" r="6.5"/><path d="M16 16l4.5 4.5"/>"##,
            Icon::Film => {
                r##"<rect x="3.5" y="4.5" width="17" height="15" rx="2"/><path d="M8 4.5v15M16 4.5v15M3.5 9.5H8M3.5 14.5H8M16 9.5h4.5M16 14.5h4.5"/>"##
            }
            Icon::Tv => r##"<rect x="3" y="5" width="18" height="12" rx="2"/><path d="M8 21h8M12 17v4"/>"##,
            Icon::Star => r##"<path d="M12 3.5l2.6 5.4 5.9.8-4.3 4.1 1 5.8-5.2-2.8-5.2 2.8 1-5.8L3.5 9.7l5.9-.8z"/>"##,
            Icon::Heart => r##"<path d="M12 19.5l-7-6.8a4.4 4.4 0 0 1 6.2-6.2l.8.8.8-.8a4.4 4.4 0 0 1 6.2 6.2z"/>"##,
            Icon::Folder => {
                r##"<path d="M3.5 7a2 2 0 0 1 2-2h4l2 2.5h7a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z"/>"##
            }
            Icon::Playlist => {
                r##"<path d="M4 6h16M4 11h16M4 16h7"/><path d="M15 14v6.5l5-3.25z" fill="#fff" stroke="none"/>"##
            }
            Icon::Play => {
                r##"<path d="M8 5.2v13.6a.6.6 0 0 0 .9.5l11-6.8a.6.6 0 0 0 0-1L8.9 4.7a.6.6 0 0 0-.9.5z" fill="#fff" stroke="none"/>"##
            }
            Icon::Pause => {
                r##"<rect x="6" y="5" width="4.2" height="14" rx="1" fill="#fff" stroke="none"/><rect x="13.8" y="5" width="4.2" height="14" rx="1" fill="#fff" stroke="none"/>"##
            }
            Icon::Back10 => {
                r##"<path d="M4.5 12a7.5 7.5 0 1 0 2.4-5.5"/><path d="M4 4v4.5h4.5"/><path d="M9.6 11.3l1.1-.8v5" stroke-width="1.4"/><ellipse cx="13.9" cy="12.9" rx="1.45" ry="2.35" stroke-width="1.4"/>"##
            }
            Icon::Fwd10 => {
                r##"<path d="M19.5 12a7.5 7.5 0 1 1-2.4-5.5"/><path d="M20 4v4.5h-4.5"/><path d="M9.6 11.3l1.1-.8v5" stroke-width="1.4"/><ellipse cx="13.9" cy="12.9" rx="1.45" ry="2.35" stroke-width="1.4"/>"##
            }
            Icon::Volume => {
                r##"<path d="M4 9.5v5h3.5l4.5 4v-13l-4.5 4z"/><path d="M15.5 9a4.2 4.2 0 0 1 0 6M18 6.5a8 8 0 0 1 0 11"/>"##
            }
            Icon::Mute => r##"<path d="M4 9.5v5h3.5l4.5 4v-13l-4.5 4z"/><path d="M16 9.5l5 5M21 9.5l-5 5"/>"##,
            Icon::Subtitles => {
                r##"<rect x="3" y="5" width="18" height="14" rx="2.5"/><path d="M7 15h4M13.5 15H17M7 11.5h2.5M12 11.5h5"/>"##
            }
            Icon::Settings => {
                r##"<path d="M4 7h9M17 7h3M4 17h3M11 17h9"/><circle cx="15" cy="7" r="2"/><circle cx="9" cy="17" r="2"/>"##
            }
            Icon::Fullscreen => r##"<path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"/>"##,
            Icon::FullscreenExit => r##"<path d="M9 4v5H4M15 4v5h5M9 20v-5H4M15 20v-5h5"/>"##,
            Icon::Minimize => r##"<path d="M6 12h12"/>"##,
            Icon::Maximize => r##"<rect x="6" y="6" width="12" height="12" rx="1.5"/>"##,
            Icon::Close => r##"<path d="M6.5 6.5l11 11M17.5 6.5l-11 11"/>"##,
            Icon::ArrowLeft => r##"<path d="M19 12H5M11 6l-6 6 6 6"/>"##,
            Icon::ChevronLeft => r##"<path d="M14.5 6l-6 6 6 6"/>"##,
            Icon::ChevronRight => r##"<path d="M9.5 6l6 6-6 6"/>"##,
            Icon::Check => r##"<path d="M5 12.5l4.5 4.5L19 7.5"/>"##,
            Icon::Warning => r##"<path d="M12 4l9 15.5H3z"/><path d="M12 10v4.5M12 17.2v.3"/>"##,
            Icon::ServerOff => {
                r##"<rect x="4" y="4.5" width="16" height="6" rx="1.5"/><rect x="4" y="13.5" width="16" height="6" rx="1.5"/><path d="M7.5 7.5h.01M7.5 16.5h.01M3 3l18 18"/>"##
            }
            Icon::Next => r##"<path d="M6 5.5v13l9-6.5z" fill="#fff" stroke="none"/><path d="M18 5.5v13"/>"##,
            Icon::Link => {
                r##"<path d="M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1"/>"##
            }
            Icon::File => {
                r##"<path d="M7 3.5h7l4 4V19a1.5 1.5 0 0 1-1.5 1.5h-9.5A1.5 1.5 0 0 1 5.5 19V5A1.5 1.5 0 0 1 7 3.5z"/><path d="M10.5 11v5l4-2.5z"/>"##
            }
            Icon::Drop => r##"<path d="M12 4v10M7.5 10l4.5 4.5 4.5-4.5M4.5 18.5h15"/>"##,
            Icon::Sort => r##"<path d="M7 5v14M3.5 15.5L7 19l3.5-3.5M17 19V5M13.5 8.5L17 5l3.5 3.5"/>"##,
            Icon::Filter => r##"<path d="M4 5.5h16l-6.2 7.3v5.4l-3.6 1.8v-7.2z"/>"##,
            Icon::Stats => r##"<path d="M3 12h4l2.5-6 4 12 2.5-6h5"/>"##,
            Icon::Eye => {
                r##"<path d="M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12z"/><circle cx="12" cy="12" r="2.8"/>"##
            }
            Icon::Retry => r##"<path d="M19.5 12a7.5 7.5 0 1 1-2.4-5.5"/><path d="M20 4v4.5h-4.5"/>"##,
            Icon::Bolt => r##"<path d="M13 3L5 13.5h6L10 21l8-10.5h-6z"/>"##,
            Icon::Audio => r##"<path d="M5 10v4M9 6v12M13 9v6M17 4v16M21 10v4"/>"##,
            Icon::Headphones => {
                r##"<path d="M4.5 14.5V12a7.5 7.5 0 0 1 15 0v2.5"/><rect x="3" y="14" width="4.5" height="6.5" rx="1.8"/><rect x="16.5" y="14" width="4.5" height="6.5" rx="1.8"/>"##
            }
            Icon::Speed => r##"<path d="M4.5 17a8.5 8.5 0 1 1 15 0"/><path d="M12 13l4-5"/>"##,
            Icon::Wand => r##"<path d="M5 19L16 8M14 6l4 4M18 14v4M16 16h4M7 4v3M5.5 5.5h3"/>"##,
            Icon::Hd => {
                r##"<rect x="3" y="6" width="18" height="12" rx="2.5"/><path d="M7 9.5v5M10.5 9.5v5M7 12h3.5M13.5 9.5v5h1.5a2.5 2.5 0 0 0 0-5z"/>"##
            }
            Icon::Chapters => r##"<path d="M9 6.5h11M9 12h11M9 17.5h11M4.5 6.5h.01M4.5 12h.01M4.5 17.5h.01"/>"##,
            Icon::Keyboard => {
                r##"<rect x="2.5" y="6" width="19" height="12" rx="2"/><path d="M6.5 10h.01M10.2 10h.01M13.8 10h.01M17.5 10h.01M8 14h8"/>"##
            }
            Icon::Users => {
                r##"<circle cx="9" cy="8.5" r="3.5"/><path d="M2.5 19.5a6.5 6.5 0 0 1 13 0"/><path d="M15.5 5.3a3.5 3.5 0 0 1 0 6.4M18 14.2a6.5 6.5 0 0 1 3.5 5.3"/>"##
            }
            Icon::Spinner => r##"<circle cx="12" cy="12" r="9" stroke-width="2.5" stroke-dasharray="38 100"/>"##,
            Icon::Download => {
                r##"<path d="M12 4v11M7.5 10.5L12 15l4.5-4.5M4 16v2.5A1.5 1.5 0 0 0 5.5 20h13a1.5 1.5 0 0 0 1.5-1.5V16"/>"##
            }
            Icon::Trash => {
                r##"<path d="M4.5 7h15M9.5 7V4.5h5V7M6.5 7l.8 12a1.5 1.5 0 0 0 1.5 1.5h6.4a1.5 1.5 0 0 0 1.5-1.5l.8-12M10 11v5.5M14 11v5.5"/>"##
            }
        };
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="#fff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"##
        )
    }

    pub const ALL: [Icon; 49] = [
        Icon::Home,
        Icon::Logo,
        Icon::Search,
        Icon::Film,
        Icon::Tv,
        Icon::Star,
        Icon::Heart,
        Icon::Folder,
        Icon::Playlist,
        Icon::Play,
        Icon::Pause,
        Icon::Back10,
        Icon::Fwd10,
        Icon::Volume,
        Icon::Mute,
        Icon::Subtitles,
        Icon::Settings,
        Icon::Fullscreen,
        Icon::FullscreenExit,
        Icon::Minimize,
        Icon::Maximize,
        Icon::Close,
        Icon::ArrowLeft,
        Icon::ChevronLeft,
        Icon::ChevronRight,
        Icon::Check,
        Icon::Warning,
        Icon::ServerOff,
        Icon::Next,
        Icon::Link,
        Icon::File,
        Icon::Drop,
        Icon::Sort,
        Icon::Filter,
        Icon::Stats,
        Icon::Eye,
        Icon::Retry,
        Icon::Bolt,
        Icon::Audio,
        Icon::Headphones,
        Icon::Speed,
        Icon::Wand,
        Icon::Hd,
        Icon::Chapters,
        Icon::Keyboard,
        Icon::Users,
        Icon::Spinner,
        Icon::Download,
        Icon::Trash,
    ];
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(Icon::ALL.iter().find(|i| i.file() == path).map(|i| Cow::Owned(i.svg().into_bytes())))
    }

    fn list(&self, _path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Icon::ALL.iter().map(|i| i.path()).collect())
    }
}

/// `cargo test dump_icons -- --ignored` writes the SVGs to target/icons so they can be checked.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_its_own_static_path() {
        for i in Icon::ALL {
            assert_eq!(i.path().as_ref(), format!("icons/{i:?}.svg"));
            // the same text each time, not a copy
            assert_eq!(i.path().as_ref().as_ptr(), i.path().as_ref().as_ptr());
            assert!(Assets.load(&i.path()).unwrap().is_some());
        }
        assert!(Assets.load("icons/Unknown.svg").unwrap().is_none());
    }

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
