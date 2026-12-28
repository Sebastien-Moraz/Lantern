//! "Invisible" (windowless) OpenGL context through EGL, so that mpv renders the
//! video on the GPU. This is essential for GLSL shaders (Anime4K, FSRCNNX…),
//! which mpv's software renderer cannot run.
//!
//! Two modes:
//! - `new_wayland` (default): mpv draws directly into a Wayland surface
//!   (subsurface of the window, see `subsurface.rs`), presented by the compositor.
//!   No copy: the frame never leaves the GPU.
//! - `new` (fallback): surfaceless context; mpv draws into a framebuffer (FBO)
//!   that we read back (`glReadPixels`) to hand it to GPUI as an image.
//!
//! This whole module must be used from a single thread (the render thread).

use std::ffi::{CStr, c_char, c_void};

use khronos_egl as egl;

type Egl = egl::DynamicInstance<egl::EGL1_5>;

// --- EGL / OpenGL constants used
const EGL_PLATFORM_DEVICE_EXT: egl::Enum = 0x313F;
const EGL_PLATFORM_SURFACELESS_MESA: egl::Enum = 0x31DD;
const EGL_PLATFORM_WAYLAND_KHR: egl::Enum = 0x31D8;
const GL_FRAMEBUFFER: u32 = 0x8D40;
const GL_TEXTURE_2D: u32 = 0x0DE1;
const GL_RGBA8: i32 = 0x8058;
const GL_RGBA: u32 = 0x1908;
const GL_BGRA: u32 = 0x80E1;
const GL_UNSIGNED_BYTE: u32 = 0x1401;
const GL_COLOR_ATTACHMENT0: u32 = 0x8CE0;
const GL_FRAMEBUFFER_COMPLETE: u32 = 0x8CD5;
const GL_PACK_ALIGNMENT: u32 = 0x0D05;
const GL_RENDERER: u32 = 0x1F01;
const GL_TEXTURE_MIN_FILTER: u32 = 0x2801;
const GL_TEXTURE_MAG_FILTER: u32 = 0x2800;
const GL_LINEAR: i32 = 0x2601;
const GL_SCISSOR_TEST: u32 = 0x0C11;
const GL_COLOR_BUFFER_BIT: u32 = 0x4000;

/// The few OpenGL functions we need, loaded through eglGetProcAddress.
#[allow(clippy::type_complexity)]
struct Fns {
    gen_framebuffers: extern "system" fn(i32, *mut u32),
    delete_framebuffers: extern "system" fn(i32, *const u32),
    bind_framebuffer: extern "system" fn(u32, u32),
    framebuffer_texture_2d: extern "system" fn(u32, u32, u32, u32, i32),
    check_framebuffer_status: extern "system" fn(u32) -> u32,
    gen_textures: extern "system" fn(i32, *mut u32),
    delete_textures: extern "system" fn(i32, *const u32),
    bind_texture: extern "system" fn(u32, u32),
    tex_image_2d: extern "system" fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void),
    tex_parameteri: extern "system" fn(u32, u32, i32),
    pixel_storei: extern "system" fn(u32, i32),
    read_pixels: extern "system" fn(i32, i32, i32, i32, u32, u32, *mut c_void),
    get_string: extern "system" fn(u32) -> *const u8,
    enable: extern "system" fn(u32),
    disable: extern "system" fn(u32),
    scissor: extern "system" fn(i32, i32, i32, i32),
    clear_color: extern "system" fn(f32, f32, f32, f32),
    clear: extern "system" fn(u32),
}

pub struct GlContext {
    egl: Box<Egl>,
    display: egl::Display,
    context: egl::Context,
    /// Window surface (direct Wayland mode), otherwise rendering into an FBO.
    surface: Option<egl::Surface>,
    fns: Fns,
    /// Name of the GPU / OpenGL driver (for the statistics).
    pub renderer: String,
    /// Bits per color channel of the surface (8 or 10), 0 in FBO mode.
    pub depth: i32,
    fbo: u32,
    tex: u32,
    size: (i32, i32),
}

/// `true` if the driver is a software renderer (llvmpipe…): we do not want it.
fn is_software(renderer: &str) -> bool {
    let r = renderer.to_lowercase();
    r.contains("llvmpipe") || r.contains("softpipe") || r.contains("lavapipe") || r.contains("swrast")
}

/// Text returned by `glGetString`, which is null when the context is unusable.
fn gl_string(text: *const u8) -> Result<String, String> {
    if text.is_null() {
        return Err("glGetString returned nothing".into());
    }
    // SAFETY: when not null, OpenGL returns a static string ending with a NUL.
    Ok(unsafe { CStr::from_ptr(text as *const c_char) }.to_string_lossy().into_owned())
}

impl GlContext {
    /// Creates a windowless OpenGL context on a hardware GPU and makes it current
    /// on the calling thread.
    pub fn new() -> Result<Self, String> {
        let egl = unsafe { Egl::load_required() }.map_err(|e| format!("libEGL: {e}"))?;
        let egl = Box::new(egl);

        // 1) one EGL "display" per graphics card (EGL_EXT_platform_device),
        // 2) failing that, Mesa's surfaceless display.
        let mut displays: Vec<egl::Display> = Vec::new();
        if let Some(query) = egl.get_proc_address("eglQueryDevicesEXT") {
            let query: extern "system" fn(i32, *mut *mut c_void, *mut i32) -> u32 =
                unsafe { std::mem::transmute(query) };
            let mut devices = [std::ptr::null_mut(); 16];
            let mut n = 0;
            if query(devices.len() as i32, devices.as_mut_ptr(), &mut n) != 0 {
                for dev in &devices[..n.max(0) as usize] {
                    if let Ok(d) =
                        unsafe { egl.get_platform_display(EGL_PLATFORM_DEVICE_EXT, *dev, &[egl::ATTRIB_NONE]) }
                    {
                        displays.push(d);
                    }
                }
            }
        }
        if let Ok(d) = unsafe {
            egl.get_platform_display(EGL_PLATFORM_SURFACELESS_MESA, egl::DEFAULT_DISPLAY, &[egl::ATTRIB_NONE])
        } {
            displays.push(d);
        }

        let mut last_err = String::from("no EGL device");
        for display in displays {
            match Self::try_display(&egl, display) {
                Ok((context, fns, renderer)) => {
                    return Ok(Self {
                        egl,
                        display,
                        context,
                        surface: None,
                        fns,
                        renderer,
                        depth: 0,
                        fbo: 0,
                        tex: 0,
                        size: (0, 0),
                    });
                }
                Err(e) => {
                    last_err = e;
                    let _ = egl.terminate(display);
                }
            }
        }
        Err(last_err)
    }

    /// OpenGL context that draws into `egl_window` (a `wl_egl_window*`) on the
    /// Wayland connection `wl_display`.
    pub fn new_wayland(wl_display: *mut c_void, egl_window: *mut c_void) -> Result<Self, String> {
        let egl = unsafe { Egl::load_required() }.map_err(|e| format!("libEGL: {e}"))?;
        let egl = Box::new(egl);
        let display = unsafe { egl.get_platform_display(EGL_PLATFORM_WAYLAND_KHR, wl_display, &[egl::ATTRIB_NONE]) }
            .map_err(|e| format!("eglGetPlatformDisplay(wayland): {e}"))?;
        egl.initialize(display).map_err(|e| format!("eglInitialize: {e}"))?;
        egl.bind_api(egl::OPENGL_API).map_err(|e| format!("eglBindAPI: {e}"))?;
        // Surface with an alpha channel: pixels outside the window's rounded corners
        // are made transparent (`clear_corners`).
        // 8 bits by default: mpv will dither the image (dither-depth), which avoids banding.
        // `PLAYER_DEPTH=10` requests 10 bits, only useful if the compositor and the display
        // are 10-bit (otherwise the compositor truncates, without dithering). The NVIDIA driver
        // does not offer it under Wayland anyway (only 16-bit float).
        let mut configs = Vec::with_capacity(64);
        egl.choose_config(
            display,
            &[
                egl::RENDERABLE_TYPE,
                egl::OPENGL_BIT,
                egl::SURFACE_TYPE,
                egl::WINDOW_BIT,
                egl::RED_SIZE,
                8,
                egl::GREEN_SIZE,
                8,
                egl::BLUE_SIZE,
                8,
                egl::NONE,
            ],
            &mut configs,
        )
        .map_err(|e| e.to_string())?;
        let attr = |c, a| egl.get_config_attrib(display, c, a).unwrap_or(-1);
        let want_10 = std::env::var("PLAYER_DEPTH").as_deref() == Ok("10");
        let find = |red: i32| {
            configs.iter().copied().find(|&c| {
                attr(c, egl::RED_SIZE) == red && attr(c, egl::GREEN_SIZE) == red && attr(c, egl::ALPHA_SIZE) > 0
            })
        };
        let config = want_10
            .then(|| find(10))
            .flatten()
            .or_else(|| find(8))
            .or(configs.first().copied())
            .ok_or("no EGL window configuration")?;
        let depth = attr(config, egl::RED_SIZE);
        let context = Self::create_context(&egl, display, config)?;
        let surface = unsafe { egl.create_window_surface(display, config, egl_window, None) }
            .map_err(|e| format!("eglCreateWindowSurface: {e}"))?;
        egl.make_current(display, Some(surface), Some(surface), Some(context))
            .map_err(|e| format!("eglMakeCurrent: {e}"))?;
        // No waiting for vertical sync: mpv paces the frames itself, and
        // eglSwapBuffers must not block when the window is hidden.
        let _ = egl.swap_interval(display, 0);
        let fns = Self::load_fns(&egl)?;
        let renderer = match gl_string((fns.get_string)(GL_RENDERER)) {
            Ok(r) => r,
            Err(e) => {
                let _ = egl.make_current(display, None, None, None);
                let _ = egl.destroy_surface(display, surface);
                let _ = egl.destroy_context(display, context);
                return Err(e);
            }
        };
        Ok(Self { egl, display, context, surface: Some(surface), fns, renderer, depth, fbo: 0, tex: 0, size: (0, 0) })
    }

    /// Makes the pixels outside the bottom rounded corners transparent (radius `r`
    /// in physical pixels), row by row. The window's framebuffer has its
    /// origin at the bottom left.
    pub fn clear_corners(&self, w: i32, h: i32, r: f32, left: bool, right: bool) {
        if r < 1. || !(left || right) {
            return;
        }
        let f = &self.fns;
        (f.enable)(GL_SCISSOR_TEST);
        (f.clear_color)(0., 0., 0., 0.);
        for y in 0..(r.ceil() as i32).min(h) {
            let dy = r - (y as f32 + 0.5);
            let dx = (r - (r * r - dy * dy).max(0.).sqrt()).round() as i32;
            if dx <= 0 {
                continue;
            }
            if left {
                (f.scissor)(0, y, dx, 1);
                (f.clear)(GL_COLOR_BUFFER_BIT);
            }
            if right {
                (f.scissor)(w - dx, y, dx, 1);
                (f.clear)(GL_COLOR_BUFFER_BIT);
            }
        }
        (f.disable)(GL_SCISSOR_TEST);
    }

    /// Presents the drawn frame (direct Wayland mode).
    pub fn swap_buffers(&self) -> Result<(), String> {
        let s = self.surface.ok_or("no surface")?;
        // Direct call: the khronos-egl wrapper panics when the swap fails without an
        // error code (window being closed), which used to stop the whole program.
        type Swap = unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32;
        let swap = self.egl.get_proc_address("eglSwapBuffers").ok_or("eglSwapBuffers not found")?;
        let swap: Swap = unsafe { std::mem::transmute(swap) };
        if unsafe { swap(self.display.as_ptr(), s.as_ptr()) } == 1 {
            Ok(())
        } else {
            Err(match self.egl.get_error() {
                Some(e) => format!("eglSwapBuffers: {e}"),
                None => "eglSwapBuffers failed".to_string(),
            })
        }
    }

    fn create_context(egl: &Egl, display: egl::Display, config: egl::Config) -> Result<egl::Context, String> {
        // OpenGL 4.x (core profile): required for the most demanding shaders
        for (major, minor) in [(4, 6), (4, 5), (4, 0), (3, 3)] {
            let attrs = [
                egl::CONTEXT_MAJOR_VERSION,
                major,
                egl::CONTEXT_MINOR_VERSION,
                minor,
                egl::CONTEXT_OPENGL_PROFILE_MASK,
                egl::CONTEXT_OPENGL_CORE_PROFILE_BIT,
                egl::NONE,
            ];
            if let Ok(c) = egl.create_context(display, config, None, &attrs) {
                return Ok(c);
            }
        }
        Err("could not create the OpenGL context".into())
    }

    fn try_display(egl: &Egl, display: egl::Display) -> Result<(egl::Context, Fns, String), String> {
        egl.initialize(display).map_err(|e| format!("eglInitialize: {e}"))?;
        egl.bind_api(egl::OPENGL_API).map_err(|e| format!("eglBindAPI: {e}"))?;
        let config = egl
            .choose_first_config(
                display,
                &[egl::RENDERABLE_TYPE, egl::OPENGL_BIT, egl::SURFACE_TYPE, egl::PBUFFER_BIT, egl::NONE],
            )
            .map_err(|e| e.to_string())?
            .ok_or("no EGL OpenGL configuration")?;
        let context = Self::create_context(egl, display, config)?;
        // no surface: EGL_KHR_surfaceless_context
        egl.make_current(display, None, None, Some(context)).map_err(|e| format!("eglMakeCurrent: {e}"))?;

        let fns = Self::load_fns(egl)?;
        let renderer = match gl_string((fns.get_string)(GL_RENDERER)) {
            Ok(r) => r,
            Err(e) => {
                let _ = egl.make_current(display, None, None, None);
                let _ = egl.destroy_context(display, context);
                return Err(e);
            }
        };
        if is_software(&renderer) {
            let _ = egl.make_current(display, None, None, None);
            let _ = egl.destroy_context(display, context);
            return Err(format!("software rendering ignored ({renderer})"));
        }
        Ok((context, fns, renderer))
    }

    // `load!` converts to the type of the `Fns` field, which cannot be written in the macro.
    #[allow(clippy::missing_transmute_annotations)]
    fn load_fns(egl: &Egl) -> Result<Fns, String> {
        macro_rules! load {
            ($name:literal) => {{
                let f = egl.get_proc_address($name).ok_or(concat!("missing OpenGL function: ", $name))?;
                unsafe { std::mem::transmute::<extern "system" fn(), _>(f) }
            }};
        }
        Ok(Fns {
            gen_framebuffers: load!("glGenFramebuffers"),
            delete_framebuffers: load!("glDeleteFramebuffers"),
            bind_framebuffer: load!("glBindFramebuffer"),
            framebuffer_texture_2d: load!("glFramebufferTexture2D"),
            check_framebuffer_status: load!("glCheckFramebufferStatus"),
            gen_textures: load!("glGenTextures"),
            delete_textures: load!("glDeleteTextures"),
            bind_texture: load!("glBindTexture"),
            tex_image_2d: load!("glTexImage2D"),
            tex_parameteri: load!("glTexParameteri"),
            pixel_storei: load!("glPixelStorei"),
            read_pixels: load!("glReadPixels"),
            get_string: load!("glGetString"),
            enable: load!("glEnable"),
            disable: load!("glDisable"),
            scissor: load!("glScissor"),
            clear_color: load!("glClearColor"),
            clear: load!("glClear"),
        })
    }

    /// For `mpv_opengl_init_params::get_proc_address`.
    pub unsafe extern "C" fn get_proc_address(ctx: *mut c_void, name: *const c_char) -> *mut c_void {
        let egl = unsafe { &*(ctx as *const Egl) };
        let name = unsafe { CStr::from_ptr(name) }.to_string_lossy();
        egl.get_proc_address(&name).map(|f| f as *mut c_void).unwrap_or(std::ptr::null_mut())
    }

    /// Pointer to pass as `get_proc_address_ctx`.
    pub fn proc_ctx(&self) -> *mut c_void {
        &*self.egl as *const Egl as *mut c_void
    }

    /// Framebuffer of the requested size (recreated if the size changes). Returns its id.
    pub fn framebuffer(&mut self, w: i32, h: i32) -> Result<u32, String> {
        if self.size == (w, h) && self.fbo != 0 {
            return Ok(self.fbo);
        }
        self.free_framebuffer();
        let f = &self.fns;
        (f.gen_textures)(1, &mut self.tex);
        (f.bind_texture)(GL_TEXTURE_2D, self.tex);
        (f.tex_image_2d)(GL_TEXTURE_2D, 0, GL_RGBA8, w, h, 0, GL_RGBA, GL_UNSIGNED_BYTE, std::ptr::null());
        (f.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
        (f.tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
        (f.gen_framebuffers)(1, &mut self.fbo);
        (f.bind_framebuffer)(GL_FRAMEBUFFER, self.fbo);
        (f.framebuffer_texture_2d)(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, self.tex, 0);
        let status = (f.check_framebuffer_status)(GL_FRAMEBUFFER);
        if status != GL_FRAMEBUFFER_COMPLETE {
            return Err(format!("incomplete framebuffer ({status:#x})"));
        }
        self.size = (w, h);
        Ok(self.fbo)
    }

    /// Reads the framebuffer back as BGRA (rows top to bottom if mpv rendered with flip_y).
    pub fn read_bgra(&self, out: &mut [u8]) {
        let (w, h) = self.size;
        debug_assert_eq!(out.len(), (w * h * 4) as usize);
        let f = &self.fns;
        (f.bind_framebuffer)(GL_FRAMEBUFFER, self.fbo);
        (f.pixel_storei)(GL_PACK_ALIGNMENT, 4);
        (f.read_pixels)(0, 0, w, h, GL_BGRA, GL_UNSIGNED_BYTE, out.as_mut_ptr() as *mut c_void);
    }

    fn free_framebuffer(&mut self) {
        let f = &self.fns;
        if self.fbo != 0 {
            (f.delete_framebuffers)(1, &self.fbo);
            self.fbo = 0;
        }
        if self.tex != 0 {
            (f.delete_textures)(1, &self.tex);
            self.tex = 0;
        }
    }
}

impl Drop for GlContext {
    fn drop(&mut self) {
        self.free_framebuffer();
        let _ = self.egl.make_current(self.display, None, None, None);
        if let Some(s) = self.surface {
            let _ = self.egl.destroy_surface(self.display, s);
        }
        let _ = self.egl.destroy_context(self.display, self.context);
        // No eglTerminate: the EGLDisplay is shared per Wayland connection (a single
        // object for the whole window); closing it would cut off any other context.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_opengl_string_is_an_error() {
        assert!(gl_string(std::ptr::null()).is_err());
        assert_eq!(gl_string(c"Some GPU".as_ptr() as *const u8), Ok("Some GPU".into()));
    }
}
