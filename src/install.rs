//! App launcher and icon for the desktop.
//!
//! Without a `.desktop` file bearing the same name as the window (`app_id`), the desktop
//! shows a raw name and a generic icon in the dock and the window switcher.
//! At startup, we therefore drop `lantern.desktop` and `lantern.svg` into the user's
//! directory (`~/.local/share`), and update them if the executable has moved.

#[cfg(target_os = "linux")]
use std::path::Path;

/// App identifier: name of the window (`app_id`), of the launcher and of the icon.
pub const APP_ID: &str = "lantern";

#[cfg(target_os = "linux")]
/// The icon: the logo's orange lantern, on a dark rounded square (also used by the packages).
const ICON: &str = include_str!("../assets/lantern.svg");

#[cfg(target_os = "linux")]
/// Writes `content` to `path` if it is not already there. Returns `true` if it changed.
fn write_if_changed(path: &Path, content: &str) -> bool {
    if std::fs::read_to_string(path).is_ok_and(|old| old == content) {
        return false;
    }
    path.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) && std::fs::write(path, content).is_ok()
}

#[cfg(target_os = "linux")]
/// Drops (or updates) the launcher and the icon. No effect if they are already up to date.
pub fn desktop_entry() {
    // inside an AppImage the executable lives in a temporary mount: launch the image itself
    let appimage = std::env::var_os("APPIMAGE").map(std::path::PathBuf::from);
    let (Some(data), Some(exe)) = (crate::paths::user_data_home(), appimage.or_else(|| std::env::current_exe().ok()))
    else {
        return;
    };
    let entry = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Lantern\n\
         GenericName=Video player\n\
         GenericName[fr]=Lecteur vidéo\n\
         Comment=Video player for Jellyfin and local files\n\
         Comment[fr]=Lecteur vidéo pour Jellyfin et les fichiers locaux\n\
         Exec=\"{}\" %U\n\
         Icon={APP_ID}\n\
         Terminal=false\n\
         Categories=AudioVideo;Video;Player;\n\
         StartupWMClass={APP_ID}\n\
         MimeType=video/mp4;video/x-matroska;video/webm;video/quicktime;video/x-msvideo;video/mpeg;video/mp2t;\n",
        exe.display()
    );
    let icons = data.join("icons/hicolor");
    if write_if_changed(&icons.join(format!("scalable/apps/{APP_ID}.svg")), ICON) {
        // the desktop rereads an icon theme when its directory's modification date changes
        let _ = std::fs::File::open(&icons).and_then(|d| d.set_modified(std::time::SystemTime::now()));
    }
    write_if_changed(&data.join(format!("applications/{APP_ID}.desktop")), &entry);
}
