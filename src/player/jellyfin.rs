//! Lecture d'un élément Jellyfin : flux direct (fichier d'origine) ou transcodé par le
//! serveur à la qualité choisie, sous-titres externes, reprise, et suivi de lecture envoyé
//! au serveur (début, progression, arrêt) pour que « Reprendre » et « vu » soient à jour.

use super::*;
use crate::jellyfin::{Client, Item, MediaSource, PlaybackReport, Quality, TICKS_PER_SEC};

/// Intervalle d'envoi de la progression au serveur.
const REPORT_EVERY: Duration = Duration::from_secs(10);

pub(super) struct JellyfinPlayback {
    pub(super) client: Client,
    /// Fiche complète de l'élément lu.
    pub(super) item: Item,
    /// Fichier d'origine (pour les infos de résolution et de débit).
    pub(super) source: MediaSource,
    /// Qualité transcodée par le serveur, `None` en lecture directe.
    pub(super) transcoded: Option<Quality>,
    pub(super) report: PlaybackReport,
    last_report: Instant,
    /// Dernière position connue (la position de mpv retombe à 0 à l'arrêt).
    pub(super) last_pos: f64,
}

/// Ce qu'il faut donner à mpv pour lire l'élément.
struct Stream {
    url: String,
    subtitles: Vec<String>,
    play_session_id: String,
    transcoded: Option<Quality>,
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

/// Transcoder n'a de sens que si la qualité demandée est en dessous de l'original.
pub(super) fn needs_transcode(q: Quality, source: &MediaSource) -> bool {
    let w = source.video().and_then(|v| v.width).unwrap_or(u32::MAX);
    let bitrate = source.bitrate.unwrap_or(u64::MAX);
    q.width < w || q.bitrate < bitrate
}

// ------------------------------------------------------------ préférence de qualité

fn quality_file() -> Option<std::path::PathBuf> {
    Some(crate::paths::state_dir()?.join("jellyfin-quality.txt"))
}

/// Qualité choisie la dernière fois (`None` : originale).
pub(super) fn load_quality() -> Option<Quality> {
    let text = std::fs::read_to_string(quality_file()?).ok()?;
    let (size, bitrate) = text.trim().split_once('@')?;
    let (w, h) = size.split_once('x')?;
    Some(Quality { width: w.parse().ok()?, height: h.parse().ok()?, bitrate: bitrate.parse().ok()? })
}

fn save_quality(q: Option<Quality>) {
    let Some(f) = quality_file() else { return };
    let _ = std::fs::create_dir_all(f.parent().unwrap());
    let text = q.map(|q| format!("{}x{}@{}", q.width, q.height, q.bitrate)).unwrap_or_default();
    let _ = std::fs::write(f, text);
}

/// Prépare le flux (bloquant : à appeler en fond).
fn prepare(client: &Client, item: &Item, quality: Option<Quality>, start: f64) -> Result<Stream, String> {
    let source = item.media_sources.first().ok_or("aucun fichier lisible pour cet élément")?;
    if let Some(q) = quality.filter(|q| needs_transcode(*q, source)) {
        let (t, session) = client.transcode_info(&item.id, &source.id, q, start)?;
        let subtitles = t
            .media_streams
            .iter()
            .filter(|s| s.kind == "Subtitle" && s.delivery_method.as_deref() == Some("External"))
            .filter_map(|s| s.delivery_url.as_deref().map(|u| client.absolute_url(u)))
            .collect();
        let url = client.absolute_url(t.transcoding_url.as_deref().unwrap_or_default());
        return Ok(Stream { url, subtitles, play_session_id: session, transcoded: Some(q) });
    }
    let session = Client::new_play_session_id();
    let subtitles = source
        .media_streams
        .iter()
        .filter(|s| s.kind == "Subtitle" && s.is_external)
        .map(|s| {
            client.absolute_url(&format!(
                "/Videos/{}/{}/Subtitles/{}/0/Stream.{}",
                item.id,
                source.id,
                s.index,
                subtitle_format(s.codec.as_deref())
            ))
        })
        .collect();
    Ok(Stream {
        url: client.stream_url(&item.id, &source.id, &session),
        subtitles,
        play_session_id: session,
        transcoded: None,
    })
}

impl Player {
    /// Lit `item` à partir de `start` secondes, à la qualité préférée. La fiche complète
    /// est relue d'abord (fichier, pistes), puis le flux est préparé (transcodage éventuel).
    pub(super) fn play_jellyfin(&mut self, item: Item, start: f64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.browser.read(cx).client_for_playback() else { return };
        self.osd(format!("Chargement de « {} »…", item.name), cx);
        let quality = self.jellyfin_quality;
        let c = client.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move {
                    let full = c.item(&item.id)?;
                    let stream = prepare(&c, &full, quality, start)?;
                    Ok::<_, String>((full, stream))
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match r {
                Ok((full, stream)) => this.start_stream(client, full, stream, start, window, cx),
                Err(e) => {
                    this.error = Some(format!("Jellyfin : {e}").into());
                    this.osd(format!("Lecture impossible : {e}"), cx);
                }
            });
        })
        .detach();
    }

    fn start_stream(
        &mut self,
        client: Client,
        item: Item,
        stream: Stream,
        start: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(m) = self.mpv.clone() else { return };
        let Some(source) = item.media_sources.first().cloned() else { return };
        self.stop_jellyfin(cx);
        self.clear_frame(window, cx);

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
        for s in &stream.subtitles {
            opts.push(format!("sub-files-append={}", quoted(s)));
        }
        if let Err(e) = m.command(&["loadfile", &stream.url, "replace", "-1", &opts.join(",")]) {
            self.error = Some(format!("mpv : {e}").into());
            cx.notify();
            return;
        }
        m.set_flag("pause", false);
        self.error = None;
        self.st.idle = false;

        let report = PlaybackReport {
            item_id: item.id.clone(),
            media_source_id: source.id.clone(),
            play_session_id: stream.play_session_id,
            position_ticks: (start * TICKS_PER_SEC) as i64,
            can_seek: true,
            play_method: if stream.transcoded.is_some() { "Transcode" } else { "DirectStream" }.into(),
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
        crate::jellyfin::pending::save(client.session(), &report);
        self.jellyfin = Some(JellyfinPlayback {
            client,
            item,
            source,
            transcoded: stream.transcoded,
            report,
            last_report: Instant::now(),
            last_pos: start,
        });
        self.menu = Menu::Closed;
        self.poke(cx);
        cx.notify();
    }

    /// Change la qualité : reprend le même film à la même position.
    pub(super) fn set_jellyfin_quality(&mut self, q: Option<Quality>, window: &mut Window, cx: &mut Context<Self>) {
        self.jellyfin_quality = q;
        save_quality(q);
        let Some(j) = &self.jellyfin else { return };
        let (item, pos) = (j.item.clone(), self.st.pos.max(j.last_pos));
        self.menu = Menu::Closed;
        self.play_jellyfin(item, pos, window, cx);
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
        // gardé sur disque : envoyé au prochain lancement si l'appli est tuée
        crate::jellyfin::pending::save(j.client.session(), &j.report);
        let (c, r) = (j.client.clone(), j.report.clone());
        cx.background_executor().spawn(async move { c.report_progress(&r) }).detach();
    }

    /// Fin de lecture : position finale envoyée au serveur (il marque « vu » au-delà
    /// de 90 %), transcodage arrêté, puis l'accueil du catalogue est rafraîchi.
    pub(super) fn stop_jellyfin(&mut self, cx: &mut Context<Self>) {
        let Some(mut j) = self.jellyfin.take() else { return };
        j.report.position_ticks = (j.last_pos * TICKS_PER_SEC) as i64;
        let transcoded = j.transcoded.is_some();
        let browser = self.browser.downgrade();
        cx.spawn(async move |_, cx| {
            let (c, r) = (j.client.clone(), j.report.clone());
            let _ = cx
                .background_executor()
                .spawn(async move {
                    if c.report_stopped(&r).is_ok() {
                        crate::jellyfin::pending::clear();
                    }
                    if transcoded {
                        c.stop_transcoding(&r.play_session_id);
                    }
                })
                .await;
            let _ = browser.update(cx, |b, cx| b.load_home(cx));
        })
        .detach();
    }

    /// À la fermeture de l'appli : envoi bloquant (le processus va s'arrêter).
    pub(super) fn stop_jellyfin_blocking(&mut self) {
        if let Some(mut j) = self.jellyfin.take() {
            j.report.position_ticks = (j.last_pos * TICKS_PER_SEC) as i64;
            if j.client.report_stopped(&j.report).is_ok() {
                crate::jellyfin::pending::clear();
            }
            if j.transcoded.is_some() {
                j.client.stop_transcoding(&j.report.play_session_id);
            }
        }
    }

    /// Libellé de la qualité en cours (menu des réglages).
    pub(super) fn quality_label(&self) -> String {
        match &self.jellyfin {
            Some(j) => match j.transcoded {
                Some(q) => q.label(),
                None => format!("Originale · {}", j.source.resolution_label().unwrap_or_default()),
            },
            None => "—".into(),
        }
    }
}
