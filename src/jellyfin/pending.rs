//! Abrupt shutdown during Jellyfin playback: the final position must still reach the
//! server (otherwise "Resume" keeps an old position and the session stays open on the
//! server side).
//!
//! - the last progress report is kept in memory and on disk
//!   (`~/.local/state/lantern/jellyfin-pending.json`, on every send, every 10 s);
//! - signal (`kill`, Ctrl+C, end of session) or panic: `flush_now` sends it at once;
//! - shutdown that cannot be intercepted (`kill -9`, power cut): `flush_at_startup`
//!   sends it on the next launch.

use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::{Client, PlaybackReport, Session};

#[derive(Clone, Serialize, Deserialize)]
struct Pending {
    session: Session,
    report: PlaybackReport,
}

static CURRENT: Mutex<Option<Pending>> = Mutex::new(None);

fn file() -> Option<std::path::PathBuf> {
    Some(crate::paths::state_dir()?.join("jellyfin-pending.json"))
}

/// Stores the last progress report (in memory and on disk, private file).
pub fn save(session: &Session, report: &PlaybackReport) {
    let p = Pending { session: session.clone(), report: report.clone() };
    if let (Some(f), Ok(text)) = (file(), serde_json::to_string(&p)) {
        use std::io::Write;
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        // contains the token: readable by the user only
        if let Ok(mut out) = crate::paths::create_private(&f) {
            let _ = out.write_all(text.as_bytes());
        }
    }
    *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = Some(p);
}

/// Playback ended normally.
pub fn clear() {
    *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = None;
    if let Some(f) = file() {
        let _ = std::fs::remove_file(f);
    }
}

fn send(p: &Pending) -> bool {
    let client = Client::new(p.session.clone());
    let ok = client.report_stopped(&p.report).is_ok();
    if p.report.play_method == "Transcode" {
        client.stop_transcoding(&p.report.play_session_id);
    }
    ok
}

/// Sends the current playback as stopped right away (signal, panic). Blocking.
pub fn flush_now() {
    let p = CURRENT.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(p) = p
        && send(&p)
        && let Some(f) = file()
    {
        let _ = std::fs::remove_file(f);
    }
}

/// At startup: ends, on the server side, a playback interrupted the previous time.
pub fn flush_at_startup() {
    // only once per launch: later, the file is that of the current playback
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let Some(f) = file() else { return };
    let Some(p) = std::fs::read_to_string(&f).ok().and_then(|t| serde_json::from_str::<Pending>(&t).ok()) else {
        return;
    };
    if send(&p) {
        let _ = std::fs::remove_file(f);
    }
}

/// Intercepts SIGTERM, SIGINT and SIGHUP: sends the final position then exits.
/// Call at the very start of `main`, before any other thread is created (the signal
/// mask is inherited: only the dedicated thread receives them).
pub fn install_handlers() {
    // (Windows: no signals; a closed session is caught up by `flush_at_startup`)
    #[cfg(target_os = "linux")]
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for s in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::sigaddset(&mut set, s);
        }
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        let _ = std::thread::Builder::new().name("signals".into()).spawn(move || {
            let mut sig: libc::c_int = 0;
            libc::sigwait(&set, &mut sig);
            flush_now();
            // immediate exit: `exit` would run the libraries' cleanups (graphics driver,
            // mpv), which can block from this thread
            libc::_exit(128 + sig);
        });
    }
    // panic (even with panic = "abort", the hook runs before the abort)
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        flush_now();
    }));
}
