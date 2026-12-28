//! Video player in Rust: GPUI (interface, GPU rendering) + libmpv (playback).
//!
//! Full-frame interface in the style of YouTube / Netflix / Plex: overlay controls
//! that hide on their own, progress bar with time preview and buffered range,
//! speed / audio / subtitle menus, playback resume, recents,
//! drag and drop, YouTube keyboard shortcuts.

// Windows: a graphical program, started without a console window.
#![cfg_attr(windows, windows_subsystem = "windows")]

// (first: its `trf!` macro is used by the other modules)
#[macro_use]
mod i18n;

mod audio;
mod browse;
#[cfg_attr(windows, path = "desktop_windows.rs")]
mod desktop;
mod gpu;
mod icons;
mod install;
mod jellyfin;
mod keys;
mod mpv;
mod offline;
mod paths;
mod player;
mod prefs;
mod recent;
mod shaders;
mod system;
mod ui;
mod update;

use std::rc::Rc;

use gpui::{
    App, Application, Bounds, CursorHideMode, Platform, WindowBackgroundAppearance, WindowBounds, WindowDecorations,
    WindowOptions, prelude::*, px, size,
};

use icons::Assets;
use player::Player;

/// GPUI's platform, to hide the mouse cursor: `App` only does it on key presses.
struct HostPlatform(Rc<dyn Platform>);

impl gpui::Global for HostPlatform {}

impl HostPlatform {
    /// Hides the cursor until the mouse moves.
    fn hide_cursor(cx: &App) {
        if let Some(platform) = cx.try_global::<Self>() {
            platform.0.hide_cursor_until_mouse_moves();
        }
    }
}

/// Command-line mode for Jellyfin (diagnostics):
/// `--jellyfin-login <server>` (Quick Connect) and `--jellyfin-test`.
fn jellyfin_cli(args: &[String]) -> Option<i32> {
    use jellyfin::{Client, Session, normalize_server};
    match args.first().map(String::as_str)? {
        "--jellyfin-login" => {
            let mut session = Session::load();
            session.server = normalize_server(args.get(1).map(String::as_str).unwrap_or(&session.server));
            session.token.clear();
            let client = Client::new(session);
            let info = match client.public_info() {
                Ok(i) => i,
                Err(e) => {
                    eprintln!("Server unreachable: {e}");
                    return Some(1);
                }
            };
            println!("Server \"{}\" (Jellyfin {})", info.server_name, info.version);
            let qc = match client.quick_connect_start() {
                Ok(q) => q,
                Err(e) => {
                    eprintln!("Quick Connect unavailable: {e}");
                    return Some(1);
                }
            };
            println!("Quick Connect code: {}", qc.code);
            println!("Approve it in Jellyfin: Settings (profile) → Quick Connect. Waiting…");
            for _ in 0..300 {
                std::thread::sleep(std::time::Duration::from_secs(2));
                if client.quick_connect_check(&qc.secret).unwrap_or(false) {
                    match client.quick_connect_finish(&qc.secret) {
                        Ok(auth) => {
                            let c = client.with_auth(&auth, &info.server_name);
                            c.session().save();
                            println!("Signed in as {}.", auth.user.name);
                            return Some(0);
                        }
                        Err(e) => {
                            eprintln!("{e}");
                            return Some(1);
                        }
                    }
                }
            }
            eprintln!("Timed out.");
            Some(1)
        }
        "--jellyfin-probe" => {
            // previews and segments of an item, as read by the player
            let client = Client::new(Session::load());
            let Some(id) = args.get(1) else {
                eprintln!("usage: --jellyfin-probe <id>");
                return Some(2);
            };
            let item = match client.item(id) {
                Ok(i) => i,
                Err(e) => {
                    eprintln!("{e}");
                    return Some(1);
                }
            };
            println!("{} ({})", item.name, item.kind);
            let source = item.media_sources.first().map(|s| s.id.clone()).unwrap_or_default();
            match item.trickplay_for(&source) {
                Some(t) => {
                    println!(
                        "previews: {}×{} px, sheets of {}×{}, {} thumbnails, one every {} ms",
                        t.width, t.height, t.tile_width, t.tile_height, t.thumbnail_count, t.interval
                    );
                    match client.trickplay_sheet(&item.id, &source, t.width, 0).map(|b| image::load_from_memory(&b)) {
                        Ok(Ok(img)) => println!("sheet 0: {}×{} px", img.width(), img.height()),
                        Ok(Err(e)) => println!("sheet 0 unreadable: {e}"),
                        Err(e) => println!("sheet 0: {e}"),
                    }
                }
                None => println!("previews: none"),
            }
            match client.media_segments(&item.id) {
                Ok(v) if v.is_empty() => println!("segments: none"),
                Ok(v) => {
                    for s in v {
                        println!("segment {:<6} {:>7.1} s → {:>7.1} s", s.kind, s.start(), s.end());
                    }
                }
                Err(e) => println!("segments: {e}"),
            }
            Some(0)
        }
        "--jellyfin-tracks" => {
            // audio track and subtitle chosen at the start of a playback (preferences applied)
            let client = Client::new(Session::load());
            let Some(id) = args.get(1) else {
                eprintln!("usage: --jellyfin-tracks <id>");
                return Some(2);
            };
            let item = match client.item(id) {
                Ok(i) => i,
                Err(e) => {
                    eprintln!("{e}");
                    return Some(1);
                }
            };
            let Some(source) = item.media_sources.first() else {
                eprintln!("no playable file");
                return Some(1);
            };
            let p = prefs::get();
            println!("{} — audio {:?}, subtitles {:?}", item.name, p.audio_lang, p.subtitles);
            let pick = jellyfin::tracks::pick(source, p.audio_lang, p.subtitles, None, false);
            for s in source.media_streams.iter().filter(|s| s.kind == "Audio" || s.kind == "Subtitle") {
                let chosen = Some(s.index) == pick.audio || Some(s.index) == pick.subtitle;
                println!(
                    "{} {:>2} {:<8} {:<40} lang={:?}{}",
                    if chosen { "→" } else { " " },
                    s.index,
                    s.kind,
                    s.display_title.as_deref().unwrap_or(""),
                    jellyfin::tracks::lang(s),
                    if s.kind == "Subtitle" && jellyfin::tracks::is_forced(s) { " forced" } else { "" }
                );
            }
            Some(0)
        }
        "--jellyfin-test" => {
            let client = Client::new(Session::load());
            let show = |title: &str, r: Result<Vec<jellyfin::Item>, String>| match r {
                Ok(items) => {
                    println!("== {title} ({})", items.len());
                    for i in items.iter().take(8) {
                        println!(
                            "   {:<10} {:<45} {} {}",
                            i.kind,
                            i.series_name.as_ref().map_or(i.name.clone(), |s| format!("{s} — {}", i.name)),
                            i.collection_type.clone().unwrap_or_default(),
                            i.progress().map_or(String::new(), |p| format!("{:.0}%", p * 100.))
                        );
                    }
                }
                Err(e) => println!("== {title}: ERROR {e}"),
            };
            let views = client.views();
            show("Libraries", views.clone());
            show("Resume", client.resume(12));
            show("Next up", client.next_up(12));
            for v in views.unwrap_or_default() {
                show(&format!("Latest: {}", v.name), client.latest(&v.id, 8));
                match client.library(&v, &Default::default(), 0, 5) {
                    Ok(r) => println!("   → {} items in total", r.total_record_count),
                    Err(e) => println!("   → ERROR {e}"),
                }
            }
            Some(0)
        }
        _ => None,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = jellyfin_cli(&args) {
        std::process::exit(code);
    }
    // (just updated: the previous version is still quitting)
    #[cfg(target_os = "linux")]
    update::wait_for_previous();
    env_logger::init(); // internal GPUI/mpv messages: RUST_LOG=warn cargo run
    system::select_graphics_driver();
    // after select_graphics_driver (which modifies the environment): spawns a thread
    jellyfin::pending::install_handlers();
    // launcher and icon for the desktop (off the startup path); after the two above, which
    // must run before any other thread exists
    #[cfg(target_os = "linux")]
    std::thread::spawn(install::desktop_entry);
    #[cfg(windows)]
    std::thread::spawn(update::remove_old_files);
    let platform = gpui_platform::current_platform(false);
    Application::with_platform(platform.clone()).with_assets(Assets).run(|cx: &mut App| {
        cx.set_global(HostPlatform(platform));
        // the player hides the cursor itself, along with its controls
        cx.set_cursor_hide_mode(CursorHideMode::Never);
        ui::theme::load_fonts(cx);
        ui::theme::set_accent(prefs::get().accent);
        keys::apply(&prefs::get().shortcuts, cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1280.), px(760.)), cx);
        let window = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                window_decorations: Some(WindowDecorations::Client),
                // transparent where the video under the interface shows through (Wayland
                // subsurface, Windows child window); `Opaque` would paint it white on Windows
                window_background: WindowBackgroundAppearance::Transparent,
                window_min_size: Some(size(px(560.), px(360.))),
                app_id: Some(install::APP_ID.into()),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Player::new(window, cx)),
        );
        cx.spawn(async move |cx| {
            window.await.expect("cannot open the window");
            cx.update(|cx| cx.activate(true));
        })
        .detach();
    });
}

#[cfg(test)]
mod tests {
    /// Cargo only warns when a `[patch]` no longer applies (GPUI upgrade): on Windows, the
    /// video would then hide the player's interface.
    #[test]
    fn the_windows_renderer_draws_above_the_video() {
        let lock = include_str!("../Cargo.lock").replace("\r\n", "\n");
        let packages: Vec<_> =
            lock.split("[[package]]\n").filter(|p| p.starts_with("name = \"gpui_renderer_d3d11\"\n")).collect();
        assert_eq!(packages.len(), 1);
        assert!(!packages[0].contains("source = "), "the patched renderer is not used");

        let renderer = include_str!("../patches/gpui_renderer_d3d11/src/directx_renderer.rs");
        assert!(renderer.contains("CreateTargetForHwnd(hwnd, true)"));
        assert!(!renderer.contains("CreateTargetForHwnd(hwnd, false)"));
    }
}
