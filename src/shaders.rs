//! mpv GLSL shaders: presets (official Anime4K chains, FSRCNNX…),
//! detection of the files present and remembering the choice.
//!
//! Shaders only work with GPU rendering.
//!
//! The .glsl files in the project's `shaders/` directory are embedded in the binary
//! and extracted at launch (see `install`). We pass full paths to mpv:
//! libmpv does not load mpv's configuration and does not understand `~~/`.

use crate::i18n::{Text, tr};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub struct Preset {
    /// Identifies the preset, whatever the language.
    pub name: &'static str,
    pub label: Text,
    pub desc: Text,
    /// File names in `~~/shaders/`, in the order they are applied.
    pub files: &'static [&'static str],
}

/// Preset for live-action films and series: igv's FSRCNNX (luma, ×2, only when
/// the picture is enlarged by more than 1.3×) and KrigBilateral (chroma, which is
/// stored at half resolution in nearly every video).
pub const FILMS: &str = "Films et séries (FSRCNNX + KrigBilateral)";
/// Default for anime libraries.
pub const ANIME_DEFAULT: &str = "Anime4K A+A (HQ) — ton réglage";

const CLAMP: &str = "Anime4K_Clamp_Highlights.glsl";
const DOWN2: &str = "Anime4K_AutoDownscalePre_x2.glsl";
const DOWN4: &str = "Anime4K_AutoDownscalePre_x4.glsl";

/// Anime4K modes taken from the official documentation (GLSL_Instructions_Advanced).
pub const PRESETS: &[Preset] = &[
    Preset {
        name: ANIME_DEFAULT,
        label: Text::new(ANIME_DEFAULT, "Anime4K A+A (HQ) — your setting"),
        desc: Text::new(
            "Restauration VL + agrandissement VL, puis seconde restauration",
            "VL restoration + VL upscaling, then a second restoration",
        ),
        files: &[
            CLAMP,
            "Anime4K_Restore_CNN_VL.glsl",
            "Anime4K_Upscale_CNN_x2_VL.glsl",
            "Anime4K_Restore_CNN_M.glsl",
            DOWN2,
            DOWN4,
            "Anime4K_Upscale_CNN_x2_M.glsl",
        ],
    },
    Preset {
        name: "Anime4K A (HQ)",
        label: Text::same("Anime4K A (HQ)"),
        desc: Text::new("Sources 1080p floues ou compressées", "Blurry or compressed 1080p sources"),
        files: &[
            CLAMP,
            "Anime4K_Restore_CNN_VL.glsl",
            "Anime4K_Upscale_CNN_x2_VL.glsl",
            DOWN2,
            DOWN4,
            "Anime4K_Upscale_CNN_x2_M.glsl",
        ],
    },
    Preset {
        name: "Anime4K B (HQ)",
        label: Text::same("Anime4K B (HQ)"),
        desc: Text::new("Sources 720p, restauration douce", "720p sources, soft restoration"),
        files: &[
            CLAMP,
            "Anime4K_Restore_CNN_Soft_VL.glsl",
            "Anime4K_Upscale_CNN_x2_VL.glsl",
            DOWN2,
            DOWN4,
            "Anime4K_Upscale_CNN_x2_M.glsl",
        ],
    },
    Preset {
        name: "Anime4K C (HQ)",
        label: Text::same("Anime4K C (HQ)"),
        desc: Text::new(
            "Sources 480p ou très bruitées : débruitage + agrandissement",
            "480p or very noisy sources: denoising + upscaling",
        ),
        files: &[CLAMP, "Anime4K_Upscale_Denoise_CNN_x2_VL.glsl", DOWN2, DOWN4, "Anime4K_Upscale_CNN_x2_M.glsl"],
    },
    Preset {
        name: "Anime4K B+B (HQ)",
        label: Text::same("Anime4K B+B (HQ)"),
        desc: Text::new("Mode B avec une seconde restauration douce", "Mode B with a second soft restoration"),
        files: &[
            CLAMP,
            "Anime4K_Restore_CNN_Soft_VL.glsl",
            "Anime4K_Upscale_CNN_x2_VL.glsl",
            DOWN2,
            DOWN4,
            "Anime4K_Restore_CNN_Soft_M.glsl",
            "Anime4K_Upscale_CNN_x2_M.glsl",
        ],
    },
    Preset {
        name: "Anime4K C+A (HQ)",
        label: Text::same("Anime4K C+A (HQ)"),
        desc: Text::new("Mode C suivi d'une restauration", "Mode C followed by a restoration"),
        files: &[
            CLAMP,
            "Anime4K_Upscale_Denoise_CNN_x2_VL.glsl",
            DOWN2,
            DOWN4,
            "Anime4K_Restore_CNN_M.glsl",
            "Anime4K_Upscale_CNN_x2_M.glsl",
        ],
    },
    Preset {
        name: "Anime4K A (rapide)",
        label: Text::new("Anime4K A (rapide)", "Anime4K A (fast)"),
        desc: Text::new("Version légère du mode A", "Light version of mode A"),
        files: &[
            CLAMP,
            "Anime4K_Restore_CNN_M.glsl",
            "Anime4K_Upscale_CNN_x2_M.glsl",
            DOWN2,
            DOWN4,
            "Anime4K_Upscale_CNN_x2_S.glsl",
        ],
    },
    Preset {
        name: "Anime4K B (rapide)",
        label: Text::new("Anime4K B (rapide)", "Anime4K B (fast)"),
        desc: Text::new("Version légère du mode B", "Light version of mode B"),
        files: &[
            CLAMP,
            "Anime4K_Restore_CNN_Soft_M.glsl",
            "Anime4K_Upscale_CNN_x2_M.glsl",
            DOWN2,
            DOWN4,
            "Anime4K_Upscale_CNN_x2_S.glsl",
        ],
    },
    Preset {
        name: "Anime4K C (rapide)",
        label: Text::new("Anime4K C (rapide)", "Anime4K C (fast)"),
        desc: Text::new("Version légère du mode C", "Light version of mode C"),
        files: &[CLAMP, "Anime4K_Upscale_Denoise_CNN_x2_M.glsl", DOWN2, DOWN4, "Anime4K_Upscale_CNN_x2_S.glsl"],
    },
    Preset {
        name: FILMS,
        label: Text::new(FILMS, "Movies and series (FSRCNNX + KrigBilateral)"),
        desc: Text::new(
            "FSRCNNX x2 (contours) + KrigBilateral (couleurs) : prises de vues réelles",
            "FSRCNNX x2 (edges) + KrigBilateral (colors): live action",
        ),
        files: &["FSRCNNX_x2_16-0-4-1.glsl", "KrigBilateral.glsl"],
    },
    Preset {
        name: "FSRCNNX x2",
        label: Text::same("FSRCNNX x2"),
        desc: Text::new(
            "Agrandissement par réseau de neurones, contours seulement — ton mpv.conf",
            "Neural network upscaling, edges only — your mpv.conf",
        ),
        files: &["FSRCNNX_x2_16-0-4-1.glsl"],
    },
    Preset {
        name: "FSRCNNX + Anime4K A+A",
        label: Text::same("FSRCNNX + Anime4K A+A"),
        desc: Text::new("Ta chaîne anime4k_chain.hook", "Your anime4k_chain.hook chain"),
        files: &[
            "FSRCNNX_x2_16-0-4-1.glsl",
            CLAMP,
            "Anime4K_Restore_CNN_VL.glsl",
            "Anime4K_Upscale_CNN_x2_VL.glsl",
            "Anime4K_Restore_CNN_M.glsl",
            DOWN2,
            DOWN4,
            "Anime4K_Upscale_CNN_x2_M.glsl",
        ],
    },
    Preset {
        name: "Traits fins + plus sombres",
        label: Text::new("Traits fins + plus sombres", "Thinner + darker lines"),
        desc: Text::new(
            "Anime4K Thin HQ + Darken HQ (contours d'animation)",
            "Anime4K Thin HQ + Darken HQ (animation outlines)",
        ),
        files: &["Anime4K_Thin_HQ.glsl", "Anime4K_Darken_HQ.glsl"],
    },
    Preset {
        name: "Débruitage léger",
        label: Text::new("Débruitage léger", "Light denoising"),
        desc: Text::same("Anime4K Denoise Bilateral Mode"),
        files: &["Anime4K_Denoise_Bilateral_Mode.glsl"],
    },
];

// Generated by build.rs: `EMBEDDED: &[(&str, &[u8])]` = (file name, contents)
// for each .glsl file in the project's `shaders/` directory.
include!(concat!(env!("OUT_DIR"), "/embedded_shaders.rs"));

/// Directory where the embedded shaders are extracted (mpv needs real files):
/// `$XDG_DATA_HOME/lantern/shaders`, by default `~/.local/share/…`.
pub fn dir() -> Option<&'static Path> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| Some(crate::paths::data_dir()?.join("shaders"))).as_deref()
}

/// File of the shaders directory that tells which program extracted them.
const STAMP: &str = ".stamp";

/// Extracts the shaders embedded in the binary (only those missing or modified).
pub fn install() -> Result<(), String> {
    let d = dir().ok_or("home directory not found")?;
    install_into(d, EMBEDDED, &stamp()).map(|_| ())
}

/// Identifies this program: its version, and its file (which changes with each build).
fn stamp() -> String {
    let file = std::env::current_exe().and_then(std::fs::metadata).ok();
    let built = file.as_ref().and_then(|f| f.modified().ok());
    let built = built.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |t| t.as_nanos());
    format!("{} {} {built}", env!("CARGO_PKG_VERSION"), file.map_or(0, |f| f.len()))
}

/// Extracts `files` into `d`. If this program (`stamp`) already did, only looks at whether
/// they are all there: their content is not read again. Returns `true` if it was.
fn install_into(d: &Path, files: &[(&str, &[u8])], stamp: &str) -> Result<bool, String> {
    let mark = d.join(STAMP);
    let there = |(name, data): &(&str, &[u8])| {
        std::fs::metadata(d.join(name)).is_ok_and(|m| m.is_file() && m.len() == data.len() as u64)
    };
    if std::fs::read_to_string(&mark).is_ok_and(|s| s == stamp) && files.iter().all(there) {
        return Ok(false);
    }
    std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    // (interrupted from here on: everything is compared again at the next launch)
    let _ = std::fs::remove_file(&mark);
    for (name, data) in files {
        let path = d.join(name);
        if std::fs::read(&path).ok().as_deref() != Some(*data) {
            std::fs::write(&path, data).map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    let _ = std::fs::write(&mark, stamp);
    Ok(true)
}

/// Full path of an embedded shader.
pub fn mpv_path(file: &str) -> String {
    match dir() {
        Some(d) => d.join(file).to_string_lossy().into_owned(),
        None => file.to_string(),
    }
}

/// Normalizes a remembered path: an embedded shader (identified by its file name,
/// e.g. `~~/shaders/Anime4K_….glsl` coming from mpv.conf) points to the embedded
/// copy; otherwise `~~/` (mpv config, which libmpv does not understand) and `~/` are expanded.
pub fn expand(path: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    if EMBEDDED.iter().any(|(n, _)| *n == file) {
        return mpv_path(file);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if let (Some(rest), Some(h)) = (path.strip_prefix("~~/"), &home) {
        return h.join(".config/mpv").join(rest).to_string_lossy().into_owned();
    }
    if let (Some(rest), Some(h)) = (path.strip_prefix("~/"), &home) {
        return h.join(rest).to_string_lossy().into_owned();
    }
    path.to_string()
}

/// Embedded shaders, sorted by name.
pub fn available() -> Vec<String> {
    let mut v: Vec<String> = EMBEDDED.iter().map(|(n, _)| n.to_string()).collect();
    v.sort_by_key(|n| n.to_lowercase());
    v
}

/// Short name for display: "Restore CNN VL" rather than "Anime4K_Restore_CNN_VL.glsl".
pub fn short_name(path: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.trim_end_matches(".glsl").trim_start_matches("Anime4K_").replace('_', " ")
}

impl Preset {
    pub fn paths(&self) -> Vec<String> {
        self.files.iter().map(|f| mpv_path(f)).collect()
    }
    /// Files of the preset missing from the shaders directory.
    pub fn missing(&self, available: &[String]) -> Vec<&'static str> {
        self.files.iter().copied().filter(|f| !available.iter().any(|a| a == f)).collect()
    }
}

/// Label of the preset exactly matching the active chain, if there is one.
pub fn preset_label(active: &[String]) -> Option<&'static str> {
    PRESETS.iter().find(|p| p.paths() == active).map(|p| p.label.get())
}

/// Kind of video, each with its own shader chain: Anime4K suits drawn animation
/// but damages live-action pictures, for which FSRCNNX is made.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Category {
    Anime,
    #[default]
    Other,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Category::Anime => tr("animés", "anime"),
            Category::Other => tr("films et séries", "movies and series"),
        }
    }

    fn file(self) -> Option<PathBuf> {
        let name = match self {
            Category::Anime => "shaders-anime.txt",
            Category::Other => "shaders-films.txt",
        };
        Some(crate::paths::state_dir()?.join(name))
    }

    /// Chain used when nothing was chosen yet: for anime, the single chain of the
    /// earlier versions (`shaders.txt`) if there is one.
    fn default_chain(self) -> Vec<String> {
        let preset = |name: &str| PRESETS.iter().find(|p| p.name == name).map(|p| p.paths()).unwrap_or_default();
        match self {
            Category::Anime => {
                let legacy =
                    crate::paths::state_dir().and_then(|d| std::fs::read_to_string(d.join("shaders.txt")).ok());
                match legacy {
                    Some(text) => parse(&text),
                    None => preset(ANIME_DEFAULT),
                }
            }
            Category::Other => preset(FILMS),
        }
    }
}

fn parse(text: &str) -> Vec<String> {
    text.lines().filter(|l| !l.trim().is_empty()).map(|l| expand(l.trim())).collect()
}

/// Shader chain of a kind of video.
pub fn load(category: Category) -> Vec<String> {
    match category.file().and_then(|f| std::fs::read_to_string(f).ok()) {
        Some(text) => parse(&text),
        None => category.default_chain(),
    }
}

pub fn save(category: Category, list: &[String]) {
    if let Some(f) = category.file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, list.join("\n"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shaders_are_compared_again_only_for_another_program_or_a_missing_file() {
        let d = std::env::temp_dir().join(format!("lantern-shaders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let files: &[(&str, &[u8])] = &[("a.glsl", b"aaaa"), ("b.glsl", b"bb")];
        let read = |name: &str| std::fs::read(d.join(name)).unwrap();
        assert_eq!(install_into(&d, files, "1"), Ok(true));
        assert_eq!(read("a.glsl"), b"aaaa");
        assert_eq!(install_into(&d, files, "1"), Ok(false));
        // deleted, or cut short
        std::fs::remove_file(d.join("a.glsl")).unwrap();
        assert_eq!(install_into(&d, files, "1"), Ok(true));
        std::fs::write(d.join("b.glsl"), b"b").unwrap();
        assert_eq!(install_into(&d, files, "1"), Ok(true));
        assert_eq!((read("a.glsl"), read("b.glsl")), (b"aaaa".to_vec(), b"bb".to_vec()));
        // another version: same size, other content
        let newer: &[(&str, &[u8])] = &[("a.glsl", b"AAAA"), ("b.glsl", b"bb")];
        assert_eq!(install_into(&d, newer, "2"), Ok(true));
        assert_eq!(read("a.glsl"), b"AAAA");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
