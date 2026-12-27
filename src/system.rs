//! Graphics driver selection at startup, before any thread is created.
//!
//! - NVIDIA card: we load only its driver (Vulkan and EGL), otherwise the loader
//!   also loads Mesa and libLLVM (~25 MB) for nothing.
//! - NVIDIA driver updated without a reboot: the kernel module in memory (old)
//!   and the installed libraries (new) no longer have the same version, and no
//!   program can open the card any more. Instead of crashing, we switch to software
//!   rendering (Mesa lavapipe / llvmpipe) and warn the user.

#[cfg(target_os = "linux")]
use std::path::Path;
use std::sync::OnceLock;

/// NVIDIA kernel module and library versions, when they do not match.
static DEGRADED: OnceLock<(String, String)> = OnceLock::new();

/// Message to display when GPU rendering is unavailable (software rendering).
pub fn degraded() -> Option<String> {
    let (kernel, lib) = DEGRADED.get()?;
    Some(trf!(
        "Pilote NVIDIA mis à jour ({kernel} → {lib}) : redémarre l'ordinateur pour retrouver le GPU. \
         En attendant, rendu logiciel (lent, sans shaders).",
        "NVIDIA driver updated ({kernel} → {lib}): restart the computer to get the GPU back. \
         Meanwhile, software rendering (slow, no shaders)."
    ))
}

#[cfg(target_os = "linux")]
/// First "123.45" or "123.45.67" in a text.
fn first_version(text: &str) -> Option<String> {
    text.split_whitespace()
        .find(|w| {
            w.split('.').count() >= 2 && w.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        })
        .map(str::to_string)
}

#[cfg(target_os = "linux")]
/// Version of the loaded NVIDIA kernel module.
fn nvidia_kernel_version() -> Option<String> {
    let text = std::fs::read_to_string("/proc/driver/nvidia/version").ok()?;
    first_version(text.lines().next()?)
}

#[cfg(target_os = "linux")]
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
    #[cfg(target_os = "linux")]
    select_nvidia_driver();
}

/// NVIDIA card: loads its driver only, or falls back to software rendering when the
/// kernel module and the libraries no longer match.
#[cfg(target_os = "linux")]
fn select_nvidia_driver() {
    let Some(kernel) = nvidia_kernel_version() else { return };
    let library = nvidia_library_version();
    if let Some(lib) = library.filter(|l| *l != kernel) {
        // Software rendering: Vulkan lavapipe for the interface, OpenGL llvmpipe for mpv.
        set_default("VK_LOADER_DRIVERS_SELECT", "*lvp*");
        let mesa = "/usr/share/glvnd/egl_vendor.d/50_mesa.json";
        if Path::new(mesa).exists() {
            set_default("__EGL_VENDOR_LIBRARY_FILENAMES", mesa);
        }
        eprintln!("NVIDIA driver updated ({kernel} → {lib}): software rendering until the computer is restarted");
        let _ = DEGRADED.set((kernel, lib));
        return;
    }
    set_default("VK_LOADER_DRIVERS_SELECT", "*nvidia*");
    let egl = "/usr/share/glvnd/egl_vendor.d/10_nvidia.json";
    if Path::new(egl).exists() {
        set_default("__EGL_VENDOR_LIBRARY_FILENAMES", egl);
    }
}

/// Laptops with two graphics cards: asks the NVIDIA / AMD drivers to run the app on
/// the discrete card rather than on the integrated one (symbols they look up in the
/// executable).
#[cfg(windows)]
mod discrete_gpu {
    #[used]
    #[unsafe(no_mangle)]
    pub static NvOptimusEnablement: u32 = 1;
    #[used]
    #[unsafe(no_mangle)]
    pub static AmdPowerXpressRequestHighPerformance: u32 = 1;
    /// Linker directive: exports the two symbols from the executable.
    #[used]
    #[unsafe(link_section = ".drectve")]
    static EXPORTS: [u8; 83] = *b" -export:NvOptimusEnablement,data -export:AmdPowerXpressRequestHighPerformance,data";
}

/// Name of the most powerful graphics card, as mpv's `d3d11-adapter` option expects it.
/// `None` on a computer with a single card (nothing to choose).
#[cfg(windows)]
pub fn high_performance_adapter() -> Option<String> {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIAdapter1, IDXGIFactory6,
    };
    unsafe {
        let factory: IDXGIFactory6 = CreateDXGIFactory1().ok()?;
        let adapter: IDXGIAdapter1 =
            factory.EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE).ok()?;
        // a single card: leave mpv's default alone
        factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(1, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE).ok()?;
        let desc = adapter.GetDesc1().ok()?;
        let len = desc.Description.iter().position(|c| *c == 0).unwrap_or(desc.Description.len());
        Some(String::from_utf16_lossy(&desc.Description[..len]))
    }
}
