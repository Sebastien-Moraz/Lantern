//! Lecture d'un élément Jellyfin : flux direct (fichier d'origine) ou transcodé par le
//! serveur à la qualité choisie, pistes audio et sous-titres (noms et langues de Jellyfin),
//! reprise, et suivi de lecture envoyé au serveur (début, progression, arrêt).
//!
//! Changement de qualité ou de piste audio transcodée **sans coupure** : un second
//! lecteur, caché, ouvre le nouveau flux `LEAD` secondes plus loin pendant que le premier
//! continue de jouer ; quand la lecture atteint ce point, on bascule de l'un à l'autre.

use std::collections::HashMap;

use super::*;
use crate::jellyfin::{Client, Item, MediaSource, MediaStream, PlaybackReport, Quality, TICKS_PER_SEC};
use crate::mpv::Track;

/// Intervalle d'envoi de la progression au serveur.
const REPORT_EVERY: Duration = Duration::from_secs(10);
/// Avance prise pour préparer le nouveau flux pendant que l'ancien joue encore.
const LEAD: f64 = 10.;
/// Abandon d'un changement qui ne se prépare pas.
const SWITCH_TIMEOUT: Duration = Duration::from_secs(45);

/// Sous-titre voulu : laisser mpv choisir (langues préférées), désactivé, ou une piste.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum SubChoice {
    Auto,
    Off,
    Track(i32),
}

/// Ce qu'il faut donner à mpv pour lire l'élément.
struct Stream {
    url: String,
    /// Sous-titres externes : index Jellyfin → URL.
    subtitles: Vec<(i32, String)>,
    play_session_id: String,
    transcoded: Option<Quality>,
    /// Piste audio transcodée (une seule piste dans le flux), index Jellyfin.
    audio: Option<i32>,
}

/// Réglages à appliquer une fois le fichier ouvert par mpv.
struct PostLoad {
    /// `file_gen` du lecteur au moment du `loadfile` : appliqué quand il augmente.
    loaded_gen: u64,
    done: bool,
    audio: Option<i32>,
    sub: SubChoice,
}

pub(super) struct JellyfinPlayback {
    pub(super) client: Client,
    /// Fiche complète de l'élément lu.
    pub(super) item: Item,
    /// Fichier d'origine (résolution, débit, pistes).
    pub(super) source: MediaSource,
    /// Qualité transcodée par le serveur, `None` en lecture directe.
    pub(super) transcoded: Option<Quality>,
    /// Piste audio du flux transcodé (index Jellyfin).
    transcoded_audio: Option<i32>,
    /// Sous-titres ajoutés à mpv : index Jellyfin → URL.
    sub_urls: HashMap<i32, String>,
    post_load: PostLoad,
    pub(super) report: PlaybackReport,
    last_report: Instant,
    /// Dernière position connue (la position de mpv retombe à 0 à l'arrêt).
    pub(super) last_pos: f64,
}

/// Changement en préparation dans un second lecteur caché.
pub(super) struct Switch {
    mpv: Arc<Mpv>,
    stream: Stream,
    /// Sous-titres du nouveau flux : index Jellyfin → URL.
    sub_urls: HashMap<i32, String>,
    post_load: PostLoad,
    /// Position où le nouveau flux commence (et où l'on bascule).
    target: f64,
    started: Instant,
    /// Libellé annoncé à la bascule.
    label: String,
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

/// Pistes d'un type, dans l'ordre du fichier (celui de mpv pour les pistes intégrées).
fn streams<'a>(source: &'a MediaSource, kind: &str) -> Vec<&'a MediaStream> {
    let mut v: Vec<_> = source.media_streams.iter().filter(|s| s.kind == kind).collect();
    v.sort_by_key(|s| (s.is_external, s.index));
    v
}

fn stream_label(s: &MediaStream) -> String {
    s.display_title.clone().or_else(|| s.language.clone()).unwrap_or_else(|| format!("Piste {}", s.index))
}

/// Sous-titre en image (PGS, VobSub…) : pas livrable en fichier séparé quand on transcode.
fn is_image_subtitle(s: &MediaStream) -> bool {
    let codec = s.codec.as_deref().unwrap_or("").to_ascii_lowercase();
    matches!(codec.as_str(), "pgssub" | "pgs" | "dvdsub" | "dvbsub" | "vobsub" | "hdmv_pgs_subtitle")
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
fn prepare(
    client: &Client,
    item: &Item,
    quality: Option<Quality>,
    start: f64,
    audio: Option<i32>,
) -> Result<Stream, String> {
    let source = item.media_sources.first().ok_or("aucun fichier lisible pour cet élément")?;
    if let Some(q) = quality.filter(|q| needs_transcode(*q, source)) {
        let (t, session) = client.transcode_info(&item.id, &source.id, q, start, audio)?;
        let subtitles = t
            .media_streams
            .iter()
            .filter(|s| s.kind == "Subtitle" && s.delivery_method.as_deref() == Some("External"))
            .filter_map(|s| Some((s.index, client.absolute_url(s.delivery_url.as_deref()?))))
            .collect();
        let url = client.absolute_url(t.transcoding_url.as_deref().unwrap_or_default());
        let audio = audio.or_else(|| streams(source, "Audio").first().map(|s| s.index));
        return Ok(Stream { url, subtitles, play_session_id: session, transcoded: Some(q), audio });
    }
    let session = Client::new_play_session_id();
    let subtitles = source
        .media_streams
        .iter()
        .filter(|s| s.kind == "Subtitle" && s.is_external)
        .map(|s| {
            let path = format!(
                "/Videos/{}/{}/Subtitles/{}/0/Stream.{}",
                item.id,
                source.id,
                s.index,
                subtitle_format(s.codec.as_deref())
            );
            (s.index, client.absolute_url(&path))
        })
        .collect();
    Ok(Stream {
        url: client.stream_url(&item.id, &source.id, &session),
        subtitles,
        play_session_id: session,
        transcoded: None,
        audio: None,
    })
}

/// Lance le fichier dans `m` (sans le sélectionner tant que `post_load` n'est pas appliqué).
fn load_into(m: &Mpv, item: &Item, stream: &Stream, start: f64, paused: bool) -> Result<(), String> {
    let mut opts = vec![
        format!("force-media-title={}", quoted(&display_title(item))),
        // fin du film : retour au catalogue (pas de boucle, pas d'image figée)
        "loop-file=no".into(),
        "keep-open=no".into(),
        // la reprise est gérée par Jellyfin ; l'URL (avec le jeton) n'est pas mémorisée
        "save-position-on-quit=no".into(),
        "resume-playback=no".into(),
        format!("pause={}", if paused { "yes" } else { "no" }),
    ];
    if start > 1. {
        opts.push(format!("start={start:.2}"));
    }
    m.command(&["loadfile", &stream.url, "replace", "-1", &opts.join(",")])
}

/// Correspondance entre les pistes Jellyfin et celles d'un lecteur mpv, pour un flux
/// donné (direct : toutes les pistes du fichier ; transcodé : une piste audio, et les
/// sous-titres ajoutés séparément).
struct TrackMap<'a> {
    source: &'a MediaSource,
    transcoded: Option<Quality>,
    transcoded_audio: Option<i32>,
    sub_urls: &'a HashMap<i32, String>,
}

impl TrackMap<'_> {
    /// Index Jellyfin → identifiant mpv de la piste, et inversement.
    fn mpv_audio_id(&self, jf: i32, tracks: &[Track]) -> Option<i64> {
        let mpv_audio: Vec<&Track> = tracks.iter().filter(|t| t.kind == TrackKind::Audio).collect();
        if self.transcoded.is_some() {
            // une seule piste : celle demandée au serveur
            return (self.transcoded_audio == Some(jf)).then(|| mpv_audio.first().map(|t| t.id)).flatten();
        }
        let pos = streams(self.source, "Audio").iter().position(|s| s.index == jf)?;
        mpv_audio.get(pos).map(|t| t.id)
    }

    fn mpv_sub_id(&self, jf: i32, tracks: &[Track]) -> Option<i64> {
        if let Some(url) = self.sub_urls.get(&jf) {
            return tracks.iter().find(|t| t.kind == TrackKind::Sub && t.external.as_ref() == Some(url)).map(|t| t.id);
        }
        if self.transcoded.is_some() {
            return None; // pistes intégrées absentes du flux transcodé
        }
        let pos =
            streams(self.source, "Subtitle").into_iter().filter(|s| !s.is_external).position(|s| s.index == jf)?;
        tracks.iter().filter(|t| t.kind == TrackKind::Sub && t.external.is_none()).nth(pos).map(|t| t.id)
    }

    /// Piste audio en cours (index Jellyfin).
    fn current_audio(&self, tracks: &[Track]) -> Option<i32> {
        if self.transcoded.is_some() {
            return self.transcoded_audio;
        }
        let sel = tracks.iter().find(|t| t.kind == TrackKind::Audio && t.selected)?;
        streams(self.source, "Audio").iter().map(|s| s.index).find(|&jf| self.mpv_audio_id(jf, tracks) == Some(sel.id))
    }

    /// Sous-titre en cours (index Jellyfin), `None` si désactivé.
    fn current_sub(&self, tracks: &[Track]) -> Option<i32> {
        let sel = tracks.iter().find(|t| t.kind == TrackKind::Sub && t.selected)?;
        streams(self.source, "Subtitle").iter().map(|s| s.index).find(|&jf| self.mpv_sub_id(jf, tracks) == Some(sel.id))
    }
}

impl JellyfinPlayback {
    fn map(&self) -> TrackMap<'_> {
        TrackMap {
            source: &self.source,
            transcoded: self.transcoded,
            transcoded_audio: self.transcoded_audio,
            sub_urls: &self.sub_urls,
        }
    }
    pub(super) fn current_audio(&self, tracks: &[Track]) -> Option<i32> {
        self.map().current_audio(tracks)
    }
    pub(super) fn current_sub(&self, tracks: &[Track]) -> Option<i32> {
        self.map().current_sub(tracks)
    }
}

/// Pistes affichées dans les menus (d'après Jellyfin).
pub(super) struct JfTrack {
    pub(super) index: i32,
    pub(super) label: String,
    pub(super) selected: bool,
    /// Indisponible dans le mode actuel (sous-titre en image pendant un transcodage).
    pub(super) note: Option<&'static str>,
}

impl Player {
    /// Lit `item` à partir de `start` secondes, à la qualité préférée. La fiche complète
    /// est relue d'abord (fichier, pistes), puis le flux est préparé (transcodage éventuel).
    pub(super) fn play_jellyfin(&mut self, item: Item, start: f64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.browser.read(cx).client_for_playback() else { return };
        self.cancel_switch();
        self.osd(format!("Chargement de « {} »…", item.name), cx);
        let quality = self.jellyfin_quality;
        let c = client.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move {
                    let full = c.item(&item.id)?;
                    let stream = prepare(&c, &full, quality, start, None)?;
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
        let loaded_gen = m.state().file_gen;
        if let Err(e) = load_into(&m, &item, &stream, start, false) {
            self.error = Some(format!("mpv : {e}").into());
            cx.notify();
            return;
        }
        self.error = None;
        self.st.idle = false;
        let report = self.new_report(&item, &source, &stream, start);
        self.send_start(&client, &report, cx);
        self.jellyfin = Some(JellyfinPlayback {
            client,
            item,
            source,
            transcoded: stream.transcoded,
            transcoded_audio: stream.audio,
            sub_urls: stream.subtitles.iter().cloned().collect(),
            post_load: PostLoad { loaded_gen, done: false, audio: None, sub: SubChoice::Auto },
            report,
            last_report: Instant::now(),
            last_pos: start,
        });
        self.menu = Menu::Closed;
        self.poke(cx);
        cx.notify();
    }

    fn new_report(&self, item: &Item, source: &MediaSource, stream: &Stream, start: f64) -> PlaybackReport {
        PlaybackReport {
            item_id: item.id.clone(),
            media_source_id: source.id.clone(),
            play_session_id: stream.play_session_id.clone(),
            position_ticks: (start * TICKS_PER_SEC) as i64,
            can_seek: true,
            play_method: if stream.transcoded.is_some() { "Transcode" } else { "DirectStream" }.into(),
            volume_level: self.st.volume as i32,
            audio_stream_index: stream.audio,
            ..Default::default()
        }
    }

    fn send_start(&self, client: &Client, report: &PlaybackReport, cx: &mut Context<Self>) {
        let (c, r) = (client.clone(), report.clone());
        cx.background_executor()
            .spawn(async move {
                if let Err(e) = c.report_start(&r) {
                    eprintln!("Jellyfin : {e}");
                }
            })
            .detach();
        crate::jellyfin::pending::save(client.session(), report);
    }

    // ------------------------------------------------------------ pistes

    /// Pistes audio ou sous-titres de l'élément lu, avec la sélection courante.
    pub(super) fn jellyfin_tracks(&self, kind: TrackKind) -> Vec<JfTrack> {
        let Some(j) = &self.jellyfin else { return Vec::new() };
        let (name, current) = match kind {
            TrackKind::Audio => ("Audio", j.current_audio(&self.tracks)),
            TrackKind::Sub => ("Subtitle", j.current_sub(&self.tracks)),
        };
        streams(&j.source, name)
            .into_iter()
            .map(|s| JfTrack {
                index: s.index,
                label: stream_label(s),
                selected: current == Some(s.index),
                note: (kind == TrackKind::Sub && j.transcoded.is_some() && !j.sub_urls.contains_key(&s.index))
                    .then_some(if is_image_subtitle(s) { "qualité originale" } else { "indisponible" }),
            })
            .collect()
    }

    /// Libellé de la piste en cours (menu principal).
    pub(super) fn jellyfin_track_label(&self, kind: TrackKind) -> Option<String> {
        self.jellyfin_tracks(kind).into_iter().find(|t| t.selected).map(|t| t.label)
    }

    /// Choix d'une piste dans le menu. Une autre piste audio d'un flux transcodé demande
    /// au serveur un nouveau flux : changement sans coupure, comme pour la qualité.
    pub(super) fn select_jellyfin_track(
        &mut self,
        kind: TrackKind,
        index: Option<i32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(j), Some(m)) = (&self.jellyfin, self.mpv.clone()) else { return };
        match (kind, index) {
            (TrackKind::Sub, None) => m.set_string("sid", "no"),
            (TrackKind::Sub, Some(i)) => match j.map().mpv_sub_id(i, &self.tracks) {
                Some(id) => m.set_string("sid", &id.to_string()),
                None => self.osd("Ce sous-titre n'est disponible qu'en qualité originale", cx),
            },
            (TrackKind::Audio, Some(i)) if j.transcoded.is_some() => {
                if j.transcoded_audio != Some(i) {
                    let q = j.transcoded;
                    self.begin_switch(q, Some(i), window, cx);
                }
            }
            (TrackKind::Audio, Some(i)) => {
                if let Some(id) = j.map().mpv_audio_id(i, &self.tracks) {
                    m.set_string("aid", &id.to_string());
                }
            }
            (TrackKind::Audio, None) => {}
        }
        self.tracks = m.tracks();
        self.menu = Menu::Closed;
        cx.notify();
    }

    /// Ajoute les sous-titres (avec leur nom et leur langue) et rétablit les pistes voulues,
    /// une fois le fichier ouvert par `m`.
    fn apply_post_load(m: &Mpv, map: &TrackMap, post: &mut PostLoad) -> bool {
        if post.done || m.state().file_gen <= post.loaded_gen {
            return post.done;
        }
        post.done = true;
        let mut subs: Vec<(&i32, &String)> = map.sub_urls.iter().collect();
        subs.sort();
        for (index, url) in subs {
            let s = map.source.media_streams.iter().find(|s| s.kind == "Subtitle" && s.index == *index);
            let title = s.map(stream_label).unwrap_or_default();
            let lang = s.and_then(|s| s.language.clone()).unwrap_or_default();
            let _ = m.command(&["sub-add", url, "auto", &title, &lang]);
        }
        let tracks = m.tracks();
        if let Some(a) = post.audio
            && let Some(id) = map.mpv_audio_id(a, &tracks)
        {
            m.set_string("aid", &id.to_string());
        }
        match post.sub {
            SubChoice::Auto => {}
            SubChoice::Off => m.set_string("sid", "no"),
            SubChoice::Track(i) => match map.mpv_sub_id(i, &tracks) {
                Some(id) => m.set_string("sid", &id.to_string()),
                None => m.set_string("sid", "no"),
            },
        }
        true
    }

    // ------------------------------------------------------------ qualité

    /// Change la qualité : préparée dans un second lecteur, sans couper la lecture.
    pub(super) fn set_jellyfin_quality(&mut self, q: Option<Quality>, window: &mut Window, cx: &mut Context<Self>) {
        self.jellyfin_quality = q;
        save_quality(q);
        self.menu = Menu::Closed;
        let Some(j) = &self.jellyfin else { return };
        let want = q.filter(|q| needs_transcode(*q, &j.source));
        if want == j.transcoded && self.switch.is_none() {
            return; // déjà à cette qualité
        }
        let audio = j.current_audio(&self.tracks);
        self.begin_switch(q, audio, window, cx);
    }

    /// Prépare le nouveau flux (qualité `q`, piste audio `audio`) dans un lecteur caché,
    /// `LEAD` secondes plus loin ; la bascule se fait dans `switch_tick`.
    fn begin_switch(&mut self, q: Option<Quality>, audio: Option<i32>, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_switch();
        let Some(j) = &self.jellyfin else { return };
        let Some(current) = self.mpv.clone() else { return };
        let (client, item) = (j.client.clone(), j.item.clone());
        let sub = match j.current_sub(&self.tracks) {
            Some(i) => SubChoice::Track(i),
            None if self.tracks.iter().any(|t| t.kind == TrackKind::Sub) => SubChoice::Off,
            None => SubChoice::Auto,
        };
        let pos = self.st.pos.max(0.);
        let end = if self.st.duration > 0. { self.st.duration - 2. } else { f64::MAX };
        // en pause : bascule dès que prêt, au même endroit
        let target = if self.st.paused { pos } else { (pos + LEAD).min(end).max(pos) };
        let label = match q.filter(|q| needs_transcode(*q, &j.source)) {
            Some(q) => q.label(),
            None => format!("Originale · {}", j.source.resolution_label().unwrap_or_default()),
        };
        self.osd(format!("Préparation : {label}…"), cx);
        let shaders = self.active_shaders.clone();
        let (volume, muted, speed) = (self.st.volume, self.st.muted, self.st.speed);
        let (tx, wayland, rect) = (self.notify_tx.clone(), self.wayland, current.video_rect());
        cx.spawn_in(window, async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move {
                    let stream = prepare(&client, &item, q, target, audio)?;
                    let m = Mpv::new(
                        move |c| {
                            let _ = tx.unbounded_send(c);
                        },
                        wayland,
                    )?;
                    m.set_hidden(true);
                    m.set_video_rect(rect);
                    if m.supports_shaders() {
                        m.set_shaders(&shaders);
                    }
                    m.set_f64("volume", volume);
                    m.set_flag("mute", muted);
                    m.set_f64("speed", speed);
                    let loaded_gen = m.state().file_gen;
                    load_into(&m, &item, &stream, target, true)?;
                    Ok::<_, String>((Arc::new(m), stream, loaded_gen))
                })
                .await;
            let _ = this.update_in(cx, |this, _, cx| match r {
                Ok((m, stream, loaded_gen)) => {
                    this.switch = Some(Switch {
                        mpv: m,
                        sub_urls: stream.subtitles.iter().cloned().collect(),
                        post_load: PostLoad { loaded_gen, done: false, audio: stream.audio, sub },
                        stream,
                        target,
                        started: Instant::now(),
                        label,
                    });
                }
                Err(e) => this.osd(format!("Changement impossible : {e}"), cx),
            });
        })
        .detach();
    }

    /// Abandonne un changement en préparation (le lecteur caché est détruit en fond).
    fn cancel_switch(&mut self) {
        let Some(sw) = self.switch.take() else { return };
        let client = self.jellyfin.as_ref().map(|j| j.client.clone());
        std::thread::spawn(move || {
            if let (Some(c), Some(_)) = (client, sw.stream.transcoded) {
                c.stop_transcoding(&sw.stream.play_session_id);
            }
            drop(sw);
        });
    }

    /// Surveille le changement en préparation : bascule quand le nouveau flux est prêt et
    /// que la lecture atteint le point de départ préparé.
    pub(super) fn switch_tick(&mut self, cx: &mut Context<Self>) {
        let (Some(sw), Some(j)) = (&mut self.switch, &self.jellyfin) else { return };
        let b = sw.mpv.state();
        let map = TrackMap {
            source: &j.source,
            transcoded: sw.stream.transcoded,
            transcoded_audio: sw.stream.audio,
            sub_urls: &sw.sub_urls,
        };
        let loaded = Self::apply_post_load(&sw.mpv, &map, &mut sw.post_load);
        let ready = loaded && b.video_ready && !b.seeking && !b.idle;
        let pos = self.st.pos;
        let (target, started) = (sw.target, sw.started);
        if b.idle && b.file_gen > sw.post_load.loaded_gen || started.elapsed() > SWITCH_TIMEOUT {
            self.cancel_switch();
            self.osd("Le nouveau flux n'a pas pu être préparé", cx);
            return;
        }
        // l'utilisateur a sauté ailleurs : la préparation ne sert plus
        if pos < target - LEAD - 3. || pos > target + 30. {
            self.cancel_switch();
            self.osd("Changement annulé (saut dans la vidéo)", cx);
            return;
        }
        if ready && (self.st.paused || pos >= target - 0.1) {
            self.complete_switch(cx);
        }
    }

    /// Bascule sur le lecteur préparé : il devient visible et joue, l'ancien est détruit.
    fn complete_switch(&mut self, cx: &mut Context<Self>) {
        let Some(sw) = self.switch.take() else { return };
        let Some(old) = self.mpv.replace(sw.mpv.clone()) else { return };
        let b = &sw.mpv;
        b.set_f64("volume", self.st.volume);
        b.set_flag("mute", self.st.muted);
        b.set_hidden(false);
        b.set_flag("pause", self.st.paused);
        old.set_flag("pause", true);
        if let Some(slot) = &self.mpv_slot {
            *slot.write().unwrap() = sw.mpv.clone();
        }
        // anciens réglages relus depuis le nouveau lecteur
        self.tracks = b.tracks();
        self.tracks_gen = u64::MAX;
        self.file_gen = u64::MAX;

        let pos = self.st.pos.max(sw.target);
        if let Some(j) = &mut self.jellyfin {
            // fin de l'ancienne session côté serveur, début de la nouvelle
            let mut old_report = j.report.clone();
            old_report.position_ticks = (pos * TICKS_PER_SEC) as i64;
            let (c, was_transcoded) = (j.client.clone(), j.transcoded.is_some());
            std::thread::spawn(move || {
                let _ = c.report_stopped(&old_report);
                if was_transcoded {
                    c.stop_transcoding(&old_report.play_session_id);
                }
                drop(old); // destruction de l'ancien lecteur, hors de l'interface
            });
            j.transcoded = sw.stream.transcoded;
            j.transcoded_audio = sw.stream.audio;
            j.sub_urls = sw.sub_urls;
            j.post_load = PostLoad { loaded_gen: 0, done: true, audio: None, sub: SubChoice::Auto };
            j.report.play_session_id = sw.stream.play_session_id.clone();
            j.report.play_method = if sw.stream.transcoded.is_some() { "Transcode" } else { "DirectStream" }.into();
            j.report.audio_stream_index = sw.stream.audio;
            j.report.position_ticks = (pos * TICKS_PER_SEC) as i64;
            j.last_pos = pos;
            j.last_report = Instant::now();
            let (c, r) = (j.client.clone(), j.report.clone());
            self.send_start(&c, &r, cx);
        }
        self.osd(sw.label, cx);
        cx.notify();
    }

    // ------------------------------------------------------------ suivi

    /// Appelé régulièrement : sous-titres du fichier ouvert, préparation d'un changement,
    /// progression envoyée au serveur (toutes les 10 s, ou tout de suite à la pause).
    pub(super) fn jellyfin_tick(&mut self, cx: &mut Context<Self>) {
        if let (Some(j), Some(m)) = (&mut self.jellyfin, &self.mpv)
            && !j.post_load.done
        {
            let mut post = std::mem::replace(
                &mut j.post_load,
                PostLoad { loaded_gen: 0, done: true, audio: None, sub: SubChoice::Auto },
            );
            if Self::apply_post_load(m, &j.map(), &mut post) {
                self.tracks = m.tracks();
            }
            j.post_load = post;
        }
        self.switch_tick(cx);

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
        self.cancel_switch();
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
        if let Some(sw) = self.switch.take()
            && let (Some(j), Some(_)) = (&self.jellyfin, sw.stream.transcoded)
        {
            j.client.stop_transcoding(&sw.stream.play_session_id);
        }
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

    /// Changement en préparation (pour le menu).
    pub(super) fn switch_pending(&self) -> bool {
        self.switch.is_some()
    }
}
