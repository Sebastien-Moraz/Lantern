//! `mpv-events` thread: receives mpv's notifications (observed properties,
//! file loaded, seek finished) and keeps `PlayerState` up to date.

use super::*;

/// Player state, kept up to date by mpv's notifications (`mpv-events` thread):
/// reading it only costs a lock, no call to mpv.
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
    /// mpv has configured the video output (at least one frame ready).
    pub video_ready: bool,
    /// Incremented when a file ends by itself (played to the end).
    pub eof_gen: u64,
    /// Incremented when a file stops on an error (`error` says which one).
    pub error_gen: u64,
    pub error: String,
    /// End of the buffered range, in seconds.
    pub cache_end: f64,
    /// Incremented when the track list changes.
    pub tracks_gen: u64,
    /// Incremented for each file loaded.
    pub file_gen: u64,
    /// Incremented when playback (re)starts at a new place: file opened, seek finished.
    pub restart_gen: u64,
    /// Channel layout of the audio track as decoded ("stereo", "5.1(side)"…), empty without one.
    pub audio_layout: String,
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
            eof_gen: 0,
            error_gen: 0,
            error: String::new(),
            cache_end: 0.,
            tracks_gen: 0,
            file_gen: 0,
            restart_gen: 0,
            audio_layout: String::new(),
        }
    }
}

/// What changed, reported to the UI.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change {
    /// New video frame (readback mode), or subsurface moved (direct mode).
    Frame,
    /// An important piece of state changed (pause, title, volume…), not just the position.
    State,
    /// Seek in the video finished.
    Seeked,
}

/// Observed properties: (name, format). The index is used as the identifier.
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
    ("audio-params/channels", MPV_FORMAT_STRING),
];

/// Replaces `*slot` with `v`; `true` if the value changed.
fn set<T: PartialEq>(slot: &mut T, v: T) -> bool {
    let changed = *slot != v;
    *slot = v;
    changed
}

/// Waits for mpv's notifications and keeps `PlayerState` up to date.
pub(super) fn event_loop(handle: Handle, shared: Arc<Shared>) {
    while !shared.events_stop.load(Ordering::Relaxed) {
        let ev = unsafe { &*mpv_wait_event(handle.0, -1.) };
        match ev.event_id {
            EVENT_SHUTDOWN => break,
            EVENT_FILE_LOADED => {
                shared.player.lock().unwrap().file_gen += 1;
                (shared.notify)(Change::State);
            }
            EVENT_END_FILE => {
                let end = unsafe { &*(ev.data as *const MpvEventEndFile) };
                let mut st = shared.player.lock().unwrap();
                match end.reason {
                    END_FILE_EOF => st.eof_gen += 1,
                    END_FILE_ERROR => {
                        st.error_gen += 1;
                        st.error = err_str(end.error);
                    }
                    _ => continue, // stop requested, file replaced
                }
                drop(st);
                (shared.notify)(Change::State);
            }
            EVENT_PLAYBACK_RESTART => {
                shared.player.lock().unwrap().restart_gen += 1;
                (shared.notify)(Change::Seeked)
            }
            EVENT_PROPERTY_CHANGE => {
                let prop = unsafe { &*(ev.data as *const MpvEventProperty) };
                let Some(&(name, _)) = OBSERVED.get(ev.reply_userdata as usize) else { continue };
                let present = prop.format != MPV_FORMAT_NONE && !prop.data.is_null();
                let flag = || present && unsafe { *(prop.data as *const c_int) } != 0;
                let num = |default: f64| if present { unsafe { *(prop.data as *const f64) } } else { default };
                let text = || {
                    if !present {
                        return String::new();
                    }
                    let p = unsafe { *(prop.data as *const *const c_char) };
                    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
                };
                let mut st = shared.player.lock().unwrap();
                let st = &mut *st;
                // the position and the cache change constantly: the UI re-reads them at its own pace
                let important = match name {
                    "idle-active" => set(&mut st.idle, !present || flag()),
                    "time-pos" => {
                        st.pos = num(0.);
                        false
                    }
                    "duration" => set(&mut st.duration, num(0.)),
                    "pause" => set(&mut st.paused, flag()),
                    "volume" => set(&mut st.volume, num(100.)),
                    "mute" => set(&mut st.muted, flag()),
                    "speed" => set(&mut st.speed, num(1.)),
                    "media-title" => set(&mut st.title, text()),
                    "audio-params/channels" => set(&mut st.audio_layout, text()),
                    "paused-for-cache" => set(&mut st.paused_for_cache, flag()),
                    "seeking" => set(&mut st.seeking, flag()),
                    "core-idle" => set(&mut st.core_idle, flag()),
                    "vo-configured" => set(&mut st.video_ready, flag()),
                    "demuxer-cache-time" => {
                        st.cache_end = num(0.);
                        false
                    }
                    "track-list" => {
                        st.tracks_gen += 1;
                        true
                    }
                    _ => false,
                };
                if important {
                    (shared.notify)(Change::State);
                }
            }
            _ => {}
        }
    }
}
