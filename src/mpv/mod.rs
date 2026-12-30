//! libmpv integration.
//!
//! GPUI draws with Vulkan (through wgpu), whereas mpv's GPU rendering API is
//! OpenGL. Three ways to display the video, from best to worst:
//! 1. **direct**: mpv draws with OpenGL into a Wayland subsurface placed below
//!    the GPUI window (see `subsurface`) — no copy, GPUI is not redrawn;
//! 2. **OpenGL + readback**: mpv draws into an offscreen FBO, read back into RAM and then
//!    handed to GPUI as an image;
//! 3. **software**: mpv draws on the CPU into a buffer, handed to GPUI.
//!
//! `PLAYER_RENDER=readback` or `PLAYER_RENDER=sw` forces mode 2 or 3.
//!
//! Threads:
//! - mpv has its own threads (decoding, audio…);
//! - `mpv-render` (`render`) draws each frame (modes 2 and 3: stores it in
//!   `latest_frame`, which the UI picks up with `take_frame()`). Its render context
//!   only exists during playback (`acquire_render` / `release_render`);
//! - `mpv-events` (`events`) keeps the player state up to date (`state()`).
//!
//! Modules: `ffi` (C declarations), `gl` (EGL/OpenGL contexts), `subsurface`
//! (Wayland subsurface).

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

mod events;
mod ffi;
#[cfg(target_os = "linux")]
mod gl;
#[cfg(test)]
pub(crate) mod headless;
mod render;
#[cfg(target_os = "linux")]
pub mod subsurface;
#[cfg(windows)]
pub mod video_window;

pub use events::{Change, PlayerState};
use events::{OBSERVED, event_loop};
use ffi::*;
use render::render_loop;

use crate::i18n::tr;
use crate::jellyfin::{Chapter, TICKS_PER_SEC};
use crate::prefs::{Hdr, ToneMapping};

#[cfg(target_os = "linux")]
use subsurface::VideoSurface;
#[cfg(target_os = "linux")]
pub use subsurface::{Placement, WaylandWindow as ParentWindow};
#[cfg(windows)]
use video_window::VideoWindow;
#[cfg(windows)]
pub use video_window::{ParentWindow, Placement};

/// Allowed hardware decoders, in order of preference (NVIDIA, then AMD/Intel).
/// vulkan / vulkan-copy are deliberately excluded (corrupted picture on NVIDIA).
#[cfg(target_os = "linux")]
const HWDEC_COPY: &str = "nvdec-copy,vaapi-copy";
/// Windows: Direct3D 11 decoding (any GPU), then NVIDIA's own decoder.
#[cfg(windows)]
const HWDEC_COPY: &str = "d3d11va-copy,nvdec-copy";
/// With OpenGL rendering: zero-copy decoding, the frame stays on the GPU.
#[cfg(target_os = "linux")]
const HWDEC_GL: &str = "nvdec,vaapi,nvdec-copy,vaapi-copy";

/// Read-ahead cache, in seconds: enough to ride out a network hiccup. More would only
/// hold memory (a 4K file takes 8 to 10 MB per second).
const CACHE_AHEAD_SECS: u32 = 60;
/// Back cache (video already watched, to seek backwards without re-reading), in seconds.
const CACHE_BACK_SECS: f64 = 20.;
/// Upper limits of both caches, whatever the bitrate of the file.
const CACHE_AHEAD_MAX: &str = "384MiB";
const CACHE_BACK_MAX_MIB: f64 = 128.;

/// Identifier of the seeks made while the seek bar is dragged.
const SCRUB_SEEK: u64 = 1 << 32;
/// A seek not seen to finish after this long no longer holds the next one.
const SCRUB_TIMEOUT: Duration = Duration::from_secs(2);

/// Seeks made while the seek bar is dragged: one at a time, then the last position asked for
/// meanwhile. (in percent)
#[derive(Default)]
struct Scrub {
    /// Seek mpv has not finished yet.
    running: Option<Instant>,
    next: Option<f64>,
}

impl Scrub {
    /// The bar is at `pct`: returned if mpv must go there now.
    fn ask(&mut self, pct: f64, now: Instant) -> Option<f64> {
        if self.running.is_some_and(|at| now.saturating_duration_since(at) < SCRUB_TIMEOUT) {
            self.next = Some(pct);
            return None;
        }
        *self = Self { running: Some(now), next: None };
        Some(pct)
    }

    /// A seek is finished: where to go next, if the bar has moved since.
    fn finished(&mut self, now: Instant) -> Option<f64> {
        let next = self.next.take();
        self.running = next.map(|_| now);
        next
    }
}

/// Seeks in the background. `fast`: to the nearest keyframe.
fn scrub_seek(handle: Handle, pct: f64, fast: bool) -> Result<(), String> {
    let mode = if fast { "absolute-percent+keyframes" } else { "absolute-percent+exact" };
    command_async(handle, SCRUB_SEEK, &["seek", &format!("{:.3}", pct.clamp(0., 100.)), mode])
}

fn command_async(handle: Handle, id: u64, args: &[&str]) -> Result<(), String> {
    let owned = args.iter().map(|a| c_string(a)).collect::<Result<Vec<_>, _>>()?;
    let mut ptrs: Vec<*const c_char> = owned.iter().map(|c| c.as_ptr()).collect();
    ptrs.push(std::ptr::null());
    check(unsafe { mpv_command_async(handle.0, id, ptrs.as_mut_ptr()) }, args[0])
}

/// Sets a list of strings at once, whatever characters they hold.
fn set_string_list(handle: Handle, name: &str, values: &[String]) -> Result<(), String> {
    let c_name = c_string(name)?;
    let owned = values.iter().map(|v| c_string(v)).collect::<Result<Vec<_>, _>>()?;
    let mut nodes: Vec<MpvNode> =
        owned.iter().map(|v| MpvNode { u: MpvNodeValue { string: v.as_ptr() }, format: MPV_FORMAT_STRING }).collect();
    let mut list = MpvNodeList { num: nodes.len() as c_int, values: nodes.as_mut_ptr(), keys: std::ptr::null_mut() };
    let mut node = MpvNode { u: MpvNodeValue { list: &mut list }, format: MPV_FORMAT_NODE_ARRAY };
    let r = unsafe { mpv_set_property(handle.0, c_name.as_ptr(), MPV_FORMAT_NODE, &mut node as *mut _ as _) };
    check(r, name)
}

/// Gives mpv the HDR → SDR settings through `set`. Never fails: what this mpv does not
/// know is logged and left as it is. `gpu_next`: see `ToneMapping::mpv_curves`.
fn apply_hdr(hdr: Hdr, gpu_next: bool, mut set: impl FnMut(&str, &str) -> Result<(), String>) {
    let off = hdr.tone_mapping == ToneMapping::Off;
    let mut refused = None;
    let applied = hdr.tone_mapping.mpv_curves(gpu_next).iter().any(|curve| match set("tone-mapping", curve) {
        Ok(()) => true,
        Err(e) => {
            refused = Some(e);
            false
        }
    });
    if !applied && let Some(e) = refused {
        eprintln!("mpv: option ignored — {e}");
    }
    let peak = if off { "auto" } else { hdr.target_peak.mpv_value() };
    let compute = match (off, hdr.compute_peak) {
        (true, _) => "auto",
        (false, true) => "yes",
        (false, false) => "no",
    };
    for (name, value) in [("target-peak", peak), ("hdr-compute-peak", compute)] {
        if let Err(e) = set(name, value) {
            eprintln!("mpv: option ignored — {e}");
        }
    }
}

/// Render thread measurements (for the statistics panel).
#[derive(Default, Clone, Copy)]
pub struct RenderStats {
    /// Total number of frames rendered.
    pub frames: u64,
    pub width: u32,
    pub height: u32,
    /// Duration of the last mpv render call, in ms: conversion + scaling,
    /// plus the wait for the frame's display time (mpv paces the video).
    pub render_ms: f32,
    /// Duration of the copy to the BGRA buffer (or of the presentation in direct mode), in ms.
    pub copy_ms: f32,
}

/// A video frame ready to display: BGRA pixels, alpha at 255.
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

#[derive(Default)]
struct RenderState {
    dirty: bool,
    stop: bool,
    /// The render thread has released everything and exited.
    stopped: bool,
    /// The render context is requested (playback) or not (idle: it is destroyed).
    want_ctx: bool,
    /// The render thread has a context ready.
    has_ctx: bool,
    /// Last creation failure.
    ctx_error: Option<String>,
}

struct Shared {
    state: Mutex<RenderState>,
    /// Size of the display area in physical pixels (w << 32 | h).
    target: AtomicU64,
    /// Rectangle of the video within the window (direct mode).
    placement: Mutex<Placement>,
    /// Direct mode active (Wayland subsurface): no image to hand to GPUI.
    direct: AtomicBool,
    /// Windows, direct mode: the child window mpv draws into.
    #[cfg(windows)]
    video_window: Option<VideoWindow>,
    /// Keep the last frame on screen while no video is loaded
    /// (stream reload, e.g. quality change) rather than a black screen.
    freeze: AtomicBool,
    wake: Condvar,
    /// Signals the creation / destruction of the render context (`acquire_render`).
    ctx_changed: Condvar,
    latest_frame: Mutex<Option<VideoFrame>>,
    /// Display size of the video (w << 32 | h), 0 without one: the render thread must not
    /// ask mpv for it, the event thread keeps it up to date.
    video_size: AtomicU64,
    stats: Mutex<RenderStats>,
    /// Description of the rendering backend ("GPU OpenGL (…)" or "CPU (logiciel)").
    backend: Mutex<String>,
    /// Player state (updated by the event thread).
    player: Mutex<PlayerState>,
    /// The playback is shared with a SyncPlay group: the desktop's seeks are not done but
    /// kept here, for the interface to ask the group.
    grouped: AtomicBool,
    asked_seek: Mutex<Option<f64>>,
    /// Seeks of the seek bar being dragged. Held while they are given to mpv, which must get
    /// the one of the release last.
    scrub: Mutex<Scrub>,
    /// Shader chain mpv has: loading it again would compile it again for nothing.
    shaders: Mutex<Vec<String>>,
    /// HDR → SDR settings mpv has.
    hdr: Mutex<Hdr>,
    /// `limit_back_cache` is running.
    limiting_cache: AtomicBool,
    /// Stops the event thread.
    events_stop: AtomicBool,
    /// Notifies the UI (from the render / event threads).
    notify: Box<dyn Fn(Change) + Send + Sync>,
}

impl Shared {
    fn set_video_size(&self, w: i64, h: i64) {
        let v = if w > 0 && h > 0 { ((w as u64) << 32) | (h as u64 & 0xffff_ffff) } else { 0 };
        if self.video_size.swap(v, Ordering::Relaxed) != v && v != 0 {
            // (a frame may have been left aside meanwhile)
            self.state.lock().unwrap().dirty = true;
            self.wake.notify_one();
        }
    }
}

pub struct Mpv {
    handle: Handle,
    shared: Arc<Shared>,
    render_thread: Option<JoinHandle<()>>,
    event_thread: Option<JoinHandle<()>>,
}

impl Mpv {
    /// `notify` is called from a background thread:
    /// - `Change::Frame` on each new frame (in direct mode: only when the
    ///   subsurface has moved, so that GPUI commits its position);
    /// - `Change::State` / `Change::Seeked` when the player state changes.
    ///
    /// `window`: window of the interface, under which the video is displayed in direct
    /// mode (Wayland subsurface, or child window on Windows). To be called on its thread.
    pub fn new(
        notify: impl Fn(Change) + Send + Sync + 'static,
        window: Option<ParentWindow>,
        hdr: Hdr,
    ) -> Result<Self, String> {
        let raw = unsafe { mpv_create() };
        if raw.is_null() {
            return Err(tr("mpv_create a échoué", "mpv_create failed").into());
        }
        let handle = Handle(raw);
        let opt = |k: &str, v: &str| {
            let (name, v) = (c_string(k)?, c_string(v)?);
            check(unsafe { mpv_set_option_string(raw, name.as_ptr(), v.as_ptr()) }, k)
        };
        // Essential options: without one of them, no player.
        for (k, v) in [
            // the video goes through the render API, not through an mpv window
            ("vo", "libmpv"),
            // the server's certificate is checked (off by default with some versions of mpv):
            // the stream URLs contain the Jellyfin token
            ("tls-verify", "yes"),
        ] {
            if let Err(e) = opt(k, v) {
                unsafe { mpv_terminate_destroy(raw) };
                return Err(e);
            }
        }
        // Convenience options: a failure (option missing depending on the version) is not fatal.
        for (k, v) in [
            // Hardware decoding, frames copied back to RAM (adjusted later if GPU rendering
            // is available). Definitely not "auto-copy": it picks vulkan-copy, which
            // corrupts the picture (macroblocks) with the NVIDIA driver.
            ("hwdec", HWDEC_COPY),
            ("sws-fast", "yes"), // faster software scaling
            ("idle", "yes"),     // the player stays alive with no file loaded
            // end of file: back to the catalogue (resuming is handled by Jellyfin)
            ("keep-open", "no"),
            ("save-position-on-quit", "no"),
            ("resume-playback", "no"),
            ("slang", "fr,fre,fra,en,eng"),
            ("alang", "fr,fre,fra,en,eng,ja,jpn"),
            ("input-default-bindings", "no"),
            // Lua scripts built into mpv, useless here (YouTube, console, on-screen
            // statistics…): 6 fewer threads and a few MB less, and no yt-dlp launched when
            // a stream fails.
            ("ytdl", "no"),
            ("load-scripts", "no"),
            ("load-stats-overlay", "no"),
            ("load-console", "no"),
            ("load-auto-profiles", "no"),
            ("load-select", "no"),
            ("load-context-menu", "no"),
            ("load-commands", "no"),
            ("load-positioning", "no"),
            // Cache: up to one minute ahead. Backwards, mpv can only limit in
            // bytes: `limit_back_cache` converts 20 s into bytes based on the file's bitrate.
            // cache always on (by default, only for network streams: a file
            // on a mounted network share would not benefit from it, nor from the back cache)
            ("cache", "yes"),
            // mpv's default read buffer (128 KiB) throttles high-bitrate WAN streams over HTTPS
            ("stream-buffer-size", "4MiB"),
            ("cache-secs", &CACHE_AHEAD_SECS.to_string()),
            ("demuxer-readahead-secs", &CACHE_AHEAD_SECS.to_string()),
            ("demuxer-max-bytes", CACHE_AHEAD_MAX),
            ("demuxer-max-back-bytes", "16MiB"),
            // otherwise the back cache takes over the free space of the forward cache and ignores its limit
            ("demuxer-donate-buffer", "no"),
            // Quality scaling with GPU rendering (equivalent of profile=gpu-hq)
            // software rendering (GPU driver unavailable): lightweight settings
            ("profile", if crate::system::degraded().is_some() { "fast" } else { "high-quality" }),
            // dithering matched to the output depth (8 bits: avoids banding)
            ("dither-depth", "auto"),
            ("terminal", "no"),
            ("osd-level", "0"),
        ] {
            if let Err(e) = opt(k, v) {
                eprintln!("mpv: option ignored — {e}");
            }
        }
        // Windows, direct mode: mpv draws by itself (Direct3D 11) into a child window placed
        // under the interface, instead of handing us frames. PLAYER_RENDER=sw: software.
        #[cfg(windows)]
        let video_window = match window {
            Some(parent) if std::env::var("PLAYER_RENDER").as_deref() != Ok("sw") => {
                VideoWindow::create(parent).map_err(|e| eprintln!("Direct display unavailable ({e})")).ok()
            }
            _ => None,
        };
        #[cfg(windows)]
        if let Some(video) = &video_window {
            for (k, v) in [
                ("vo", "gpu-next"),
                ("gpu-api", "d3d11"),
                ("wid", video.id().to_string().as_str()),
                // zero-copy hardware decoding: the decoded frame stays on the GPU
                ("hwdec", "d3d11va,nvdec,d3d11va-copy"),
                // no window without a video, and no input: GPUI handles keyboard and mouse
                ("force-window", "no"),
                ("input-vo-keyboard", "no"),
                ("input-cursor", "no"),
                ("cursor-autohide", "no"),
            ] {
                if let Err(e) = opt(k, v) {
                    eprintln!("mpv: option ignored — {e}");
                }
            }
        }
        #[cfg(windows)]
        let gpu_next = video_window.is_some();
        #[cfg(not(windows))]
        let gpu_next = false;
        // (after the profile, which sets some of them)
        apply_hdr(hdr, gpu_next, opt);
        #[cfg(windows)]
        {
            // media keys and the system's media overlay (title, play/pause, seek)
            if let Err(e) = opt("media-controls", "yes") {
                eprintln!("mpv: option ignored — {e}");
            }
            // laptop with two graphics cards: render and decode on the powerful one
            if let Some(adapter) = crate::system::high_performance_adapter() {
                let _ = opt("d3d11-adapter", &adapter);
            }
        }
        // PLAYER_MPV_OPTS="key=value,key=value": extra mpv options (diagnostics)
        if let Ok(extra) = std::env::var("PLAYER_MPV_OPTS") {
            for kv in extra.split(',') {
                if let Some((k, v)) = kv.split_once('=') {
                    let _ = opt(k, v);
                }
            }
        }
        // PLAYER_MPV_LOG=1: prints mpv's warnings/errors to the terminal
        if std::env::var_os("PLAYER_MPV_LOG").is_some() {
            let _ = opt("terminal", "yes");
            let _ = opt("msg-level", "all=warn");
        }
        if let Err(e) = check(unsafe { mpv_initialize(raw) }, "mpv_initialize") {
            unsafe { mpv_terminate_destroy(raw) };
            return Err(e);
        }
        // As a precaution, FFmpeg writes nothing to the terminal: its messages contain
        // the stream URLs, hence the Jellyfin token.
        #[cfg(target_os = "linux")]
        unsafe {
            av_log_set_level(AV_LOG_QUIET)
        };

        let shared = Arc::new(Shared {
            state: Mutex::new(RenderState::default()),
            target: AtomicU64::new((1280 << 32) | 720),
            placement: Mutex::new(Placement::default()),
            #[cfg(target_os = "linux")]
            direct: AtomicBool::new(false),
            #[cfg(windows)]
            direct: AtomicBool::new(video_window.is_some()),
            freeze: AtomicBool::new(false),
            wake: Condvar::new(),
            ctx_changed: Condvar::new(),
            latest_frame: Mutex::new(None),
            video_size: AtomicU64::new(0),
            stats: Mutex::new(RenderStats::default()),
            #[cfg(target_os = "linux")]
            backend: Mutex::new(String::new()),
            #[cfg(windows)]
            backend: Mutex::new(if video_window.is_some() {
                "GPU Direct3D 11 direct, zero-copy".into()
            } else {
                String::new()
            }),
            #[cfg(windows)]
            video_window,
            player: Mutex::new(PlayerState::default()),
            grouped: AtomicBool::new(false),
            asked_seek: Mutex::new(None),
            scrub: Default::default(),
            shaders: Default::default(),
            hdr: Mutex::new(hdr),
            limiting_cache: AtomicBool::new(false),
            events_stop: AtomicBool::new(false),
            notify: Box::new(notify),
        });

        let thread_shared = shared.clone();
        let render_thread = std::thread::Builder::new()
            .name("mpv-render".into())
            .spawn(move || render_loop(handle, window, thread_shared))
            .map_err(|e| e.to_string())?;

        for (i, (name, format)) in OBSERVED.iter().enumerate() {
            let name = CString::new(*name).unwrap();
            unsafe { mpv_observe_property(raw, i as u64, name.as_ptr(), *format) };
        }
        let event_shared = shared.clone();
        let event_thread = std::thread::Builder::new()
            .name("mpv-events".into())
            .spawn(move || event_loop(handle, event_shared))
            .map_err(|e| e.to_string())?;

        Ok(Self { handle, shared, render_thread: Some(render_thread), event_thread: Some(event_thread) })
    }

    /// Requests the render context without waiting (it is created while the stream is being prepared).
    pub fn prepare_render(&self) {
        let mut st = self.shared.state.lock().unwrap();
        if !st.want_ctx {
            st.want_ctx = true;
            st.ctx_error = None;
            self.shared.wake.notify_one();
        }
    }

    /// Creates the render context if it does not exist and waits until it is ready. Must be called
    /// before any `loadfile`: without a context, mpv would open the file without video.
    pub fn acquire_render(&self) -> Result<(), String> {
        let mut st = self.shared.state.lock().unwrap();
        if !st.want_ctx {
            st.want_ctx = true;
            st.ctx_error = None;
            self.shared.wake.notify_one();
        }
        while !st.has_ctx && st.ctx_error.is_none() && !st.stop {
            st = self.shared.ctx_changed.wait(st).unwrap();
        }
        match st.ctx_error.take() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// Destroys the render context (OpenGL, CUDA interop, subsurface): to be called when
    /// the player has been idle for a while. No effect during playback.
    pub fn release_render(&self) {
        if !self.state().idle {
            return;
        }
        let mut st = self.shared.state.lock().unwrap();
        if st.want_ctx {
            st.want_ctx = false;
            self.shared.wake.notify_one();
        }
    }

    pub fn command(&self, args: &[&str]) -> Result<(), String> {
        let owned = args.iter().map(|a| c_string(a)).collect::<Result<Vec<_>, _>>()?;
        let mut ptrs: Vec<*const c_char> = owned.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        check(unsafe { mpv_command(self.handle.0, ptrs.as_mut_ptr()) }, args[0])
    }

    /// Command run in the background by mpv: the function returns immediately.
    /// For commands that can take a long time (`sub-add` of a remote file…).
    pub fn command_async(&self, args: &[&str]) -> Result<(), String> {
        command_async(self.handle, 0, args)
    }

    pub fn load(&self, path_or_url: &str) -> Result<(), String> {
        self.acquire_render()?;
        self.command(&["loadfile", path_or_url, "replace"])?;
        self.set_flag("pause", false);
        Ok(())
    }
    /// `loadfile` with per-file options (`key=value,key=value`).
    pub fn load_with(&self, path_or_url: &str, options: &str) -> Result<(), String> {
        self.acquire_render()?;
        // stream reload: the picture stays frozen until the new one has a size
        let size = &self.shared.video_size;
        let previous = if self.shared.freeze.load(Ordering::Relaxed) { size.swap(0, Ordering::Relaxed) } else { 0 };
        let r = self.command(&["loadfile", path_or_url, "replace", "-1", options]);
        if r.is_err() && previous != 0 {
            size.store(previous, Ordering::Relaxed);
        }
        r
    }
    pub fn seek_relative(&self, secs: f64) {
        let _ = self.command_async(&["seek", &secs.to_string(), "relative"]);
    }
    /// `fast`: jumps to the nearest keyframe (for dragging on the seek bar), one seek at a
    /// time. Otherwise goes to the exact place, and forgets the seeks of the drag.
    pub fn seek_percent(&self, pct: f64, fast: bool) {
        let mut scrub = self.shared.scrub.lock().unwrap();
        let now = Instant::now();
        let target = if fast {
            scrub.ask(pct, now)
        } else {
            *scrub = Scrub { running: Some(now), next: None };
            Some(pct)
        };
        if let Some(pct) = target
            && scrub_seek(self.handle, pct, fast).is_err()
        {
            *scrub = Scrub::default();
        }
    }
    pub fn set_string(&self, name: &str, v: &str) {
        if let Err(e) = self.try_set_string(name, v) {
            eprintln!("mpv: {e}");
        }
    }
    fn try_set_string(&self, name: &str, v: &str) -> Result<(), String> {
        let (c_name, v) = (c_string(name)?, c_string(v)?);
        check(unsafe { mpv_set_property_string(self.handle.0, c_name.as_ptr(), v.as_ptr()) }, name)
    }
    /// Replaces the audio filter chain (`af`, empty for none). `false` if mpv refuses
    /// it (a filter missing from this build): the previous chain stays in place.
    pub fn set_audio_filters(&self, af: &str) -> bool {
        self.try_set_string("af", af).is_ok()
    }
    pub fn get_i64(&self, name: &str) -> Option<i64> {
        let name = CString::new(name).unwrap();
        let mut v = 0i64;
        let r = unsafe { mpv_get_property(self.handle.0, name.as_ptr(), MPV_FORMAT_INT64, &mut v as *mut _ as _) };
        (r >= 0).then_some(v)
    }

    /// List of the audio / subtitle tracks of the current file (a single mpv call:
    /// the list is read as JSON, instead of 7 properties per track).
    pub fn tracks(&self) -> Vec<Track> {
        #[derive(serde::Deserialize)]
        struct Raw {
            #[serde(rename = "type")]
            kind: String,
            id: i64,
            title: Option<String>,
            lang: Option<String>,
            #[serde(default)]
            selected: bool,
            #[serde(rename = "external-filename")]
            external: Option<String>,
        }
        let Some(json) = self.get_string("track-list") else { return Vec::new() };
        let raw: Vec<Raw> = serde_json::from_str(&json).unwrap_or_default();
        raw.into_iter()
            .filter_map(|t| {
                let kind = match t.kind.as_str() {
                    "audio" => TrackKind::Audio,
                    "sub" => TrackKind::Sub,
                    _ => return None,
                };
                let label = match (t.title, t.lang) {
                    (Some(title), Some(l)) => format!("{title} ({l})"),
                    (Some(title), None) => title,
                    (None, Some(l)) => l,
                    (None, None) => trf!("Piste {}", "Track {}", t.id),
                };
                Some(Track { kind, id: t.id, label, selected: t.selected, external: t.external })
            })
            .collect()
    }

    /// The current file has a picture (the cover of an audio file does not count).
    pub fn has_video(&self) -> bool {
        self.get_string("track-list").is_some_and(|json| has_video_track(&json))
    }

    /// Chapters of the current file, in order.
    pub fn chapters(&self) -> Vec<Chapter> {
        self.get_string("chapter-list").map(|json| parse_chapters(&json)).unwrap_or_default()
    }

    /// Size (physical pixels) of the area where the video is displayed.
    /// Rendering is done at this size (capped), then redrawn if it changes.
    fn set_target_size(&self, w: u32, h: u32) {
        let v = ((w.max(2) as u64) << 32) | h.max(2) as u64;
        if self.shared.target.swap(v, Ordering::Relaxed) != v {
            self.shared.state.lock().unwrap().dirty = true;
            self.shared.wake.notify_one();
        }
    }
    /// Adjusts the back cache to `CACHE_BACK_SECS` of video, based on the file's bitrate
    /// (mpv only limits it in bytes). To be called regularly: the bitrate is an estimate.
    /// Waits for mpv several times: call it in the background.
    pub fn limit_back_cache(&self) {
        if self.shared.limiting_cache.swap(true, Ordering::Relaxed) {
            return; // mpv is slow to answer: the previous call is still waiting
        }
        self.update_back_cache();
        self.shared.limiting_cache.store(false, Ordering::Relaxed);
    }

    fn update_back_cache(&self) {
        // average bitrate of the file if known, otherwise the measured bitrate
        // (an HLS stream has no useful size: that of its playlist, a few kB)
        let size = self.get_i64("file-size").unwrap_or(0) as f64;
        let duration = self.get_f64("duration").unwrap_or(0.);
        let bits_per_s = if size > 10_000_000. && duration > 1. {
            size * 8. / duration
        } else {
            self.get_f64("video-bitrate").unwrap_or(0.) + self.get_f64("audio-bitrate").unwrap_or(0.)
        };
        if bits_per_s <= 0. {
            return;
        }
        // +25% margin: the bitrate varies from one scene to the next
        let bytes =
            (bits_per_s / 8. * CACHE_BACK_SECS * 1.25).clamp(1. * 1048576., CACHE_BACK_MAX_MIB * 1048576.) as i64;
        let cur = self.get_i64("demuxer-max-back-bytes").unwrap_or(0);
        if (bytes - cur).abs() > cur / 10 {
            self.set_string("demuxer-max-back-bytes", &bytes.to_string());
        }
    }

    /// Position and size (logical pixels) of the video area within the window.
    pub fn set_video_rect(&self, p: Placement) {
        self.set_target_size((p.w * p.scale).round() as u32, (p.h * p.scale).round() as u32);
        let mut cur = self.shared.placement.lock().unwrap();
        if *cur != p {
            *cur = p;
            drop(cur);
            // (called while GPUI paints, hence on the window's thread)
            #[cfg(windows)]
            if let Some(video) = &self.shared.video_window {
                video.place(p);
            }
            self.shared.state.lock().unwrap().dirty = true;
            self.shared.wake.notify_one();
        }
    }
    /// The video is displayed by the compositor (subsurface), not by GPUI.
    pub fn is_direct(&self) -> bool {
        self.shared.direct.load(Ordering::Relaxed)
    }
    /// During a stream reload: keep the last displayed frame (direct mode)
    /// until the first frame of the new stream.
    pub fn set_freeze(&self, freeze: bool) {
        self.shared.freeze.store(freeze, Ordering::Relaxed);
    }
    /// The playback follows a SyncPlay group (or no longer does).
    pub fn follow_group(&self, on: bool) {
        self.shared.grouped.store(on, Ordering::Relaxed);
        *self.shared.asked_seek.lock().unwrap() = None;
    }
    /// Seek asked by the desktop (MPRIS), in seconds: in a group, left to the interface.
    #[cfg(target_os = "linux")]
    pub fn seek_from_desktop(&self, secs: f64) {
        if self.shared.grouped.load(Ordering::Relaxed) {
            *self.shared.asked_seek.lock().unwrap() = Some(secs);
        } else {
            let _ = self.command(&["seek", &format!("{:.3}", secs.max(0.)), "absolute"]);
        }
    }
    /// Speed asked by the desktop (MPRIS): in a group, everyone has the same.
    #[cfg(target_os = "linux")]
    pub fn speed_from_desktop(&self, speed: f64) {
        if !self.shared.grouped.load(Ordering::Relaxed) {
            self.set_f64("speed", speed);
        }
    }
    /// The seek the desktop asked for since the last call.
    pub fn take_asked_seek(&self) -> Option<f64> {
        self.shared.asked_seek.lock().unwrap().take()
    }
    pub fn toggle_pause(&self) {
        let paused = self.get_flag("pause").unwrap_or(false);
        self.set_flag("pause", !paused);
    }

    pub fn get_f64(&self, name: &str) -> Option<f64> {
        let name = CString::new(name).unwrap();
        let mut v = 0f64;
        let r = unsafe { mpv_get_property(self.handle.0, name.as_ptr(), MPV_FORMAT_DOUBLE, &mut v as *mut _ as _) };
        (r >= 0).then_some(v)
    }
    pub fn set_f64(&self, name: &str, mut v: f64) {
        let name = CString::new(name).unwrap();
        unsafe { mpv_set_property(self.handle.0, name.as_ptr(), MPV_FORMAT_DOUBLE, &mut v as *mut _ as _) };
    }
    pub fn get_flag(&self, name: &str) -> Option<bool> {
        let name = CString::new(name).unwrap();
        let mut v: c_int = 0;
        let r = unsafe { mpv_get_property(self.handle.0, name.as_ptr(), MPV_FORMAT_FLAG, &mut v as *mut _ as _) };
        (r >= 0).then_some(v != 0)
    }
    pub fn set_flag(&self, name: &str, v: bool) {
        let name = CString::new(name).unwrap();
        let mut v: c_int = v as c_int;
        unsafe { mpv_set_property(self.handle.0, name.as_ptr(), MPV_FORMAT_FLAG, &mut v as *mut _ as _) };
    }
    pub fn get_string(&self, name: &str) -> Option<String> {
        let name = CString::new(name).unwrap();
        let p = unsafe { mpv_get_property_string(self.handle.0, name.as_ptr()) };
        if p.is_null() {
            return None;
        }
        let s = unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned();
        unsafe { mpv_free(p as _) };
        Some(s)
    }

    /// Rendering backend of the last playback (empty until something has been played).
    pub fn backend(&self) -> String {
        self.shared.backend.lock().unwrap().clone()
    }
    /// GLSL shaders only work with GPU rendering (assumed available as long as
    /// the render context has not been created).
    pub fn supports_shaders(&self) -> bool {
        let backend = self.shared.backend.lock().unwrap();
        (backend.is_empty() || backend.starts_with("GPU")) && crate::system::degraded().is_none()
    }
    /// Replaces the GLSL shader chain (full paths). Does nothing if mpv already has it.
    pub fn set_shaders(&self, paths: &[String]) {
        let mut current = self.shared.shaders.lock().unwrap();
        if *current == paths {
            return;
        }
        match set_string_list(self.handle, "glsl-shaders", paths) {
            Ok(()) => *current = paths.to_vec(),
            Err(e) => eprintln!("mpv: {e}"),
        }
    }

    /// Changes the HDR → SDR conversion, during playback too. Does nothing if mpv already
    /// has these settings.
    pub fn set_tone_mapping(&self, hdr: Hdr) {
        let mut current = self.shared.hdr.lock().unwrap();
        if *current != hdr {
            // (not `direct`: on Linux, direct mode still renders with `vo=libmpv`)
            #[cfg(windows)]
            let gpu_next = self.shared.video_window.is_some();
            #[cfg(not(windows))]
            let gpu_next = false;
            apply_hdr(hdr, gpu_next, |name, value| self.try_set_string(name, value));
            *current = hdr;
        }
    }

    /// Current player state (without calling mpv).
    pub fn state(&self) -> PlayerState {
        self.shared.player.lock().unwrap().clone()
    }

    pub fn render_stats(&self) -> RenderStats {
        *self.shared.stats.lock().unwrap()
    }

    /// Takes the last rendered frame (if there is a new one).
    pub fn take_frame(&self) -> Option<VideoFrame> {
        self.shared.latest_frame.lock().unwrap().take()
    }
}

/// Text for mpv, which reads it up to the first NUL: refused if it holds one.
fn c_string(s: &str) -> Result<CString, String> {
    CString::new(s).map_err(|_| tr("texte invalide (caractère nul)", "invalid text (NUL character)").into())
}

/// Does mpv's `track-list` (JSON) hold a video track, other than a cover?
fn has_video_track(json: &str) -> bool {
    #[derive(serde::Deserialize)]
    struct Raw {
        #[serde(rename = "type")]
        kind: String,
        #[serde(default)]
        albumart: bool,
    }
    let raw: Vec<Raw> = serde_json::from_str(json).unwrap_or_default();
    raw.iter().any(|t| t.kind == "video" && !t.albumart)
}

/// mpv's `chapter-list`, as JSON.
fn parse_chapters(json: &str) -> Vec<Chapter> {
    #[derive(serde::Deserialize)]
    struct Raw {
        title: Option<String>,
        time: f64,
    }
    let raw: Vec<Raw> = serde_json::from_str(json).unwrap_or_default();
    raw.into_iter()
        .map(|c| Chapter { start_position_ticks: (c.time * TICKS_PER_SEC).round() as i64, name: c.title })
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
pub enum TrackKind {
    Audio,
    Sub,
}

#[derive(Clone)]
pub struct Track {
    pub kind: TrackKind,
    pub id: i64,
    pub label: String,
    pub selected: bool,
    /// File (URL) of a track added separately (`sub-add`), otherwise `None`.
    pub external: Option<String>,
}

impl Mpv {
    /// Stops rendering before the program exits: the render thread releases the mpv
    /// and OpenGL contexts, and we wait for it to finish (3 s at most).
    ///
    /// Without this, the program exits while this thread is still drawing: the
    /// graphics driver and the Wayland connection are torn down underneath it, and it crashes
    /// (`eglSwapBuffers` failing, segmentation fault while freeing the decoder).
    pub fn shutdown(&self) {
        let mut st = self.shared.state.lock().unwrap();
        st.stop = true;
        self.shared.wake.notify_one();
        let end = Instant::now() + Duration::from_secs(3);
        while !st.stopped {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            st = self.shared.ctx_changed.wait_timeout(st, left).unwrap().0;
        }
    }
}

impl Drop for Mpv {
    fn drop(&mut self) {
        // 1. stop the event thread (it is the only one calling mpv_wait_event)
        self.shared.events_stop.store(true, Ordering::Relaxed);
        unsafe { mpv_wakeup(self.handle.0) };
        if let Some(t) = self.event_thread.take() {
            let _ = t.join();
        }
        // 2. stop the render thread (it releases the render context)
        self.shared.state.lock().unwrap().stop = true;
        self.shared.wake.notify_one();
        if let Some(t) = self.render_thread.take() {
            let _ = t.join();
        }
        // 3. destroy the player
        unsafe { mpv_terminate_destroy(self.handle.0) };
        #[cfg(target_os = "linux")]
        unsafe {
            av_log_set_level(AV_LOG_QUIET)
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_chapters_of_a_file() {
        let c = parse_chapters(r#"[{"title":"Intro","time":0.000000},{"time":90.5}]"#);
        assert_eq!(c.iter().map(Chapter::start_secs).collect::<Vec<_>>(), [0., 90.5]);
        assert_eq!((c[0].name.as_deref(), c[1].name.as_deref()), (Some("Intro"), None));
        assert!(parse_chapters("").is_empty());
    }

    #[test]
    fn dragging_the_bar_seeks_once_at_a_time_to_the_last_place() {
        let t = Instant::now();
        let mut s = Scrub::default();
        assert_eq!(s.ask(10., t), Some(10.));
        assert_eq!(s.ask(20., t), None);
        assert_eq!(s.ask(30., t), None);
        assert_eq!(s.finished(t), Some(30.)); // 20 is skipped
        assert_eq!(s.ask(40., t), None); // 30 is on its way
        assert_eq!(s.finished(t), Some(40.));
        assert_eq!(s.finished(t), None);
        assert_eq!(s.ask(50., t), Some(50.));
        // never seen to finish: no longer waited for
        assert_eq!(s.ask(60., t + SCRUB_TIMEOUT), Some(60.));
    }

    #[test]
    fn a_list_of_strings_is_set_at_once() {
        unsafe {
            let handle = Handle(mpv_create());
            assert!(!handle.0.is_null());
            let get = || {
                let p = mpv_get_property_string(handle.0, c"glsl-shaders".as_ptr());
                let s = CStr::from_ptr(p).to_string_lossy().into_owned();
                mpv_free(p as _);
                s
            };
            assert!(mpv_set_option_string(handle.0, c"vo".as_ptr(), c"null".as_ptr()) >= 0);
            assert!(mpv_initialize(handle.0) >= 0);
            set_string_list(handle, "glsl-shaders", &["/a/x.glsl".into(), "/b c/y,z.glsl".into()]).unwrap();
            let both = get();
            assert!(both.contains("/a/x.glsl") && both.contains("/b c/y,z.glsl"), "{both}");
            set_string_list(handle, "glsl-shaders", &[]).unwrap();
            assert_eq!(get(), "");
            mpv_terminate_destroy(handle.0);
        }
    }

    /// HTTPS server on the loopback address, whose certificate no authority has signed: it
    /// sends a short sound to whoever accepts it. Returns its URL and the requests received.
    #[cfg(target_os = "linux")]
    fn untrusted_https_server() -> (String, Arc<AtomicU64>) {
        use std::io::{Read, Write};

        let rcgen::CertifiedKey { cert, signing_key } =
            rcgen::generate_simple_self_signed(["localhost".to_string(), "127.0.0.1".to_string()]).unwrap();
        let key = rustls::pki_types::PrivatePkcs8KeyDer::from(signing_key.serialize_der());
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert.der().clone()], key.into())
            .unwrap();
        let config = Arc::new(config);

        // WAV: half a second of silence, 8000 Hz, mono, 16 bits
        let data = [0u8; 8000];
        let mut wav = b"RIFF".to_vec();
        wav.extend((36 + data.len() as u32).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        wav.extend(8000u32.to_le_bytes());
        wav.extend(16000u32.to_le_bytes());
        wav.extend(b"\x02\0\x10\0data");
        wav.extend((data.len() as u32).to_le_bytes());
        wav.extend(data);

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("https://127.0.0.1:{}/sound.wav", listener.local_addr().unwrap().port());
        let requests = Arc::new(AtomicU64::new(0));
        let received = requests.clone();
        std::thread::spawn(move || {
            for tcp in listener.incoming().flatten() {
                let _ = tcp.set_read_timeout(Some(Duration::from_secs(5)));
                let mut tls = rustls::StreamOwned::new(rustls::ServerConnection::new(config.clone()).unwrap(), tcp);
                // (a client that refuses the certificate leaves here, without a request)
                let mut request = [0; 4096];
                if !matches!(tls.read(&mut request), Ok(n) if n > 0) {
                    continue;
                }
                received.fetch_add(1, Ordering::SeqCst);
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    wav.len()
                );
                let _ = tls.write_all(head.as_bytes()).and_then(|()| tls.write_all(&wav));
                tls.conn.send_close_notify();
                let _ = tls.flush();
            }
        });
        (url, requests)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_server_with_an_untrusted_certificate_is_refused() {
        let (url, requests) = untrusted_https_server();
        let mpv = Mpv::new(|_| {}, None, Hdr::default()).unwrap();
        mpv.set_string("ao", "null");
        // state once the file is open or refused (no `load`: the sound needs no rendering)
        let open = || {
            let before = mpv.state();
            mpv.command(&["loadfile", &url]).unwrap();
            let limit = Instant::now() + Duration::from_secs(20);
            loop {
                let now = mpv.state();
                if now.file_gen > before.file_gen || now.error_gen > before.error_gen {
                    return now;
                }
                assert!(Instant::now() < limit, "mpv neither opened nor refused the file");
                std::thread::sleep(Duration::from_millis(20));
            }
        };

        let refused = open();
        assert_eq!((refused.file_gen, refused.error_gen), (0, 1), "{}", refused.error);
        assert_eq!(requests.load(Ordering::SeqCst), 0, "the URL was sent to an untrusted server");

        // the certificate was the only reason: the same file opens without the check
        mpv.set_string("tls-verify", "no");
        let opened = open();
        assert_eq!((opened.file_gen, opened.error_gen), (1, 1), "{}", opened.error);
        assert!(requests.load(Ordering::SeqCst) > 0);
    }

    /// What `apply_hdr` sets on an mpv that refuses the values `unknown`.
    fn hdr_options(hdr: Hdr, gpu_next: bool, unknown: &[&str]) -> Vec<(String, String)> {
        let mut set = Vec::new();
        apply_hdr(hdr, gpu_next, |name, value| {
            if unknown.contains(&name) || unknown.contains(&value) {
                return Err(name.into());
            }
            set.push((name.into(), value.into()));
            Ok(())
        });
        set
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect()
    }

    #[test]
    fn hdr_settings_become_mpv_options() {
        use crate::prefs::TargetPeak;
        let expected = |curve, peak, compute| {
            pairs(&[("tone-mapping", curve), ("target-peak", peak), ("hdr-compute-peak", compute)])
        };
        assert_eq!(hdr_options(Hdr::default(), true, &[]), expected("spline", "auto", "yes"));
        assert_eq!(hdr_options(Hdr::default(), false, &[]), expected("bt.2390", "auto", "yes"));
        for (tone_mapping, curve) in
            [(ToneMapping::Vibrant, "bt.2390"), (ToneMapping::Faithful, "hable"), (ToneMapping::Clip, "clip")]
        {
            let hdr = Hdr { tone_mapping, target_peak: TargetPeak::Nits203, compute_peak: false };
            assert_eq!(hdr_options(hdr, false, &[]), expected(curve, "203", "no"));
        }
        let off = Hdr { tone_mapping: ToneMapping::Off, target_peak: TargetPeak::Nits100, compute_peak: true };
        assert_eq!(hdr_options(off, false, &[]), expected("auto", "auto", "auto"));
    }

    #[test]
    fn an_older_mpv_gets_the_next_curve_and_the_other_options() {
        let curve = |gpu_next, unknown| hdr_options(Hdr::default(), gpu_next, unknown)[0].1.clone();
        assert_eq!(curve(true, &["spline"]), "bt.2446a");
        assert_eq!(curve(true, &["spline", "bt.2446a"]), "hable");
        assert_eq!(curve(false, &["bt.2390"]), "hable");
        let left = hdr_options(Hdr::default(), false, &["tone-mapping", "hdr-compute-peak"]);
        assert_eq!(left, pairs(&[("target-peak", "auto")]));
    }

    #[test]
    fn hdr_settings_change_on_a_running_mpv() {
        let mpv = Mpv::new(|_| {}, None, Hdr::default()).unwrap();
        for tone_mapping in ToneMapping::ALL {
            let hdr = Hdr { tone_mapping, ..Hdr::default() };
            mpv.set_tone_mapping(hdr);
            let set = mpv.get_string("tone-mapping").unwrap();
            assert!(tone_mapping.mpv_curves(false).contains(&set.as_str()), "{tone_mapping:?}: {set}");
        }
    }

    #[test]
    fn text_with_a_nul_is_refused() {
        assert_eq!(c_string("loadfile").unwrap().to_str(), Ok("loadfile"));
        assert!(c_string("a\0b").is_err());
    }

    #[test]
    fn a_cover_is_not_a_video_track() {
        assert!(has_video_track(r#"[{"type":"audio","id":1},{"type":"video","id":1,"albumart":false}]"#));
        assert!(!has_video_track(r#"[{"type":"video","id":1,"albumart":true},{"type":"audio","id":1}]"#));
        assert!(!has_video_track("[]"));
    }
}
