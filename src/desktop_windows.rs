//! Desktop integration on Windows (`desktop` thread): the screen does not turn off
//! and the computer does not go to sleep while a video is playing.
//!
//! (Media keys and the system media overlay are handled by mpv itself: `media-controls`.)

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use crate::mpv::Mpv;

const ES_CONTINUOUS: u32 = 0x8000_0000;
const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;
const ES_DISPLAY_REQUIRED: u32 = 0x0000_0002;

#[link(name = "kernel32")]
unsafe extern "system" {
    /// The state belongs to the calling thread: always called from the `desktop` thread.
    fn SetThreadExecutionState(flags: u32) -> u32;
}

enum Msg {
    Update,
}

/// Handle to the desktop thread.
pub struct Desktop {
    tx: Sender<Msg>,
}

impl Desktop {
    /// (`open`: nothing asks for a file to be played on Windows)
    pub fn start(mpv: Arc<Mpv>, _open: impl Fn(String) + Send + Sync + 'static) -> Self {
        let (tx, rx) = channel();
        let _ = std::thread::Builder::new().name("desktop".into()).spawn(move || run(mpv, rx));
        Self { tx }
    }
    pub fn update(&self) {
        let _ = self.tx.send(Msg::Update);
    }
    pub fn seeked(&self) {}
}

fn run(mpv: Arc<Mpv>, rx: Receiver<Msg>) {
    let mut awake = false;
    while let Ok(Msg::Update) = rx.recv() {
        let st = mpv.state();
        let playing = !st.idle && !st.paused;
        if playing != awake {
            awake = playing;
            let keep = if playing { ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED } else { 0 };
            unsafe { SetThreadExecutionState(ES_CONTINUOUS | keep) };
        }
    }
    unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
}
