//! Desktop integration, over D-Bus (`desktop` thread):
//! - **MPRIS**: keyboard/headset media keys and player controls in the
//!   GNOME system menu (title, play/pause, position, volume);
//! - **sleep inhibition**: the screen does not turn off during playback
//!   (`org.freedesktop.ScreenSaver.Inhibit`, handled by GNOME and KDE).
//!
//! mpv only blocks sleep in its own window, not as libmpv.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use zbus::blocking::Connection;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, OwnedValue, Value};

use crate::i18n::tr;
use crate::mpv::{Mpv, PlayerState};

const PATH: &str = "/org/mpris/MediaPlayer2";
const BUS_NAME: &str = "org.mpris.MediaPlayer2.lantern";

/// MPRIS identifier of the current media (changes with each file).
fn track_id(st: &PlayerState) -> ObjectPath<'static> {
    ObjectPath::try_from(format!("/org/lantern/track/{}", st.file_gen)).unwrap()
}

// ------------------------------------------------------------------ MPRIS

struct Root;

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) {}
    fn quit(&self) {}
    #[zbus(property)]
    fn can_quit(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn can_raise(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn identity(&self) -> String {
        "Lantern".into()
    }
    #[zbus(property)]
    fn desktop_entry(&self) -> String {
        "lantern".into()
    }
    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        vec!["file".into(), "http".into(), "https".into()]
    }
    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        Vec::new()
    }
}

/// What the desktop asks for, left to the interface.
pub enum Ask {
    /// Play a file or an address.
    Open(String),
    /// Media keys: another episode or chapter.
    Next,
    Previous,
}

/// Is there something next, or previous? (told by the interface)
#[derive(Default)]
struct Neighbours {
    next: AtomicBool,
    previous: AtomicBool,
}

impl Neighbours {
    fn get(&self) -> (bool, bool) {
        (self.next.load(Ordering::Relaxed), self.previous.load(Ordering::Relaxed))
    }
}

struct Player {
    mpv: Arc<Mpv>,
    neighbours: Arc<Neighbours>,
    ask: Box<dyn Fn(Ask) + Send + Sync>,
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn play(&self) {
        self.mpv.set_flag("pause", false);
    }
    fn pause(&self) {
        self.mpv.set_flag("pause", true);
    }
    fn play_pause(&self) {
        self.mpv.toggle_pause();
    }
    fn stop(&self) {
        self.mpv.set_flag("pause", true);
    }
    fn next(&self) {
        (self.ask)(Ask::Next);
    }
    fn previous(&self) {
        (self.ask)(Ask::Previous);
    }
    /// `offset` in microseconds.
    fn seek(&self, offset: i64) {
        self.mpv.seek_from_desktop(self.mpv.state().pos + offset as f64 / 1e6);
    }
    fn set_position(&self, track: ObjectPath<'_>, position: i64) {
        if track == track_id(&self.mpv.state()) {
            self.mpv.seek_from_desktop(position as f64 / 1e6);
        }
    }
    fn open_uri(&self, uri: &str) {
        (self.ask)(Ask::Open(uri.to_string()));
    }

    #[zbus(signal)]
    async fn seeked(emitter: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> String {
        let st = self.mpv.state();
        if st.idle {
            "Stopped"
        } else if st.paused {
            "Paused"
        } else {
            "Playing"
        }
        .into()
    }
    #[zbus(property)]
    fn loop_status(&self) -> String {
        "None".into()
    }
    #[zbus(property)]
    fn rate(&self) -> f64 {
        self.mpv.state().speed
    }
    #[zbus(property)]
    fn set_rate(&mut self, rate: f64) {
        if rate > 0. {
            self.mpv.speed_from_desktop(rate.clamp(0.25, 4.));
        }
    }
    #[zbus(property)]
    fn shuffle(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedValue> {
        let st = self.mpv.state();
        let mut m = HashMap::new();
        let mut put = |k: &str, v: Value<'_>| {
            if let Ok(v) = OwnedValue::try_from(v) {
                m.insert(k.to_string(), v);
            }
        };
        put("mpris:trackid", Value::from(track_id(&st)));
        if !st.idle {
            put("xesam:title", Value::from(st.title.clone()));
            if st.duration > 0. {
                put("mpris:length", Value::from((st.duration * 1e6) as i64));
            }
        }
        m
    }
    #[zbus(property)]
    fn volume(&self) -> f64 {
        let st = self.mpv.state();
        if st.muted { 0. } else { st.volume / 100. }
    }
    #[zbus(property)]
    fn set_volume(&mut self, v: f64) {
        self.mpv.set_f64("volume", (v * 100.).clamp(0., 100.));
        self.mpv.set_flag("mute", false);
    }
    /// Read on demand by the desktop (no change signal, as MPRIS requires).
    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        (self.mpv.state().pos * 1e6) as i64
    }
    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        0.25
    }
    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        4.
    }
    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.neighbours.get().0
    }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.neighbours.get().1
    }
    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_seek(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------ thread

enum Msg {
    /// The player state changed: signal what moved.
    Update,
    /// Seek finished: MPRIS `Seeked` signal.
    Seeked,
}

/// Handle to the D-Bus thread.
pub struct Desktop {
    tx: Sender<Msg>,
    neighbours: Arc<Neighbours>,
}

impl Desktop {
    /// Starts the thread. Without a session bus, the integration is simply absent.
    /// `ask` is called from another thread with what the desktop asks for.
    pub fn start(mpv: Arc<Mpv>, ask: impl Fn(Ask) + Send + Sync + 'static) -> Self {
        let (tx, rx) = channel();
        let neighbours = Arc::new(Neighbours::default());
        let known = neighbours.clone();
        let _ = std::thread::Builder::new().name("desktop".into()).spawn(move || {
            if let Err(e) = run(mpv, Box::new(ask), known, rx) {
                eprintln!("Desktop integration (D-Bus) unavailable: {e}");
            }
        });
        Self { tx, neighbours }
    }
    /// Is there something for the "next" and "previous" keys? Called often: only a change counts.
    pub fn can_go(&self, next: bool, previous: bool) {
        if self.neighbours.get() != (next, previous) {
            self.neighbours.next.store(next, Ordering::Relaxed);
            self.neighbours.previous.store(previous, Ordering::Relaxed);
            self.update();
        }
    }
    pub fn update(&self) {
        let _ = self.tx.send(Msg::Update);
    }
    pub fn seeked(&self) {
        let _ = self.tx.send(Msg::Seeked);
    }
}

fn run(
    mpv: Arc<Mpv>,
    ask: Box<dyn Fn(Ask) + Send + Sync>,
    neighbours: Arc<Neighbours>,
    rx: Receiver<Msg>,
) -> zbus::Result<()> {
    let conn = zbus::blocking::connection::Builder::session()?
        .name(BUS_NAME)?
        .serve_at(PATH, Root)?
        .serve_at(PATH, Player { mpv: mpv.clone(), neighbours: neighbours.clone(), ask })?
        .build()?;
    let iface = conn.object_server().interface::<_, Player>(PATH)?;
    let emitter = iface.signal_emitter().clone();

    let mut last = mpv.state();
    let mut last_neighbours = (false, false);
    let mut inhibit: Option<u32> = None;
    while let Ok(msg) = rx.recv() {
        let st = mpv.state();
        match msg {
            Msg::Seeked => {
                let _ = zbus::block_on(Player::seeked(&emitter, (st.pos * 1e6) as i64));
            }
            Msg::Update => {
                let p = iface.get();
                let around = neighbours.get();
                zbus::block_on(async {
                    if (st.idle, st.paused) != (last.idle, last.paused) {
                        let _ = p.playback_status_changed(&emitter).await;
                    }
                    if (st.idle, &st.title, st.duration, st.file_gen)
                        != (last.idle, &last.title, last.duration, last.file_gen)
                    {
                        let _ = p.metadata_changed(&emitter).await;
                    }
                    if (st.volume, st.muted) != (last.volume, last.muted) {
                        let _ = p.volume_changed(&emitter).await;
                    }
                    if st.speed != last.speed {
                        let _ = p.rate_changed(&emitter).await;
                    }
                    if around.0 != last_neighbours.0 {
                        let _ = p.can_go_next_changed(&emitter).await;
                    }
                    if around.1 != last_neighbours.1 {
                        let _ = p.can_go_previous_changed(&emitter).await;
                    }
                });
                last_neighbours = around;
            }
        }
        // inhibit sleep as long as a video is playing
        let playing = !st.idle && !st.paused;
        match (playing, inhibit) {
            (true, None) => inhibit = screensaver_inhibit(&conn),
            (false, Some(cookie)) => {
                screensaver_release(&conn, cookie);
                inhibit = None;
            }
            _ => {}
        }
        last = st;
    }
    if let Some(cookie) = inhibit {
        screensaver_release(&conn, cookie);
    }
    Ok(())
}

fn screensaver_inhibit(conn: &Connection) -> Option<u32> {
    let reply = conn
        .call_method(
            Some("org.freedesktop.ScreenSaver"),
            "/org/freedesktop/ScreenSaver",
            Some("org.freedesktop.ScreenSaver"),
            "Inhibit",
            &("lantern", tr("Lecture vidéo", "Video playback")),
        )
        .map_err(|e| eprintln!("Could not inhibit sleep: {e}"))
        .ok()?;
    reply.body().deserialize::<u32>().ok()
}

fn screensaver_release(conn: &Connection, cookie: u32) {
    let _ = conn.call_method(
        Some("org.freedesktop.ScreenSaver"),
        "/org/freedesktop/ScreenSaver",
        Some("org.freedesktop.ScreenSaver"),
        "UnInhibit",
        &(cookie,),
    );
}
