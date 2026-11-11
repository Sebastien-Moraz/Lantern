//! Thread `mpv-events` : reçoit les notifications de mpv (propriétés observées,
//! fichier chargé, saut terminé) et tient `PlayerState` à jour.

use super::*;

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
    /// Fin du fichier atteinte (le lecteur reste sur la dernière image).
    pub eof: bool,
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
            eof: false,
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
pub(super) const OBSERVED: &[(&str, c_int)] = &[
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
    ("eof-reached", MPV_FORMAT_FLAG),
];

/// Attend les notifications de mpv et tient `PlayerState` à jour.
pub(super) fn event_loop(handle: Handle, shared: Arc<Shared>) {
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
                    "eof-reached" => st.eof = flag(),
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
