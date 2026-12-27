//! `mpv-events` thread: receives mpv's notifications (observed properties,
//! file loaded, seek finished) and keeps `PlayerState` up to date.

use std::time::Instant;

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
    /// The current file is open: its tracks are known.
    pub loaded: bool,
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
            loaded: false,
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
    ("dwidth", MPV_FORMAT_INT64),
    ("dheight", MPV_FORMAT_INT64),
];

/// Replaces `*slot` with `v`; `true` if the value changed.
fn set<T: PartialEq>(slot: &mut T, v: T) -> bool {
    let changed = *slot != v;
    *slot = v;
    changed
}

/// Integer property, 0 if it is not available.
fn get_i64(handle: Handle, name: &CStr) -> i64 {
    let mut v = 0i64;
    let r = unsafe { mpv_get_property(handle.0, name.as_ptr(), MPV_FORMAT_INT64, &mut v as *mut _ as _) };
    if r >= 0 { v } else { 0 }
}

/// Speed as the interface and the desktop know it. In a SyncPlay group everyone plays at 1×:
/// what differs only catches up with the group, for a moment.
fn shown_speed(speed: f64, grouped: bool) -> f64 {
    if grouped { 1. } else { speed }
}

/// Waits for mpv's notifications and keeps `PlayerState` up to date.
pub(super) fn event_loop(handle: Handle, shared: Arc<Shared>) {
    // display size of the video, 0 without one
    let (mut dw, mut dh) = (0i64, 0i64);
    while !shared.events_stop.load(Ordering::Relaxed) {
        let ev = unsafe { &*mpv_wait_event(handle.0, -1.) };
        match ev.event_id {
            EVENT_SHUTDOWN => break,
            EVENT_COMMAND_REPLY if ev.reply_userdata == SCRUB_SEEK && ev.error < 0 => {
                *shared.scrub.lock().unwrap() = Scrub::default(); // (it will not finish)
            }
            EVENT_FILE_LOADED => {
                *shared.scrub.lock().unwrap() = Scrub::default();
                let mut st = shared.player.lock().unwrap();
                st.file_gen += 1;
                st.loaded = true;
                drop(st);
                (shared.notify)(Change::State);
            }
            EVENT_END_FILE => {
                let end = unsafe { &*(ev.data as *const MpvEventEndFile) };
                let mut st = shared.player.lock().unwrap();
                st.loaded = false;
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
                // mpv says nothing when the new stream has the size of the previous one, which
                // `load_with` has forgotten
                (dw, dh) = (get_i64(handle, c"dwidth"), get_i64(handle, c"dheight"));
                shared.set_video_size(dw, dh);
                shared.player.lock().unwrap().restart_gen += 1;
                let mut scrub = shared.scrub.lock().unwrap();
                if let Some(pct) = scrub.finished(Instant::now()) {
                    let _ = scrub_seek(handle, pct, true);
                }
                drop(scrub);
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
                if matches!(name, "dwidth" | "dheight") {
                    let v = if present { unsafe { *(prop.data as *const i64) } } else { 0 };
                    *(if name == "dwidth" { &mut dw } else { &mut dh }) = v;
                    shared.set_video_size(dw, dh);
                    continue;
                }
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
                    "speed" => set(&mut st.speed, shown_speed(num(1.), shared.grouped.load(Ordering::Relaxed))),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catching_up_with_a_group_is_not_shown_as_a_speed() {
        assert_eq!(shown_speed(1.05, true), 1.);
        assert_eq!(shown_speed(1.05, false), 1.05);
    }
}
