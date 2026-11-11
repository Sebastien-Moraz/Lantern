//! Choix du pilote graphique au démarrage, avant la création de tout thread.
//!
//! - Carte NVIDIA : on ne charge que son pilote (Vulkan et EGL), sinon le chargeur
//!   charge aussi Mesa et libLLVM (~25 Mo) pour rien.
//! - Pilote NVIDIA mis à jour sans redémarrage : le module noyau en mémoire (ancien)
//!   et les bibliothèques installées (nouvelles) n'ont plus la même version, et plus
//!   aucun programme ne peut ouvrir la carte. Au lieu de planter, on passe en rendu
//!   logiciel (Mesa lavapipe / llvmpipe) et on prévient l'utilisateur.

use std::path::Path;
use std::sync::OnceLock;

static DEGRADED: OnceLock<String> = OnceLock::new();

/// Message à afficher quand le rendu GPU est indisponible (rendu logiciel).
pub fn degraded() -> Option<&'static str> {
    DEGRADED.get().map(String::as_str)
}

/// Premier « 123.45 » ou « 123.45.67 » d'un texte.
fn first_version(text: &str) -> Option<String> {
    text.split_whitespace()
        .find(|w| {
            w.split('.').count() >= 2 && w.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        })
        .map(str::to_string)
}

/// Version du module noyau NVIDIA chargé.
fn nvidia_kernel_version() -> Option<String> {
    let text = std::fs::read_to_string("/proc/driver/nvidia/version").ok()?;
    first_version(text.lines().next()?)
}

/// Version des bibliothèques NVIDIA installées (d'après `libnvidia-glcore.so.<version>`).
fn nvidia_library_version() -> Option<String> {
    ["/usr/lib64", "/usr/lib/x86_64-linux-gnu", "/usr/lib"].iter().find_map(|dir| {
        std::fs::read_dir(dir).ok()?.flatten().find_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let v = name.strip_prefix("libnvidia-glcore.so.")?;
            (v.contains('.')).then(|| v.to_string())
        })
    })
}

fn set_default(var: &str, value: &str) {
    if std::env::var_os(var).is_none() {
        // SAFETY : appelé au tout début de main, avant la création de tout thread.
        unsafe { std::env::set_var(var, value) };
    }
}

/// À appeler en tout premier dans `main`.
pub fn select_graphics_driver() {
    let Some(kernel) = nvidia_kernel_version() else { return };
    let library = nvidia_library_version();
    if let Some(lib) = library.filter(|l| *l != kernel) {
        // Rendu logiciel : Vulkan lavapipe pour l'interface, OpenGL llvmpipe pour mpv.
        set_default("VK_LOADER_DRIVERS_SELECT", "*lvp*");
        let mesa = "/usr/share/glvnd/egl_vendor.d/50_mesa.json";
        if Path::new(mesa).exists() {
            set_default("__EGL_VENDOR_LIBRARY_FILENAMES", mesa);
        }
        let msg = format!(
            "Pilote NVIDIA mis à jour ({kernel} → {lib}) : redémarre l'ordinateur pour retrouver le GPU. \
             En attendant, rendu logiciel (lent, sans shaders)."
        );
        eprintln!("{msg}");
        let _ = DEGRADED.set(msg);
        return;
    }
    set_default("VK_LOADER_DRIVERS_SELECT", "*nvidia*");
    let egl = "/usr/share/glvnd/egl_vendor.d/10_nvidia.json";
    if Path::new(egl).exists() {
        set_default("__EGL_VENDOR_LIBRARY_FILENAMES", egl);
    }
}
