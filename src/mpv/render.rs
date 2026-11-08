//! Thread `mpv-render` : crée le contexte de rendu (direct, OpenGL + relecture ou
//! logiciel) et dessine chaque image quand mpv le demande.

use super::*;

/// Taille maximale de rendu : le rendu logiciel coûte cher en CPU,
/// au-delà GPUI agrandit l'image.
const MAX_W: i64 = 1920;
const MAX_H: i64 = 1080;
/// En rendu GPU, on rend à la taille de l'écran, jusqu'à la 4K.
const GL_MAX_W: f64 = 3840.;
const GL_MAX_H: f64 = 2160.;

/// Appelé par mpv (depuis un de ses threads) : on ne doit appeler aucune
/// fonction mpv ici, juste réveiller notre thread de rendu.
unsafe extern "C" fn on_update(data: *mut c_void) {
    let shared = unsafe { &*(data as *const Shared) };
    shared.state.lock().unwrap().dirty = true;
    shared.wake.notify_one();
}

/// Buffer aligné sur 64 octets, comme recommandé par mpv pour le SIMD.
#[repr(C, align(64))]
#[derive(Clone, Copy)]
struct Block([u8; 64]);

/// Comment mpv dessine les frames.
#[allow(clippy::large_enum_variant)] // une seule instance, sur la pile du thread de rendu
enum Backend {
    /// OpenGL directement dans la sous-surface Wayland. `gl` est déclaré avant `surface`
    /// pour être détruit en premier (la surface EGL dépend de la fenêtre Wayland).
    Direct { gl: gl::GlContext, surface: VideoSurface },
    /// Sur le GPU via OpenGL (EGL sans fenêtre) : shaders GLSL disponibles.
    Gl(gl::GlContext),
    /// Sur le CPU : pas de shaders, mise à l'échelle lente.
    Sw { scratch: Vec<Block> },
}

/// Crée un contexte de rendu mpv OpenGL sur le contexte `gl` (courant sur ce thread).
fn create_gl_render_context(handle: Handle, gl: &gl::GlContext) -> Result<*mut MpvRenderContext, String> {
    let mut ctx: *mut MpvRenderContext = std::ptr::null_mut();
    let api = CString::new("opengl").unwrap();
    let mut init =
        MpvOpenglInitParams { get_proc_address: gl::GlContext::get_proc_address, get_proc_address_ctx: gl.proc_ctx() };
    let mut params = [
        MpvRenderParam { ty: PARAM_API_TYPE, data: api.as_ptr() as _ },
        MpvRenderParam { ty: PARAM_OPENGL_INIT_PARAMS, data: &mut init as *mut _ as _ },
        MpvRenderParam { ty: PARAM_INVALID, data: std::ptr::null_mut() },
    ];
    let r = unsafe { mpv_render_context_create(&mut ctx, handle.0, params.as_mut_ptr()) };
    check(r, "mpv_render_context_create(opengl)")?;
    // décodage matériel sans copie : l'image décodée reste sur le GPU
    let (k, v) = (CString::new("hwdec").unwrap(), CString::new(HWDEC_GL).unwrap());
    unsafe { mpv_set_property_string(handle.0, k.as_ptr(), v.as_ptr()) };
    Ok(ctx)
}

/// Crée le contexte de rendu mpv : direct (sous-surface Wayland) si possible,
/// sinon OpenGL avec relecture, sinon logiciel.
fn create_render_context(
    handle: Handle,
    window: Option<WaylandWindow>,
) -> Result<(*mut MpvRenderContext, Backend, String), String> {
    let mode = std::env::var("PLAYER_RENDER").unwrap_or_default();
    if let Some(win) = window
        && mode.is_empty()
    {
        let direct = VideoSurface::new(win).and_then(|surface| {
            let gl = gl::GlContext::new_wayland(surface.wl_display(), surface.egl_window())?;
            let ctx = create_gl_render_context(handle, &gl)?;
            Ok((ctx, gl, surface))
        });
        match direct {
            Ok((ctx, gl, surface)) => {
                let name = format!("GPU OpenGL direct, sans copie, {} bits ({})", gl.depth, gl.renderer);
                return Ok((ctx, Backend::Direct { gl, surface }, name));
            }
            Err(e) => eprintln!("Affichage direct impossible ({e}) — repli sur la relecture"),
        }
    }
    if mode != "sw" {
        match gl::GlContext::new() {
            Ok(gl) => match create_gl_render_context(handle, &gl) {
                Ok(ctx) => {
                    let name = format!("GPU OpenGL + relecture ({})", gl.renderer);
                    return Ok((ctx, Backend::Gl(gl), name));
                }
                Err(e) => eprintln!("mpv : {e} — repli sur le rendu logiciel"),
            },
            Err(e) => eprintln!("OpenGL indisponible ({e}) — repli sur le rendu logiciel"),
        }
    }
    let mut ctx: *mut MpvRenderContext = std::ptr::null_mut();
    let api = CString::new("sw").unwrap();
    let mut params = [
        MpvRenderParam { ty: PARAM_API_TYPE, data: api.as_ptr() as _ },
        MpvRenderParam { ty: PARAM_INVALID, data: std::ptr::null_mut() },
    ];
    let r = unsafe { mpv_render_context_create(&mut ctx, handle.0, params.as_mut_ptr()) };
    check(r, "mpv_render_context_create(sw)")?;
    Ok((ctx, Backend::Sw { scratch: Vec::new() }, "CPU (logiciel)".into()))
}

/// Force l'alpha à 255 (GPUI attend du BGRA opaque), en traitant les pixels comme des u32.
fn force_opaque(bgra: &mut [u8]) {
    let (head, px, _) = unsafe { bgra.align_to_mut::<u32>() };
    if head.is_empty() {
        for p in px {
            *p |= u32::from_le_bytes([0, 0, 0, 255]);
        }
    } else {
        bgra.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
    }
}

pub(super) fn render_loop(
    handle: Handle,
    window: Option<WaylandWindow>,
    shared: Arc<Shared>,
    ready: std::sync::mpsc::Sender<Result<(), String>>,
) {
    // Le contexte de rendu (et le contexte OpenGL) vivent uniquement sur ce thread.
    let (ctx, mut backend, name) = match create_render_context(handle, window) {
        Ok(x) => x,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    *shared.backend.lock().unwrap() = name;
    shared.direct.store(matches!(backend, Backend::Direct { .. }), Ordering::Relaxed);
    unsafe { mpv_render_context_set_update_callback(ctx, Some(on_update), Arc::as_ptr(&shared) as *mut c_void) };
    let _ = ready.send(Ok(()));

    let format = CString::new("bgr0").unwrap();
    let (w_name, h_name) = (CString::new("dwidth").unwrap(), CString::new("dheight").unwrap());
    let mut last_target = 0u64;

    loop {
        {
            let mut st = shared.state.lock().unwrap();
            while !st.dirty && !st.stop {
                st = shared.wake.wait(st).unwrap();
            }
            if st.stop {
                break;
            }
            st.dirty = false;
        }

        let new_frame = unsafe { mpv_render_context_update(ctx) } & UPDATE_FRAME != 0;

        // Mode direct : mpv dessine dans la sous-surface, le compositeur l'affiche.
        if let Backend::Direct { gl, surface } = &mut backend {
            surface.dispatch();
            let moved = surface.apply(*shared.placement.lock().unwrap());
            if !surface.placed() || !(new_frame || moved) {
                continue;
            }
            // rechargement en cours : pas d'écran noir, la dernière image reste affichée
            if shared.freeze.load(Ordering::Relaxed) {
                let mut dw = 0i64;
                unsafe { mpv_get_property(handle.0, w_name.as_ptr(), MPV_FORMAT_INT64, &mut dw as *mut _ as _) };
                if dw <= 0 {
                    continue;
                }
            }
            let (w, h) = surface.buffer_size;
            let t0 = std::time::Instant::now();
            let mut fbo = MpvOpenglFbo { fbo: 0, w, h, internal_format: 0 };
            let mut flip: c_int = 1; // le framebuffer d'une fenêtre est « à l'envers »
            let mut params = [
                MpvRenderParam { ty: PARAM_OPENGL_FBO, data: &mut fbo as *mut _ as _ },
                MpvRenderParam { ty: PARAM_FLIP_Y, data: &mut flip as *mut _ as _ },
                MpvRenderParam { ty: PARAM_INVALID, data: std::ptr::null_mut() },
            ];
            let ok = unsafe { mpv_render_context_render(ctx, params.as_mut_ptr()) } >= 0;
            let t1 = std::time::Instant::now();
            if ok {
                let (r, left, right) = surface.corners;
                gl.clear_corners(w, h, r, left, right);
                if let Err(e) = gl.swap_buffers() {
                    eprintln!("{e}");
                }
                unsafe { mpv_render_context_report_swap(ctx) };
            }
            let t2 = std::time::Instant::now();
            {
                let mut st = shared.stats.lock().unwrap();
                st.frames += 1;
                st.width = w as u32;
                st.height = h as u32;
                st.render_ms = (t1 - t0).as_secs_f32() * 1000.;
                st.copy_ms = (t2 - t1).as_secs_f32() * 1000.;
            }
            // la nouvelle position n'est prise en compte qu'au prochain commit de GPUI
            if moved {
                (shared.notify)(Change::Frame);
            }
            continue;
        }

        let target = shared.target.load(Ordering::Relaxed);
        // une nouvelle frame, ou la fenêtre a changé de taille (on redessine la frame courante)
        if !new_frame && target == last_target {
            continue;
        }
        last_target = target;
        let (tw, th) = ((target >> 32) as f64, (target & 0xffff_ffff) as f64);

        // Taille d'affichage de la vidéo (tient compte du ratio d'aspect)
        let (mut dw, mut dh) = (0i64, 0i64);
        unsafe {
            mpv_get_property(handle.0, w_name.as_ptr(), MPV_FORMAT_INT64, &mut dw as *mut _ as _);
            mpv_get_property(handle.0, h_name.as_ptr(), MPV_FORMAT_INT64, &mut dh as *mut _ as _);
        }
        if dw <= 0 || dh <= 0 {
            continue; // pas (encore) de vidéo, p.ex. fichier audio seul
        }
        let (dw, dh) = (dw as f64, dh as f64);
        // Taille de rendu = la vidéo ajustée à la zone d'affichage.
        // GPU : on agrandit (c'est là que servent les shaders), jusqu'à 4K.
        // CPU : jamais plus grand que la vidéo, et au plus 1080p.
        let scale = match backend {
            Backend::Direct { .. } => unreachable!(),
            Backend::Gl(_) => (tw.min(GL_MAX_W) / dw).min(th.min(GL_MAX_H) / dh),
            Backend::Sw { .. } => (tw.min(MAX_W as f64) / dw).min(th.min(MAX_H as f64) / dh).min(1.0),
        };
        let w = ((dw * scale).round() as usize).max(2);
        let h = ((dh * scale).round() as usize).max(2);

        let t0 = std::time::Instant::now();
        let mut bgra = vec![0u8; w * h * 4];
        let (t1, ok) = match &mut backend {
            Backend::Direct { .. } => unreachable!(),
            Backend::Gl(gl) => {
                let fbo = match gl.framebuffer(w as i32, h as i32) {
                    Ok(f) => f,
                    Err(e) => {
                        eprintln!("OpenGL : {e}");
                        continue;
                    }
                };
                let mut target_fbo =
                    MpvOpenglFbo { fbo: fbo as c_int, w: w as c_int, h: h as c_int, internal_format: 0 };
                let mut params = [
                    MpvRenderParam { ty: PARAM_OPENGL_FBO, data: &mut target_fbo as *mut _ as _ },
                    MpvRenderParam { ty: PARAM_INVALID, data: std::ptr::null_mut() },
                ];
                let ok = unsafe { mpv_render_context_render(ctx, params.as_mut_ptr()) } >= 0;
                let t1 = std::time::Instant::now();
                if ok {
                    gl.read_bgra(&mut bgra);
                }
                (t1, ok)
            }
            Backend::Sw { scratch } => {
                let stride = (w * 4).div_ceil(64) * 64;
                scratch.resize(stride * h / 64, Block([0; 64]));
                let mut size = [w as c_int, h as c_int];
                let mut stride_v = stride;
                let mut params = [
                    MpvRenderParam { ty: PARAM_SW_SIZE, data: size.as_mut_ptr() as _ },
                    MpvRenderParam { ty: PARAM_SW_FORMAT, data: format.as_ptr() as _ },
                    MpvRenderParam { ty: PARAM_SW_STRIDE, data: &mut stride_v as *mut usize as _ },
                    MpvRenderParam { ty: PARAM_SW_POINTER, data: scratch.as_mut_ptr() as _ },
                    MpvRenderParam { ty: PARAM_INVALID, data: std::ptr::null_mut() },
                ];
                let ok = unsafe { mpv_render_context_render(ctx, params.as_mut_ptr()) } >= 0;
                let t1 = std::time::Instant::now();
                if ok {
                    // copie compacte, sans le padding de fin de ligne
                    let src: &[u8] = unsafe { std::slice::from_raw_parts(scratch.as_ptr() as *const u8, stride * h) };
                    for (dst, row) in bgra.chunks_exact_mut(w * 4).zip(src.chunks_exact(stride)) {
                        dst.copy_from_slice(&row[..w * 4]);
                    }
                }
                (t1, ok)
            }
        };
        if !ok {
            continue;
        }
        force_opaque(&mut bgra);
        let t2 = std::time::Instant::now();
        {
            let mut st = shared.stats.lock().unwrap();
            st.frames += 1;
            st.width = w as u32;
            st.height = h as u32;
            st.render_ms = (t1 - t0).as_secs_f32() * 1000.;
            st.copy_ms = (t2 - t1).as_secs_f32() * 1000.;
        }
        *shared.latest_frame.lock().unwrap() = Some(VideoFrame { width: w as u32, height: h as u32, bgra });
        (shared.notify)(Change::Frame);
    }

    unsafe { mpv_render_context_free(ctx) };
    drop(backend); // le contexte OpenGL est détruit après celui de mpv
}
