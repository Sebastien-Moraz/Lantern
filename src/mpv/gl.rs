//! Contexte OpenGL « invisible » (sans fenêtre) via EGL, pour que mpv rende la
//! vidéo sur le GPU. C'est indispensable pour les shaders GLSL (Anime4K, FSRCNNX…),
//! que le rendu logiciel de mpv ne sait pas exécuter.
//!
//! Deux modes :
//! - `new_wayland` (par défaut) : mpv dessine directement dans une surface Wayland
//!   (sous-surface de la fenêtre, voir `subsurface.rs`), présentée par le compositeur.
//!   Aucune copie : l'image ne quitte jamais le GPU.
//! - `new` (repli) : contexte sans surface ; mpv dessine dans un framebuffer (FBO)
//!   qu'on relit (`glReadPixels`) pour le donner à GPUI comme image.
//!
//! Tout ce module doit être utilisé depuis un seul thread (le thread de rendu).

use std::ffi::{CStr, c_char, c_void};

use khronos_egl as egl;

type Egl = egl::DynamicInstance<egl::EGL1_5>;

// --- constantes EGL / OpenGL utilisées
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

/// Les quelques fonctions OpenGL dont on a besoin, chargées via eglGetProcAddress.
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
    /// Surface de fenêtre (mode Wayland direct), sinon rendu dans un FBO.
    surface: Option<egl::Surface>,
    fns: Fns,
    /// Nom du GPU / pilote OpenGL (pour les statistiques).
    pub renderer: String,
    /// Bits par couleur de la surface (8 ou 10), 0 en mode FBO.
    pub depth: i32,
    fbo: u32,
    tex: u32,
    size: (i32, i32),
}

/// `true` si le pilote est un rendu logiciel (llvmpipe…) : on n'en veut pas.
fn is_software(renderer: &str) -> bool {
    let r = renderer.to_lowercase();
    r.contains("llvmpipe") || r.contains("softpipe") || r.contains("lavapipe") || r.contains("swrast")
}

impl GlContext {
    /// Crée un contexte OpenGL sans fenêtre sur un GPU matériel et le rend courant
    /// sur le thread appelant.
    pub fn new() -> Result<Self, String> {
        let egl = unsafe { Egl::load_required() }.map_err(|e| format!("libEGL : {e}"))?;
        let egl = Box::new(egl);

        // 1) un « display » EGL par carte graphique (EGL_EXT_platform_device),
        // 2) à défaut, l'affichage sans surface de Mesa.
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

        let mut last_err = String::from("aucun périphérique EGL");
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

    /// Contexte OpenGL qui dessine dans `egl_window` (un `wl_egl_window*`) sur la
    /// connexion Wayland `wl_display`.
    pub fn new_wayland(wl_display: *mut c_void, egl_window: *mut c_void) -> Result<Self, String> {
        let egl = unsafe { Egl::load_required() }.map_err(|e| format!("libEGL : {e}"))?;
        let egl = Box::new(egl);
        let display = unsafe { egl.get_platform_display(EGL_PLATFORM_WAYLAND_KHR, wl_display, &[egl::ATTRIB_NONE]) }
            .map_err(|e| format!("eglGetPlatformDisplay(wayland) : {e}"))?;
        egl.initialize(display).map_err(|e| format!("eglInitialize : {e}"))?;
        egl.bind_api(egl::OPENGL_API).map_err(|e| format!("eglBindAPI : {e}"))?;
        // Surface avec canal alpha : les pixels hors des coins arrondis de la fenêtre
        // sont rendus transparents (`clear_corners`).
        // 8 bits par défaut : mpv tramera l'image (dither-depth), ce qui évite les bandes.
        // `PLAYER_DEPTH=10` demande du 10 bits, utile seulement si le compositeur et l'écran
        // sont en 10 bits (sinon le compositeur tronque, sans tramage). Le pilote NVIDIA
        // n'en propose de toute façon pas sous Wayland (seulement du 16 bits flottant).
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
            .ok_or("aucune configuration EGL fenêtre")?;
        let depth = attr(config, egl::RED_SIZE);
        let context = Self::create_context(&egl, display, config)?;
        let surface = unsafe { egl.create_window_surface(display, config, egl_window, None) }
            .map_err(|e| format!("eglCreateWindowSurface : {e}"))?;
        egl.make_current(display, Some(surface), Some(surface), Some(context))
            .map_err(|e| format!("eglMakeCurrent : {e}"))?;
        // Pas d'attente de la synchro verticale : mpv cadence lui-même les images, et
        // eglSwapBuffers ne doit pas bloquer quand la fenêtre est cachée.
        let _ = egl.swap_interval(display, 0);
        let fns = Self::load_fns(&egl)?;
        let renderer =
            unsafe { CStr::from_ptr((fns.get_string)(GL_RENDERER) as *const c_char) }.to_string_lossy().into_owned();
        Ok(Self { egl, display, context, surface: Some(surface), fns, renderer, depth, fbo: 0, tex: 0, size: (0, 0) })
    }

    /// Rend transparents les pixels situés hors des coins arrondis du bas (rayon `r`
    /// en pixels physiques), ligne par ligne. Le framebuffer de la fenêtre a son
    /// origine en bas à gauche.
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

    /// Présente l'image dessinée (mode Wayland direct).
    pub fn swap_buffers(&self) -> Result<(), String> {
        let s = self.surface.ok_or("pas de surface")?;
        self.egl.swap_buffers(self.display, s).map_err(|e| format!("eglSwapBuffers : {e}"))
    }

    fn create_context(egl: &Egl, display: egl::Display, config: egl::Config) -> Result<egl::Context, String> {
        // OpenGL 4.x (profil core) : nécessaire pour les shaders les plus gourmands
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
        Err("création du contexte OpenGL impossible".into())
    }

    fn try_display(egl: &Egl, display: egl::Display) -> Result<(egl::Context, Fns, String), String> {
        egl.initialize(display).map_err(|e| format!("eglInitialize : {e}"))?;
        egl.bind_api(egl::OPENGL_API).map_err(|e| format!("eglBindAPI : {e}"))?;
        let config = egl
            .choose_first_config(
                display,
                &[egl::RENDERABLE_TYPE, egl::OPENGL_BIT, egl::SURFACE_TYPE, egl::PBUFFER_BIT, egl::NONE],
            )
            .map_err(|e| e.to_string())?
            .ok_or("aucune configuration EGL OpenGL")?;
        let context = Self::create_context(egl, display, config)?;
        // pas de surface : EGL_KHR_surfaceless_context
        egl.make_current(display, None, None, Some(context)).map_err(|e| format!("eglMakeCurrent : {e}"))?;

        let fns = Self::load_fns(egl)?;
        let renderer =
            unsafe { CStr::from_ptr((fns.get_string)(GL_RENDERER) as *const c_char) }.to_string_lossy().into_owned();
        if is_software(&renderer) {
            let _ = egl.make_current(display, None, None, None);
            let _ = egl.destroy_context(display, context);
            return Err(format!("rendu logiciel ignoré ({renderer})"));
        }
        Ok((context, fns, renderer))
    }

    // `load!` convertit vers le type du champ de `Fns`, qu'on ne peut pas écrire dans la macro.
    #[allow(clippy::missing_transmute_annotations)]
    fn load_fns(egl: &Egl) -> Result<Fns, String> {
        macro_rules! load {
            ($name:literal) => {{
                let f = egl.get_proc_address($name).ok_or(concat!("fonction OpenGL manquante : ", $name))?;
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

    /// Pour `mpv_opengl_init_params::get_proc_address`.
    pub unsafe extern "C" fn get_proc_address(ctx: *mut c_void, name: *const c_char) -> *mut c_void {
        let egl = unsafe { &*(ctx as *const Egl) };
        let name = unsafe { CStr::from_ptr(name) }.to_string_lossy();
        egl.get_proc_address(&name).map(|f| f as *mut c_void).unwrap_or(std::ptr::null_mut())
    }

    /// Pointeur à passer comme `get_proc_address_ctx`.
    pub fn proc_ctx(&self) -> *mut c_void {
        &*self.egl as *const Egl as *mut c_void
    }

    /// Framebuffer de la taille demandée (recréé si la taille change). Renvoie son id.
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
            return Err(format!("framebuffer incomplet ({status:#x})"));
        }
        self.size = (w, h);
        Ok(self.fbo)
    }

    /// Relit le framebuffer en BGRA (lignes de haut en bas si mpv a rendu avec flip_y).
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
        // Pas d'eglTerminate : l'EGLDisplay est le même pour tous les lecteurs de la
        // fenêtre (un par connexion Wayland) ; le fermer couperait l'autre lecteur
        // pendant un changement de qualité.
    }
}
