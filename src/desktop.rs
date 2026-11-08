//! Intégration au bureau, par D-Bus (thread `desktop`) :
//! - **MPRIS** : touches multimédia du clavier/casque et contrôles du lecteur dans
//!   le menu système de GNOME (titre, lecture/pause, position, volume) ;
//! - **anti-veille** : l'écran ne s'éteint pas pendant la lecture
//!   (`org.freedesktop.ScreenSaver.Inhibit`, géré par GNOME et KDE).
//!
//! mpv ne bloque la mise en veille que dans sa propre fenêtre, pas en libmpv.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use zbus::blocking::Connection;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, OwnedValue, Value};

use crate::mpv::{MpvSlot, PlayerState};

const PATH: &str = "/org/mpris/MediaPlayer2";
const BUS_NAME: &str = "org.mpris.MediaPlayer2.gpui_player";

/// Identifiant MPRIS du média en cours (change à chaque fichier).
fn track_id(st: &PlayerState) -> ObjectPath<'static> {
    ObjectPath::try_from(format!("/org/gpui_player/track/{}", st.file_gen)).unwrap()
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
        "Lecteur".into()
    }
    #[zbus(property)]
    fn desktop_entry(&self) -> String {
        "gpui-player".into()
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

struct Player {
    /// Lecteur actif (il change quand la qualité change : voir `MpvSlot`).
    slot: MpvSlot,
}

impl Player {
    fn mpv(&self) -> Arc<crate::mpv::Mpv> {
        self.slot.read().unwrap().clone()
    }
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn play(&self) {
        self.mpv().set_flag("pause", false);
    }
    fn pause(&self) {
        self.mpv().set_flag("pause", true);
    }
    fn play_pause(&self) {
        self.mpv().toggle_pause();
    }
    fn stop(&self) {
        self.mpv().set_flag("pause", true);
    }
    fn next(&self) {}
    fn previous(&self) {}
    /// `offset` en microsecondes.
    fn seek(&self, offset: i64) {
        self.mpv().seek_relative(offset as f64 / 1e6);
    }
    fn set_position(&self, track: ObjectPath<'_>, position: i64) {
        if track == track_id(&self.mpv().state()) {
            let _ = self.mpv().command(&["seek", &format!("{:.3}", position as f64 / 1e6), "absolute"]);
        }
    }
    fn open_uri(&self, uri: &str) {
        let _ = self.mpv().load(uri);
    }

    #[zbus(signal)]
    async fn seeked(emitter: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> String {
        let st = self.mpv().state();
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
        self.mpv().state().speed
    }
    #[zbus(property)]
    fn set_rate(&mut self, rate: f64) {
        if rate > 0. {
            self.mpv().set_f64("speed", rate.clamp(0.25, 4.));
        }
    }
    #[zbus(property)]
    fn shuffle(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedValue> {
        let st = self.mpv().state();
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
        let st = self.mpv().state();
        if st.muted { 0. } else { st.volume / 100. }
    }
    #[zbus(property)]
    fn set_volume(&mut self, v: f64) {
        self.mpv().set_f64("volume", (v * 100.).clamp(0., 100.));
        self.mpv().set_flag("mute", false);
    }
    /// Lue à la demande par le bureau (pas de signal de changement, comme le veut MPRIS).
    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        (self.mpv().state().pos * 1e6) as i64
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
        false
    }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        false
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
    /// L'état du lecteur a changé : signaler ce qui a bougé.
    Update,
    /// Saut terminé : signal MPRIS `Seeked`.
    Seeked,
}

/// Poignée vers le thread D-Bus.
pub struct Desktop {
    tx: Sender<Msg>,
}

impl Desktop {
    /// Lance le thread. Sans bus de session, l'intégration est simplement absente.
    pub fn start(mpv: MpvSlot) -> Self {
        let (tx, rx) = channel();
        let _ = std::thread::Builder::new().name("desktop".into()).spawn(move || {
            if let Err(e) = run(mpv, rx) {
                eprintln!("Intégration au bureau (D-Bus) indisponible : {e}");
            }
        });
        Self { tx }
    }
    pub fn update(&self) {
        let _ = self.tx.send(Msg::Update);
    }
    pub fn seeked(&self) {
        let _ = self.tx.send(Msg::Seeked);
    }
}

fn run(slot: MpvSlot, rx: Receiver<Msg>) -> zbus::Result<()> {
    let mpv = || slot.read().unwrap().clone();
    let conn = zbus::blocking::connection::Builder::session()?
        .name(BUS_NAME)?
        .serve_at(PATH, Root)?
        .serve_at(PATH, Player { slot: slot.clone() })?
        .build()?;
    let iface = conn.object_server().interface::<_, Player>(PATH)?;
    let emitter = iface.signal_emitter().clone();

    let mut last = mpv().state();
    let mut inhibit: Option<u32> = None;
    while let Ok(msg) = rx.recv() {
        let st = mpv().state();
        match msg {
            Msg::Seeked => {
                let _ = zbus::block_on(Player::seeked(&emitter, (st.pos * 1e6) as i64));
            }
            Msg::Update => {
                let p = iface.get();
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
                });
            }
        }
        // anti-veille tant qu'une vidéo est en lecture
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
            &("gpui-player", "Lecture vidéo"),
        )
        .map_err(|e| eprintln!("Anti-veille impossible : {e}"))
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
