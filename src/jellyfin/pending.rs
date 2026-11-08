//! Fermeture brutale pendant une lecture Jellyfin : la position finale doit quand même
//! arriver au serveur (sinon « Reprendre » garde une position ancienne et la session
//! reste ouverte côté serveur).
//!
//! - la dernière progression est gardée en mémoire et sur disque
//!   (`~/.local/state/gpui-player/jellyfin-pending.json`, à chaque envoi, toutes les 10 s) ;
//! - signal (`kill`, Ctrl+C, fin de session) ou panique : `flush_now` l'envoie aussitôt ;
//! - arrêt impossible à intercepter (`kill -9`, coupure de courant) : `flush_at_startup`
//!   l'envoie au lancement suivant.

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

/// Mémorise la dernière progression (en mémoire et sur disque, fichier privé).
pub fn save(session: &Session, report: &PlaybackReport) {
    let p = Pending { session: session.clone(), report: report.clone() };
    if let (Some(f), Ok(text)) = (file(), serde_json::to_string(&p)) {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        // contient le jeton : lisible par l'utilisateur seul
        if let Ok(mut out) = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&f) {
            let _ = out.write_all(text.as_bytes());
        }
    }
    *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = Some(p);
}

/// La lecture s'est terminée normalement.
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

/// Envoie tout de suite la lecture en cours comme terminée (signal, panique). Bloquant.
pub fn flush_now() {
    let p = CURRENT.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(p) = p
        && send(&p)
        && let Some(f) = file()
    {
        let _ = std::fs::remove_file(f);
    }
}

/// Au lancement : termine côté serveur une lecture interrompue la fois précédente.
pub fn flush_at_startup() {
    // une seule fois par lancement : plus tard, le fichier est celui de la lecture en cours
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

/// Intercepte SIGTERM, SIGINT et SIGHUP : envoie la position finale puis quitte.
/// À appeler au tout début de `main`, avant la création d'autres threads (le masque
/// de signaux est hérité : seul le thread dédié les reçoit).
pub fn install_handlers() {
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
            // sortie immédiate : `exit` lancerait les nettoyages des bibliothèques (pilote
            // graphique, mpv), qui peuvent bloquer depuis ce thread
            libc::_exit(128 + sig);
        });
    }
    // panique (même avec panic = "abort", le hook s'exécute avant l'arrêt)
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        flush_now();
    }));
}
