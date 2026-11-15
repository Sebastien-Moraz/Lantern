//! Graphics driver selection at startup, before any thread is created.
//!
//! - NVIDIA card: we load only its driver (Vulkan and EGL), otherwise the loader
//!   also loads Mesa and libLLVM (~25 MB) for nothing.
//! - NVIDIA driver updated without a reboot: the kernel module in memory (old)
//!   and the installed libraries (new) no longer have the same version, and no
//!   program can open the card any more. Instead of crashing, we switch to software
//!   rendering (Mesa lavapipe / llvmpipe) and warn the user.

use std::path::Path;
use std::sync::OnceLock;

static DEGRADED: OnceLock<String> = OnceLock::new();

/// Message to display when GPU rendering is unavailable (software rendering).
pub fn degraded() -> Option<&'static str> {
    DEGRADED.get().map(String::as_str)
}

/// First "123.45" or "123.45.67" in a text.
fn first_version(text: &str) -> Option<String> {
    text.split_whitespace()
        .find(|w| {
            w.split('.').count() >= 2 && w.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        })
        .map(str::to_string)
}

/// Version of the loaded NVIDIA kernel module.
fn nvidia_kernel_version() -> Option<String> {
    let text = std::fs::read_to_string("/proc/driver/nvidia/version").ok()?;
    first_version(text.lines().next()?)
}

/// Version of the installed NVIDIA libraries (from `libnvidia-glcore.so.<version>`).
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
        // SAFETY: called at the very start of main, before any thread is created.
        unsafe { std::env::set_var(var, value) };
    }
}

/// To be called first thing in `main`.
pub fn select_graphics_driver() {
    // GPUI keeps a window-sized texture for drawing vector paths,
    // in ×4 MSAA by default: 60 MB of video memory at 1440p, 130 MB at 4K. The interface
    // draws none (rectangles, images, mask icons): a single sample is enough.
    set_default("ZED_PATH_SAMPLE_COUNT", "1");

    let Some(kernel) = nvidia_kernel_version() else { return };
    let library = nvidia_library_version();
    if let Some(lib) = library.filter(|l| *l != kernel) {
        // Software rendering: Vulkan lavapipe for the interface, OpenGL llvmpipe for mpv.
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
