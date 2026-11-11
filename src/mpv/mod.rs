//! Intégration de libmpv.
//!
//! GPUI dessine avec Vulkan (via blade), alors que l'API de rendu GPU de mpv
//! est en OpenGL. Trois façons d'afficher la vidéo, de la meilleure à la pire :
//! 1. **directe** : mpv dessine en OpenGL dans une sous-surface Wayland placée sous
//!    la fenêtre GPUI (voir `subsurface`) — aucune copie, GPUI n'est pas redessiné ;
//! 2. **OpenGL + relecture** : mpv dessine dans un FBO hors écran, relu en RAM puis
//!    donné à GPUI comme image ;
//! 3. **logiciel** : mpv dessine sur le CPU dans un buffer, donné à GPUI.
//!
//! `PLAYER_RENDER=readback` ou `PLAYER_RENDER=sw` force le mode 2 ou 3.
//!
//! Threads :
//! - mpv a ses propres threads (décodage, audio…) ;
//! - `mpv-render` (`render`) dessine chaque image (modes 2 et 3 : la dépose dans
//!   `latest_frame`, que l'interface récupère avec `take_frame()`) ;
//! - `mpv-events` (`events`) tient l'état du lecteur à jour (`state()`).
//!
//! Modules : `ffi` (déclarations C), `gl` (contextes EGL/OpenGL), `subsurface`
//! (sous-surface Wayland).

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

mod events;
mod ffi;
mod gl;
mod render;
pub mod subsurface;

pub use events::{Change, PlayerState};
use events::{OBSERVED, event_loop};
use ffi::*;
use render::render_loop;

use subsurface::VideoSurface;
pub use subsurface::{Placement, WaylandWindow};

/// Décodeurs matériels autorisés, par ordre de préférence (NVIDIA puis AMD/Intel).
/// vulkan / vulkan-copy sont volontairement exclus (image corrompue sur NVIDIA).
const HWDEC_COPY: &str = "nvdec-copy,vaapi-copy";
/// Avec le rendu OpenGL : décodage sans copie, l'image reste sur le GPU.
const HWDEC_GL: &str = "nvdec,vaapi,nvdec-copy,vaapi-copy";

/// Cache en avance, en secondes.
const CACHE_AHEAD_SECS: u32 = 180;
/// Cache en arrière (vidéo déjà vue, pour reculer sans relire), en secondes.
const CACHE_BACK_SECS: f64 = 30.;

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
    /// Garder la dernière image à l'écran tant qu'aucune vidéo n'est chargée
    /// (rechargement du flux, p.ex. changement de qualité) plutôt qu'un écran noir.
    freeze: AtomicBool,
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
    ///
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
            ("sws-fast", "yes"), // mise à l'échelle logicielle plus rapide
            ("idle", "yes"),     // le lecteur reste vivant sans fichier chargé
            // fin du fichier : retour au catalogue (la reprise est gérée par Jellyfin)
            ("keep-open", "no"),
            ("save-position-on-quit", "no"),
            ("resume-playback", "no"),
            ("slang", "fr,fre,fra,en,eng"),
            ("alang", "fr,fre,fra,en,eng,ja,jpn"),
            ("input-default-bindings", "no"),
            // Scripts Lua intégrés à mpv, inutiles ici (YouTube, console, statistiques à
            // l'écran…) : 6 threads et quelques Mo de moins, et pas de yt-dlp lancé quand
            // un flux échoue.
            ("ytdl", "no"),
            ("load-scripts", "no"),
            ("load-stats-overlay", "no"),
            ("load-console", "no"),
            ("load-auto-profiles", "no"),
            ("load-select", "no"),
            ("load-commands", "no"),
            ("load-positioning", "no"),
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
            // rendu logiciel (pilote GPU indisponible) : réglages légers
            ("profile", if crate::system::degraded().is_some() { "fast" } else { "high-quality" }),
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
        // Par précaution, FFmpeg n'écrit rien dans le terminal : ses messages contiennent
        // les URLs des flux, donc le jeton Jellyfin.
        unsafe { av_log_set_level(AV_LOG_QUIET) };

        let shared = Arc::new(Shared {
            state: Mutex::new(RenderState::default()),
            target: AtomicU64::new((1280 << 32) | 720),
            placement: Mutex::new(Placement::default()),
            direct: AtomicBool::new(false),
            freeze: AtomicBool::new(false),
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

    /// Commande exécutée en fond par mpv : la fonction rend la main tout de suite.
    /// Pour les commandes qui peuvent être longues (`sub-add` d'un fichier distant…).
    pub fn command_async(&self, args: &[&str]) -> Result<(), String> {
        let owned: Vec<CString> = args.iter().map(|a| CString::new(*a).unwrap()).collect();
        let mut ptrs: Vec<*const c_char> = owned.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        check(unsafe { mpv_command_async(self.handle.0, 0, ptrs.as_mut_ptr()) }, args[0])
    }

    pub fn load(&self, path_or_url: &str) -> Result<(), String> {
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

    /// Liste des pistes audio / sous-titres du fichier en cours (un seul appel à mpv :
    /// la liste est lue en JSON, au lieu de 7 propriétés par piste).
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
                    (None, None) => format!("Piste {}", t.id),
                };
                Some(Track { kind, id: t.id, label, selected: t.selected, external: t.external })
            })
            .collect()
    }

    /// Taille (pixels physiques) de la zone où la vidéo est affichée.
    /// Le rendu est fait à cette taille (bornée), puis redessiné si elle change.
    fn set_target_size(&self, w: u32, h: u32) {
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
        // (un flux HLS n'a pas de taille utile : celle de sa liste de lecture, quelques Ko)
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
    /// Pendant un rechargement du flux : garder la dernière image affichée (mode direct)
    /// jusqu'à la première image du nouveau flux.
    pub fn set_freeze(&self, freeze: bool) {
        self.shared.freeze.store(freeze, Ordering::Relaxed);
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
        self.backend().starts_with("GPU") && crate::system::degraded().is_none()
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
    /// Fichier (URL) d'une piste ajoutée séparément (`sub-add`), sinon `None`.
    pub external: Option<String>,
}

impl Drop for Mpv {
    fn drop(&mut self) {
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
        unsafe { av_log_set_level(AV_LOG_QUIET) };
    }
}
