//! Lecteur vidéo en Rust : GPUI (interface, rendu GPU) + libmpv (lecture).
//!
//! Interface plein cadre façon YouTube / Netflix / Plex : contrôles en surimpression
//! qui se masquent tout seuls, barre de progression avec aperçu du temps et zone
//! préchargée, menus vitesse / audio / sous-titres, reprise de lecture, récents,
//! glisser-déposer, raccourcis clavier YouTube.

mod desktop;
mod gpu;
mod icons;
mod mpv;
mod paths;
mod player;
mod recent;
mod shaders;
mod ui;

use gpui::{
    App, Application, Bounds, KeyBinding, WindowBackgroundAppearance, WindowBounds, WindowDecorations, WindowOptions,
    prelude::*, px, size,
};

use icons::Assets;
use player::*;

/// Le chargeur Vulkan charge tous les pilotes installés, dont plusieurs tirent
/// libLLVM (~25 Mo). Avec une carte NVIDIA, on ne garde que son pilote.
fn select_vulkan_driver() {
    let var = "VK_LOADER_DRIVERS_SELECT";
    if std::env::var_os(var).is_none() && std::path::Path::new("/proc/driver/nvidia/version").exists() {
        // SAFETY : appelé au tout début de main, avant la création de tout thread.
        unsafe { std::env::set_var(var, "*nvidia*") };
        // Idem pour EGL : sinon libglvnd charge aussi Mesa, qui tire libLLVM (~27 Mo).
        let egl = "/usr/share/glvnd/egl_vendor.d/10_nvidia.json";
        if std::env::var_os("__EGL_VENDOR_LIBRARY_FILENAMES").is_none() && std::path::Path::new(egl).exists() {
            unsafe { std::env::set_var("__EGL_VENDOR_LIBRARY_FILENAMES", egl) };
        }
    }
}

fn main() {
    env_logger::init(); // messages internes de GPUI/mpv : RUST_LOG=warn cargo run
    select_vulkan_driver();
    Application::new().with_assets(Assets).run(|cx: &mut App| {
        cx.bind_keys([
            KeyBinding::new("space", PlayPause, None),
            KeyBinding::new("k", PlayPause, None),
            KeyBinding::new("left", SeekBack5, None),
            KeyBinding::new("right", SeekFwd5, None),
            KeyBinding::new("j", SeekBack10, None),
            KeyBinding::new("l", SeekFwd10, None),
            KeyBinding::new("up", VolumeUp, None),
            KeyBinding::new("down", VolumeDown, None),
            KeyBinding::new("m", ToggleMute, None),
            KeyBinding::new("f", ToggleFullscreen, None),
            KeyBinding::new("f11", ToggleFullscreen, None),
            KeyBinding::new("escape", Escape, None),
            KeyBinding::new("c", CycleSubs, None),
            KeyBinding::new("ctrl-o", OpenFile, None),
            KeyBinding::new("ctrl-v", PasteUrl, None),
            KeyBinding::new("ctrl-w", CloseMedia, None),
            KeyBinding::new("ctrl-q", Quit, None),
            KeyBinding::new("q", Quit, None),
            KeyBinding::new("i", ToggleStats, None),
        ]);
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1280.), px(760.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                window_decorations: Some(WindowDecorations::Client),
                window_background: WindowBackgroundAppearance::Transparent,
                window_min_size: Some(size(px(560.), px(360.))),
                app_id: Some("gpui-player".into()),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Player::new(window, cx)),
        )
        .unwrap();
        cx.activate(true);
    });
}
