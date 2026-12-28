//! mpv without picture nor sound, for the tests: what it asks for, and where it plays.

use std::time::{Duration, Instant};

use super::ffi::*;
use super::*;

pub(crate) struct Headless(Handle);

impl Headless {
    /// Opens `url` as the player does, paused at `start` seconds.
    pub(crate) fn open(url: &str, start: f64) -> Self {
        let m = Self(Handle(unsafe { mpv_create() }));
        let start = format!("{start:.2}");
        let options = [
            ("config", "no"),
            ("ytdl", "no"),
            ("vo", "null"),
            ("ao", "null"),
            ("hwdec", "no"),
            ("pause", "yes"),
            ("cache", "yes"),
            ("cache-secs", "5"),
            ("demuxer-readahead-secs", "5"),
            ("start", &start),
        ];
        for (name, value) in options {
            let (name, value) = (c_string(name).unwrap(), c_string(value).unwrap());
            assert!(unsafe { mpv_set_option_string(m.0.0, name.as_ptr(), value.as_ptr()) } >= 0, "{name:?}");
        }
        assert!(unsafe { mpv_initialize(m.0.0) } >= 0);
        m.command(&["loadfile", url]);
        m.wait_restart();
        m
    }

    fn command(&self, args: &[&str]) {
        let owned: Vec<_> = args.iter().map(|a| c_string(a).unwrap()).collect();
        let mut args: Vec<_> = owned.iter().map(|a| a.as_ptr()).chain([std::ptr::null()]).collect();
        check(unsafe { mpv_command(self.0.0, args.as_mut_ptr()) }, "command").unwrap();
    }

    fn wait_restart(&self) {
        let limit = Instant::now() + Duration::from_secs(20);
        while Instant::now() < limit {
            match unsafe { (*mpv_wait_event(self.0.0, 1.)).event_id } {
                EVENT_PLAYBACK_RESTART => return,
                EVENT_END_FILE => panic!("mpv gave up"),
                _ => {}
            }
        }
        panic!("mpv did not start");
    }

    pub(crate) fn seek(&self, to: f64) {
        self.command(&["seek", &to.to_string(), "absolute+exact"]);
        self.wait_restart();
    }

    pub(crate) fn number(&self, name: &str) -> f64 {
        let name = c_string(name).unwrap();
        let mut v = 0f64;
        let r = unsafe { mpv_get_property(self.0.0, name.as_ptr(), MPV_FORMAT_DOUBLE, &mut v as *mut _ as _) };
        check(r, "property").unwrap();
        v
    }
}

impl Drop for Headless {
    fn drop(&mut self) {
        unsafe { mpv_terminate_destroy(self.0.0) }
    }
}
