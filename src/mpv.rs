//! Intégration minimale de libmpv.
//!
//! GPUI dessine avec Vulkan (via blade), alors que l'API de rendu GPU de mpv
//! est en OpenGL. Trois façons d'afficher la vidéo, de la meilleure à la pire :
//! 1. **directe** : mpv dessine en OpenGL dans une sous-surface Wayland placée sous
//!    la fenêtre GPUI (voir `subsurface.rs`) — aucune copie, GPUI n'est pas redessiné ;
//! 2. **OpenGL + relecture** : mpv dessine dans un FBO hors écran, relu en RAM puis
//!    donné à GPUI comme image ;
//! 3. **logiciel** : mpv dessine sur le CPU dans un buffer, donné à GPUI.
//!
//! `PLAYER_RENDER=readback` ou `PLAYER_RENDER=sw` force le mode 2 ou 3.
//!
//! Threads :
//! - mpv a ses propres threads (décodage, audio…) ;
//! - un thread « render » attend que mpv signale une nouvelle frame, la rend dans
//!   un buffer et la dépose dans `latest_frame` ;
//! - l'UI récupère la dernière frame via `take_frame()` quand elle est notifiée.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use crate::subsurface::{Placement, VideoSurface, WaylandWindow};

// ---------------------------------------------------------------------------
// FFI (sous-ensemble de mpv/client.h et mpv/render.h, mpv 0.41)
// ---------------------------------------------------------------------------

#[repr(C)]
struct MpvHandle {
    _p: [u8; 0],
}
#[repr(C)]
struct MpvRenderContext {
    _p: [u8; 0],
}
#[repr(C)]
struct MpvRenderParam {
    ty: c_int,
    data: *mut c_void,
}

const MPV_FORMAT_NONE: c_int = 0;
const MPV_FORMAT_STRING: c_int = 1;
const MPV_FORMAT_FLAG: c_int = 3;
const MPV_FORMAT_INT64: c_int = 4;
const MPV_FORMAT_DOUBLE: c_int = 5;

const PARAM_INVALID: c_int = 0;
const PARAM_API_TYPE: c_int = 1;
const PARAM_OPENGL_INIT_PARAMS: c_int = 2;
const PARAM_OPENGL_FBO: c_int = 3;
const PARAM_FLIP_Y: c_int = 4;
const PARAM_SW_SIZE: c_int = 17;
const PARAM_SW_FORMAT: c_int = 18;
const PARAM_SW_STRIDE: c_int = 19;
const PARAM_SW_POINTER: c_int = 20;
const UPDATE_FRAME: u64 = 1;

#[repr(C)]
struct MpvEvent {
    event_id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *mut c_void,
}
#[repr(C)]
struct MpvEventProperty {
    name: *const c_char,
    format: c_int,
    data: *mut c_void,
}
const EVENT_SHUTDOWN: c_int = 1;
const EVENT_FILE_LOADED: c_int = 8;
const EVENT_PLAYBACK_RESTART: c_int = 21;
const EVENT_PROPERTY_CHANGE: c_int = 22;

#[link(name = "mpv")]
unsafe extern "C" {
    fn mpv_observe_property(ctx: *mut MpvHandle, userdata: u64, name: *const c_char, format: c_int) -> c_int;
    fn mpv_wait_event(ctx: *mut MpvHandle, timeout: f64) -> *mut MpvEvent;
    fn mpv_wakeup(ctx: *mut MpvHandle);
    fn mpv_create() -> *mut MpvHandle;
    fn mpv_initialize(ctx: *mut MpvHandle) -> c_int;
    fn mpv_terminate_destroy(ctx: *mut MpvHandle);
    fn mpv_error_string(error: c_int) -> *const c_char;
    fn mpv_set_option_string(ctx: *mut MpvHandle, name: *const c_char, data: *const c_char) -> c_int;
    fn mpv_command(ctx: *mut MpvHandle, args: *mut *const c_char) -> c_int;
    fn mpv_get_property(ctx: *mut MpvHandle, name: *const c_char, format: c_int, data: *mut c_void) -> c_int;
    fn mpv_set_property(ctx: *mut MpvHandle, name: *const c_char, format: c_int, data: *mut c_void) -> c_int;
    fn mpv_set_property_string(ctx: *mut MpvHandle, name: *const c_char, data: *const c_char) -> c_int;
    fn mpv_get_property_string(ctx: *mut MpvHandle, name: *const c_char) -> *mut c_char;
    fn mpv_free(data: *mut c_void);

    fn mpv_render_context_create(
        res: *mut *mut MpvRenderContext,
        mpv: *mut MpvHandle,
        params: *mut MpvRenderParam,
    ) -> c_int;
    fn mpv_render_context_set_update_callback(
        ctx: *mut MpvRenderContext,
        callback: Option<unsafe extern "C" fn(*mut c_void)>,
        callback_ctx: *mut c_void,
    );
    fn mpv_render_context_update(ctx: *mut MpvRenderContext) -> u64;
    fn mpv_render_context_render(ctx: *mut MpvRenderContext, params: *mut MpvRenderParam) -> c_int;
    fn mpv_render_context_report_swap(ctx: *mut MpvRenderContext);
    fn mpv_render_context_free(ctx: *mut MpvRenderContext);
}

fn err_str(code: c_int) -> String {
    unsafe { CStr::from_ptr(mpv_error_string(code)) }.to_string_lossy().into_owned()
}

fn check(code: c_int, what: &str) -> Result<(), String> {
    if code < 0 { Err(format!("{what}: {}", err_str(code))) } else { Ok(()) }
}

/// Pointeur brut vers le handle mpv. L'API client de mpv est thread-safe.
#[derive(Clone, Copy)]
struct Handle(*mut MpvHandle);
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

/// Décodeurs matériels autorisés, par ordre de préférence (NVIDIA puis AMD/Intel).
/// vulkan / vulkan-copy sont volontairement exclus (image corrompue sur NVIDIA).
const HWDEC_COPY: &str = "nvdec-copy,vaapi-copy";
/// Avec le rendu OpenGL : décodage sans copie, l'image reste sur le GPU.
const HWDEC_GL: &str = "nvdec,vaapi,nvdec-copy,vaapi-copy";

/// Cache en avance, en secondes.
const CACHE_AHEAD_SECS: u32 = 180;
/// Cache en arrière (vidéo déjà vue, pour reculer sans relire), en secondes.
pub const CACHE_BACK_SECS: f64 = 30.;

/// Taille maximale de rendu : le rendu logiciel coûte cher en CPU,
/// au-delà GPUI agrandit l'image.
const MAX_W: i64 = 1920;
const MAX_H: i64 = 1080;
/// En rendu GPU, on rend à la taille de l'écran, jusqu'à la 4K.
const GL_MAX_W: f64 = 3840.;
const GL_MAX_H: f64 = 2160.;

/// Mesures du thread de rendu (pour le panneau de statistiques).
#[derive(Default, Clone, Copy)]
pub struct RenderStats {
    /// Nombre total de frames rendues.
    pub frames: u64,
    pub width: u32,
    pub height: u32,
    /// Durée du dernier appel de rendu mpv, en ms : conversion + mise à l'échelle,
    /// plus l'attente de l'heure d'affichage de la frame (mpv cadence la vidéo).
    pub render_ms: f32,
    /// Durée de la copie vers le buffer BGRA (ou de la présentation en mode direct), en ms.
    pub copy_ms: f32,
}

/// Une frame vidéo prête à afficher : pixels BGRA, alpha à 255.
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// État du lecteur, tenu à jour par les notifications de mpv (thread `mpv-events`) :
/// le lire ne coûte qu'un verrou, aucun appel à mpv.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerState {
    pub idle: bool,
    pub pos: f64,
    pub duration: f64,
    pub paused: bool,
    pub volume: f64,
    pub muted: bool,
    pub speed: f64,
    pub title: String,
    pub paused_for_cache: bool,
    pub seeking: bool,
    pub core_idle: bool,
    /// mpv a configuré la sortie vidéo (au moins une image prête).
    pub video_ready: bool,
    /// Fin de la zone préchargée, en secondes.
    pub cache_end: f64,
    /// Incrémenté quand la liste des pistes change.
    pub tracks_gen: u64,
    /// Incrémenté à chaque fichier chargé.
    pub file_gen: u64,
}

impl Default for PlayerState {
    fn default() -> Self {
        Self {
            idle: true,
            pos: 0.,
            duration: 0.,
            paused: false,
            volume: 100.,
            muted: false,
            speed: 1.,
            title: String::new(),
            paused_for_cache: false,
            seeking: false,
            core_idle: true,
            video_ready: false,
            cache_end: 0.,
            tracks_gen: 0,
            file_gen: 0,
        }
    }
}

/// Ce qui a changé, signalé à l'interface.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change {
    /// Nouvelle image vidéo (mode relecture), ou sous-surface déplacée (mode direct).
    Frame,
    /// Un état important a changé (pause, titre, volume…), pas seulement la position.
    State,
    /// Saut dans la vidéo terminé.
    Seeked,
}

/// Propriétés observées : (nom, format). L'index sert d'identifiant.
const OBSERVED: &[(&str, c_int)] = &[
    ("idle-active", MPV_FORMAT_FLAG),
    ("time-pos", MPV_FORMAT_DOUBLE),
    ("duration", MPV_FORMAT_DOUBLE),
    ("pause", MPV_FORMAT_FLAG),
    ("volume", MPV_FORMAT_DOUBLE),
    ("mute", MPV_FORMAT_FLAG),
    ("speed", MPV_FORMAT_DOUBLE),
    ("media-title", MPV_FORMAT_STRING),
    ("paused-for-cache", MPV_FORMAT_FLAG),
    ("seeking", MPV_FORMAT_FLAG),
    ("core-idle", MPV_FORMAT_FLAG),
    ("vo-configured", MPV_FORMAT_FLAG),
    ("demuxer-cache-time", MPV_FORMAT_DOUBLE),
    ("track-list", MPV_FORMAT_NONE),
];

#[derive(Default)]
struct RenderState {
    dirty: bool,
    stop: bool,
}

struct Shared {
    state: Mutex<RenderState>,
    /// Taille de la zone d'affichage en pixels physiques (w << 32 | h).
    target: AtomicU64,
    /// Rectangle de la vidéo dans la fenêtre (mode direct).
    placement: Mutex<Placement>,
    /// Mode direct actif (sous-surface Wayland) : pas d'image à donner à GPUI.
    direct: AtomicBool,
    wake: Condvar,
    latest_frame: Mutex<Option<VideoFrame>>,
    stats: Mutex<RenderStats>,
    /// Description du moteur de rendu (« GPU OpenGL (…) » ou « CPU (logiciel) »).
    backend: Mutex<String>,
    /// État du lecteur (mis à jour par le thread d'événements).
    player: Mutex<PlayerState>,
    /// Arrêt du thread d'événements.
    events_stop: AtomicBool,
    /// Prévient l'interface (depuis les threads de rendu / d'événements).
    notify: Box<dyn Fn(Change) + Send + Sync>,
}

/// Appelé par mpv (depuis un de ses threads) : on ne doit appeler aucune
/// fonction mpv ici, juste réveiller notre thread de rendu.
unsafe extern "C" fn on_update(data: *mut c_void) {
    let shared = unsafe { &*(data as *const Shared) };
    shared.state.lock().unwrap().dirty = true;
    shared.wake.notify_one();
}

pub struct Mpv {
    handle: Handle,
    shared: Arc<Shared>,
    render_thread: Option<JoinHandle<()>>,
    event_thread: Option<JoinHandle<()>>,
}

impl Mpv {
    /// `notify` est appelé depuis un thread de fond :
    /// - `Change::Frame` à chaque nouvelle image (en mode direct : seulement quand la
    ///   sous-surface a bougé, pour que GPUI valide sa position) ;
    /// - `Change::State` / `Change::Seeked` quand l'état du lecteur change.
    /// `window` : fenêtre Wayland où créer la sous-surface vidéo (mode direct).
    pub fn new(notify: impl Fn(Change) + Send + Sync + 'static, window: Option<WaylandWindow>) -> Result<Self, String> {
        let raw = unsafe { mpv_create() };
        if raw.is_null() {
            return Err("mpv_create a échoué".into());
        }
        let handle = Handle(raw);
        let opt = |k: &str, v: &str| {
            let (k, v) = (CString::new(k).unwrap(), CString::new(v).unwrap());
            check(unsafe { mpv_set_option_string(raw, k.as_ptr(), v.as_ptr()) }, k.to_str().unwrap())
        };
        // Indispensable : la vidéo passe par l'API de rendu, pas par une fenêtre mpv.
        opt("vo", "libmpv")?;
        // Options de confort : un échec (option absente selon la version) n'est pas bloquant.
        for (k, v) in [
            // Décodage matériel, frames recopiées en RAM (ajusté ensuite si le rendu GPU
            // est disponible). Surtout pas « auto-copy » : il choisit vulkan-copy, qui
            // corrompt l'image (macroblocs) avec le pilote NVIDIA.
            ("hwdec", HWDEC_COPY),
            ("sws-fast", "yes"),    // mise à l'échelle logicielle plus rapide
            ("keep-open", "yes"),   // ne pas décharger le fichier à la fin
            ("loop-file", "inf"),
            ("ytdl", "yes"), // URLs YouTube & co. via yt-dlp
            ("ytdl-format", "bestvideo[height<=?1080]+bestaudio/best"),
            ("idle", "yes"), // le lecteur reste vivant sans fichier chargé
            ("save-position-on-quit", "yes"), // reprise là où on s'était arrêté
            ("watch-later-options", "start,volume,mute,speed,sid,aid"),
            ("slang", "fr,fre,fra,en,eng"),
            ("alang", "fr,fre,fra,en,eng,ja,jpn"),
            ("sub-auto", "fuzzy"),
            ("input-default-bindings", "no"),
            // Cache : jusqu'à 3 minutes d'avance. En arrière, mpv ne sait limiter qu'en
            // octets : `limit_back_cache` convertit 30 s en octets selon le débit du fichier.
            // cache toujours actif (par défaut, seulement pour les flux réseau : un fichier
            // sur un partage réseau monté n'en profiterait pas, ni du cache arrière)
            ("cache", "yes"),
            ("cache-secs", &CACHE_AHEAD_SECS.to_string()),
            ("demuxer-readahead-secs", &CACHE_AHEAD_SECS.to_string()),
            ("demuxer-max-bytes", "1GiB"),
            ("demuxer-max-back-bytes", "16MiB"),
            // sinon le cache arrière récupère la place libre du cache avant et ignore sa limite
            ("demuxer-donate-buffer", "no"),
            // Mise à l'échelle de qualité en rendu GPU (équivalent de profile=gpu-hq)
            ("profile", "high-quality"),
            // tramage adapté à la profondeur de la sortie (8 bits : évite les bandes)
            ("dither-depth", "auto"),
            ("terminal", "no"),
            ("osd-level", "0"),
        ] {
            if let Err(e) = opt(k, v) {
                eprintln!("mpv: option ignorée — {e}");
            }
        }
        // PLAYER_MPV_OPTS="clé=valeur,clé=valeur" : options mpv supplémentaires (diagnostic)
        if let Ok(extra) = std::env::var("PLAYER_MPV_OPTS") {
            for kv in extra.split(',') {
                if let Some((k, v)) = kv.split_once('=') {
                    let _ = opt(k, v);
                }
            }
        }
        // PLAYER_MPV_LOG=1 : affiche les avertissements/erreurs de mpv dans le terminal
        if std::env::var_os("PLAYER_MPV_LOG").is_some() {
            let _ = opt("terminal", "yes");
            let _ = opt("msg-level", "all=warn");
        }
        if let Err(e) = check(unsafe { mpv_initialize(raw) }, "mpv_initialize") {
            unsafe { mpv_terminate_destroy(raw) };
            return Err(e);
        }

        let shared = Arc::new(Shared {
            state: Mutex::new(RenderState::default()),
            target: AtomicU64::new((1280 << 32) | 720),
            placement: Mutex::new(Placement::default()),
            direct: AtomicBool::new(false),
            wake: Condvar::new(),
            latest_frame: Mutex::new(None),
            stats: Mutex::new(RenderStats::default()),
            backend: Mutex::new(String::new()),
            player: Mutex::new(PlayerState::default()),
            events_stop: AtomicBool::new(false),
            notify: Box::new(notify),
        });

        let thread_shared = shared.clone();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let render_thread = std::thread::Builder::new()
            .name("mpv-render".into())
            .spawn(move || render_loop(handle, window, thread_shared, ready_tx))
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

        let mpv = Self { handle, shared, render_thread: Some(render_thread), event_thread: Some(event_thread) };
        ready_rx.recv().map_err(|_| "thread de rendu mort".to_string())??;
        Ok(mpv)
    }

    pub fn command(&self, args: &[&str]) -> Result<(), String> {
        let owned: Vec<CString> = args.iter().map(|a| CString::new(*a).unwrap()).collect();
        let mut ptrs: Vec<*const c_char> = owned.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        check(unsafe { mpv_command(self.handle.0, ptrs.as_mut_ptr()) }, args[0])
    }

    pub fn load(&self, path_or_url: &str) -> Result<(), String> {
        self.save_position();
        self.command(&["loadfile", path_or_url, "replace"])?;
        self.set_flag("pause", false);
        Ok(())
    }
    pub fn seek_relative(&self, secs: f64) {
        let _ = self.command(&["seek", &secs.to_string(), "relative"]);
    }
    /// `fast` : saute à l'image clé la plus proche (pour le glisser sur la barre).
    pub fn seek_percent(&self, pct: f64, fast: bool) {
        let mode = if fast { "absolute-percent+keyframes" } else { "absolute-percent+exact" };
        let _ = self.command(&["seek", &format!("{:.3}", pct.clamp(0., 100.)), mode]);
    }
    /// Mémorise la position du fichier en cours (reprise au prochain lancement).
    pub fn save_position(&self) {
        if self.get_flag("idle-active") == Some(false) {
            let _ = self.command(&["write-watch-later-config"]);
        }
    }
    pub fn set_string(&self, name: &str, v: &str) {
        let (name, v) = (CString::new(name).unwrap(), CString::new(v).unwrap());
        unsafe { mpv_set_property_string(self.handle.0, name.as_ptr(), v.as_ptr()) };
    }
    pub fn get_i64(&self, name: &str) -> Option<i64> {
        let name = CString::new(name).unwrap();
        let mut v = 0i64;
        let r = unsafe { mpv_get_property(self.handle.0, name.as_ptr(), MPV_FORMAT_INT64, &mut v as *mut _ as _) };
        (r >= 0).then_some(v)
    }

    /// Liste des pistes audio / sous-titres du fichier en cours.
    pub fn tracks(&self) -> Vec<Track> {
        let n = self.get_i64("track-list/count").unwrap_or(0);
        (0..n)
            .filter_map(|i| {
                let get = |k: &str| self.get_string(&format!("track-list/{i}/{k}"));
                let kind = match get("type")?.as_str() {
                    "audio" => TrackKind::Audio,
                    "sub" => TrackKind::Sub,
                    _ => return None,
                };
                let lang = get("lang");
                let title = get("title");
                let label = match (title, lang) {
                    (Some(t), Some(l)) => format!("{t} ({l})"),
                    (Some(t), None) => t,
                    (None, Some(l)) => l,
                    (None, None) => format!("Piste {}", get("id").unwrap_or_default()),
                };
                Some(Track {
                    kind,
                    id: self.get_i64(&format!("track-list/{i}/id"))?,
                    label,
                    selected: get("selected").as_deref() == Some("yes"),
                })
            })
            .collect()
    }

    /// Taille (pixels physiques) de la zone où la vidéo est affichée.
    /// Le rendu est fait à cette taille (bornée), puis redessiné si elle change.
    pub fn set_target_size(&self, w: u32, h: u32) {
        let v = ((w.max(2) as u64) << 32) | h.max(2) as u64;
        if self.shared.target.swap(v, Ordering::Relaxed) != v {
            self.shared.state.lock().unwrap().dirty = true;
            self.shared.wake.notify_one();
        }
    }
    /// Ajuste le cache arrière à `CACHE_BACK_SECS` de vidéo, d'après le débit du fichier
    /// (mpv ne le limite qu'en octets). À appeler régulièrement : le débit est une estimation.
    pub fn limit_back_cache(&self) {
        // débit moyen du fichier si on le connaît, sinon le débit mesuré
        let size = self.get_i64("file-size").unwrap_or(0) as f64;
        let duration = self.get_f64("duration").unwrap_or(0.);
        let bits_per_s = if size > 0. && duration > 1. {
            size * 8. / duration
        } else {
            self.get_f64("video-bitrate").unwrap_or(0.) + self.get_f64("audio-bitrate").unwrap_or(0.)
        };
        if bits_per_s <= 0. {
            return;
        }
        // +25 % de marge : le débit varie d'une scène à l'autre
        let bytes = (bits_per_s / 8. * CACHE_BACK_SECS * 1.25).clamp(1. * 1048576., 256. * 1048576.) as i64;
        let cur = self.get_i64("demuxer-max-back-bytes").unwrap_or(0);
        if (bytes - cur).abs() > cur / 10 {
            self.set_string("demuxer-max-back-bytes", &bytes.to_string());
        }
    }

    /// Position et taille (pixels logiques) de la zone vidéo dans la fenêtre.
    pub fn set_video_rect(&self, p: Placement) {
        self.set_target_size((p.w * p.scale).round() as u32, (p.h * p.scale).round() as u32);
        let mut cur = self.shared.placement.lock().unwrap();
        if *cur != p {
            *cur = p;
            drop(cur);
            self.shared.state.lock().unwrap().dirty = true;
            self.shared.wake.notify_one();
        }
    }
    /// La vidéo est affichée par le compositeur (sous-surface), pas par GPUI.
    pub fn is_direct(&self) -> bool {
        self.shared.direct.load(Ordering::Relaxed)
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

    /// Récupère la dernière frame rendue (s'il y en a une nouvelle).
    pub fn backend(&self) -> String {
        self.shared.backend.lock().unwrap().clone()
    }
    /// Les shaders GLSL ne fonctionnent qu'avec le rendu GPU.
    pub fn supports_shaders(&self) -> bool {
        self.backend().starts_with("GPU")
    }
    /// Remplace la chaîne de shaders GLSL (chemins, `~~/` = dossier de config mpv).
    pub fn set_shaders(&self, paths: &[String]) {
        let _ = self.command(&["change-list", "glsl-shaders", "clr", ""]);
        for p in paths {
            let _ = self.command(&["change-list", "glsl-shaders", "append", p]);
        }
    }

    /// État courant du lecteur (sans appel à mpv).
    pub fn state(&self) -> PlayerState {
        self.shared.player.lock().unwrap().clone()
    }

    pub fn render_stats(&self) -> RenderStats {
        *self.shared.stats.lock().unwrap()
    }

    pub fn take_frame(&self) -> Option<VideoFrame> {
        self.shared.latest_frame.lock().unwrap().take()
    }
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
}

impl Drop for Mpv {
    fn drop(&mut self) {
        self.save_position();
        // 1. arrêter le thread d'événements (seul lui appelle mpv_wait_event)
        self.shared.events_stop.store(true, Ordering::Relaxed);
        unsafe { mpv_wakeup(self.handle.0) };
        if let Some(t) = self.event_thread.take() {
            let _ = t.join();
        }
        // 2. arrêter le thread de rendu (il libère le contexte de rendu)
        self.shared.state.lock().unwrap().stop = true;
        self.shared.wake.notify_one();
        if let Some(t) = self.render_thread.take() {
            let _ = t.join();
        }
        // 3. détruire le lecteur
        unsafe { mpv_terminate_destroy(self.handle.0) };
    }
}

/// Attend les notifications de mpv et tient `PlayerState` à jour.
fn event_loop(handle: Handle, shared: Arc<Shared>) {
    while !shared.events_stop.load(Ordering::Relaxed) {
        let ev = unsafe { &*mpv_wait_event(handle.0, -1.) };
        match ev.event_id {
            EVENT_SHUTDOWN => break,
            EVENT_FILE_LOADED => {
                shared.player.lock().unwrap().file_gen += 1;
                (shared.notify)(Change::State);
            }
            EVENT_PLAYBACK_RESTART => (shared.notify)(Change::Seeked),
            EVENT_PROPERTY_CHANGE => {
                let prop = unsafe { &*(ev.data as *const MpvEventProperty) };
                let Some(&(name, _)) = OBSERVED.get(ev.reply_userdata as usize) else { continue };
                let present = prop.format != MPV_FORMAT_NONE && !prop.data.is_null();
                let flag = || present && unsafe { *(prop.data as *const c_int) } != 0;
                let num = |default: f64| if present { unsafe { *(prop.data as *const f64) } } else { default };
                let mut st = shared.player.lock().unwrap();
                let before = st.clone();
                match name {
                    "idle-active" => st.idle = !present || flag(),
                    "time-pos" => st.pos = num(0.),
                    "duration" => st.duration = num(0.),
                    "pause" => st.paused = flag(),
                    "volume" => st.volume = num(100.),
                    "mute" => st.muted = flag(),
                    "speed" => st.speed = num(1.),
                    "media-title" => {
                        st.title = if present {
                            let p = unsafe { *(prop.data as *const *const c_char) };
                            unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
                        } else {
                            String::new()
                        }
                    }
                    "paused-for-cache" => st.paused_for_cache = flag(),
                    "seeking" => st.seeking = flag(),
                    "core-idle" => st.core_idle = flag(),
                    "vo-configured" => st.video_ready = flag(),
                    "demuxer-cache-time" => st.cache_end = num(0.),
                    "track-list" => st.tracks_gen += 1,
                    _ => {}
                }
                // la position et le cache changent sans cesse : l'interface les relit à son rythme
                let important = !matches!(name, "time-pos" | "demuxer-cache-time") && *st != before;
                drop(st);
                if important {
                    (shared.notify)(Change::State);
                }
            }
            _ => {}
        }
    }
}

/// Buffer aligné sur 64 octets, comme recommandé par mpv pour le SIMD.
#[repr(C, align(64))]
#[derive(Clone, Copy)]
struct Block([u8; 64]);

/// Comment mpv dessine les frames.
enum Backend {
    /// OpenGL directement dans la sous-surface Wayland. `gl` est déclaré avant `surface`
    /// pour être détruit en premier (la surface EGL dépend de la fenêtre Wayland).
    Direct { gl: crate::gl::GlContext, surface: VideoSurface },
    /// Sur le GPU via OpenGL (EGL sans fenêtre) : shaders GLSL disponibles.
    Gl(crate::gl::GlContext),
    /// Sur le CPU : pas de shaders, mise à l'échelle lente.
    Sw { scratch: Vec<Block> },
}

#[repr(C)]
struct MpvOpenglInitParams {
    get_proc_address: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    get_proc_address_ctx: *mut c_void,
}

#[repr(C)]
struct MpvOpenglFbo {
    fbo: c_int,
    w: c_int,
    h: c_int,
    internal_format: c_int,
}

/// Crée un contexte de rendu mpv OpenGL sur le contexte `gl` (courant sur ce thread).
fn create_gl_render_context(handle: Handle, gl: &crate::gl::GlContext) -> Result<*mut MpvRenderContext, String> {
    let mut ctx: *mut MpvRenderContext = std::ptr::null_mut();
    let api = CString::new("opengl").unwrap();
    let mut init = MpvOpenglInitParams {
        get_proc_address: crate::gl::GlContext::get_proc_address,
        get_proc_address_ctx: gl.proc_ctx(),
    };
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
            let gl = crate::gl::GlContext::new_wayland(surface.wl_display(), surface.egl_window())?;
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
        match crate::gl::GlContext::new() {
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

fn render_loop(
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
    unsafe {
        mpv_render_context_set_update_callback(ctx, Some(on_update), Arc::as_ptr(&shared) as *mut c_void)
    };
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
                let mut target_fbo = MpvOpenglFbo { fbo: fbo as c_int, w: w as c_int, h: h as c_int, internal_format: 0 };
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
                    let src: &[u8] =
                        unsafe { std::slice::from_raw_parts(scratch.as_ptr() as *const u8, stride * h) };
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
