//! `mpv-render` thread: creates the render context (direct, OpenGL + readback or
//! software) and draws each frame when mpv asks for it.

use super::*;

/// Maximum render size: software rendering is CPU-expensive,
/// beyond that GPUI upscales the image.
const MAX_W: i64 = 1920;
const MAX_H: i64 = 1080;
/// With GPU rendering, we render at the screen size, up to 4K.
#[cfg(target_os = "linux")]
const GL_MAX_W: f64 = 3840.;
#[cfg(target_os = "linux")]
const GL_MAX_H: f64 = 2160.;

/// Called by mpv (from one of its threads): we must not call any
/// mpv function here, just wake up our render thread.
unsafe extern "C" fn on_update(data: *mut c_void) {
    let shared = unsafe { &*(data as *const Shared) };
    shared.state.lock().unwrap().dirty = true;
    shared.wake.notify_one();
}

/// Buffer aligned on 64 bytes, as recommended by mpv for SIMD.
#[repr(C, align(64))]
#[derive(Clone, Copy)]
struct Block([u8; 64]);

/// How mpv draws frames.
#[allow(clippy::large_enum_variant)] // a single instance, on the render thread's stack
enum Backend {
    /// OpenGL directly into the Wayland subsurface. `gl` is declared before `surface`
    /// so that it is dropped first (the EGL surface depends on the Wayland window).
    #[cfg(target_os = "linux")]
    Direct { gl: gl::GlContext, surface: VideoSurface },
    /// On the GPU through OpenGL (windowless EGL): GLSL shaders available.
    #[cfg(target_os = "linux")]
    Gl(gl::GlContext),
    /// On the CPU: no shaders, slow scaling.
    Sw { scratch: Vec<Block> },
}

#[cfg(target_os = "linux")]
/// Creates an OpenGL mpv render context on the `gl` context (current on this thread).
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
    // zero-copy hardware decoding: the decoded frame stays on the GPU
    let (k, v) = (CString::new("hwdec").unwrap(), CString::new(HWDEC_GL).unwrap());
    unsafe { mpv_set_property_string(handle.0, k.as_ptr(), v.as_ptr()) };
    Ok(ctx)
}

/// Creates the mpv render context: direct (Wayland subsurface) if possible,
/// otherwise OpenGL with readback, otherwise software.
fn create_render_context(
    handle: Handle,
    window: Option<ParentWindow>,
) -> Result<(*mut MpvRenderContext, Backend, String), String> {
    #[cfg(not(target_os = "linux"))]
    let _ = window;
    #[cfg(target_os = "linux")]
    {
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
                    let name = format!("GPU OpenGL direct, zero-copy, {} bits ({})", gl.depth, gl.renderer);
                    return Ok((ctx, Backend::Direct { gl, surface }, name));
                }
                Err(e) => eprintln!("Direct display unavailable ({e}) — falling back to readback"),
            }
        }
        if mode != "sw" {
            match gl::GlContext::new() {
                Ok(gl) => match create_gl_render_context(handle, &gl) {
                    Ok(ctx) => {
                        let name = format!("GPU OpenGL + readback ({})", gl.renderer);
                        return Ok((ctx, Backend::Gl(gl), name));
                    }
                    Err(e) => eprintln!("mpv: {e} — falling back to software rendering"),
                },
                Err(e) => eprintln!("OpenGL unavailable ({e}) — falling back to software rendering"),
            }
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

/// Forces alpha to 255 (GPUI expects opaque BGRA), treating the pixels as u32s.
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

/// mpv render context and its target (subsurface, FBO or buffer). Created on demand
/// (first playback) and destroyed when the player stays idle: the CUDA interop that mpv
/// loads with it costs ≈ 170 MB of RAM, ≈ 160 MB of video memory and an active thread.
struct Renderer {
    ctx: *mut MpvRenderContext,
    backend: Backend,
    last_target: u64,
    /// Size of the video when it was last drawn (see `Shared::video_size`).
    last_size: u64,
    /// Buffers of the frames the interface had no time to show, used again for the next ones.
    /// (those it shows belong to GPUI from then on, which does not give them back)
    spare: Vec<Vec<u8>>,
}

/// Buffers kept: the frame being drawn and the one waiting for the interface.
const SPARE_BUFFERS: usize = 2;

/// Buffer of `len` bytes, among `spare` if there is one. Its content is to be overwritten.
fn take_buffer(spare: &mut Vec<Vec<u8>>, len: usize) -> Vec<u8> {
    spare.retain(|b| b.len() == len); // (the video area was resized)
    spare.pop().unwrap_or_else(|| vec![0; len])
}

fn keep_buffer(spare: &mut Vec<Vec<u8>>, buffer: Vec<u8>) {
    if spare.len() < SPARE_BUFFERS {
        spare.push(buffer);
    }
}

impl Renderer {
    fn create(handle: Handle, window: Option<ParentWindow>, shared: &Arc<Shared>) -> Result<Self, String> {
        // Windows, direct mode: mpv displays the video by itself, there is no render context
        #[cfg(windows)]
        if shared.video_window.is_some() {
            return Ok(Self {
                ctx: std::ptr::null_mut(),
                backend: Backend::Sw { scratch: Vec::new() },
                last_target: 0,
                last_size: 0,
                spare: Vec::new(),
            });
        }
        let (ctx, backend, name) = create_render_context(handle, window)?;
        *shared.backend.lock().unwrap() = name;
        #[cfg(target_os = "linux")]
        shared.direct.store(matches!(backend, Backend::Direct { .. }), Ordering::Relaxed);
        unsafe { mpv_render_context_set_update_callback(ctx, Some(on_update), Arc::as_ptr(shared) as *mut c_void) };
        Ok(Self { ctx, backend, last_target: 0, last_size: 0, spare: Vec::new() })
    }

    /// Draws the current frame if mpv has a new one (or if the video area has changed).
    fn draw(&mut self, shared: &Shared) {
        if self.ctx.is_null() {
            return;
        }
        let new_frame = unsafe { mpv_render_context_update(self.ctx) } & UPDATE_FRAME != 0;
        // told by the event thread: only the render API may be called from this one. It can come
        // after the first frame, which is then drawn when it does.
        let size = shared.video_size.load(Ordering::Relaxed);
        let resized = size != 0 && size != self.last_size;

        // Direct mode: mpv draws into the subsurface, the compositor displays it.
        #[cfg(target_os = "linux")]
        if let Backend::Direct { gl, surface } = &mut self.backend {
            surface.dispatch();
            let moved = surface.apply(*shared.placement.lock().unwrap());
            if !surface.placed() || !(new_frame || moved || resized) {
                return;
            }
            // reload in progress: no black screen, the last frame stays displayed
            if shared.freeze.load(Ordering::Relaxed) && size == 0 {
                self.last_size = 0; // drawn as soon as the size is known, even if it is the same
                return;
            }
            self.last_size = size;
            let (w, h) = surface.buffer_size;
            let t0 = std::time::Instant::now();
            let mut fbo = MpvOpenglFbo { fbo: 0, w, h, internal_format: 0 };
            let mut flip: c_int = 1; // a window's framebuffer is "upside down"
            let mut params = [
                MpvRenderParam { ty: PARAM_OPENGL_FBO, data: &mut fbo as *mut _ as _ },
                MpvRenderParam { ty: PARAM_FLIP_Y, data: &mut flip as *mut _ as _ },
                MpvRenderParam { ty: PARAM_INVALID, data: std::ptr::null_mut() },
            ];
            let ok = unsafe { mpv_render_context_render(self.ctx, params.as_mut_ptr()) } >= 0;
            let t1 = std::time::Instant::now();
            if ok {
                let (r, left, right) = surface.corners;
                gl.clear_corners(w, h, r, left, right);
                if let Err(e) = gl.swap_buffers() {
                    eprintln!("{e}");
                }
                unsafe { mpv_render_context_report_swap(self.ctx) };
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
            // the new position only takes effect at GPUI's next commit
            if moved {
                (shared.notify)(Change::Frame);
            }
            return;
        }

        let target = shared.target.load(Ordering::Relaxed);
        // a new frame, or the window was resized (we redraw the current frame)
        if !new_frame && !resized && target == self.last_target {
            return;
        }
        self.last_target = target;
        let (tw, th) = ((target >> 32) as f64, (target & 0xffff_ffff) as f64);

        // Display size of the video (takes the aspect ratio into account)
        if size == 0 {
            self.last_size = 0;
            return; // no video (yet), e.g. audio-only file
        }
        self.last_size = size;
        let (dw, dh) = ((size >> 32) as f64, (size & 0xffff_ffff) as f64);
        // Render size = the video fitted to the display area.
        // GPU: we upscale (that is where shaders are useful), up to 4K.
        // CPU: never larger than the video, and at most 1080p.
        let scale = match self.backend {
            #[cfg(target_os = "linux")]
            Backend::Direct { .. } => unreachable!(),
            #[cfg(target_os = "linux")]
            Backend::Gl(_) => (tw.min(GL_MAX_W) / dw).min(th.min(GL_MAX_H) / dh),
            Backend::Sw { .. } => (tw.min(MAX_W as f64) / dw).min(th.min(MAX_H as f64) / dh).min(1.0),
        };
        let w = ((dw * scale).round() as usize).max(2);
        let h = ((dh * scale).round() as usize).max(2);

        let t0 = std::time::Instant::now();
        let mut bgra = take_buffer(&mut self.spare, w * h * 4);
        let (t1, ok) = match &mut self.backend {
            #[cfg(target_os = "linux")]
            Backend::Direct { .. } => unreachable!(),
            #[cfg(target_os = "linux")]
            Backend::Gl(gl) => {
                let fbo = match gl.framebuffer(w as i32, h as i32) {
                    Ok(f) => f,
                    Err(e) => {
                        eprintln!("OpenGL: {e}");
                        return;
                    }
                };
                let mut target_fbo =
                    MpvOpenglFbo { fbo: fbo as c_int, w: w as c_int, h: h as c_int, internal_format: 0 };
                let mut params = [
                    MpvRenderParam { ty: PARAM_OPENGL_FBO, data: &mut target_fbo as *mut _ as _ },
                    MpvRenderParam { ty: PARAM_INVALID, data: std::ptr::null_mut() },
                ];
                let ok = unsafe { mpv_render_context_render(self.ctx, params.as_mut_ptr()) } >= 0;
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
                    MpvRenderParam { ty: PARAM_SW_FORMAT, data: c"bgr0".as_ptr() as _ },
                    MpvRenderParam { ty: PARAM_SW_STRIDE, data: &mut stride_v as *mut usize as _ },
                    MpvRenderParam { ty: PARAM_SW_POINTER, data: scratch.as_mut_ptr() as _ },
                    MpvRenderParam { ty: PARAM_INVALID, data: std::ptr::null_mut() },
                ];
                let ok = unsafe { mpv_render_context_render(self.ctx, params.as_mut_ptr()) } >= 0;
                let t1 = std::time::Instant::now();
                if ok {
                    // compact copy, without the end-of-row padding
                    let src: &[u8] = unsafe { std::slice::from_raw_parts(scratch.as_ptr() as *const u8, stride * h) };
                    for (dst, row) in bgra.chunks_exact_mut(w * 4).zip(src.chunks_exact(stride)) {
                        dst.copy_from_slice(&row[..w * 4]);
                    }
                }
                (t1, ok)
            }
        };
        if !ok {
            keep_buffer(&mut self.spare, bgra);
            return;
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
        let frame = VideoFrame { width: w as u32, height: h as u32, bgra };
        let missed = shared.latest_frame.lock().unwrap().replace(frame);
        if let Some(missed) = missed {
            keep_buffer(&mut self.spare, missed.bgra);
        }
        (shared.notify)(Change::Frame);
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        // the OpenGL context (`backend`, dropped afterwards) must outlive mpv's
        if !self.ctx.is_null() {
            unsafe { mpv_render_context_free(self.ctx) };
        }
    }
}

pub(super) fn render_loop(handle: Handle, window: Option<ParentWindow>, shared: Arc<Shared>) {
    // The render context (and the OpenGL context) live only on this thread.
    let mut renderer: Option<Renderer> = None;
    loop {
        let want = {
            let mut st = shared.state.lock().unwrap();
            while !st.stop && st.want_ctx == renderer.is_some() && !(st.dirty && renderer.is_some()) {
                st = shared.wake.wait(st).unwrap();
            }
            if st.stop {
                break;
            }
            st.dirty = false;
            if !st.want_ctx {
                // under the same lock: `acquire_render` must not take the context about to be
                // destroyed for a ready one
                st.has_ctx = false;
            }
            st.want_ctx
        };
        match (&mut renderer, want) {
            (Some(r), true) => r.draw(&shared),
            (None, true) => {
                let created = Renderer::create(handle, window, &shared);
                let mut st = shared.state.lock().unwrap();
                match created {
                    Ok(r) => {
                        renderer = Some(r);
                        st.has_ctx = true;
                        // first pass: places the subsurface if the video area is already known
                        st.dirty = true;
                    }
                    Err(e) => {
                        st.want_ctx = false;
                        st.ctx_error = Some(e);
                    }
                }
                drop(st);
                shared.ctx_changed.notify_all();
            }
            (Some(_), false) => {
                renderer = None;
                // End of playback: otherwise the memory freed by mpv, FFmpeg and the driver (demuxer
                // cache, decoded frames…) stays in malloc's free pools.
                #[cfg(target_os = "linux")]
                unsafe {
                    libc::malloc_trim(0)
                };
            }
            (None, false) => {}
        }
    }
    drop(renderer);
    let mut st = shared.state.lock().unwrap();
    st.has_ctx = false;
    st.stopped = true;
    drop(st);
    shared.ctx_changed.notify_all();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_buffer_is_used_again_for_a_frame_of_the_same_size() {
        let mut spare = Vec::new();
        let first = take_buffer(&mut spare, 64);
        let address = first.as_ptr();
        keep_buffer(&mut spare, first);
        let again = take_buffer(&mut spare, 64);
        assert_eq!(again.as_ptr(), address);
        keep_buffer(&mut spare, again);
        assert_eq!(take_buffer(&mut spare, 128).len(), 128);
        assert!(spare.is_empty());
        (0..5).for_each(|_| keep_buffer(&mut spare, vec![0; 8]));
        assert_eq!(spare.len(), SPARE_BUFFERS);
    }
}
