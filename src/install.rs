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
/// The icon: the logo's orange lantern, on a dark rounded square.
const ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128" width="128" height="128">
<rect x="8" y="8" width="112" height="112" rx="26" fill="#14181D"/>
<g transform="translate(22 20) scale(3.5)" fill="none" stroke="#FF8C2B" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
<path d="M9.5 6a2.5 2.5 0 0 1 5 0"/><rect x="6" y="6" width="12" height="12" rx="2.5"/><path d="M8.5 20h7"/>
<path d="M10.4 9.4v5.2l4.5-2.6z" fill="#FF8C2B" stroke="none"/>
</g>
</svg>
"##;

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
    let (Some(data), Ok(exe)) = (crate::paths::user_data_home(), std::env::current_exe()) else { return };
    let entry = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Lantern\n\
         GenericName=Lecteur vidéo\n\
         Comment=Lecteur vidéo pour Jellyfin et les fichiers locaux\n\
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
