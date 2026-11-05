//! Lecteur vidéo en Rust : GPUI (interface, rendu GPU) + libmpv (lecture).
//!
//! Interface plein cadre façon YouTube / Netflix / Plex : contrôles en surimpression
//! qui se masquent tout seuls, barre de progression avec aperçu du temps et zone
//! préchargée, menus vitesse / audio / sous-titres, reprise de lecture, récents,
//! glisser-déposer, raccourcis clavier YouTube.

mod desktop;
mod gl;
mod gpu;
mod icons;
mod mpv;
mod recent;
mod shaders;
mod subsurface;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use gpui::{
    Animation, AnimationExt, AnyElement, App, Application, Bounds, BoxShadow, ClickEvent, Context,
    CursorStyle, Decorations, DispatchPhase, Div, ExternalPaths, FocusHandle, FontWeight,
    HitboxBehavior, Hsla, KeyBinding, KeyDownEvent, MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent,
    MouseUpEvent, ObjectFit, PathPromptOptions, Pixels, Point, RenderImage, ResizeEdge,
    SharedString, Size, Stateful, Transformation, Window, WindowBackgroundAppearance, WindowBounds,
    WindowDecorations, WindowOptions, actions, black, canvas, div, ease_in_out, img,
    linear_color_stop, linear_gradient, percentage, point, prelude::*, px, relative, rgb, size,
    svg, transparent_black, white,
};

use icons::{Assets, Icon};
use mpv::{Change, Mpv, Track, TrackKind};

actions!(
    player,
    [
        PlayPause, SeekBack5, SeekFwd5, SeekBack10, SeekFwd10, VolumeUp, VolumeDown, ToggleMute,
        ToggleFullscreen, Escape, CycleSubs, OpenFile, PasteUrl, CloseMedia, Quit, ToggleStats,
    ]
);

/// Mire de test générée par ffmpeg : permet d'essayer sans fichier vidéo.
const TEST_PATTERN: &str = "av://lavfi:testsrc2=size=1920x1080:rate=30";
const ACCENT: u32 = 0xe50914;
/// Délai d'inactivité de la souris avant de masquer les contrôles.
/// Délai pour distinguer un simple clic d'un double clic sur la vidéo
/// (même valeur que GPUI sous Linux, sinon un double clic lent mettrait en pause).
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const HIDE_AFTER: Duration = Duration::from_millis(1500);
const RESIZE_MARGIN: Pixels = px(8.);
const ROUNDING: Pixels = px(10.);
const SPEEDS: [f64; 8] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];

fn accent() -> Hsla {
    rgb(ACCENT).into()
}

fn fmt_time(secs: f64) -> String {
    let s = secs.max(0.) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

fn fmt_speed(s: f64) -> String {
    if (s - 1.).abs() < 1e-3 { "Normale".into() } else { format!("{s}×") }
}

/// État du lecteur, relu régulièrement depuis mpv.
#[derive(Default, Clone, PartialEq)]
struct Status {
    idle: bool,
    pos: f64,
    duration: f64,
    paused: bool,
    volume: f64,
    muted: bool,
    speed: f64,
    title: String,
    buffering: bool,
    /// mpv a affiché au moins une image du fichier en cours (mode direct).
    video_ready: bool,
    /// Fin de la zone déjà téléchargée / préchargée, en secondes.
    cache_end: f64,
}

#[derive(Clone, Copy, PartialEq)]
enum Menu {
    Closed,
    Main,
    Speed,
    Audio,
    Subs,
    Shaders,
}

#[derive(Clone, Copy)]
enum Flash {
    Play,
    Pause,
    Back,
    Fwd,
}

/// Échantillon précédent, pour calculer des débits (images/s, CPU…).
struct StatSample {
    at: Instant,
    mpv_frames: u64,
    ui_frames: u64,
    redraws: u64,
    cpu_ticks: u64,
}

/// Lit RSS (octets), temps CPU (ticks) et nombre de threads de notre processus.
fn proc_self() -> (u64, u64, u64) {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    // les champs après le nom du processus « (…) »
    let f: Vec<&str> = stat.rsplit_once(')').map(|x| x.1).unwrap_or("").split_whitespace().collect();
    let num = |i: usize| f.get(i).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    // f[0] = état (champ 3) : utime = champ 14 → f[11], stime → f[12], threads = champ 20 → f[17], rss = champ 24 → f[21]
    (num(21) * 4096, num(11) + num(12), num(17))
}

/// Valeur numérique `"clé":nombre` (première occurrence) dans un texte JSON de mpv.
fn json_number(json: &str, key: &str) -> Option<f64> {
    let rest = json.split(&format!("\"{key}\":")).nth(1)?;
    rest.split(|c| c == ',' || c == '}' || c == ']').next()?.parse().ok()
}

/// Secondes de vidéo déjà vue encore en cache (début de la plage en cache → position).
fn cache_behind(m: &Mpv) -> f64 {
    let (Some(pos), Some(state)) = (m.get_f64("time-pos"), m.get_string("demuxer-cache-state")) else {
        return 0.;
    };
    // la plage en cache qui contient la position actuelle (JSON : "seekable-ranges":[{"start":…,"end":…}])
    let mut best = 0.;
    for range in state.split("\"start\":").skip(1) {
        let start: f64 = range.split(|c| c == ',' || c == '}').next().and_then(|v| v.parse().ok()).unwrap_or(f64::MAX);
        let end: f64 = range
            .split("\"end\":")
            .nth(1)
            .and_then(|e| e.split(|c| c == ',' || c == '}').next())
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.);
        if start <= pos && pos <= end + 1. {
            best = pos - start;
        }
    }
    best
}

fn fmt_rate(bits_per_s: f64) -> String {
    if bits_per_s >= 1e6 { format!("{:.1} Mb/s", bits_per_s / 1e6) } else { format!("{:.0} kb/s", bits_per_s / 1e3) }
}

struct Player {
    focus: FocusHandle,
    /// Chaîne de shaders GLSL active (chemins mpv, dans l'ordre).
    active_shaders: Vec<String>,
    /// Shaders intégrés au binaire (dossier shaders/ du projet).
    available_shaders: Vec<String>,
    show_stats: bool,
    /// Affiche les stats dans le terminal (variable d'environnement PLAYER_STATS=1).
    log_stats: bool,
    stats: Vec<(&'static str, String)>,
    stat_sample: Option<StatSample>,
    ui_frames: u64,
    redraws: u64,
    mpv: Option<Arc<Mpv>>,
    error: Option<SharedString>,
    frame: Option<Arc<RenderImage>>,
    st: Status,
    tracks: Vec<Track>,
    menu: Menu,
    recents: Vec<String>,
    show_remaining: bool,

    // --- auto-masquage des contrôles
    last_activity: Instant,
    controls_visible: bool,
    hovering_controls: bool,
    /// La souris est sortie de la fenêtre : les contrôles se masquent aussitôt.
    mouse_outside: bool,
    /// Pause différée d'un simple clic sur la vidéo (annulée par un double clic).
    pending_click: Option<gpui::Task<()>>,

    // --- barre de progression / volume
    seek_bounds: Rc<Cell<Bounds<Pixels>>>,
    vol_bounds: Rc<Cell<Bounds<Pixels>>>,
    seek_hover_x: Option<Pixels>,
    /// Position (0..1) pendant qu'on fait glisser la barre de progression.
    scrubbing: Option<f32>,
    dragging_volume: bool,

    // --- retours visuels
    flash: Option<(usize, Flash, Instant)>,
    flash_seq: usize,
    osd: Option<(SharedString, Instant)>,

    /// Clic enfoncé sur la barre du haut : le prochain mouvement déplace la fenêtre.
    should_move: bool,
    /// Taille de la fenêtre avant le plein écran, rétablie à la sortie (sinon GPUI
    /// perd la marge des décorations : 16 px de moins à chaque aller-retour).
    windowed_size: Option<Size<Pixels>>,
    was_fullscreen: bool,
    /// Mesure de l'utilisation GPU, ouverte au premier affichage des statistiques.
    gpu: Option<Option<gpu::Gpu>>,
    /// MPRIS + anti-veille.
    desktop: Option<desktop::Desktop>,
    /// Dernières générations vues (pistes, fichier) : relire quand elles changent.
    tracks_gen: u64,
    file_gen: u64,
    ticks: u32,
    _tasks: Vec<gpui::Task<()>>,
}

impl Player {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus);

        // mpv signale les nouvelles images et les changements d'état depuis ses threads.
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Change>();
        let (mpv, error) = match Mpv::new(
            move |c| {
                let _ = tx.unbounded_send(c);
            },
            wayland_window(window),
        ) {
            Ok(m) => (Some(Arc::new(m)), None),
            Err(e) => (None, Some(format!("Impossible de démarrer mpv : {e}").into())),
        };

        let desktop = mpv.clone().map(desktop::Desktop::start);
        let frames = cx.spawn_in(window, async move |this, cx| {
            while let Some(first) = rx.next().await {
                // on regroupe les notifications en attente
                let mut pending = vec![first];
                while let Ok(c) = rx.try_recv() {
                    pending.push(c);
                }
                let r = this.update_in(cx, |this, window, cx| {
                    if pending.contains(&Change::Frame) {
                        this.show_new_frame(window, cx);
                    }
                    if pending.contains(&Change::State) {
                        if this.sync_state(window, cx) {
                            cx.notify();
                        }
                        if let Some(d) = &this.desktop {
                            d.update();
                        }
                    }
                    if pending.contains(&Change::Seeked)
                        && let Some(d) = &this.desktop
                    {
                        d.seeked();
                    }
                });
                if r.is_err() {
                    break;
                }
            }
        });
        let ticker = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(150)).await;
                if this.update_in(cx, |this, window, cx| this.tick(window, cx)).is_err() {
                    break;
                }
            }
        });
        // Mémorise la position si l'appli est quittée (reprise au prochain lancement).
        cx.on_app_quit(|this, _| {
            if let Some(m) = &this.mpv {
                m.save_position();
            }
            async {}
        })
        .detach();

        if let Err(e) = shaders::install() {
            eprintln!("Extraction des shaders impossible : {e}");
        }
        let active_shaders = shaders::load_active();
        if let Some(m) = &mpv
            && m.supports_shaders()
        {
            m.set_shaders(&active_shaders);
        }

        let mut this = Self {
            focus,
            active_shaders,
            available_shaders: shaders::available(),
            show_stats: false,
            log_stats: std::env::var_os("PLAYER_STATS").is_some(),
            stats: Vec::new(),
            stat_sample: None,
            ui_frames: 0,
            redraws: 0,
            mpv,
            error,
            frame: None,
            st: Status { idle: true, volume: 100., speed: 1., ..Default::default() },
            tracks: Vec::new(),
            menu: Menu::Closed,
            recents: recent::load(),
            show_remaining: false,
            last_activity: Instant::now(),
            controls_visible: true,
            hovering_controls: false,
            mouse_outside: false,
            pending_click: None,
            seek_bounds: Rc::default(),
            vol_bounds: Rc::default(),
            seek_hover_x: None,
            scrubbing: None,
            dragging_volume: false,
            flash: None,
            flash_seq: 0,
            osd: None,
            should_move: false,
            windowed_size: None,
            was_fullscreen: false,
            gpu: None,
            desktop,
            tracks_gen: 0,
            file_gen: 0,
            ticks: 0,
            _tasks: vec![frames, ticker],
        };
        let args: Vec<String> = std::env::args().skip(1).collect();
        if args.iter().any(|a| a == "--fullscreen" || a == "-f") {
            window.toggle_fullscreen();
        }
        if let Some(arg) = args.into_iter().find(|a| !a.starts_with('-')) {
            let source = std::fs::canonicalize(&arg)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or(arg);
            this.load(&source, window, cx);
        }
        this
    }

    // ------------------------------------------------------------------ mpv

    fn show_new_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // mode direct : la sous-surface vidéo a bougé, GPUI doit valider sa position
        if self.mpv.as_ref().is_some_and(|m| m.is_direct()) {
            window.refresh();
            return;
        }
        let Some(f) = self.mpv.as_ref().and_then(|m| m.take_frame()) else { return };
        let Some(buf) = image::RgbaImage::from_raw(f.width, f.height, f.bgra) else { return };
        let new = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(buf)]));
        // Libère la texture GPU de la frame précédente.
        if let Some(old) = self.frame.replace(new) {
            cx.drop_image(old, Some(window));
        }
        self.ui_frames += 1;
        cx.notify();
    }

    /// Recalcule les statistiques (environ deux fois par seconde quand elles sont affichées).
    fn update_stats(&mut self, window: &Window) {
        let Some(m) = &self.mpv else { return };
        let now = Instant::now();
        let rs = m.render_stats();
        let (rss, cpu_ticks, threads) = proc_self();
        let prev = self.stat_sample.replace(StatSample {
            at: now,
            mpv_frames: rs.frames,
            ui_frames: self.ui_frames,
            redraws: self.redraws,
            cpu_ticks,
        });
        let Some(prev) = prev else { return };
        let dt = (now - prev.at).as_secs_f64().max(1e-3);
        let per_s = |a: u64, b: u64| a.saturating_sub(b) as f64 / dt;
        let clk = 100.; // sysconf(_SC_CLK_TCK) vaut 100 sous Linux

        let gs = |k: &str| m.get_string(k).unwrap_or_else(|| "—".into());
        let gf = |k: &str| m.get_f64(k);
        let gi = |k: &str| m.get_i64(k).unwrap_or(0);
        let hw = gs("hwdec-current");
        let gpu_line = match self.gpu.get_or_insert_with(gpu::Gpu::open) {
            None => "non mesurable".to_string(),
            Some(g) => {
                let u = g.sample();
                let mo = |b: u64| b as f64 / 1048576.;
                let mut parts = Vec::new();
                if let Some(sm) = u.process {
                    parts.push(format!("lecteur {sm} %"));
                }
                parts.push(format!("total {} %", u.total));
                if let Some(d) = u.decoder {
                    parts.push(format!("décodeur vidéo {d} %"));
                }
                match (u.process_vram, u.vram) {
                    (Some(p), Some((used, tot))) => parts.push(format!(
                        "VRAM {:.0} Mo (total {:.1}/{:.0} Go)",
                        mo(p),
                        mo(used) / 1024.,
                        mo(tot) / 1024.
                    )),
                    (None, Some((used, tot))) => {
                        parts.push(format!("VRAM {:.1}/{:.0} Go", mo(used) / 1024., mo(tot) / 1024.))
                    }
                    _ => {}
                }
                parts.join(" · ")
            }
        };
        let vp = window.viewport_size();
        let sf = window.scale_factor();

        let mut v: Vec<(&'static str, String)> = vec![
            ("Fichier", format!("{} ({})", gs("filename"), gs("file-format"))),
            (
                "Vidéo",
                format!(
                    "{} · {}×{} · {}",
                    gs("video-format"),
                    gi("video-params/w"),
                    gi("video-params/h"),
                    gs("video-params/pixelformat")
                ),
            ),
            (
                "Images/s",
                format!(
                    "source {:.2} · affichées {:.1}",
                    gf("container-fps").unwrap_or(0.),
                    gf("estimated-vf-fps").unwrap_or(0.)
                ),
            ),
            (
                "Moteur",
                format!("{} · shaders : {}", m.backend(), self.shaders_label()),
            ),
            ("Décodage", if hw == "no" || hw == "—" { "logiciel (CPU)".into() } else { format!("matériel ({hw})") }),
            (
                "Images perdues",
                format!("{} affichage · {} décodeur", gi("frame-drop-count"), gi("decoder-frame-drop-count")),
            ),
            (
                "Débit",
                format!(
                    "vidéo {} · audio {}",
                    gf("video-bitrate").map(fmt_rate).unwrap_or("—".into()),
                    gf("audio-bitrate").map(fmt_rate).unwrap_or("—".into())
                ),
            ),
            (
                "Audio",
                format!(
                    "{} · {} Hz · {} canaux",
                    gs("audio-codec-name"),
                    gi("audio-params/samplerate"),
                    gi("audio-params/channel-count")
                ),
            ),
            ("Sync A/V", format!("{:+.1} ms", gf("avsync").unwrap_or(0.) * 1000.)),
            (
                "Cache",
                format!(
                    "{:.0} s en avance · {:.0} s en arrière · {:.0} Mo · {}",
                    gf("demuxer-cache-duration").unwrap_or(0.),
                    cache_behind(m),
                    m.get_string("demuxer-cache-state").and_then(|s| json_number(&s, "total-bytes")).unwrap_or(0.)
                        / 1048576.,
                    fmt_rate(gf("cache-speed").unwrap_or(0.) * 8.)
                ),
            ),
            (
                "Rendu mpv",
                format!(
                    "{}×{} · rendu+synchro {:.1} ms · {} {:.1} ms · {:.1} img/s",
                    rs.width,
                    rs.height,
                    rs.render_ms,
                    if m.is_direct() { "présentation" } else { "copie" },
                    rs.copy_ms,
                    per_s(rs.frames, prev.mpv_frames)
                ),
            ),
            ("GPU", gpu_line),
            (
                "Interface",
                format!(
                    "{:.0}×{:.0} (×{sf}) · {:.1} img vidéo/s · {:.1} redessins/s",
                    vp.width / px(1.),
                    vp.height / px(1.),
                    per_s(self.ui_frames, prev.ui_frames),
                    per_s(self.redraws, prev.redraws)
                ),
            ),
            (
                "Processus",
                format!(
                    "RAM {:.0} Mo · CPU {:.0} % · {} threads",
                    rss as f64 / 1048576.,
                    per_s(cpu_ticks, prev.cpu_ticks) / clk * 100.,
                    threads
                ),
            ),
        ];
        if cfg!(debug_assertions) {
            v.push(("Build", "debug (lent : utilise --release)".into()));
        }
        if self.log_stats {
            let keys = ["Moteur", "Images perdues", "Interface", "GPU", "Processus"];
            let line: Vec<String> =
                v.iter().filter(|(k, _)| keys.contains(k)).map(|(k, val)| format!("{k}: {val}")).collect();
            eprintln!("[stats] fullscreen={} | {}", window.is_fullscreen(), line.join(" | "));
        }
        self.stats = v;
    }

    fn clear_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(old) = self.frame.take() {
            cx.drop_image(old, Some(window));
        }
    }

    /// Appelé toutes les 150 ms : relit l'état de mpv, gère l'auto-masquage.
    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ticks = self.ticks.wrapping_add(1);
        let fullscreen = window.is_fullscreen();
        if fullscreen != self.was_fullscreen {
            self.was_fullscreen = fullscreen;
            if !fullscreen
                && let Some(size) = self.windowed_size
                && window.viewport_size() != size
            {
                window.resize(size);
            }
        } else if !fullscreen && !window.is_maximized() {
            self.windowed_size = Some(window.viewport_size());
        }
        let mut changed = false;

        changed |= self.sync_state(window, cx);

        if (self.show_stats || self.log_stats) && self.ticks % 4 == 0 && !self.st.idle {
            self.update_stats(window);
            changed |= self.show_stats;
        }

        let visible = self.wants_controls();
        if visible != self.controls_visible {
            self.controls_visible = visible;
            if !visible {
                self.seek_hover_x = None;
            }
            changed = true;
        }
        if self.flash.as_ref().is_some_and(|f| f.2.elapsed() > Duration::from_millis(700)) {
            self.flash = None;
            changed = true;
        }
        if self.osd.as_ref().is_some_and(|o| o.1.elapsed() > Duration::from_millis(1200)) {
            self.osd = None;
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    /// Recopie l'état de mpv (tenu à jour par ses notifications, sans appel à mpv).
    /// Renvoie `true` s'il faut redessiner : la position n'est prise en compte qu'à la
    /// seconde près, et seulement si les contrôles sont visibles.
    fn sync_state(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(m) = self.mpv.clone() else { return false };
        let ps = m.state();
        let st = Status {
            idle: ps.idle,
            pos: ps.pos,
            duration: ps.duration,
            paused: ps.paused,
            volume: ps.volume,
            muted: ps.muted,
            speed: ps.speed,
            title: ps.title,
            buffering: ps.paused_for_cache || ps.seeking && ps.core_idle,
            video_ready: ps.video_ready,
            cache_end: ps.cache_end,
        };
        if st.idle && !self.st.idle {
            self.clear_frame(window, cx);
        }
        if ps.tracks_gen != self.tracks_gen {
            self.tracks_gen = ps.tracks_gen;
            self.tracks = m.tracks();
        }
        // cache arrière : recalculé à chaque fichier, puis toutes les ~5 s (débit estimé)
        if ps.file_gen != self.file_gen || (self.ticks % 33 == 0 && !st.idle) {
            self.file_gen = ps.file_gen;
            m.limit_back_cache();
        }
        if st == self.st {
            return false;
        }
        let without_time = |s: &Status| Status { pos: 0., cache_end: 0., ..s.clone() };
        let seconds = |s: &Status| (s.pos.floor(), s.cache_end.floor());
        let shown = self.controls_visible || st.idle || self.show_stats;
        let redraw = without_time(&st) != without_time(&self.st) || (shown && seconds(&st) != seconds(&self.st));
        self.st = st;
        redraw
    }

    fn wants_controls(&self) -> bool {
        self.st.idle
            || self.st.paused && !self.mouse_outside
            || self.menu != Menu::Closed
            || self.scrubbing.is_some()
            || self.dragging_volume
            || self.hovering_controls
            || self.last_activity.elapsed() < HIDE_AFTER
    }

    fn poke(&mut self, cx: &mut Context<Self>) {
        self.last_activity = Instant::now();
        if !self.controls_visible {
            self.controls_visible = true;
            cx.notify();
        }
    }

    fn load(&mut self, source: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.mpv.clone() else { return };
        self.clear_frame(window, cx);
        match m.load(source) {
            Ok(()) => {
                self.error = None;
                self.st.idle = false;
                if source != TEST_PATTERN {
                    self.recents = recent::push(source);
                }
            }
            Err(e) => self.error = Some(e.into()),
        }
        self.menu = Menu::Closed;
        self.poke(cx);
        cx.notify();
    }

    fn osd(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.osd = Some((text.into(), Instant::now()));
        cx.notify();
    }

    fn flash(&mut self, kind: Flash, cx: &mut Context<Self>) {
        self.flash_seq += 1;
        self.flash = Some((self.flash_seq, kind, Instant::now()));
        cx.notify();
    }

    fn seek_to_fraction(&mut self, f: f32, fast: bool) {
        if let Some(m) = &self.mpv {
            m.seek_percent(f as f64 * 100., fast);
        }
    }

    fn fraction_at(bounds: Bounds<Pixels>, x: Pixels) -> f32 {
        if bounds.size.width <= px(0.) {
            return 0.;
        }
        ((x - bounds.origin.x) / bounds.size.width).clamp(0., 1.)
    }

    fn set_volume(&mut self, v: f64, cx: &mut Context<Self>) {
        if let Some(m) = &self.mpv {
            let v = v.clamp(0., 130.);
            m.set_f64("volume", v);
            if v > 0. {
                m.set_flag("mute", false);
            }
            self.st.volume = v;
            self.st.muted = false;
            cx.notify();
        }
    }

    // -------------------------------------------------------------- actions

    fn play_pause(&mut self, _: &PlayPause, _: &mut Window, cx: &mut Context<Self>) {
        if self.st.idle {
            return;
        }
        if let Some(m) = &self.mpv {
            m.toggle_pause();
            self.st.paused = !self.st.paused;
            let f = if self.st.paused { Flash::Pause } else { Flash::Play };
            self.flash(f, cx);
        }
    }
    fn seek_by(&mut self, secs: f64, cx: &mut Context<Self>) {
        if self.st.idle {
            return;
        }
        if let Some(m) = &self.mpv {
            m.seek_relative(secs);
            self.flash(if secs < 0. { Flash::Back } else { Flash::Fwd }, cx);
            self.poke(cx);
        }
    }
    fn seek_back5(&mut self, _: &SeekBack5, _: &mut Window, cx: &mut Context<Self>) {
        self.seek_by(-5., cx)
    }
    fn seek_fwd5(&mut self, _: &SeekFwd5, _: &mut Window, cx: &mut Context<Self>) {
        self.seek_by(5., cx)
    }
    fn seek_back10(&mut self, _: &SeekBack10, _: &mut Window, cx: &mut Context<Self>) {
        self.seek_by(-10., cx)
    }
    fn seek_fwd10(&mut self, _: &SeekFwd10, _: &mut Window, cx: &mut Context<Self>) {
        self.seek_by(10., cx)
    }
    fn volume_up(&mut self, _: &VolumeUp, _: &mut Window, cx: &mut Context<Self>) {
        self.set_volume(self.st.volume + 5., cx);
        self.osd(format!("Volume {:.0} %", self.st.volume), cx);
    }
    fn volume_down(&mut self, _: &VolumeDown, _: &mut Window, cx: &mut Context<Self>) {
        self.set_volume(self.st.volume - 5., cx);
        self.osd(format!("Volume {:.0} %", self.st.volume), cx);
    }
    fn toggle_mute(&mut self, _: &ToggleMute, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(m) = &self.mpv {
            self.st.muted = !self.st.muted;
            m.set_flag("mute", self.st.muted);
            self.osd(if self.st.muted { "Son coupé" } else { "Son activé" }, cx);
        }
    }
    fn toggle_fullscreen(&mut self, _: &ToggleFullscreen, window: &mut Window, _: &mut Context<Self>) {
        window.toggle_fullscreen();
    }
    fn escape(&mut self, _: &Escape, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu != Menu::Closed {
            self.menu = Menu::Closed;
            cx.notify();
        } else if window.is_fullscreen() {
            window.toggle_fullscreen();
        }
    }
    fn cycle_subs(&mut self, _: &CycleSubs, _: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = &self.mpv else { return };
        let _ = m.command(&["cycle", "sub"]);
        self.tracks = m.tracks();
        let label = self
            .tracks
            .iter()
            .find(|t| t.kind == TrackKind::Sub && t.selected)
            .map(|t| t.label.clone())
            .unwrap_or_else(|| "désactivés".into());
        self.osd(format!("Sous-titres : {label}"), cx);
    }
    fn open_file(&mut self, _: &OpenFile, window: &mut Window, cx: &mut Context<Self>) {
        // Sous Wayland, passe par le portail XDG (sélecteur de fichiers du bureau).
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Ouvrir une vidéo".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await
                && let Some(path) = paths.first()
            {
                let path = path.to_string_lossy().into_owned();
                let _ = this.update_in(cx, |this, window, cx| this.load(&path, window, cx));
            }
        })
        .detach();
    }
    /// GPUI n'a pas de champ texte prêt à l'emploi : on lit l'URL du presse-papiers.
    fn paste_url(&mut self, _: &PasteUrl, window: &mut Window, cx: &mut Context<Self>) {
        let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
        let url = text.trim().to_string();
        if url.is_empty() || url.contains('\n') {
            self.osd("Copie d'abord une URL (YouTube, lien direct…)", cx);
        } else {
            self.load(&url, window, cx);
        }
    }
    fn close_media(&mut self, _: &CloseMedia, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(m) = &self.mpv {
            m.save_position();
            let _ = m.command(&["stop"]);
        }
        self.st.idle = true;
        self.recents = recent::load();
        self.clear_frame(window, cx);
        cx.notify();
    }
    /// Applique une chaîne de shaders, la mémorise et l'annonce.
    fn apply_shaders(&mut self, list: Vec<String>, cx: &mut Context<Self>) {
        if let Some(m) = &self.mpv {
            m.set_shaders(&list);
        }
        shaders::save_active(&list);
        self.active_shaders = list;
        let label = self.shaders_label();
        self.osd(format!("Shaders : {label}"), cx);
    }

    fn shaders_label(&self) -> String {
        match (self.active_shaders.len(), shaders::preset_name(&self.active_shaders)) {
            (0, _) => "aucun".into(),
            (_, Some(name)) => name.into(),
            (1, None) => shaders::short_name(&self.active_shaders[0]),
            (n, None) => format!("combinaison de {n}"),
        }
    }

    fn toggle_stats(&mut self, _: &ToggleStats, window: &mut Window, cx: &mut Context<Self>) {
        self.show_stats = !self.show_stats;
        if self.show_stats {
            self.stat_sample = None;
            self.update_stats(window);
        }
        cx.notify();
    }
    fn quit(&mut self, _: &Quit, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(m) = &self.mpv {
            m.save_position();
        }
        cx.quit();
    }

    /// Touches non liées à une action : 0-9 (aller à 0-90 %), < et > (vitesse).
    fn on_key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        if k.modifiers.control || k.modifiers.alt || k.modifiers.platform || self.st.idle {
            return;
        }
        let Some(ch) = k.key_char.as_deref().and_then(|c| c.chars().next()) else { return };
        match ch {
            '0'..='9' => {
                let f = ch.to_digit(10).unwrap() as f32 / 10.;
                self.seek_to_fraction(f, false);
                self.poke(cx);
            }
            '<' | '>' => {
                let i = SPEEDS.iter().position(|s| (s - self.st.speed).abs() < 1e-3).unwrap_or(3);
                let i = if ch == '<' { i.saturating_sub(1) } else { (i + 1).min(SPEEDS.len() - 1) };
                if let Some(m) = &self.mpv {
                    m.set_f64("speed", SPEEDS[i]);
                    self.st.speed = SPEEDS[i];
                }
                self.osd(format!("Vitesse : {}", fmt_speed(SPEEDS[i])), cx);
            }
            _ => {}
        }
    }

    /// Mouvements / relâchements de souris captés au niveau de la fenêtre entière
    /// (même au-dessus des contrôles) : activité, glisser de la barre et du volume.
    fn on_global_mouse_move(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        self.mouse_outside = false;
        self.poke(cx);
        if e.pressed_button != Some(MouseButton::Left) {
            return;
        }
        if self.scrubbing.is_some() {
            let f = Self::fraction_at(self.seek_bounds.get(), e.position.x);
            if self.scrubbing.is_some_and(|old| (old - f).abs() > 0.002) {
                self.scrubbing = Some(f);
                self.seek_hover_x = Some(e.position.x);
                self.seek_to_fraction(f, true);
                cx.notify();
            }
        } else if self.dragging_volume {
            let f = Self::fraction_at(self.vol_bounds.get(), e.position.x);
            self.set_volume(f as f64 * 100., cx);
        }
    }

    /// La souris quitte la fenêtre : on masque les contrôles tout de suite (sauf menu
    /// ouvert ou glisser en cours). Une touche du clavier les réaffiche brièvement.
    fn on_mouse_exit(&mut self, cx: &mut Context<Self>) {
        self.mouse_outside = true;
        self.hovering_controls = false;
        self.seek_hover_x = None;
        self.last_activity = Instant::now() - HIDE_AFTER;
        let visible = self.wants_controls();
        if visible != self.controls_visible {
            self.controls_visible = visible;
            cx.notify();
        }
    }

    fn on_global_mouse_up(&mut self, _: &MouseUpEvent, cx: &mut Context<Self>) {
        if let Some(f) = self.scrubbing.take() {
            self.seek_to_fraction(f, false); // position exacte au relâchement
            self.st.pos = f as f64 * self.st.duration;
            cx.notify();
        }
        if self.dragging_volume {
            self.dragging_volume = false;
            cx.notify();
        }
        self.should_move = false;
    }
}

// ====================================================================== vue

fn icon(i: Icon, sz: f32) -> gpui::Svg {
    svg().path(i.path()).size(px(sz)).flex_none().text_color(white())
}

/// Bouton rond avec une icône, façon YouTube.
fn icon_button(id: impl Into<gpui::ElementId>, i: Icon, sz: f32) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(sz + 16.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .hover(|s| s.bg(white().opacity(0.12)))
        .active(|s| s.bg(white().opacity(0.2)))
        .child(icon(i, sz))
}

/// Bouton « reculer / avancer de 10 s » : flèche circulaire + « 10 » au centre.
fn skip_button(id: &'static str, i: Icon) -> Stateful<Div> {
    icon_button(id, i, 26.).relative().child(
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .pt(px(3.))
            .text_size(px(8.5))
            .font_weight(FontWeight::BOLD)
            .child("10"),
    )
}

/// Bouton rond de la barre de titre. On stoppe la propagation du clic souris
/// pour que la barre de titre ne lance pas un déplacement de fenêtre.
fn window_button(id: &'static str, i: Icon, hover_bg: Option<Hsla>) -> Stateful<Div> {
    let hover_bg = hover_bg.unwrap_or(white().opacity(0.12));
    div()
        .id(id)
        .size(px(26.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(icon(i, 14.).text_color(white().opacity(0.75)))
}

fn pill_button(id: &'static str, i: Icon, label: &'static str, primary: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .px_5()
        .py_3()
        .rounded_lg()
        .cursor_pointer()
        .font_weight(FontWeight::SEMIBOLD)
        .map(|d| if primary { d.bg(accent()) } else { d.bg(white().opacity(0.1)) })
        .hover(|s| s.opacity(0.85))
        .active(|s| s.opacity(0.7))
        .child(icon(i, 20.))
        .child(label)
}

impl Player {
    /// `corners` : rayon des coins arrondis du bas de la fenêtre, et quels coins.
    fn video_layer(&self, corners: (f32, bool, bool), cx: &mut Context<Self>) -> impl IntoElement {
        // Indique à mpv où se trouve la zone vidéo (position + taille, à chaque rendu).
        let mpv = self.mpv.clone();
        let placement = canvas(
            move |b, window, _| {
                if let Some(m) = &mpv {
                    m.set_video_rect(subsurface::Placement {
                        x: b.origin.x / px(1.),
                        y: b.origin.y / px(1.),
                        w: b.size.width / px(1.),
                        h: b.size.height / px(1.),
                        scale: window.scale_factor(),
                        radius: corners.0,
                        round_left: corners.1,
                        round_right: corners.2,
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        div()
            .id("video")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, e: &ClickEvent, window, cx| {
                if this.menu != Menu::Closed {
                    this.menu = Menu::Closed;
                    cx.notify();
                    return;
                }
                if this.st.idle || e.is_right_click() {
                    return;
                }
                // simple clic : lecture/pause, mais seulement après le délai du double clic ;
                // double clic : plein écran, sans toucher à la lecture.
                if e.click_count() >= 2 {
                    this.pending_click = None; // annule la pause du 1er clic
                    window.toggle_fullscreen();
                    return;
                }
                this.pending_click = Some(cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(DOUBLE_CLICK).await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.pending_click = None;
                        this.play_pause(&PlayPause, window, cx);
                    });
                }));
            }))
            .child(placement)
            .children(self.frame.clone().map(|f| img(f).size_full().object_fit(ObjectFit::Contain)))
    }

    fn welcome(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let recents = self.recents.iter().enumerate().map(|(i, src)| {
            let (load_src, del_src) = (src.clone(), src.clone());
            div()
                .id(("recent", i))
                .group("recent")
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .py_2()
                .rounded_md()
                .cursor_pointer()
                .hover(|s| s.bg(white().opacity(0.08)))
                .on_click(cx.listener(move |this, _, window, cx| this.load(&load_src, window, cx)))
                .child(icon(Icon::History, 20.).text_color(white().opacity(0.6)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().truncate().child(recent::display_name(src)))
                        .child(div().truncate().text_xs().text_color(white().opacity(0.5)).child(recent::location(src))),
                )
                .child(
                    div()
                        .id(("recent-del", i))
                        .invisible()
                        .group_hover("recent", |s| s.visible())
                        .p_1()
                        .rounded_full()
                        .hover(|s| s.bg(white().opacity(0.15)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.recents = recent::remove(&del_src);
                            cx.notify();
                        }))
                        .child(icon(Icon::Close, 16.).text_color(white().opacity(0.6))),
                )
        });

        div()
            .id("welcome")
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(linear_gradient(
                160.,
                linear_color_stop(rgb(0x1a1220), 0.),
                linear_color_stop(rgb(0x0b0b0e), 1.),
            ))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_6()
            .p_8()
            .child(icon(Icon::PlayCircle, 72.).text_color(accent()))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .child(div().text_3xl().font_weight(FontWeight::BOLD).child("Lecteur"))
                    .child(
                        div()
                            .text_color(white().opacity(0.6))
                            .child("Glisse une vidéo dans la fenêtre, ou :"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap_3()
                    .child(
                        pill_button("open", Icon::Folder, "Ouvrir un fichier", true)
                            .on_click(cx.listener(|this, _, w, cx| this.open_file(&OpenFile, w, cx))),
                    )
                    .child(
                        pill_button("url", Icon::Link, "Coller une URL", false)
                            .on_click(cx.listener(|this, _, w, cx| this.paste_url(&PasteUrl, w, cx))),
                    )
                    .child(
                        pill_button("pattern", Icon::PlayCircle, "Mire de test", false)
                            .on_click(cx.listener(|this, _, w, cx| this.load(TEST_PATTERN, w, cx))),
                    ),
            )
            .children(self.error.clone().map(|e| div().text_color(rgb(0xff8a8a)).child(e)))
            .when(!self.recents.is_empty(), |d| {
                d.child(
                    div()
                        .w_full()
                        .max_w(px(560.))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .px_3()
                                .pb_1()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(white().opacity(0.5))
                                .child("REPRENDRE LA LECTURE"),
                        )
                        .child(
                            div()
                                .id("recent-list")
                                .max_h(px(260.))
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .children(recents),
                        ),
                )
            })
            .child(
                div()
                    .text_xs()
                    .text_color(white().opacity(0.35))
                    .child("Ctrl+O ouvrir · Ctrl+V coller une URL · Ctrl+Q quitter"),
            )
    }

    /// En plein écran (pas de barre de titre) : le titre s'affiche en surimpression.
    fn fullscreen_title(&self) -> impl IntoElement {
        div()
            .id("fs-title")
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h(px(80.))
            .px_6()
            .pt_4()
            .bg(linear_gradient(
                180.,
                linear_color_stop(black().opacity(0.75), 0.),
                linear_color_stop(transparent_black(), 1.),
            ))
            .child(div().truncate().text_xl().font_weight(FontWeight::SEMIBOLD).child(self.st.title.clone()))
    }

    /// Barre de titre de la fenêtre (comme avant) : glisser pour déplacer,
    /// double-clic pour maximiser, clic droit pour le menu du compositeur.
    fn titlebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let controls = window.window_controls();
        let title = if self.st.idle || self.st.title.is_empty() { "Lecteur".to_string() } else { self.st.title.clone() };

        div()
            .id("titlebar")
            .h(px(38.))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .pl_4()
            .pr_2()
            .bg(rgb(0x18181b))
            .border_b_1()
            .border_color(rgb(0x2c2c31))
            .text_color(white())
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.should_move = true))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.should_move = false))
            .on_mouse_down_out(cx.listener(|this, _, _, _| this.should_move = false))
            .on_mouse_move(cx.listener(|this, _, window, _| {
                if this.should_move {
                    this.should_move = false;
                    window.start_window_move();
                }
            }))
            .on_click(|e, window, _| {
                if e.is_right_click() {
                    window.show_window_menu(e.position());
                } else if e.click_count() == 2 {
                    window.zoom_window();
                }
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(icon(Icon::PlayCircle, 16.).text_color(accent()))
                    .child(div().truncate().text_sm().text_color(white().opacity(0.7)).child(title)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap_1()
                    .when(controls.fullscreen, |d| {
                        d.child(window_button("w-fullscreen", Icon::Fullscreen, None).on_click(|_, w, _| w.toggle_fullscreen()))
                    })
                    .when(controls.minimize, |d| {
                        d.child(window_button("w-min", Icon::Minimize, None).on_click(|_, w, _| w.minimize_window()))
                    })
                    .when(controls.maximize, |d| {
                        let i = if window.is_maximized() { Icon::Restore } else { Icon::Maximize };
                        d.child(window_button("w-max", i, None).on_click(|_, w, _| w.zoom_window()))
                    })
                    .child(
                        window_button("w-close", Icon::Close, Some(rgb(0xe5484d).into()))
                            .on_click(|_, w, _| w.remove_window()),
                    ),
            )
    }

    fn seek_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let st = &self.st;
        let dur = st.duration.max(0.001);
        let played = self.scrubbing.unwrap_or((st.pos / dur).clamp(0., 1.) as f32);
        let cached = (st.cache_end / dur).clamp(0., 1.) as f32;
        let active = self.seek_hover_x.is_some() || self.scrubbing.is_some();
        let bounds = self.seek_bounds.get();
        let record = self.seek_bounds.clone();

        let tooltip = self.seek_hover_x.filter(|_| st.duration > 0.).map(|x| {
            let f = Self::fraction_at(bounds, x);
            // garde la bulle dans la fenêtre
            let left = (x - bounds.origin.x - px(32.)).max(px(0.)).min(bounds.size.width - px(64.));
            div()
                .absolute()
                .bottom(px(22.))
                .left(left)
                .w(px(64.))
                .flex()
                .justify_center()
                .child(
                    div()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(black().opacity(0.85))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(fmt_time(f as f64 * st.duration)),
                )
        });

        div()
            .id("seek")
            .relative()
            .w_full()
            .h(px(20.))
            .flex()
            .items_center()
            .cursor_pointer()
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                if !*h && this.scrubbing.is_none() {
                    this.seek_hover_x = None;
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                this.seek_hover_x = Some(e.position.x);
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    let f = Self::fraction_at(this.seek_bounds.get(), e.position.x);
                    this.scrubbing = Some(f);
                    this.seek_to_fraction(f, true);
                    cx.notify();
                }),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(if active { 6. } else { 4. }))
                    .rounded_full()
                    .bg(white().opacity(0.22))
                    .child(canvas(move |b, _, _| record.set(b), |_, _, _, _| {}).absolute().size_full())
                    .child(
                        div().absolute().top_0().left_0().h_full().w(relative(cached)).rounded_full().bg(white().opacity(0.3)),
                    )
                    .child(div().absolute().top_0().left_0().h_full().w(relative(played)).rounded_full().bg(accent())),
            )
            // pastille
            .when(active, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(3.))
                        .left(bounds.size.width * played - px(7.))
                        .size(px(14.))
                        .rounded_full()
                        .bg(accent()),
                )
            })
            .children(tooltip)
    }

    fn volume_control(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let v = if self.st.muted { 0. } else { (self.st.volume / 100.).clamp(0., 1.) as f32 };
        let vol_icon = match v {
            0.0 => Icon::VolumeOff,
            v if v < 0.5 => Icon::VolumeDown,
            _ => Icon::VolumeUp,
        };
        let record = self.vol_bounds.clone();
        div()
            .flex()
            .items_center()
            .child(icon_button("mute", vol_icon, 24.).on_click(cx.listener(|this, _, w, cx| this.toggle_mute(&ToggleMute, w, cx))))
            .child(
                div()
                    .id("volume")
                    .w(px(84.))
                    .h(px(20.))
                    .mr_2()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseDownEvent, _, cx| {
                            this.dragging_volume = true;
                            let f = Self::fraction_at(this.vol_bounds.get(), e.position.x);
                            this.set_volume(f as f64 * 100., cx);
                        }),
                    )
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(4.))
                            .rounded_full()
                            .bg(white().opacity(0.3))
                            .child(canvas(move |b, _, _| record.set(b), |_, _, _, _| {}).absolute().size_full())
                            .child(div().absolute().top_0().left_0().h_full().w(relative(v)).rounded_full().bg(white()))
                            .child(
                                div()
                                    .absolute()
                                    .top(px(-4.))
                                    .left(self.vol_bounds.get().size.width * v - px(6.))
                                    .size(px(12.))
                                    .rounded_full()
                                    .bg(white()),
                            ),
                    ),
            )
    }

    fn bottom_controls(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let st = &self.st;
        let subs_on = self.tracks.iter().any(|t| t.kind == TrackKind::Sub && t.selected);
        let has_subs = self.tracks.iter().any(|t| t.kind == TrackKind::Sub);
        let time = if self.show_remaining && st.duration > 0. {
            format!("-{} / {}", fmt_time(st.duration - st.pos), fmt_time(st.duration))
        } else {
            format!("{} / {}", fmt_time(st.pos), fmt_time(st.duration))
        };

        div()
            .id("controls")
            .occlude()
            .absolute()
            .bottom_0()
            .left_0()
            .w_full()
            .pt(px(56.))
            .px_4()
            .pb_2()
            .flex()
            .flex_col()
            .bg(linear_gradient(
                0.,
                linear_color_stop(black().opacity(0.85), 0.),
                linear_color_stop(transparent_black(), 1.),
            ))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.hovering_controls = *h;
                cx.notify();
            }))
            .child(self.seek_bar(cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        icon_button("play", if st.paused { Icon::Play } else { Icon::Pause }, 30.)
                            .on_click(cx.listener(|this, _, w, cx| this.play_pause(&PlayPause, w, cx))),
                    )
                    .child(skip_button("back10", Icon::Replay).on_click(cx.listener(|this, _, w, cx| this.seek_back10(&SeekBack10, w, cx))))
                    .child(skip_button("fwd10", Icon::Forward).on_click(cx.listener(|this, _, w, cx| this.seek_fwd10(&SeekFwd10, w, cx))))
                    .child(self.volume_control(cx))
                    .child(
                        div()
                            .id("time")
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .text_sm()
                            .hover(|s| s.bg(white().opacity(0.1)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_remaining = !this.show_remaining;
                                cx.notify();
                            }))
                            .child(time),
                    )
                    .child(div().flex_1())
                    .when(has_subs, |d| {
                        d.child(
                            icon_button("subs", Icon::Subtitles, 24.)
                                .relative()
                                .when(subs_on, |b| {
                                    b.child(div().absolute().bottom(px(6.)).left(px(12.)).w(px(16.)).h(px(3.)).rounded_full().bg(accent()))
                                })
                                .on_click(cx.listener(|this, _, w, cx| this.cycle_subs(&CycleSubs, w, cx))),
                        )
                    })
                    .child(icon_button("settings", Icon::Tune, 24.).on_click(cx.listener(|this, _, _, cx| {
                        this.menu = if this.menu == Menu::Closed { Menu::Main } else { Menu::Closed };
                        this.available_shaders = shaders::available();
                        if let Some(m) = &this.mpv {
                            this.tracks = m.tracks();
                        }
                        cx.notify();
                    })))
                    .child(
                        icon_button(
                            "fullscreen",
                            if window.is_fullscreen() { Icon::FullscreenExit } else { Icon::Fullscreen },
                            26.,
                        )
                        .on_click(|_, w, _| w.toggle_fullscreen()),
                    ),
            )
    }

    fn settings_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let item = |id: SharedString| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_3()
                .px_4()
                .py_2()
                .cursor_pointer()
                .hover(|s| s.bg(white().opacity(0.1)))
        };
        let header = |title: &'static str, cx: &mut Context<Self>| {
            item("menu-back".into())
                .border_b_1()
                .border_color(white().opacity(0.12))
                .mb_1()
                .font_weight(FontWeight::SEMIBOLD)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.menu = Menu::Main;
                    cx.notify();
                }))
                .child(icon(Icon::ChevronLeft, 20.))
                .child(title)
        };
        let check = |on: bool| div().size(px(20.)).flex_none().children(on.then(|| icon(Icon::Check, 20.)));

        let current = |kind| self.tracks.iter().find(|t| t.kind == kind && t.selected).map(|t| t.label.clone());
        let tracks_of = |kind| self.tracks.iter().filter(move |t| t.kind == kind).cloned().collect::<Vec<_>>();

        let body: Vec<AnyElement> = match self.menu {
            Menu::Closed => vec![],
            Menu::Main => {
                let row = |id: &'static str, i: Icon, label: &'static str, value: String, to: Menu, cx: &mut Context<Self>| {
                    item(id.into())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.menu = to;
                            cx.notify();
                        }))
                        .child(icon(i, 20.))
                        .child(div().flex_1().child(label))
                        .child(div().text_sm().text_color(white().opacity(0.6)).max_w(px(110.)).truncate().child(value))
                        .child(icon(Icon::ChevronRight, 18.).text_color(white().opacity(0.6)))
                        .into_any_element()
                };
                let stats_row = item("m-stats".into())
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.menu = Menu::Closed;
                        this.toggle_stats(&ToggleStats, w, cx);
                    }))
                    .child(icon(Icon::Tune, 20.))
                    .child(div().flex_1().child("Statistiques"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(white().opacity(0.6))
                            .child(if self.show_stats { "Affichées (I)" } else { "Masquées (I)" }),
                    )
                    .into_any_element();
                vec![
                    stats_row,
                    row("m-shaders", Icon::Tune, "Shaders", self.shaders_label(), Menu::Shaders, cx),
                    row("m-speed", Icon::PlayCircle, "Vitesse", fmt_speed(self.st.speed), Menu::Speed, cx),
                    row("m-audio", Icon::VolumeUp, "Audio", current(TrackKind::Audio).unwrap_or("—".into()), Menu::Audio, cx),
                    row(
                        "m-subs",
                        Icon::Subtitles,
                        "Sous-titres",
                        current(TrackKind::Sub).unwrap_or("Désactivés".into()),
                        Menu::Subs,
                        cx,
                    ),
                ]
            }
            Menu::Speed => {
                let mut v = vec![header("Vitesse de lecture", cx).into_any_element()];
                for (i, s) in SPEEDS.into_iter().enumerate() {
                    let on = (s - self.st.speed).abs() < 1e-3;
                    v.push(
                        item(format!("speed-{i}").into())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(m) = &this.mpv {
                                    m.set_f64("speed", s);
                                    this.st.speed = s;
                                }
                                this.menu = Menu::Closed;
                                cx.notify();
                            }))
                            .child(check(on))
                            .child(fmt_speed(s))
                            .into_any_element(),
                    );
                }
                v
            }
            Menu::Shaders => {
                let section = |t: &'static str| {
                    div()
                        .px_4()
                        .pt_2()
                        .pb_1()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(white().opacity(0.45))
                        .child(t)
                        .into_any_element()
                };
                let mut v = vec![header("Shaders", cx).into_any_element()];
                if !self.mpv.as_ref().is_some_and(|m| m.supports_shaders()) {
                    v.push(
                        div()
                            .px_4()
                            .py_2()
                            .text_color(rgb(0xffb86b))
                            .child("Rendu logiciel actif : les shaders nécessitent le rendu GPU (OpenGL).")
                            .into_any_element(),
                    );
                }
                v.push(section("PRÉRÉGLAGES"));
                v.push(
                    item("sh-none".into())
                        .on_click(cx.listener(|this, _, _, cx| this.apply_shaders(Vec::new(), cx)))
                        .child(check(self.active_shaders.is_empty()))
                        .child("Aucun")
                        .into_any_element(),
                );
                for (i, p) in shaders::PRESETS.iter().enumerate() {
                    let missing = p.missing(&self.available_shaders);
                    let on = p.paths() == self.active_shaders;
                    let el = div()
                        .id(SharedString::from(format!("sh-preset-{i}")))
                        .flex()
                        .gap_3()
                        .px_4()
                        .py_2()
                        .child(check(on))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(p.name)
                                .child(div().text_xs().text_color(white().opacity(0.5)).child(if missing.is_empty() {
                                    p.desc.to_string()
                                } else {
                                    format!("Fichiers manquants : {}", missing.join(", "))
                                })),
                        );
                    v.push(if missing.is_empty() {
                        el.cursor_pointer()
                            .hover(|s| s.bg(white().opacity(0.1)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.apply_shaders(shaders::PRESETS[i].paths(), cx)
                            }))
                            .into_any_element()
                    } else {
                        el.opacity(0.4).into_any_element()
                    });
                }
                v.push(section("COMBINER : AJOUTER / RETIRER"));
                if self.available_shaders.is_empty() {
                    v.push(
                        div()
                            .px_4()
                            .py_2()
                            .text_color(white().opacity(0.5))
                            .child("Aucun shader intégré (dossier shaders/ du projet vide)")
                            .into_any_element(),
                    );
                }
                for (i, file) in self.available_shaders.iter().enumerate() {
                    let path = shaders::mpv_path(file);
                    let pos = self.active_shaders.iter().position(|a| *a == path);
                    v.push(
                        item(format!("sh-file-{i}").into())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let mut list = this.active_shaders.clone();
                                if let Some(p) = list.iter().position(|a| *a == path) {
                                    list.remove(p);
                                } else {
                                    list.push(path.clone());
                                }
                                this.apply_shaders(list, cx);
                            }))
                            // case à cocher numérotée : l'ordre d'application compte
                            .child(
                                div()
                                    .size(px(20.))
                                    .flex_none()
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(white().opacity(0.4))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .when_some(pos, |d, p| d.bg(accent()).border_color(accent()).child((p + 1).to_string())),
                            )
                            .child(div().flex_1().min_w_0().truncate().child(shaders::short_name(file)))
                            .into_any_element(),
                    );
                }
                v
            }
            Menu::Audio | Menu::Subs => {
                let (kind, prop, title) = if self.menu == Menu::Audio {
                    (TrackKind::Audio, "aid", "Piste audio")
                } else {
                    (TrackKind::Sub, "sid", "Sous-titres")
                };
                let list = tracks_of(kind);
                let mut v = vec![header(title, cx).into_any_element()];
                if kind == TrackKind::Sub {
                    let none = !list.iter().any(|t| t.selected);
                    v.push(
                        item("sub-off".into())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(m) = &this.mpv {
                                    m.set_string("sid", "no");
                                    this.tracks = m.tracks();
                                }
                                this.menu = Menu::Closed;
                                cx.notify();
                            }))
                            .child(check(none))
                            .child("Désactivés")
                            .into_any_element(),
                    );
                }
                if list.is_empty() && kind == TrackKind::Audio {
                    v.push(div().px_4().py_2().text_color(white().opacity(0.5)).child("Aucune piste").into_any_element());
                }
                for t in list {
                    let id = t.id;
                    v.push(
                        item(format!("{prop}-{id}").into())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(m) = &this.mpv {
                                    m.set_string(prop, &id.to_string());
                                    this.tracks = m.tracks();
                                }
                                this.menu = Menu::Closed;
                                cx.notify();
                            }))
                            .child(check(t.selected))
                            .child(div().flex_1().min_w_0().truncate().child(t.label))
                            .into_any_element(),
                    );
                }
                v
            }
        };

        div()
            .id("menu")
            .occlude()
            .absolute()
            .bottom(px(76.))
            .right(px(16.))
            .w(px(if self.menu == Menu::Shaders { 380. } else { 300. }))
            .max_h(px(if self.menu == Menu::Shaders { 520. } else { 380. }))
            .overflow_y_scroll()
            .py_2()
            .rounded_xl()
            .bg(Hsla::from(rgb(0x1c1c1f)).opacity(0.96))
            .border_1()
            .border_color(white().opacity(0.08))
            .shadow_lg()
            .text_sm()
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.hovering_controls = *h;
                cx.notify();
            }))
            .children(body)
    }

    fn center_overlays(&self) -> impl IntoElement {
        // pas encore d'image : en mode direct, l'image n'est pas dans GPUI (`frame`), on demande à mpv
        let direct = self.mpv.as_ref().is_some_and(|m| m.is_direct());
        let no_picture = if direct { !self.st.video_ready } else { self.frame.is_none() };
        let loading = !self.st.idle && (self.st.buffering || no_picture) && self.error.is_none();
        let flash = self.flash.map(|(seq, kind, _)| {
            let i = match kind {
                Flash::Play => Icon::Play,
                Flash::Pause => Icon::Pause,
                Flash::Back => Icon::Replay,
                Flash::Fwd => Icon::Forward,
            };
            div()
                .size(px(76.))
                .rounded_full()
                .bg(black().opacity(0.55))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(i, 40.))
                .with_animation(("flash", seq), Animation::new(Duration::from_millis(600)), |el, t| {
                    el.opacity(1. - t).size(px(76. + 24. * t))
                })
        });

        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .when(loading, |d| {
                d.child(
                    icon(Icon::Spinner, 56.).with_animation(
                        "spinner",
                        Animation::new(Duration::from_millis(900)).repeat().with_easing(ease_in_out),
                        |s, t| s.with_transformation(Transformation::rotate(percentage(t))),
                    ),
                )
            })
            .when(!loading, |d| d.children(flash))
    }

    fn stats_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("stats")
            .occlude()
            .absolute()
            .top(px(16.))
            .left(px(16.))
            .w(px(470.))
            .max_w(relative(0.9))
            .p_3()
            .rounded_lg()
            .bg(black().opacity(0.78))
            .border_1()
            .border_color(white().opacity(0.1))
            .text_xs()
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mb_1()
                    .child(div().font_weight(FontWeight::BOLD).child("Statistiques"))
                    .child(
                        div()
                            .id("stats-close")
                            .p(px(2.))
                            .rounded_full()
                            .cursor_pointer()
                            .hover(|s| s.bg(white().opacity(0.15)))
                            .on_click(cx.listener(|this, _, w, cx| this.toggle_stats(&ToggleStats, w, cx)))
                            .child(icon(Icon::Close, 14.)),
                    ),
            )
            .when(self.stats.is_empty(), |d| d.child(div().text_color(white().opacity(0.6)).child("Mesure en cours…")))
            .children(self.stats.iter().map(|(k, v)| {
                div()
                    .flex()
                    .gap_2()
                    .child(div().w(px(100.)).flex_none().text_color(white().opacity(0.55)).child(*k))
                    .child(div().flex_1().min_w_0().child(v.clone()))
            }))
    }

    fn osd_view(&self) -> Option<impl IntoElement> {
        let (text, _) = self.osd.clone()?;
        Some(
            div().absolute().top(px(80.)).left_0().w_full().flex().justify_center().child(
                div()
                    .px_4()
                    .py_2()
                    .rounded_full()
                    .bg(black().opacity(0.75))
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(text),
            ),
        )
    }

    /// Écoute souris au niveau de la fenêtre, indépendamment de l'élément survolé.
    fn global_mouse_listener(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let e = entity.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        e.update(cx, |this, cx| this.on_global_mouse_move(ev, cx));
                    }
                });
                let e = entity.clone();
                window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        e.update(cx, |this, cx| this.on_mouse_exit(cx));
                    }
                });
                let e = entity.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                        e.update(cx, |this, cx| this.on_global_mouse_up(ev, cx));
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }
}

impl Render for Player {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.redraws += 1;
        // Mode direct : la vidéo est sous la fenêtre, GPUI laisse la zone transparente.
        let see_through = !self.st.idle && self.mpv.as_ref().is_some_and(|m| m.is_direct());
        let video_bg = if see_through { transparent_black() } else { black() };
        // coins arrondis du bas de la fenêtre, que la vidéo doit suivre (rayon intérieur,
        // dans la bordure de 1 px)
        let video_corners = match window.window_decorations() {
            Decorations::Client { tiling } if !window.is_fullscreen() => (
                (ROUNDING - px(1.)) / px(1.),
                !(tiling.bottom || tiling.left),
                !(tiling.bottom || tiling.right),
            ),
            _ => (0., false, false),
        };
        let show_ui = self.controls_visible || self.st.idle;

        let content = div()
            .id("player")
            .key_context("Player")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::play_pause))
            .on_action(cx.listener(Self::seek_back5))
            .on_action(cx.listener(Self::seek_fwd5))
            .on_action(cx.listener(Self::seek_back10))
            .on_action(cx.listener(Self::seek_fwd10))
            .on_action(cx.listener(Self::volume_up))
            .on_action(cx.listener(Self::volume_down))
            .on_action(cx.listener(Self::toggle_mute))
            .on_action(cx.listener(Self::toggle_fullscreen))
            .on_action(cx.listener(Self::escape))
            .on_action(cx.listener(Self::cycle_subs))
            .on_action(cx.listener(Self::open_file))
            .on_action(cx.listener(Self::paste_url))
            .on_action(cx.listener(Self::close_media))
            .on_action(cx.listener(Self::quit))
            .on_action(cx.listener(Self::toggle_stats))
            .on_key_down(cx.listener(Self::on_key))
            .on_scroll_wheel(cx.listener(|this, e: &gpui::ScrollWheelEvent, _, cx| {
                // molette = volume
                let dy = e.delta.pixel_delta(px(20.)).y / px(1.);
                if dy.abs() > 0.5 && !this.st.idle {
                    this.set_volume(this.st.volume + if dy > 0. { 5. } else { -5. }, cx);
                    this.osd(format!("Volume {:.0} %", this.st.volume), cx);
                }
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                if let Some(p) = paths.paths().first() {
                    let p = p.to_string_lossy().into_owned();
                    this.load(&p, window, cx);
                }
            }))
            .drag_over::<ExternalPaths>(|s, _, _, _| s.border_2().border_color(accent()))
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(video_bg)
            .text_color(white())
            .when(!show_ui, |d| d.cursor(CursorStyle::None))
            .child(self.global_mouse_listener(cx))
            .child(self.video_layer(video_corners, cx))
            .child(self.center_overlays())
            .when(self.st.idle, |d| d.child(self.welcome(cx)))
            .children(self.osd_view())
            .when(self.show_stats && !self.st.idle, |d| d.child(self.stats_panel(cx)))
            .when(show_ui && window.is_fullscreen() && !self.st.idle, |d| d.child(self.fullscreen_title()))
            .when(show_ui && !self.st.idle, |d| d.child(self.bottom_controls(window, cx)))
            .when(self.menu != Menu::Closed && !self.st.idle, |d| d.child(self.settings_menu(cx)))
            ;

        let fullscreen = window.is_fullscreen();
        let content = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(video_bg)
            .when(!fullscreen, |d| d.child(self.titlebar(window, cx)))
            .child(div().flex_1().min_h_0().child(content))
            .into_any_element();

        window_frame(window, content, see_through)
    }
}

// ============================================================ cadre fenêtre

/// Quel bord / coin se trouve sous la souris ?
fn resize_edge(pos: Point<Pixels>, m: Pixels, size: Size<Pixels>) -> Option<ResizeEdge> {
    let (left, right) = (pos.x < m, pos.x > size.width - m);
    let (top, bottom) = (pos.y < m, pos.y > size.height - m);
    Some(match (top, bottom, left, right) {
        (true, _, true, _) => ResizeEdge::TopLeft,
        (true, _, _, true) => ResizeEdge::TopRight,
        (_, true, true, _) => ResizeEdge::BottomLeft,
        (_, true, _, true) => ResizeEdge::BottomRight,
        (true, ..) => ResizeEdge::Top,
        (_, true, ..) => ResizeEdge::Bottom,
        (.., true, _) => ResizeEdge::Left,
        (.., true) => ResizeEdge::Right,
        _ => return None,
    })
}

/// Décorations côté client : marge transparente pour l'ombre et les poignées de
/// redimensionnement, coins arrondis. Rien de tout ça en plein écran.
/// `see_through` : la vidéo est affichée sous la fenêtre (mode direct), le contenu
/// est transparent à cet endroit.
fn window_frame(window: &mut Window, content: AnyElement, see_through: bool) -> AnyElement {
    let Decorations::Client { tiling } = window.window_decorations() else {
        return content;
    };
    if window.is_fullscreen() {
        window.set_client_inset(px(0.));
        return content;
    }
    window.set_client_inset(RESIZE_MARGIN);

    div()
        .id("backdrop")
        .size_full()
        .bg(transparent_black())
        .child(
            canvas(
                |_, window, _| {
                    window.insert_hitbox(
                        Bounds::new(point(px(0.), px(0.)), window.window_bounds().get_bounds().size),
                        HitboxBehavior::Normal,
                    )
                },
                move |_, hitbox, window, _| {
                    let size = window.window_bounds().get_bounds().size;
                    if let Some(edge) = resize_edge(window.mouse_position(), RESIZE_MARGIN, size) {
                        window.set_cursor_style(
                            match edge {
                                ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
                                ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
                                ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
                                ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
                            },
                            &hitbox,
                        );
                    }
                },
            )
            .size_full()
            .absolute(),
        )
        // L'ombre est un rectangle sombre peint *sous* tout le contenu : elle voilerait
        // la vidéo affichée sous la fenêtre. On ne la peint alors que dans la marge.
        .when(!tiling.is_tiled() && see_through, |d| d.child(margin_shadow()))
        .when(!tiling.top, |d| d.pt(RESIZE_MARGIN))
        .when(!tiling.bottom, |d| d.pb(RESIZE_MARGIN))
        .when(!tiling.left, |d| d.pl(RESIZE_MARGIN))
        .when(!tiling.right, |d| d.pr(RESIZE_MARGIN))
        .on_mouse_down(MouseButton::Left, |e, window, _| {
            let size = window.window_bounds().get_bounds().size;
            if let Some(edge) = resize_edge(e.position, RESIZE_MARGIN, size) {
                window.start_window_resize(edge);
            }
        })
        .child(
            div()
                .size_full()
                .overflow_hidden()
                .cursor(CursorStyle::Arrow)
                .border_color(rgb(0x2c2c31))
                .when(!tiling.top, |d| d.border_t_1())
                .when(!tiling.bottom, |d| d.border_b_1())
                .when(!tiling.left, |d| d.border_l_1())
                .when(!tiling.right, |d| d.border_r_1())
                .when(!(tiling.top || tiling.left), |d| d.rounded_tl(ROUNDING))
                .when(!(tiling.top || tiling.right), |d| d.rounded_tr(ROUNDING))
                .when(!(tiling.bottom || tiling.left), |d| d.rounded_bl(ROUNDING))
                .when(!(tiling.bottom || tiling.right), |d| d.rounded_br(ROUNDING))
                .when(!tiling.is_tiled() && !see_through, |d| d.shadow(window_shadow()))
                .child(content),
        )
        .into_any_element()
}

fn window_shadow() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: black().opacity(0.45),
        blur_radius: RESIZE_MARGIN / 2.,
        spread_radius: px(0.),
        offset: point(px(0.), px(0.)),
    }]
}

/// Ombre de la fenêtre limitée à la marge extérieure (4 bandes autour du cadre).
fn margin_shadow() -> impl IntoElement {
    canvas(
        |_, _, _| {},
        |outer, _, window, _| {
            let m = RESIZE_MARGIN;
            let inner = Bounds::new(
                point(outer.origin.x + m, outer.origin.y + m),
                size(outer.size.width - m * 2., outer.size.height - m * 2.),
            );
            let strips = [
                Bounds::new(outer.origin, size(outer.size.width, m)),
                Bounds::new(point(outer.origin.x, inner.bottom()), size(outer.size.width, m)),
                Bounds::new(point(outer.origin.x, inner.top()), size(m, inner.size.height)),
                Bounds::new(point(inner.right(), inner.top()), size(m, inner.size.height)),
            ];
            let shadow = window_shadow();
            for strip in strips {
                window.with_content_mask(Some(gpui::ContentMask { bounds: strip }), |window| {
                    window.paint_shadows(inner, gpui::Corners::all(ROUNDING), &shadow)
                });
            }
        },
    )
    .absolute()
    .size_full()
}

// ===================================================================== main

/// Pointeurs Wayland de la fenêtre GPUI, pour y attacher la sous-surface vidéo.
fn wayland_window(window: &Window) -> Option<subsurface::WaylandWindow> {
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
    let RawWindowHandle::Wayland(w) = HasWindowHandle::window_handle(window).ok()?.as_raw() else {
        return None;
    };
    let RawDisplayHandle::Wayland(d) = HasDisplayHandle::display_handle(window).ok()?.as_raw() else {
        return None;
    };
    Some(subsurface::WaylandWindow { display: d.display.as_ptr(), surface: w.surface.as_ptr() })
}

/// Le chargeur Vulkan charge tous les pilotes installés, dont plusieurs tirent
/// libLLVM (~25 Mo). Avec une carte NVIDIA, on ne garde que son pilote.
fn select_vulkan_driver() {
    let var = "VK_LOADER_DRIVERS_SELECT";
    if std::env::var_os(var).is_none() && std::path::Path::new("/proc/driver/nvidia/version").exists() {
        // SAFETY : appelé au tout début de main, avant la création de tout thread.
        unsafe { std::env::set_var(var, "*nvidia*") };
        // Idem pour EGL : sinon libglvnd charge aussi Mesa, qui tire libLLVM (~27 Mo).
        let egl = "/usr/share/glvnd/egl_vendor.d/10_nvidia.json";
        if std::env::var_os("__EGL_VENDOR_LIBRARY_FILENAMES").is_none() && std::path::Path::new(egl).exists() {
            unsafe { std::env::set_var("__EGL_VENDOR_LIBRARY_FILENAMES", egl) };
        }
    }
}

fn main() {
    env_logger::init(); // messages internes de GPUI/mpv : RUST_LOG=warn cargo run
    select_vulkan_driver();
    Application::new().with_assets(Assets).run(|cx: &mut App| {
        cx.bind_keys([
            KeyBinding::new("space", PlayPause, None),
            KeyBinding::new("k", PlayPause, None),
            KeyBinding::new("left", SeekBack5, None),
            KeyBinding::new("right", SeekFwd5, None),
            KeyBinding::new("j", SeekBack10, None),
            KeyBinding::new("l", SeekFwd10, None),
            KeyBinding::new("up", VolumeUp, None),
            KeyBinding::new("down", VolumeDown, None),
            KeyBinding::new("m", ToggleMute, None),
            KeyBinding::new("f", ToggleFullscreen, None),
            KeyBinding::new("f11", ToggleFullscreen, None),
            KeyBinding::new("escape", Escape, None),
            KeyBinding::new("c", CycleSubs, None),
            KeyBinding::new("ctrl-o", OpenFile, None),
            KeyBinding::new("ctrl-v", PasteUrl, None),
            KeyBinding::new("ctrl-w", CloseMedia, None),
            KeyBinding::new("ctrl-q", Quit, None),
            KeyBinding::new("q", Quit, None),
            KeyBinding::new("i", ToggleStats, None),
        ]);
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1280.), px(760.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                window_decorations: Some(WindowDecorations::Client),
                window_background: WindowBackgroundAppearance::Transparent,
                window_min_size: Some(size(px(560.), px(360.))),
                app_id: Some("gpui-player".into()),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Player::new(window, cx)),
        )
        .unwrap();
        cx.activate(true);
    });
}
