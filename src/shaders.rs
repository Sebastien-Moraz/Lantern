//! Shaders GLSL de mpv : préréglages (chaînes Anime4K officielles, FSRCNNX…),
//! détection des fichiers présents et mémorisation du choix.
//!
//! Les shaders ne marchent qu'avec le rendu GPU.
//!
//! Les fichiers .glsl du dossier `shaders/` du projet sont intégrés au binaire
//! et extraits au lancement (voir `install`). On passe à mpv des chemins complets :
//! libmpv ne charge pas la configuration de mpv et ne comprend pas `~~/`.

use std::path::PathBuf;

pub struct Preset {
    pub name: &'static str,
    pub desc: &'static str,
    /// Noms de fichiers dans `~~/shaders/`, dans l'ordre d'application.
    pub files: &'static [&'static str],
}

const CLAMP: &str = "Anime4K_Clamp_Highlights.glsl";
const DOWN2: &str = "Anime4K_AutoDownscalePre_x2.glsl";
const DOWN4: &str = "Anime4K_AutoDownscalePre_x4.glsl";

/// Modes Anime4K repris de la documentation officielle (GLSL_Instructions_Advanced).
pub const PRESETS: &[Preset] = &[
    Preset {
        name: "Anime4K A+A (HQ) — ton réglage",
        desc: "Restauration VL + agrandissement VL, puis seconde restauration",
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
        desc: "Sources 1080p floues ou compressées",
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
        desc: "Sources 720p, restauration douce",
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
        desc: "Sources 480p ou très bruitées : débruitage + agrandissement",
        files: &[CLAMP, "Anime4K_Upscale_Denoise_CNN_x2_VL.glsl", DOWN2, DOWN4, "Anime4K_Upscale_CNN_x2_M.glsl"],
    },
    Preset {
        name: "Anime4K B+B (HQ)",
        desc: "Mode B avec une seconde restauration douce",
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
        desc: "Mode C suivi d'une restauration",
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
        desc: "Version légère du mode A",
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
        desc: "Version légère du mode B",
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
        desc: "Version légère du mode C",
        files: &[CLAMP, "Anime4K_Upscale_Denoise_CNN_x2_M.glsl", DOWN2, DOWN4, "Anime4K_Upscale_CNN_x2_S.glsl"],
    },
    Preset {
        name: "FSRCNNX x2",
        desc: "Agrandissement par réseau de neurones (films, séries) — ton mpv.conf",
        files: &["FSRCNNX_x2_16-0-4-1.glsl"],
    },
    Preset {
        name: "FSRCNNX + Anime4K A+A",
        desc: "Ta chaîne anime4k_chain.hook",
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
        desc: "Anime4K Thin HQ + Darken HQ (contours d'animation)",
        files: &["Anime4K_Thin_HQ.glsl", "Anime4K_Darken_HQ.glsl"],
    },
    Preset {
        name: "Débruitage léger",
        desc: "Anime4K Denoise Bilateral Mode",
        files: &["Anime4K_Denoise_Bilateral_Mode.glsl"],
    },
];

// Généré par build.rs : `EMBEDDED: &[(&str, &[u8])]` = (nom de fichier, contenu)
// pour chaque fichier .glsl du dossier `shaders/` du projet.
include!(concat!(env!("OUT_DIR"), "/embedded_shaders.rs"));

/// Dossier où les shaders intégrés sont extraits (mpv a besoin de vrais fichiers) :
/// `$XDG_DATA_HOME/gpui-player/shaders`, par défaut `~/.local/share/…`.
pub fn dir() -> Option<PathBuf> {
    Some(crate::paths::data_dir()?.join("shaders"))
}

/// Extrait les shaders intégrés au binaire (seulement ceux absents ou modifiés).
pub fn install() -> Result<(), String> {
    let d = dir().ok_or("dossier personnel introuvable")?;
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    for (name, data) in EMBEDDED {
        let path = d.join(name);
        if std::fs::read(&path).ok().as_deref() != Some(*data) {
            std::fs::write(&path, data).map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    Ok(())
}

/// Chemin complet d'un shader intégré.
pub fn mpv_path(file: &str) -> String {
    match dir() {
        Some(d) => d.join(file).to_string_lossy().into_owned(),
        None => file.to_string(),
    }
}

/// Normalise un chemin mémorisé : un shader intégré (désigné par son nom de fichier,
/// p.ex. `~~/shaders/Anime4K_….glsl` venant de mpv.conf) pointe vers la copie
/// intégrée ; sinon `~~/` (config mpv, que libmpv ne comprend pas) et `~/` sont développés.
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

/// Shaders intégrés, triés par nom.
pub fn available() -> Vec<String> {
    let mut v: Vec<String> = EMBEDDED.iter().map(|(n, _)| n.to_string()).collect();
    v.sort_by_key(|n| n.to_lowercase());
    v
}

/// Nom court pour l'affichage : « Restore CNN VL » plutôt que « Anime4K_Restore_CNN_VL.glsl ».
pub fn short_name(path: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.trim_end_matches(".glsl").trim_start_matches("Anime4K_").replace('_', " ")
}

impl Preset {
    pub fn paths(&self) -> Vec<String> {
        self.files.iter().map(|f| mpv_path(f)).collect()
    }
    /// Fichiers du préréglage absents du dossier de shaders.
    pub fn missing(&self, available: &[String]) -> Vec<&'static str> {
        self.files.iter().copied().filter(|f| !available.iter().any(|a| a == f)).collect()
    }
}

/// Nom du préréglage correspondant exactement à la chaîne active, s'il y en a un.
pub fn preset_name(active: &[String]) -> Option<&'static str> {
    PRESETS.iter().find(|p| p.paths() == active).map(|p| p.name)
}

fn state_file() -> Option<PathBuf> {
    Some(crate::paths::state_dir()?.join("shaders.txt"))
}

pub fn load_active() -> Vec<String> {
    state_file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .map(|s| s.lines().filter(|l| !l.trim().is_empty()).map(|l| expand(l.trim())).collect())
        .unwrap_or_default()
}

pub fn save_active(list: &[String]) {
    if let Some(f) = state_file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let _ = std::fs::write(f, list.join("\n"));
    }
}
