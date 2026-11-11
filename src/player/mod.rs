//! Le lecteur : état, synchronisation avec mpv, auto-masquage des contrôles.
//!
//! - `actions` : commandes (clavier, souris, menus) ;
//! - `jellyfin` : lecture depuis un serveur Jellyfin et suivi de lecture ;
//! - `stats` : panneau de statistiques ;
//! - `view` : l'interface.

mod actions;
mod jellyfin;
mod stats;
mod trickplay;
mod view;

use stats::StatSample;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use gpui::{
    Animation, AnimationExt, AnyElement, Bounds, ClickEvent, Context, CursorStyle, Decorations, DispatchPhase, Entity,
    FocusHandle, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent,
    ObjectFit, Pixels, RenderImage, SharedString, Size, Transformation, Window, actions, black, canvas, div, img,
    linear_color_stop, linear_gradient, percentage, prelude::*, px, relative, rgb, svg, transparent_black, white,
};

use crate::icons::Icon;
use crate::mpv::{Change, Mpv, Track, TrackKind};
use crate::ui::format::*;
use crate::ui::theme;
use crate::ui::widgets::*;
use crate::ui::window_frame::*;
use crate::{desktop, gpu, shaders};

pub use actions::*;

/// Délai pour distinguer un simple clic d'un double clic sur la vidéo
/// (même valeur que GPUI sous Linux, sinon un double clic lent mettrait en pause).
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// Délai d'inactivité de la souris avant de masquer les contrôles.
/// Délai réglable dans les préférences (« Masquer les contrôles après »).
fn hide_after() -> Duration {
    Duration::from_millis(crate::prefs::get().hide_after_ms as u64)
}

const SPEEDS: [f64; 8] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];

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

/// Lecture à relancer après une erreur.
#[derive(Clone)]
enum Retry {
    Jellyfin(Box<crate::jellyfin::Item>, f64),
    Local(String),
}

#[derive(Clone, Copy, PartialEq)]
enum Menu {
    Closed,
    Main,
    Speed,
    Audio,
    Subs,
    Shaders,
    Quality,
}

#[derive(Clone, Copy)]
enum Flash {
    Play,
    Pause,
    Back,
    Fwd,
}

pub struct Player {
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
    /// Ce qui a échoué en dernier (bouton « Réessayer » du dialogue d'erreur).
    retry: Option<Retry>,
    frame: Option<Arc<RenderImage>>,
    st: Status,
    tracks: Vec<Track>,
    menu: Menu,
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
    /// Catalogue Jellyfin, affiché quand rien n'est en lecture.
    browser: Entity<crate::browse::Browser>,
    /// Lecture Jellyfin en cours (suivi envoyé au serveur).
    jellyfin: Option<jellyfin::JellyfinPlayback>,
    /// Qualité choisie (transcodage par le serveur), `None` : originale.
    jellyfin_quality: Option<crate::jellyfin::Quality>,
    /// Dernières générations vues (pistes, fichier) : relire quand elles changent.
    tracks_gen: u64,
    file_gen: u64,
    /// Bandeau « rendu logiciel » fermé par l'utilisateur.
    banner_closed: bool,
    /// Épisode dont la fin a déjà lancé le suivant (une seule fois).
    autoplayed_for: Option<String>,
    /// Images à retirer de l'atlas de GPUI au prochain `tick` (qui a accès à la fenêtre).
    images_to_drop: Vec<Arc<RenderImage>>,
    ticks: u32,
    _tasks: Vec<gpui::Task<()>>,
}

impl Player {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus);

        // mpv signale les nouvelles images et les changements d'état depuis ses threads.
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Change>();
        let wayland = wayland_window(window);
        let (mpv, error) = match Mpv::new(
            move |c| {
                let _ = tx.unbounded_send(c);
            },
            wayland,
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
            this.stop_jellyfin_blocking();
            async {}
        })
        .detach();

        let browser = cx.new(|cx| crate::browse::Browser::new(window, cx));
        cx.subscribe_in(&browser, window, |this, _, e: &crate::browse::BrowseEvent, window, cx| match e {
            crate::browse::BrowseEvent::Play { item, start } => {
                this.play_jellyfin((**item).clone(), *start, window, cx)
            }
            crate::browse::BrowseEvent::PlayLocal(source) => {
                // chemin relatif (glisser-déposer, presse-papiers) → absolu
                let source = if crate::recent::is_url(source) {
                    source.clone()
                } else {
                    std::fs::canonicalize(source).map(|p| p.to_string_lossy().into_owned()).unwrap_or(source.clone())
                };
                this.load(&source, window, cx);
                if this.error.is_none() {
                    crate::recent::push(&source);
                    this.browser.update(cx, |b, cx| b.refresh_recents(cx));
                }
            }
            crate::browse::BrowseEvent::SetQuality(q) => {
                this.jellyfin_quality = *q;
                crate::jellyfin::save_quality(*q);
            }
            crate::browse::BrowseEvent::SetShaders(list) => this.apply_shaders(list.clone(), cx),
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
            retry: None,
            frame: None,
            st: Status { idle: true, volume: 100., speed: 1., ..Default::default() },
            tracks: Vec::new(),
            menu: Menu::Closed,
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
            browser,
            jellyfin: None,
            jellyfin_quality: crate::jellyfin::load_quality(),
            tracks_gen: 0,
            file_gen: 0,
            banner_closed: false,
            autoplayed_for: None,
            images_to_drop: Vec::new(),
            ticks: 0,
            _tasks: vec![frames, ticker],
        };
        let args: Vec<String> = std::env::args().skip(1).collect();
        if args.iter().any(|a| a == "--fullscreen" || a == "-f") {
            window.toggle_fullscreen();
        }
        // --jellyfin-play <id> [secondes] : lit directement un élément du serveur
        if let Some(i) = args.iter().position(|a| a == "--jellyfin-play")
            && let Some(id) = args.get(i + 1)
        {
            let start = args.get(i + 2).and_then(|s| s.parse().ok()).unwrap_or(0.);
            let item = crate::jellyfin::Item { id: id.clone(), ..Default::default() };
            this.play_jellyfin(item, start, window, cx);
            return this;
        }
        if let Some(arg) = args.into_iter().find(|a| !a.starts_with('-')) {
            let source = std::fs::canonicalize(&arg).map(|p| p.to_string_lossy().into_owned()).unwrap_or(arg);
            this.load(&source, window, cx);
        }
        this
    }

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

    fn clear_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(old) = self.frame.take() {
            cx.drop_image(old, Some(window));
        }
    }

    /// Appelé toutes les 150 ms : relit l'état de mpv, gère l'auto-masquage.
    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ticks = self.ticks.wrapping_add(1);
        for img in std::mem::take(&mut self.images_to_drop) {
            cx.drop_image(img, Some(window));
        }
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
        // PLAYER_UI (captures de vérification) : menu, statistiques, survol de la barre
        if !self.st.idle && self.ticks == 20 {
            if debug_ui("menu") {
                self.menu = Menu::Main;
            }
            if debug_ui("stats") && !self.show_stats {
                self.show_stats = true;
            }
            // pauseat:<s> : pause sur une image précise (comparaison de rendus)
            if let Some(t) = std::env::var("PLAYER_UI").ok().and_then(|v| {
                v.split(',').find_map(|p| p.strip_prefix("pauseat:").and_then(|t| t.parse::<f64>().ok()))
            }) && let Some(m) = &self.mpv
            {
                m.set_flag("pause", true);
                let _ = m.command(&["seek", &format!("{t}"), "absolute+exact"]);
            }
            changed = true;
        }
        if let Some(f) = std::env::var("PLAYER_UI")
            .ok()
            .and_then(|v| v.split(',').find_map(|p| p.strip_prefix("seek:").and_then(|f| f.parse::<f32>().ok())))
            && !self.st.idle
        {
            let b = self.seek_bounds.get();
            if b.size.width > px(0.) {
                self.seek_hover_x = Some(b.origin.x + b.size.width * f);
                changed = true;
            }
        }
        self.jellyfin_tick(cx);
        self.autoplay_next(window, cx);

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
            self.stop_jellyfin(cx);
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
        debug_ui("controls")
            || self.st.idle
            || self.st.paused && !self.mouse_outside
            || self.menu != Menu::Closed
            || self.scrubbing.is_some()
            || self.dragging_volume
            || self.hovering_controls
            || self.last_activity.elapsed() < hide_after()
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
        self.stop_jellyfin(cx);
        self.clear_frame(window, cx);
        // fichier local : la bibliothèque est inconnue, les shaders s'appliquent
        self.apply_playback_prefs(&m, true, window);
        match m.load(source) {
            Ok(()) => {
                self.error = None;
                self.retry = None;
                self.st.idle = false;
            }
            Err(e) => {
                self.error = Some(e.into());
                self.retry = Some(Retry::Local(source.to_string()));
            }
        }
        self.menu = Menu::Closed;
        self.poke(cx);
        cx.notify();
    }
}

impl Player {
    /// Préférences appliquées à chaque nouvelle lecture : langues, sous-titres, vitesse,
    /// reprise (fichiers locaux), shaders, plein écran, statistiques.
    /// `shaders` : la vidéo a droit aux shaders (option « Animés seulement »).
    pub(super) fn apply_playback_prefs(&mut self, m: &Mpv, shaders: bool, window: &mut Window) {
        use crate::prefs::SubPref;
        let p = crate::prefs::get();
        m.set_string("alang", p.audio_lang.mpv_alang());
        let (slang, sid, fallback, forced) = match p.subtitles {
            SubPref::None => ("fr,fre,fra,en,eng", "no", "default", "yes"),
            SubPref::French => ("fr,fre,fra,en,eng", "auto", "default", "yes"),
            SubPref::English => ("en,eng,fr,fre,fra", "auto", "default", "yes"),
            // seulement les passages traduits (piste « forcée ») dans la langue de l'audio
            SubPref::ForcedOnly => (p.audio_lang.mpv_alang(), "auto", "no", "always"),
        };
        m.set_string("slang", slang);
        m.set_string("sid", sid);
        m.set_string("subs-fallback", fallback);
        m.set_string("subs-fallback-forced", forced);
        m.set_f64("speed", p.speed);
        m.set_string("resume-playback", if p.resume { "yes" } else { "no" });
        if m.supports_shaders() {
            m.set_shaders(if shaders { &self.active_shaders } else { &[] });
        }
        if p.start_fullscreen && !window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        if p.stats_at_launch {
            self.show_stats = true;
        }
    }

    /// Fin d'un épisode : l'épisode suivant démarre (préférence « Enchaîner »).
    fn autoplay_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ended = self.mpv.as_ref().is_some_and(|m| m.state().eof);
        if !ended || !crate::prefs::get().autoplay_next {
            return;
        }
        let Some(j) = self.jellyfin.as_ref() else { return };
        let Some(next) = j.next_episode.clone() else { return };
        if self.autoplayed_for.as_deref() == Some(j.item.id.as_str()) {
            return;
        }
        self.autoplayed_for = Some(j.item.id.clone());
        // la position finale est envoyée au serveur (épisode marqué vu) par stop_jellyfin
        let duration = self.st.duration;
        if let Some(j) = &mut self.jellyfin {
            j.last_pos = duration;
        }
        let start = if crate::prefs::get().resume { next.resume_secs() } else { 0. };
        self.play_jellyfin(next, start, window, cx);
    }
}

/// `PLAYER_UI=controls,menu,stats,seek:0.4` : états d'interface forcés, pour vérifier
/// le rendu par des captures d'écran (sans souris).
fn debug_ui(flag: &str) -> bool {
    std::env::var("PLAYER_UI").is_ok_and(|v| v.split(',').any(|p| p == flag))
}

/// Pointeurs Wayland de la fenêtre GPUI, pour y attacher la sous-surface vidéo.
fn wayland_window(window: &Window) -> Option<crate::mpv::WaylandWindow> {
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
    let RawWindowHandle::Wayland(w) = HasWindowHandle::window_handle(window).ok()?.as_raw() else {
        return None;
    };
    let RawDisplayHandle::Wayland(d) = HasDisplayHandle::display_handle(window).ok()?.as_raw() else {
        return None;
    };
    Some(crate::mpv::WaylandWindow { display: d.display.as_ptr(), surface: w.surface.as_ptr() })
}
