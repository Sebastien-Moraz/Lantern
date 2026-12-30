//! The player: state, synchronisation with mpv, auto-hiding of the controls.
//!
//! - `actions`: commands (keyboard, mouse, menus);
//! - `disk`: small writes, away from the interface's thread;
//! - `jellyfin`: playback from a Jellyfin server and playback reporting;
//! - `reports`: playback reports, sent in their order;
//! - `stats`: statistics panel;
//! - `up_next`: "Épisode suivant" countdown at the end of an episode;
//! - `syncplay`: playback shared with a group, its news and reactions;
//! - `view`: the interface.

mod actions;
mod disk;
mod jellyfin;
mod reports;
mod stats;
mod syncplay;
mod trickplay;
mod up_next;
mod view;

use stats::{StatSampler, Stats};

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use gpui::{
    Animation, AnimationExt, AnyElement, Bounds, ClickEvent, Context, Decorations, DispatchPhase, Entity, FocusHandle,
    FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, ObjectFit,
    Pixels, RenderImage, ScrollHandle, SharedString, Transformation, Window, actions, black, canvas, div, img,
    linear_color_stop, linear_gradient, percentage, prelude::*, px, relative, rgb, svg, transparent_black, white,
};

use crate::icons::Icon;
use crate::jellyfin::{Chapter, chapter_label, current_chapter, next_chapter, previous_chapter};
use crate::mpv::{Change, Mpv, PlayerState, Track, TrackKind};
use crate::ui::format::*;
use crate::ui::theme;
use crate::ui::widgets::*;
use crate::ui::window_frame::*;
use crate::{desktop, gpu, shaders};

pub use actions::*;

/// Delay used to tell a single click from a double click on the video, in a SyncPlay group
/// (same value as GPUI on Linux, otherwise a slow double click would pause).
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// Mouse inactivity delay before hiding the controls.
/// Delay adjustable in the preferences ("Masquer les contrôles après").
fn hide_after() -> Duration {
    Duration::from_millis(crate::prefs::get().hide_after_ms as u64)
}

/// Idle time (catalogue shown) before releasing mpv's render context: 30 `tick`s
/// of 150 ms. Long enough to chain an episode or restart playback without recreating it.
const RELEASE_RENDER_AFTER_TICKS: u32 = 30;
/// Time given in all to the last requests when the app quits. What the server has not heard
/// of by then is sent at the next launch.
const QUIT_DEADLINE: Duration = Duration::from_millis(1500);
/// Time given to mpv to leave idle after a `loadfile`.
const LOAD_GRACE: Duration = Duration::from_secs(2);

/// After a seek, the position asked for is shown until mpv is there, for this long at most.
const SEEK_HOLD: Duration = Duration::from_millis(1500);
/// Loudest volume, in percent (keys, wheel and slider): mpv amplifies above 100.
const VOLUME_MAX: f64 = 130.;

const SPEEDS: [f64; 8] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];

/// Player state, re-read regularly from mpv.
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
    /// mpv has displayed at least one frame of the current file (direct mode).
    video_ready: bool,
    /// The file is open, and has a video track.
    loaded: bool,
    has_video: bool,
    /// End of the already downloaded / preloaded range, in seconds.
    cache_end: f64,
}

impl Status {
    /// Nothing to wait for but the sound.
    fn audio_only(&self) -> bool {
        self.loaded && !self.has_video
    }
}

/// Seek in progress: mpv still gives the previous position for a moment.
struct SeekHold {
    target: f64,
    /// mpv's `restart_gen` when it was asked.
    restart_gen: u64,
    at: Instant,
}

impl SeekHold {
    fn over(&self, ps: &PlayerState, now: Instant) -> bool {
        !ps.loaded
            || ps.restart_gen != self.restart_gen && !ps.seeking
            || now.saturating_duration_since(self.at) > SEEK_HOLD
    }
}

/// Playback to restart after an error.
#[derive(Clone)]
enum Retry {
    /// Item, version (`None`: the first one), position, tracks asked for.
    Jellyfin(Box<crate::jellyfin::Item>, Option<String>, f64, crate::jellyfin::tracks::Asked),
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
    ToneMapping,
    Quality,
    Sound,
    Chapters,
    Group,
    Devices,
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
    /// Active GLSL shader chain (mpv paths, in order).
    active_shaders: Vec<String>,
    /// Kind of the video playing (anime or not): which chain the menu changes.
    shader_category: shaders::Category,
    /// Shaders embedded in the binary (the project's shaders/ folder).
    available_shaders: Vec<String>,
    show_stats: bool,
    /// List of the keyboard shortcuts, over everything.
    show_help: bool,
    /// Prints the stats to the terminal (PLAYER_STATS=1 environment variable).
    log_stats: bool,
    stats: Stats,
    /// `None` while it measures, in the background.
    stat_sampler: Option<StatSampler>,
    ui_frames: u64,
    redraws: u64,
    mpv: Option<Arc<Mpv>>,
    error: Option<SharedString>,
    /// What failed last ("Réessayer" button of the error dialog).
    retry: Option<Retry>,
    frame: Option<Arc<RenderImage>>,
    st: Status,
    tracks: Vec<Track>,
    /// Chapters read by mpv in the current file (used without Jellyfin, see `chapters`).
    local_chapters: Vec<Chapter>,
    menu: Menu,
    /// Scroll position of the chapter list.
    chapters_scroll: ScrollHandle,
    show_remaining: bool,

    // --- auto-hiding of the controls
    last_activity: Instant,
    controls_visible: bool,
    hovering_controls: bool,
    /// The mouse has left the window: the controls hide immediately.
    mouse_outside: bool,
    /// In a group: deferred pause from a single click on the video (cancelled by a double click).
    pending_click: Option<gpui::Task<()>>,
    /// What a single click on the video has just changed (paused before it): undone if it
    /// turns out to be a double click.
    click_undo: Option<bool>,
    /// Scrolling over the video, not enough yet for a step of volume.
    volume_scroll: view::Notches,

    // --- seek bar / volume
    seek_bounds: Rc<Cell<Bounds<Pixels>>>,
    vol_bounds: Rc<Cell<Bounds<Pixels>>>,
    seek_hover_x: Option<Pixels>,
    /// Position (0..1) while the seek bar is being dragged.
    scrubbing: Option<f32>,
    seek_hold: Option<SeekHold>,
    dragging_volume: bool,

    // --- visual feedback
    flash: Option<(usize, Flash, Instant)>,
    flash_seq: usize,
    osd: Option<(SharedString, Instant)>,

    /// Button pressed on the top bar: the next move drags the window.
    should_move: bool,
    /// MPRIS + sleep inhibition.
    desktop: Option<desktop::Desktop>,
    /// Jellyfin catalogue, shown when nothing is playing.
    browser: Entity<crate::browse::Browser>,
    /// Current Jellyfin playback (reporting sent to the server).
    jellyfin: Option<jellyfin::JellyfinPlayback>,
    /// SyncPlay group joined.
    sync: Option<syncplay::SyncPlay>,
    /// The next episode is being prepared (server requests) while the previous one has
    /// ended, or the server's conversion of a file mpv could not play: the player stays on
    /// screen rather than flashing the catalogue.
    preparing: bool,
    /// Incremented on every playback request and on closing: a preparation still on
    /// its way when another one starts (or the player is closed) is dropped.
    play_seq: u64,
    /// `play_seq` of the playback whose stream is being asked of the server.
    opening: Option<u64>,
    /// Speed another device asked for, for the title being opened (instead of the preferred one).
    opening_rate: Option<f64>,
    /// The last speed another device asked for, and when: its title may only come after it.
    early_rate: Option<(f64, Instant)>,
    /// Devices the playback can go on on ("Continuer sur…" menu); `None` while they are looked for.
    devices: Option<Result<Vec<crate::jellyfin::RemoteSession>, String>>,
    /// Next episode being prepared, or ready, while its card shows.
    next_up: Option<jellyfin::NextUp>,
    /// Playback reports on their way to the server.
    reports: reports::Reports,
    /// Progress of the downloaded titles, on its way to the disk.
    disk: disk::Disk,
    /// Series known to be in an anime library, or not.
    anime: jellyfin::AnimeCache,
    /// `shutdown` has run: nothing is left to do but close.
    closed: bool,
    /// The playback about to start follows another one (next episode).
    chained: bool,
    /// Tracks chosen by hand in a series (its id): applied to its next episodes.
    carry: Option<(String, crate::jellyfin::tracks::Carry)>,
    /// Chosen quality (transcoding by the server), `None`: original.
    jellyfin_quality: Option<crate::jellyfin::Quality>,
    /// Last generations seen (tracks, file): re-read when they change.
    tracks_gen: u64,
    file_gen: u64,
    /// Sound setting and channel layout the audio filters were last built for.
    sound_applied: Option<(crate::audio::Sound, String)>,
    /// `false` once mpv has refused the spatialisation filter (missing from its build).
    spatial_available: bool,
    /// "Software rendering" banner closed by the user.
    banner_closed: bool,
    /// Episode whose end has already started the next one (only once).
    autoplayed_for: Option<String>,
    /// A file has just been played to the end (the next episode can follow on).
    ended_naturally: bool,
    /// Last generations seen (natural end, playback error).
    eof_gen: u64,
    error_gen: u64,
    /// Current local file ("Réessayer" button if playback fails).
    last_local: Option<String>,
    /// `loadfile` sent: until mpv has taken it into account, it still reports itself as idle.
    loading_since: Option<Instant>,
    /// Number of `tick`s spent idle (the render context is released after a delay).
    idle_ticks: u32,
    /// Images to remove from GPUI's atlas at the next `tick` (which has access to the window).
    images_to_drop: Vec<Arc<RenderImage>>,
    ticks: u32,
    _tasks: Vec<gpui::Task<()>>,
}

impl Player {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);

        // mpv signals new frames and state changes from its own threads.
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Change>();
        let parent = parent_window(window);
        let (mpv, error) = match Mpv::new(
            move |c| {
                let _ = tx.unbounded_send(c);
            },
            parent,
            crate::prefs::hdr(),
        ) {
            Ok(m) => (Some(Arc::new(m)), None),
            Err(e) => (None, Some(trf!("Impossible de démarrer mpv : {e}", "Could not start mpv: {e}").into())),
        };

        let (ask, mut asked) = futures::channel::mpsc::unbounded::<desktop::Ask>();
        let desktop = mpv.clone().map(|m| {
            desktop::Desktop::start(m, move |a| {
                let _ = ask.unbounded_send(a);
            })
        });
        // what the desktop asks for and mpv cannot do by itself (MPRIS)
        let asker = cx.spawn_in(window, async move |this, cx| {
            while let Some(a) = asked.next().await {
                let r = this.update_in(cx, |this, window, cx| match a {
                    desktop::Ask::Open(uri) => this.load(&uri, window, cx),
                    desktop::Ask::Next => this.go_next(window, cx),
                    desktop::Ask::Previous => this.go_previous(window, cx),
                });
                if r.is_err() {
                    break;
                }
            }
        });
        let frames = cx.spawn_in(window, async move |this, cx| {
            while let Some(first) = rx.next().await {
                // batch the pending notifications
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
        // Saves the position if the app is quit (resume at the next launch).
        cx.on_app_quit(|this, cx| {
            this.shutdown(cx);
            async {}
        })
        .detach();
        // closed by the desktop: the player goes away with its window, before the app quits
        let player = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            let _ = player.update(cx, |this, cx| this.shutdown(cx));
            true
        });

        let browser = cx.new(|cx| crate::browse::Browser::new(window, cx));
        // back to the window: the catalogue shown catches up with the server
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() && this.st.idle {
                this.browser.update(cx, |b, cx| b.refresh(cx));
            }
        })
        .detach();
        cx.subscribe_in(&browser, window, |this, _, e: &crate::browse::BrowseEvent, window, cx| match e {
            crate::browse::BrowseEvent::Play { item, source, start } => {
                this.play_jellyfin((**item).clone(), source.clone(), *start, window, cx)
            }
            crate::browse::BrowseEvent::LeaveGroup => this.leave_group(cx),
            crate::browse::BrowseEvent::Remote(command) => this.remote_command(command, window, cx),
            crate::browse::BrowseEvent::PlayLocal(source) => {
                // relative path (drag and drop, clipboard) → absolute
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
            crate::browse::BrowseEvent::SetShaders(category, list) => {
                shaders::save(*category, list);
                // the video playing is of that kind: changed right away
                if *category == this.shader_category && !this.st.idle {
                    this.apply_shaders(list.clone(), cx);
                }
            }
        })
        .detach();

        if let Err(e) = shaders::install() {
            eprintln!("Could not extract shaders: {e}");
        }
        if let Err(e) = crate::audio::install() {
            eprintln!("Could not extract the head measurements: {e}");
        }
        let mut this = Self {
            focus,
            // set at each playback, by kind of video (see `apply_playback_prefs`)
            active_shaders: Vec::new(),
            shader_category: shaders::Category::default(),
            available_shaders: shaders::available(),
            show_stats: false,
            show_help: false,
            log_stats: std::env::var_os("PLAYER_STATS").is_some(),
            stats: Vec::new(),
            stat_sampler: Some(StatSampler::default()),
            ui_frames: 0,
            redraws: 0,
            mpv,
            error,
            retry: None,
            frame: None,
            st: Status { idle: true, volume: 100., speed: 1., ..Default::default() },
            tracks: Vec::new(),
            local_chapters: Vec::new(),
            menu: Menu::Closed,
            chapters_scroll: ScrollHandle::new(),
            show_remaining: false,
            last_activity: Instant::now(),
            controls_visible: true,
            hovering_controls: false,
            mouse_outside: false,
            pending_click: None,
            click_undo: None,
            volume_scroll: Default::default(),
            seek_bounds: Rc::default(),
            vol_bounds: Rc::default(),
            seek_hover_x: None,
            scrubbing: None,
            seek_hold: None,
            dragging_volume: false,
            flash: None,
            flash_seq: 0,
            osd: None,
            should_move: false,
            desktop,
            browser,
            jellyfin: None,
            sync: None,
            carry: None,
            preparing: false,
            play_seq: 0,
            opening: None,
            opening_rate: None,
            early_rate: None,
            devices: None,
            next_up: None,
            reports: reports::Reports::new(),
            disk: disk::Disk::new(),
            anime: Default::default(),
            closed: false,
            chained: false,
            jellyfin_quality: crate::jellyfin::load_quality(),
            tracks_gen: 0,
            file_gen: 0,
            sound_applied: None,
            spatial_available: true,
            banner_closed: false,
            autoplayed_for: None,
            ended_naturally: false,
            eof_gen: 0,
            error_gen: 0,
            last_local: None,
            loading_since: None,
            idle_ticks: 0,
            images_to_drop: Vec::new(),
            ticks: 0,
            _tasks: vec![frames, ticker, asker],
        };
        let args: Vec<String> = std::env::args().skip(1).collect();
        if args.iter().any(|a| a == "--fullscreen" || a == "-f") {
            window.toggle_fullscreen();
        }
        // --jellyfin-play <id> [seconds]: plays a server item directly
        if let Some(i) = args.iter().position(|a| a == "--jellyfin-play")
            && let Some(id) = args.get(i + 1)
        {
            let start = args.get(i + 2).and_then(|s| s.parse().ok()).unwrap_or(0.);
            let item = crate::jellyfin::Item { id: id.clone(), ..Default::default() };
            this.play_jellyfin(item, None, start, window, cx);
            return this;
        }
        if let Some(arg) = args.into_iter().find(|a| !a.starts_with('-')) {
            let source = std::fs::canonicalize(&arg).map(|p| p.to_string_lossy().into_owned()).unwrap_or(arg);
            this.load(&source, window, cx);
        }
        this
    }

    /// Everything to be done before the app ends, once: whichever way it is closed, this runs
    /// while the player still exists. The sound stops at once, then the server is told, for
    /// `QUIT_DEADLINE` at most.
    fn shutdown(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.closed, true) {
            return;
        }
        let deadline = Instant::now() + QUIT_DEADLINE;
        self.play_seq += 1; // (a title being prepared will not start)
        if let Some(m) = &self.mpv {
            let _ = m.command_async(&["stop"]);
        }
        let (busy, done) = std::sync::mpsc::channel();
        self.stop_jellyfin_at_exit(&busy);
        self.leave_group_at_exit(&busy);
        self.reports.flush(busy);
        self.browser.read(cx).offline().shutdown();
        // rendering stops cleanly before the program ends
        if let Some(m) = &self.mpv {
            m.shutdown();
        }
        reports::wait_until(&done, deadline);
    }

    fn show_new_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // direct mode: the video subsurface has moved, GPUI must commit its position
        if self.mpv.as_ref().is_some_and(|m| m.is_direct()) {
            window.refresh();
            return;
        }
        let Some(f) = self.mpv.as_ref().and_then(|m| m.take_frame()) else { return };
        let Some(buf) = image::RgbaImage::from_raw(f.width, f.height, f.bgra) else { return };
        let new = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(buf)]));
        // Frees the GPU texture of the previous frame.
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

    /// Called every 150 ms: re-reads mpv's state, handles auto-hiding.
    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closed {
            return;
        }
        self.ticks = self.ticks.wrapping_add(1);
        for img in std::mem::take(&mut self.images_to_drop) {
            cx.drop_image(img, Some(window));
        }
        // PLAYER_UI=quitat:<s> (diagnostic): quits normally after <s> seconds
        if debug_ui_value("quitat:").is_some_and(|at| self.ticks as f64 * 0.15 >= at) {
            cx.quit();
        }
        // PLAYER_UI=fscycle[,maxfirst] (diagnostic): maximises, then enters and leaves fullscreen
        if debug_ui("fscycle") {
            match self.ticks {
                10 if debug_ui("maxfirst") => window.zoom_window(),
                25 | 45 => window.toggle_fullscreen(),
                _ => {}
            }
        }
        let mut changed = false;

        changed |= self.sync_state(window, cx);
        // PLAYER_UI (verification screenshots): menu, statistics, seek bar hover
        if !self.st.idle && self.ticks == 20 {
            if debug_ui("menu") {
                self.menu = Menu::Main;
            }
            if debug_ui("help") {
                self.show_help = true;
            }
            if debug_ui("stats") && !self.show_stats {
                self.show_stats = true;
            }
            // pauseat:<s>: pauses on a precise frame (render comparison)
            if let Some(t) = debug_ui_value("pauseat:")
                && let Some(m) = &self.mpv
            {
                m.set_flag("pause", true);
                let _ = m.command(&["seek", &format!("{t}"), "absolute+exact"]);
            }
            changed = true;
        }
        if !self.st.idle
            && let Some(f) = debug_ui_value("seek:")
        {
            let f = f as f32;
            let b = self.seek_bounds.get();
            if b.size.width > px(0.) {
                self.seek_hover_x = Some(b.origin.x + b.size.width * f);
                changed = true;
            }
        }
        self.jellyfin_tick(window, cx);
        self.up_next_tick(window, cx);
        self.sync_tick(cx);
        // catalogue on screen: caught up with the server's news as they come, otherwise
        // (no connection for them) every minute: new episodes, watched marks
        let idle = self.st.idle;
        let polled = self.browser.update(cx, |b, cx| b.follow_server(idle, cx));
        if polled && idle && self.ticks % 400 == 0 && window.is_window_active() {
            self.browser.update(cx, |b, cx| b.refresh(cx));
        }

        // Idle for a while: mpv's render context is released (OpenGL, CUDA).
        // Not while a stream is being prepared, however slow the server is: it is about to serve.
        self.idle_ticks = idle_ticks(self.idle_ticks, self.st.idle, self.opening == Some(self.play_seq));
        if self.idle_ticks == RELEASE_RENDER_AFTER_TICKS
            && let Some(m) = &self.mpv
        {
            m.release_render();
        }

        if (self.show_stats || self.log_stats) && self.ticks % 4 == 0 && !self.st.idle {
            self.update_stats(window, cx);
        }
        if let Some(d) = &self.desktop {
            let (next, previous) = self.neighbours();
            d.can_go(next, previous);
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

    /// Copies mpv's state (kept up to date by its notifications, without calling mpv).
    /// Returns `true` if a redraw is needed: the position only counts to the nearest
    /// second, and only if the controls are visible.
    fn sync_state(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(m) = self.mpv.clone().filter(|_| !self.closed) else { return false };
        let ps = m.state();
        // `loadfile` just sent: mpv may not have left idle yet
        if !ps.idle || self.loading_since.is_some_and(|t| t.elapsed() > LOAD_GRACE) {
            self.loading_since = None;
        }
        // the bar stays where the seek leads, rather than going back until mpv is there
        if self.seek_hold.as_ref().is_some_and(|h| h.over(&ps, Instant::now())) {
            self.seek_hold = None;
        }
        let mut st = Status {
            idle: ps.idle && self.loading_since.is_none() && !self.preparing,
            pos: self.seek_hold.as_ref().map_or(ps.pos, |h| h.target),
            duration: ps.duration,
            paused: ps.paused,
            volume: ps.volume,
            muted: ps.muted,
            speed: ps.speed,
            title: ps.title,
            buffering: ps.paused_for_cache || ps.seeking && ps.core_idle,
            video_ready: ps.video_ready,
            loaded: ps.loaded,
            has_video: self.st.has_video,
            cache_end: ps.cache_end,
        };
        // a reload: mpv has no duration nor position until the new stream is open
        if self.jellyfin.as_ref().is_some_and(|j| j.reloading()) && (ps.duration <= 0. || ps.pos <= 0.) {
            (st.pos, st.duration) = (self.st.pos, self.st.duration);
        }
        if ps.eof_gen != self.eof_gen {
            self.eof_gen = ps.eof_gen;
            // A stream cut off (network, server restarted) also ends in "end of file" once
            // mpv has played what it had in its cache: only an end reached near the real
            // end counts, otherwise the episode would be marked watched and the next one started.
            let (pos, duration) = (self.st.pos, self.st.duration);
            let near_end = duration <= 0. || pos >= duration - 30. || pos >= duration * 0.95;
            if near_end {
                self.ended_naturally = true;
            } else {
                self.playback_failed(
                    trf!(
                        "La lecture s'est arrêtée à {} sur {} : la connexion au serveur a sans doute été perdue.",
                        "Playback stopped at {} of {}: the connection to the server was probably lost.",
                        crate::ui::format::fmt_time(pos),
                        crate::ui::format::fmt_time(duration)
                    ),
                    cx,
                );
            }
        }
        if ps.error_gen != self.error_gen {
            self.error_gen = ps.error_gen;
            if self.fall_back_to_transcode(window, cx) {
                st.idle = false;
            } else {
                self.playback_failed(ps.error, cx);
            }
        }
        if st.idle && !self.st.idle {
            self.clear_frame(window, cx);
            // played to the end: the next episode follows on, otherwise back to the catalogue
            let finished = std::mem::take(&mut self.ended_naturally);
            if finished && self.autoplay_next(window, cx) {
                st.idle = false; // the next episode is being prepared: no catalogue meanwhile
            } else {
                self.ended_in_group(finished);
                self.stop_jellyfin(cx);
            }
        }
        if ps.tracks_gen != self.tracks_gen {
            self.tracks_gen = ps.tracks_gen;
            self.tracks = m.tracks();
            st.has_video = m.has_video();
            self.settle_subtitle(&m);
        }
        // HDR conversion: follows the setting (changed in another window, or reset)
        if let Some(m) = &self.mpv {
            m.set_tone_mapping(crate::prefs::hdr());
        }
        // sound processing: follows the setting and the channels of the track being played
        let sound = (crate::prefs::sound(), ps.audio_layout);
        if self.sound_applied.as_ref() != Some(&sound) {
            let af = |spatial| crate::audio::filters(sound.0, &sound.1, spatial);
            if !m.set_audio_filters(&af(self.spatial_available)) && self.spatial_available {
                self.spatial_available = false;
                m.set_audio_filters(&af(false));
            }
            self.sound_applied = Some(sound);
        }
        if ps.file_gen != self.file_gen {
            self.local_chapters = m.chapters();
            // (the news of the track list may only come later)
            st.has_video = m.has_video();
        }
        // back cache: recomputed for each file, then every ~5 s (estimated bitrate)
        if ps.file_gen != self.file_gen || (self.ticks % 33 == 0 && !st.idle) {
            self.file_gen = ps.file_gen;
            let m = m.clone();
            cx.background_executor().spawn(async move { m.limit_back_cache() }).detach();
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
            || self.show_help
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
        self.stop_for_group();
        self.stop_jellyfin(cx);
        self.preparing = false;
        self.play_seq += 1; // (a title being prepared, for the group for instance, gives way)
        self.local_chapters.clear();
        self.clear_frame(window, cx);
        // local file: the library is unknown, the folder or file name may tell
        let anime = source.to_lowercase().contains("anime");
        let category = if anime { shaders::Category::Anime } else { shaders::Category::Other };
        self.apply_playback_prefs(&m, category, window, cx);
        self.ended_naturally = false;
        match m.load(source) {
            Ok(()) => {
                self.error = None;
                self.retry = None;
                self.last_local = Some(source.to_string());
                self.mark_loading();
            }
            Err(e) => {
                self.error = Some(e.into());
                self.retry = Some(Retry::Local(source.to_string()));
            }
        }
        self.close_menu();
        self.poke(cx);
        cx.notify();
    }
}

impl Player {
    /// Preferences applied to each new playback: languages, subtitles, speed,
    /// resume (local files), shaders, fullscreen, statistics.
    /// `category`: kind of video, which picks the shader chain.
    pub(super) fn apply_playback_prefs(
        &mut self,
        m: &Mpv,
        category: shaders::Category,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::prefs::SubMode;
        // a field of the catalogue (server address, search) no longer on screen would keep the keys
        window.focus(&self.focus, cx);
        let p = crate::prefs::get();
        let alang = p.audio_lang.mpv_alang();
        m.set_string("alang", &alang);
        let (slang, sid, fallback, forced) = match p.subtitles.mode {
            SubMode::Off => (p.subtitles.mpv_slang(), "no", "default", "yes"),
            SubMode::Auto | SubMode::Full => (p.subtitles.mpv_slang(), "auto", "default", "yes"),
            // only the translated passages ("forced" track) in the audio language
            SubMode::ForcedOnly => (alang, "auto", "no", "always"),
        };
        m.set_string("slang", &slang);
        m.set_string("sid", sid);
        m.set_string("subs-fallback", fallback);
        m.set_string("subs-fallback-forced", forced);
        // the next episode keeps the speed, the window and the panels as the viewer left them
        let chained = std::mem::take(&mut self.chained);
        if !chained {
            m.set_f64("speed", p.speed);
        }
        m.set_string("resume-playback", if p.resume { "yes" } else { "no" });
        self.load_shaders(m, category);
        if p.start_fullscreen && !window.is_fullscreen() && !chained {
            window.toggle_fullscreen();
        }
        if p.stats_at_launch && !chained {
            self.show_stats = true;
        }
    }

    /// Shader chain chosen for this kind of video.
    fn load_shaders(&mut self, m: &Mpv, category: shaders::Category) {
        self.shader_category = category;
        self.active_shaders = shaders::load(category);
        if m.supports_shaders() {
            m.set_shaders(&self.active_shaders);
        }
    }

    /// A `loadfile` has just been sent to mpv: the player is no longer idle.
    pub(super) fn mark_loading(&mut self) {
        self.st.idle = false;
        self.idle_ticks = 0;
        self.seek_hold = None;
        self.loading_since = Some(Instant::now());
    }

    /// mpv gave up playback on an error (unreadable file, dropped stream…):
    /// error dialog, with what is needed to retry at the last position.
    fn playback_failed(&mut self, detail: String, cx: &mut Context<Self>) {
        self.retry = match &self.jellyfin {
            Some(j) => {
                let (item, source) = (Box::new(j.item.clone()), Some(j.source.id.clone()));
                Some(Retry::Jellyfin(item, source, j.last_pos, j.tracks_now(&self.tracks)))
            }
            None => self.last_local.clone().map(Retry::Local),
        };
        self.error = Some(detail.into());
        self.lost_group();
        cx.notify();
    }

    /// End of an episode: the next episode starts ("Enchaîner" preference).
    /// Returns `true` if a playback was started.
    fn autoplay_next(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // (in a group, one player goes on with the next episode for all)
        let grouped = self.follows_group();
        if !crate::prefs::get().autoplay_next || !self.drives_playback() {
            return false;
        }
        let Some(j) = self.jellyfin.as_ref() else { return false };
        let Some(next) = j.next_episode.clone() else { return false };
        // "Annuler" on the card: this episode ends like the last one
        if !j.up_next.follows_end() || self.autoplayed_for.as_deref() == Some(j.item.id.as_str()) {
            return false;
        }
        self.autoplayed_for = Some(j.item.id.clone());
        // the final position is sent to the server (episode marked watched) by stop_jellyfin
        // (mpv's duration may already have dropped to 0: then the record's, otherwise the
        // last known position, close to the end)
        let duration = self.st.duration;
        if let Some(j) = &mut self.jellyfin {
            let end = if duration > 0. { duration } else { j.item.runtime_secs().unwrap_or(0.) };
            if end > 0. {
                j.last_pos = end;
            }
        }
        let start = jellyfin::start_of(&next);
        self.play_jellyfin(next, None, start, window, cx);
        // (the group's next title comes from the server: the catalogue shows meanwhile)
        !grouped
    }
}

/// Number of `tick`s spent idle, after one more. `opening`: a stream is being prepared.
fn idle_ticks(ticks: u32, idle: bool, opening: bool) -> u32 {
    if idle && !opening { ticks.saturating_add(1) } else { 0 }
}

/// `PLAYER_UI` (read only once: these functions are called on every `tick`).
fn debug_ui_spec() -> &'static str {
    static SPEC: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    SPEC.get_or_init(|| std::env::var("PLAYER_UI").unwrap_or_default())
}

/// `PLAYER_UI=controls,menu,stats,help,seek:0.4`: forced interface states, to check
/// the rendering with screenshots (without a mouse).
fn debug_ui(flag: &str) -> bool {
    debug_ui_spec().split(',').any(|p| p == flag)
}

/// Numeric value of a `PLAYER_UI` setting (`seek:0.4`, `pauseat:12`).
fn debug_ui_value(prefix: &str) -> Option<f64> {
    debug_ui_spec().split(',').find_map(|p| p.strip_prefix(prefix)?.parse().ok())
}

/// Wayland pointers of the GPUI window, to attach the video subsurface to it.
#[cfg(target_os = "linux")]
fn parent_window(window: &Window) -> Option<crate::mpv::ParentWindow> {
    use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
    let RawWindowHandle::Wayland(w) = HasWindowHandle::window_handle(window).ok()?.as_raw() else {
        return None;
    };
    let RawDisplayHandle::Wayland(d) = HasDisplayHandle::display_handle(window).ok()?.as_raw() else {
        return None;
    };
    Some(crate::mpv::ParentWindow { display: d.display.as_ptr(), surface: w.surface.as_ptr() })
}

/// Handle of the GPUI window, parent of the video window.
#[cfg(windows)]
fn parent_window(window: &Window) -> Option<crate::mpv::ParentWindow> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let RawWindowHandle::Win32(w) = HasWindowHandle::window_handle(window).ok()?.as_raw() else {
        return None;
    };
    Some(crate::mpv::ParentWindow { hwnd: w.hwnd.get() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slow_start_does_not_count_as_idle() {
        assert_eq!(idle_ticks(29, true, false), RELEASE_RENDER_AFTER_TICKS);
        assert_eq!(idle_ticks(29, true, true), 0);
        assert_eq!(idle_ticks(29, false, false), 0);
    }

    #[test]
    fn a_seek_is_shown_until_mpv_is_there() {
        let t = Instant::now();
        let h = SeekHold { target: 60., restart_gen: 4, at: t };
        let ps = PlayerState { loaded: true, restart_gen: 4, seeking: true, ..Default::default() };
        assert!(!h.over(&ps, t));
        assert!(!h.over(&PlayerState { seeking: false, ..ps.clone() }, t)); // not started yet
        assert!(!h.over(&PlayerState { restart_gen: 5, ..ps.clone() }, t)); // an earlier one ended
        assert!(h.over(&PlayerState { restart_gen: 5, seeking: false, ..ps.clone() }, t));
        assert!(h.over(&PlayerState { loaded: false, ..ps.clone() }, t));
        assert!(h.over(&ps, t + SEEK_HOLD + Duration::from_millis(1)));
    }

    #[test]
    fn a_file_is_audio_only_once_its_tracks_are_known() {
        let status = |loaded, has_video| Status { loaded, has_video, ..Default::default() };
        assert!(!status(false, false).audio_only()); // still opening
        assert!(!status(true, true).audio_only());
        assert!(status(true, false).audio_only());
    }
}
