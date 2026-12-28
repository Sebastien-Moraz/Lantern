#![cfg_attr(not(target_os = "linux"), allow(dead_code))] // OpenGL declarations are Linux-only
//! FFI: subset of `mpv/client.h` and `mpv/render.h` (mpv 0.41).

use std::ffi::{CStr, c_char, c_int, c_void};

#[repr(C)]
pub(super) struct MpvHandle {
    pub(super) _p: [u8; 0],
}
#[repr(C)]
pub(super) struct MpvRenderContext {
    pub(super) _p: [u8; 0],
}
#[repr(C)]
pub(super) struct MpvRenderParam {
    pub(super) ty: c_int,
    pub(super) data: *mut c_void,
}

pub(super) const MPV_FORMAT_NONE: c_int = 0;
pub(super) const MPV_FORMAT_STRING: c_int = 1;
pub(super) const MPV_FORMAT_FLAG: c_int = 3;
pub(super) const MPV_FORMAT_INT64: c_int = 4;
pub(super) const MPV_FORMAT_DOUBLE: c_int = 5;
pub(super) const MPV_FORMAT_NODE: c_int = 6;
pub(super) const MPV_FORMAT_NODE_ARRAY: c_int = 7;

pub(super) const PARAM_INVALID: c_int = 0;
pub(super) const PARAM_API_TYPE: c_int = 1;
pub(super) const PARAM_OPENGL_INIT_PARAMS: c_int = 2;
pub(super) const PARAM_OPENGL_FBO: c_int = 3;
pub(super) const PARAM_FLIP_Y: c_int = 4;
pub(super) const PARAM_SW_SIZE: c_int = 17;
pub(super) const PARAM_SW_FORMAT: c_int = 18;
pub(super) const PARAM_SW_STRIDE: c_int = 19;
pub(super) const PARAM_SW_POINTER: c_int = 20;
pub(super) const UPDATE_FRAME: u64 = 1;

/// `union` of `mpv_node`: only what a list of strings needs.
#[repr(C)]
pub(super) union MpvNodeValue {
    pub(super) string: *const c_char,
    pub(super) list: *mut MpvNodeList,
    /// (the size of the union, on every platform)
    pub(super) int64: i64,
}
#[repr(C)]
pub(super) struct MpvNode {
    pub(super) u: MpvNodeValue,
    pub(super) format: c_int,
}
#[repr(C)]
pub(super) struct MpvNodeList {
    pub(super) num: c_int,
    pub(super) values: *mut MpvNode,
    pub(super) keys: *mut *mut c_char,
}

#[repr(C)]
pub(super) struct MpvEvent {
    pub(super) event_id: c_int,
    pub(super) error: c_int,
    pub(super) reply_userdata: u64,
    pub(super) data: *mut c_void,
}
#[repr(C)]
pub(super) struct MpvEventProperty {
    pub(super) name: *const c_char,
    pub(super) format: c_int,
    pub(super) data: *mut c_void,
}
/// `mpv_event_end_file` (beginning of the struct).
#[repr(C)]
pub(super) struct MpvEventEndFile {
    pub(super) reason: c_int,
    pub(super) error: c_int,
}
pub(super) const END_FILE_EOF: c_int = 0;
pub(super) const END_FILE_ERROR: c_int = 4;
pub(super) const EVENT_SHUTDOWN: c_int = 1;
pub(super) const EVENT_COMMAND_REPLY: c_int = 5;
pub(super) const EVENT_END_FILE: c_int = 7;
pub(super) const EVENT_FILE_LOADED: c_int = 8;
pub(super) const EVENT_PLAYBACK_RESTART: c_int = 21;
pub(super) const EVENT_PROPERTY_CHANGE: c_int = 22;

#[link(name = "mpv")]
unsafe extern "C" {
    pub(super) fn mpv_observe_property(ctx: *mut MpvHandle, userdata: u64, name: *const c_char, format: c_int)
    -> c_int;
    pub(super) fn mpv_wait_event(ctx: *mut MpvHandle, timeout: f64) -> *mut MpvEvent;
    pub(super) fn mpv_wakeup(ctx: *mut MpvHandle);
    pub(super) fn mpv_create() -> *mut MpvHandle;
    pub(super) fn mpv_initialize(ctx: *mut MpvHandle) -> c_int;
    pub(super) fn mpv_terminate_destroy(ctx: *mut MpvHandle);
    pub(super) fn mpv_error_string(error: c_int) -> *const c_char;
    pub(super) fn mpv_set_option_string(ctx: *mut MpvHandle, name: *const c_char, data: *const c_char) -> c_int;
    pub(super) fn mpv_command_async(ctx: *mut MpvHandle, reply_userdata: u64, args: *mut *const c_char) -> c_int;
    pub(super) fn mpv_command(ctx: *mut MpvHandle, args: *mut *const c_char) -> c_int;
    pub(super) fn mpv_get_property(ctx: *mut MpvHandle, name: *const c_char, format: c_int, data: *mut c_void)
    -> c_int;
    pub(super) fn mpv_set_property(ctx: *mut MpvHandle, name: *const c_char, format: c_int, data: *mut c_void)
    -> c_int;
    pub(super) fn mpv_set_property_string(ctx: *mut MpvHandle, name: *const c_char, data: *const c_char) -> c_int;
    pub(super) fn mpv_get_property_string(ctx: *mut MpvHandle, name: *const c_char) -> *mut c_char;
    pub(super) fn mpv_free(data: *mut c_void);

    pub(super) fn mpv_render_context_create(
        res: *mut *mut MpvRenderContext,
        mpv: *mut MpvHandle,
        params: *mut MpvRenderParam,
    ) -> c_int;
    pub(super) fn mpv_render_context_set_update_callback(
        ctx: *mut MpvRenderContext,
        callback: Option<unsafe extern "C" fn(*mut c_void)>,
        callback_ctx: *mut c_void,
    );
    pub(super) fn mpv_render_context_update(ctx: *mut MpvRenderContext) -> u64;
    pub(super) fn mpv_render_context_render(ctx: *mut MpvRenderContext, params: *mut MpvRenderParam) -> c_int;
    pub(super) fn mpv_render_context_report_swap(ctx: *mut MpvRenderContext);
    pub(super) fn mpv_render_context_free(ctx: *mut MpvRenderContext);
}

pub(super) fn err_str(code: c_int) -> String {
    unsafe { CStr::from_ptr(mpv_error_string(code)) }.to_string_lossy().into_owned()
}

pub(super) fn check(code: c_int, what: &str) -> Result<(), String> {
    if code < 0 { Err(format!("{what}: {}", err_str(code))) } else { Ok(()) }
}

/// Raw pointer to the mpv handle. mpv's client API is thread-safe.
#[derive(Clone, Copy)]
pub(super) struct Handle(pub(super) *mut MpvHandle);
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

#[repr(C)]
pub(super) struct MpvOpenglInitParams {
    pub(super) get_proc_address: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    pub(super) get_proc_address_ctx: *mut c_void,
}

#[repr(C)]
pub(super) struct MpvOpenglFbo {
    pub(super) fbo: c_int,
    pub(super) w: c_int,
    pub(super) h: c_int,
    pub(super) internal_format: c_int,
}

// (Windows: FFmpeg is linked statically inside libmpv, there is no separate library)
#[cfg(target_os = "linux")]
type AvLogSetLevel = unsafe extern "C" fn(c_int);

/// Looked up at runtime: linking libavutil would pin the binary to the build machine's FFmpeg
/// SONAME. libmpv has already loaded the host's copy into the process.
#[cfg(target_os = "linux")]
fn av_log_set_level_symbol() -> Option<AvLogSetLevel> {
    static SYMBOL: std::sync::OnceLock<Option<AvLogSetLevel>> = std::sync::OnceLock::new();
    *SYMBOL.get_or_init(|| {
        let ptr = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"av_log_set_level".as_ptr()) };
        // SAFETY: a non-null result is FFmpeg's `void av_log_set_level(int)`.
        (!ptr.is_null()).then(|| unsafe { std::mem::transmute::<*mut c_void, AvLogSetLevel>(ptr) })
    })
}

/// FFmpeg's log level (library shared with mpv). Does nothing if the symbol is not found.
#[cfg(target_os = "linux")]
pub(super) unsafe fn av_log_set_level(level: c_int) {
    if let Some(set_level) = av_log_set_level_symbol() {
        unsafe { set_level(level) };
    }
}
/// AV_LOG_QUIET
#[cfg(target_os = "linux")]
pub(super) const AV_LOG_QUIET: c_int = -8;

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn av_log_set_level_is_found_through_libmpv() {
        // Calls into libmpv so that the linker keeps it in the test binary.
        assert!(!err_str(0).is_empty());
        assert!(av_log_set_level_symbol().is_some());
        unsafe { av_log_set_level(AV_LOG_QUIET) };
    }
}
