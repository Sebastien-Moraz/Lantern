//! Lecture d'un élément Jellyfin : flux direct dans mpv, sous-titres externes,
//! reprise, et suivi de lecture envoyé au serveur (début, progression, arrêt) pour
//! que « Reprendre » et « vu » soient à jour partout.

use super::*;
use crate::jellyfin::{Client, Item, PlaybackReport, TICKS_PER_SEC};

/// Intervalle d'envoi de la progression au serveur.
const REPORT_EVERY: Duration = Duration::from_secs(10);

pub(super) struct JellyfinPlayback {
    client: Client,
    report: PlaybackReport,
    last_report: Instant,
    /// Dernière position connue (la position de mpv retombe à 0 à l'arrêt).
    last_pos: f64,
}

/// Valeur d'option mpv protégée (`%longueur%texte`) : virgules et `=` autorisés.
fn quoted(v: &str) -> String {
    format!("%{}%{v}", v.len())
}

/// Titre affiché (barre de titre, MPRIS) : « Série — S01E03 · Épisode » ou le film.
fn display_title(item: &Item) -> String {
    match (item.kind.as_str(), &item.series_name) {
        ("Episode", Some(s)) => format!("{s} — {} · {}", item.episode_code().unwrap_or_default(), item.name),
        _ => match item.production_year {
            Some(y) => format!("{} ({y})", item.name),
            None => item.name.clone(),
        },
    }
}

/// Format de fichier d'un sous-titre externe, d'après son codec.
fn subtitle_format(codec: Option<&str>) -> &'static str {
    match codec.unwrap_or("") {
        "ass" | "ssa" => "ass",
        "webvtt" | "vtt" => "vtt",
        _ => "srt",
    }
}

impl Player {
    /// Lit `item` à partir de `start` secondes (la fiche complète est relue d'abord,
    /// pour connaître le fichier et ses pistes).
    pub(super) fn play_jellyfin(&mut self, item: Item, start: f64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.browser.read(cx).client_for_playback() else { return };
        self.osd(format!("Chargement de « {} »…", item.name), cx);
        let c = client.clone();
        cx.spawn_in(window, async move |this, cx| {
            let full = cx.background_executor().spawn(async move { c.item(&item.id) }).await;
            let _ = this.update_in(cx, |this, window, cx| match full {
                Ok(full) => this.start_jellyfin(client, full, start, window, cx),
                Err(e) => {
                    this.error = Some(format!("Jellyfin : {e}").into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn start_jellyfin(&mut self, client: Client, item: Item, start: f64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.mpv.clone() else { return };
        let Some(source) = item.media_sources.first() else {
            self.error = Some("Jellyfin : aucun fichier lisible pour cet élément.".into());
            cx.notify();
            return;
        };
        self.stop_jellyfin(cx);
        self.clear_frame(window, cx);

        let session_id = Client::new_play_session_id();
        let url = client.stream_url(&item.id, &source.id, &session_id);
        let mut opts = vec![
            format!("force-media-title={}", quoted(&display_title(&item))),
            // fin du film : retour au catalogue (pas de boucle, pas d'image figée)
            "loop-file=no".into(),
            "keep-open=no".into(),
            // la reprise est gérée par Jellyfin ; l'URL (avec le jeton) n'est pas mémorisée
            "save-position-on-quit=no".into(),
            "resume-playback=no".into(),
        ];
        if start > 1. {
            opts.push(format!("start={start:.1}"));
        }
        for s in source.media_streams.iter().filter(|s| s.kind == "Subtitle" && s.is_external) {
            let path = format!(
                "/Videos/{}/{}/Subtitles/{}/0/Stream.{}",
                item.id,
                source.id,
                s.index,
                subtitle_format(s.codec.as_deref())
            );
            opts.push(format!("sub-files-append={}", quoted(&client.absolute_url(&path))));
        }
        match m.command(&["loadfile", &url, "replace", "-1", &opts.join(",")]) {
            Ok(()) => {
                m.set_flag("pause", false);
                self.error = None;
                self.st.idle = false;
            }
            Err(e) => {
                self.error = Some(format!("mpv : {e}").into());
                cx.notify();
                return;
            }
        }

        let report = PlaybackReport {
            item_id: item.id.clone(),
            media_source_id: source.id.clone(),
            play_session_id: session_id,
            position_ticks: (start * TICKS_PER_SEC) as i64,
            can_seek: true,
            play_method: "DirectStream".into(),
            volume_level: self.st.volume as i32,
            ..Default::default()
        };
        let (c, r) = (client.clone(), report.clone());
        cx.background_executor()
            .spawn(async move {
                if let Err(e) = c.report_start(&r) {
                    eprintln!("Jellyfin : {e}");
                }
            })
            .detach();
        self.jellyfin = Some(JellyfinPlayback { client, report, last_report: Instant::now(), last_pos: start });
        self.menu = Menu::Closed;
        self.poke(cx);
        cx.notify();
    }

    /// Appelé régulièrement : envoie la progression (toutes les 10 s, ou tout de suite
    /// quand la pause change).
    pub(super) fn jellyfin_tick(&mut self, cx: &mut Context<Self>) {
        let (paused, muted, volume, pos, idle) =
            (self.st.paused, self.st.muted, self.st.volume, self.st.pos, self.st.idle);
        let Some(j) = &mut self.jellyfin else { return };
        if idle {
            return;
        }
        if pos > 0. {
            j.last_pos = pos;
        }
        if j.last_report.elapsed() < REPORT_EVERY && paused == j.report.is_paused {
            return;
        }
        j.last_report = Instant::now();
        j.report.position_ticks = (j.last_pos * TICKS_PER_SEC) as i64;
        j.report.is_paused = paused;
        j.report.is_muted = muted;
        j.report.volume_level = volume as i32;
        let (c, r) = (j.client.clone(), j.report.clone());
        cx.background_executor().spawn(async move { c.report_progress(&r) }).detach();
    }

    /// Fin de lecture : position finale envoyée au serveur (il marque « vu » au-delà
    /// de 90 %), puis l'accueil du catalogue est rafraîchi.
    pub(super) fn stop_jellyfin(&mut self, cx: &mut Context<Self>) {
        let Some(mut j) = self.jellyfin.take() else { return };
        j.report.position_ticks = (j.last_pos * TICKS_PER_SEC) as i64;
        let browser = self.browser.downgrade();
        cx.spawn(async move |_, cx| {
            let c = j.client.clone();
            let r = j.report.clone();
            let _ = cx.background_executor().spawn(async move { c.report_stopped(&r) }).await;
            let _ = browser.update(cx, |b, cx| b.load_home(cx));
        })
        .detach();
    }

    /// À la fermeture de l'appli : envoi bloquant (le processus va s'arrêter).
    pub(super) fn stop_jellyfin_blocking(&mut self) {
        if let Some(mut j) = self.jellyfin.take() {
            j.report.position_ticks = (j.last_pos * TICKS_PER_SEC) as i64;
            let _ = j.client.report_stopped(&j.report);
        }
    }
}
