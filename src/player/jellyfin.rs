//! Lecture d'un élément Jellyfin : flux direct (fichier d'origine) ou transcodé par le
//! serveur à la qualité choisie, pistes audio et sous-titres (noms et langues de Jellyfin),
//! reprise, et suivi de lecture envoyé au serveur (début, progression, arrêt).
//!
//! Changement de qualité (ou de piste audio d'un flux transcodé) : le flux HLS standard
//! de Jellyfin est rouvert **tout de suite, à la position actuelle**. C'est la seule
//! méthode mesurée comme exacte à l'image près : une liste de segments raccourcie s'ouvre
//! plus vite mais se décale de plusieurs secondes (le serveur repart du point clé suivant
//! sans corriger ses horodatages). Le délai restant (≈ 2 à 5 s) est le temps du serveur
//! pour démarrer le transcodage ; la dernière image reste affichée pendant ce temps.

use std::collections::HashMap;

use super::trickplay::Trickplay;
use super::*;
use crate::jellyfin::{Client, Item, MediaSegment, MediaSource, MediaStream, PlaybackReport, Quality, TICKS_PER_SEC};
use crate::mpv::Track;

/// Intervalle d'envoi de la progression au serveur.
const REPORT_EVERY: Duration = Duration::from_secs(10);
/// Segments HLS de 2 s (3 s par défaut) : le serveur livre le premier plus vite.
const SEGMENT_LENGTH: &str = "&SegmentLength=2";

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
    /// Intro, générique, résumé (renseignés à la première ouverture seulement).
    segments: Vec<MediaSegment>,
    /// Épisode suivant (bouton « Épisode suivant »).
    next_episode: Option<Item>,
    /// L'élément est dans une bibliothèque d'animés (option « shaders pour les animés »).
    anime: bool,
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
    /// Sous-titres livrés séparément : index Jellyfin → URL.
    sub_urls: HashMap<i32, String>,
    /// Ceux déjà demandés à mpv (pour ne pas les ajouter deux fois).
    requested_subs: std::cell::RefCell<std::collections::HashSet<i32>>,
    post_load: PostLoad,
    /// Rechargement en cours : la dernière image reste affichée jusqu'à la nouvelle.
    frozen: bool,
    /// Numéro du dernier rechargement demandé (une réponse plus ancienne est ignorée).
    reload_seq: u64,
    pub(super) report: PlaybackReport,
    last_report: Instant,
    /// Dernière position connue (la position de mpv retombe à 0 à l'arrêt).
    pub(super) last_pos: f64,
    /// Début (ticks) du segment dont le bouton « Passer » est affiché.
    shown_segment: Option<i64>,
    /// Aperçus de la barre de progression (si le serveur en a générés).
    pub(super) trickplay: Option<Trickplay>,
    /// Intro, générique, résumé repérés par le serveur.
    pub(super) segments: Vec<MediaSegment>,
    /// Épisode suivant de la série, s'il y en a un.
    pub(super) next_episode: Option<Item>,
    _trickplay_task: Option<gpui::Task<()>>,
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
        let url = client.absolute_url(t.transcoding_url.as_deref().unwrap_or_default()) + SEGMENT_LENGTH;
        let audio = audio.or_else(|| streams(source, "Audio").first().map(|s| s.index));
        return Ok(Stream {
            url,
            subtitles,
            play_session_id: session,
            transcoded: Some(q),
            audio,
            segments: Vec::new(),
            next_episode: None,
            anime: false,
        });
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
        segments: Vec::new(),
        next_episode: None,
        anime: false,
    })
}

/// Lance le fichier dans `m` (sans le sélectionner tant que `post_load` n'est pas appliqué).
fn load_into(m: &Mpv, item: &Item, stream: &Stream, start: f64, paused: bool) -> Result<(), String> {
    let mut opts = vec![
        format!("force-media-title={}", quoted(&display_title(item))),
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
    /// Sous-titres séparés déjà demandés à mpv (chargement en cours ou fini).
    requested: &'a std::cell::RefCell<std::collections::HashSet<i32>>,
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
            requested: &self.requested_subs,
        }
    }
    pub(super) fn current_audio(&self, tracks: &[Track]) -> Option<i32> {
        self.map().current_audio(tracks)
    }
    pub(super) fn current_sub(&self, tracks: &[Track]) -> Option<i32> {
        self.map().current_sub(tracks)
    }
}

/// Ajoute à mpv un sous-titre livré séparément (`sub_urls`) et le sélectionne à son
/// arrivée. Asynchrone : le serveur peut mettre longtemps à le fournir (extraction
/// depuis le fichier vidéo, 25 s mesurées la première fois), l'interface n'attend pas.
/// Renvoie `false` si ce sous-titre n'est pas disponible en fichier séparé.
fn add_subtitle(m: &Mpv, map: &TrackMap, index: i32) -> bool {
    let Some(url) = map.sub_urls.get(&index) else { return false };
    if !map.requested.borrow_mut().insert(index) {
        return true; // déjà en cours de chargement
    }
    let s = map.source.media_streams.iter().find(|s| s.kind == "Subtitle" && s.index == index);
    let title = s.map(stream_label).unwrap_or_default();
    let lang = s.and_then(|s| s.language.clone()).unwrap_or_default();
    m.command_async(&["sub-add", url, "select", &title, &lang]).is_ok()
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
        self.osd(format!("Chargement de « {} »…", item.name), cx);
        let quality = self.jellyfin_quality;
        let retry_item = item.clone();
        let c = client.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move {
                    let full = c.item(&item.id)?;
                    let mut stream = prepare(&c, &full, quality, start, None)?;
                    // facultatif : sans plugin de détection, pas de segments
                    stream.segments = c.media_segments(&full.id).unwrap_or_default();
                    stream.next_episode = c.next_episode(&full).ok().flatten();
                    if crate::prefs::get().anime_only_shaders {
                        stream.anime = c.in_anime_library(&full.id);
                    }
                    Ok::<_, String>((full, stream))
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match r {
                Ok((full, stream)) => this.start_stream(client, full, stream, start, window, cx),
                Err(e) => {
                    this.error = Some(e.into());
                    this.retry = Some(Retry::Jellyfin(Box::new(retry_item), start));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn start_stream(
        &mut self,
        client: Client,
        item: Item,
        mut stream: Stream,
        start: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(m) = self.mpv.clone() else { return };
        let Some(source) = item.media_sources.first().cloned() else { return };
        self.stop_jellyfin(cx);
        self.clear_frame(window, cx);
        let shaders = !crate::prefs::get().anime_only_shaders || stream.anime;
        self.apply_playback_prefs(&m, shaders, window);
        let loaded_gen = m.state().file_gen;
        if let Err(e) = load_into(&m, &item, &stream, start, false) {
            self.error = Some(format!("mpv : {e}").into());
            cx.notify();
            return;
        }
        self.error = None;
        self.retry = None;
        self.st.idle = false;
        let report = self.new_report(&item, &source, &stream, start);
        self.send_start(&client, &report, cx);
        let (trickplay, trickplay_task) = self.start_trickplay(&client, &item, &source, window, cx);
        self.jellyfin = Some(JellyfinPlayback {
            client,
            item,
            source,
            transcoded: stream.transcoded,
            transcoded_audio: stream.audio,
            sub_urls: stream.subtitles.iter().cloned().collect(),
            requested_subs: Default::default(),
            post_load: PostLoad { loaded_gen, done: false, audio: None, sub: SubChoice::Auto },
            frozen: false,
            reload_seq: 0,
            report,
            last_report: Instant::now(),
            last_pos: start,
            trickplay,
            segments: std::mem::take(&mut stream.segments),
            next_episode: stream.next_episode.take(),
            shown_segment: None,
            _trickplay_task: trickplay_task,
        });
        self.menu = Menu::Closed;
        self.poke(cx);
        cx.notify();
    }

    /// Lance le chargement des aperçus ; la tâche rafraîchit la barre quand une vignette
    /// est prête et libère celles sorties du cache.
    fn start_trickplay(
        &self,
        client: &Client,
        item: &Item,
        source: &MediaSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Option<Trickplay>, Option<gpui::Task<()>>) {
        let Some(info) = item.trickplay_for(&source.id) else { return (None, None) };
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<()>();
        let tp = Trickplay::new(client.clone(), item.id.clone(), source.id.clone(), info, move || {
            let _ = tx.unbounded_send(());
        });
        let task = cx.spawn_in(window, async move |this, cx| {
            while rx.next().await.is_some() {
                while rx.try_recv().is_ok() {}
                let r = this.update_in(cx, |this, window, cx| {
                    if let Some(t) = this.jellyfin.as_ref().and_then(|j| j.trickplay.as_ref()) {
                        for img in t.take_evicted() {
                            cx.drop_image(img, Some(window));
                        }
                    }
                    if this.seek_hover_x.is_some() {
                        cx.notify();
                    }
                });
                if r.is_err() {
                    break;
                }
            }
        });
        (Some(tp), Some(task))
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
                None if add_subtitle(&m, &j.map(), i) => self.osd("Chargement des sous-titres…", cx),
                None => self.osd("Ce sous-titre n'est disponible qu'en qualité originale", cx),
            },
            (TrackKind::Audio, Some(i)) if j.transcoded.is_some() => {
                if j.transcoded_audio != Some(i) {
                    let q = j.transcoded;
                    let label =
                        self.jellyfin_tracks(TrackKind::Audio).into_iter().find(|t| t.index == i).map(|t| t.label);
                    self.reload_jellyfin(q, Some(i), label.unwrap_or_default(), window, cx);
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
                // sous-titre séparé : chargé en fond, sélectionné à son arrivée
                None if add_subtitle(m, map, i) => {}
                None => m.set_string("sid", "no"),
            },
        }
        true
    }

    // ------------------------------------------------------------ qualité

    /// Change la qualité : le flux est rouvert à la position actuelle.
    pub(super) fn set_jellyfin_quality(&mut self, q: Option<Quality>, window: &mut Window, cx: &mut Context<Self>) {
        self.jellyfin_quality = q;
        crate::jellyfin::save_quality(q);
        self.menu = Menu::Closed;
        let Some(j) = &self.jellyfin else { return };
        let want = q.filter(|q| needs_transcode(*q, &j.source));
        if want == j.transcoded {
            return; // déjà à cette qualité
        }
        let label = match want {
            Some(q) => q.label(),
            None => format!("Originale · {}", j.source.resolution_label().unwrap_or_default()),
        };
        let audio = j.current_audio(&self.tracks);
        self.reload_jellyfin(want, audio, label, window, cx);
    }

    /// Rouvre l'élément en cours (qualité `q`, piste audio `audio`) à la position actuelle,
    /// en gardant pause, sous-titres et piste audio. La dernière image reste affichée.
    fn reload_jellyfin(
        &mut self,
        q: Option<Quality>,
        audio: Option<i32>,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(j), Some(m)) = (&mut self.jellyfin, self.mpv.clone()) else { return };
        let sub = match j.current_sub(&self.tracks) {
            Some(i) => SubChoice::Track(i),
            None if self.tracks.iter().any(|t| t.kind == TrackKind::Sub) => SubChoice::Off,
            None => SubChoice::Auto,
        };
        let pos = if self.st.pos > 0. { self.st.pos } else { j.last_pos };
        let paused = self.st.paused;
        j.reload_seq += 1;
        let seq = j.reload_seq;
        let (client, item) = (j.client.clone(), j.item.clone());
        m.set_freeze(true);
        j.frozen = true;
        self.osd(format!("Passage en {label}…"), cx);
        cx.spawn_in(window, async move |this, cx| {
            let c = client.clone();
            let it = item.clone();
            let r = cx.background_executor().spawn(async move { prepare(&c, &it, q, pos, audio) }).await;
            let _ = this.update_in(cx, |this, _, cx| {
                let (Some(j), Some(m)) = (&mut this.jellyfin, this.mpv.clone()) else { return };
                if j.reload_seq != seq {
                    return; // un autre changement a été demandé entre-temps
                }
                let stream = match r {
                    Ok(s) => s,
                    Err(e) => {
                        m.set_freeze(false);
                        j.frozen = false;
                        this.osd(format!("Changement impossible : {e}"), cx);
                        return;
                    }
                };
                // fin de l'ancienne session côté serveur
                let mut old = j.report.clone();
                old.position_ticks = (pos * TICKS_PER_SEC) as i64;
                let (oc, was_transcoded) = (j.client.clone(), j.transcoded.is_some());
                std::thread::spawn(move || {
                    let _ = oc.report_stopped(&old);
                    if was_transcoded {
                        oc.stop_transcoding(&old.play_session_id);
                    }
                });
                let loaded_gen = m.state().file_gen;
                if let Err(e) = load_into(&m, &item, &stream, pos, paused) {
                    m.set_freeze(false);
                    j.frozen = false;
                    this.osd(format!("mpv : {e}"), cx);
                    return;
                }
                j.transcoded = stream.transcoded;
                j.transcoded_audio = stream.audio;
                j.sub_urls = stream.subtitles.iter().cloned().collect();
                j.requested_subs = Default::default();
                j.post_load = PostLoad { loaded_gen, done: false, audio: stream.audio.or(audio), sub };
                j.report.play_session_id = stream.play_session_id.clone();
                j.report.play_method = if stream.transcoded.is_some() { "Transcode" } else { "DirectStream" }.into();
                j.report.audio_stream_index = stream.audio;
                j.report.position_ticks = (pos * TICKS_PER_SEC) as i64;
                j.last_pos = pos;
                j.last_report = Instant::now();
                let (c, r) = (j.client.clone(), j.report.clone());
                this.send_start(&c, &r, cx);
                this.osd(label, cx);
            });
        })
        .detach();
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
        // nouvelle image arrivée : fin du gel de l'image
        if let (Some(j), Some(m)) = (&mut self.jellyfin, &self.mpv)
            && j.frozen
            && j.post_load.done
            && self.st.video_ready
        {
            m.set_freeze(false);
            j.frozen = false;
        }

        // entrée / sortie d'un segment : affiche ou retire le bouton « Passer »
        // (même contrôles masqués, quand l'interface ne se redessine pas)
        let segment = self.current_segment().map(|s| s.start_ticks);
        if let Some(j) = &mut self.jellyfin
            && j.shown_segment != segment
        {
            j.shown_segment = segment;
            cx.notify();
            // préférence « Passer l'intro automatiquement » (intro et résumé)
            if let Some(seg) = self.current_segment().cloned()
                && matches!(seg.kind.as_str(), "Intro" | "Recap")
                && crate::prefs::get().auto_skip_intro
                && let Some(m) = &self.mpv
            {
                let _ = m.command(&["seek", &format!("{:.3}", seg.end()), "absolute"]);
                self.osd(if seg.kind == "Intro" { "Intro passée" } else { "Résumé passé" }, cx);
            }
        }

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

    // ------------------------------------------------------------ intro / générique

    /// Segment en cours qu'on peut passer (intro, résumé, générique).
    pub(super) fn current_segment(&self) -> Option<&MediaSegment> {
        let j = self.jellyfin.as_ref()?;
        let pos = self.st.pos;
        if self.st.idle {
            return None;
        }
        j.segments
            .iter()
            .find(|s| matches!(s.kind.as_str(), "Intro" | "Outro" | "Recap") && pos >= s.start() && pos < s.end() - 1.)
    }

    /// Le générique va jusqu'à la fin du fichier : le passer termine la lecture.
    pub(super) fn segment_ends_file(&self, s: &MediaSegment) -> bool {
        s.kind == "Outro" && self.st.duration > 0. && s.end() >= self.st.duration - 3.
    }

    pub(super) fn segment_label(&self, s: &MediaSegment) -> &'static str {
        match s.kind.as_str() {
            "Intro" => "Passer l'intro",
            "Recap" => "Passer le résumé",
            _ if self.segment_ends_file(s) && self.jellyfin.as_ref().is_some_and(|j| j.next_episode.is_some()) => {
                "Épisode suivant"
            }
            _ if self.segment_ends_file(s) => "Passer le générique (terminer)",
            _ => "Passer le générique",
        }
    }

    /// Saute à la fin du segment en cours (bouton « Passer… » ou touche S).
    pub(super) fn skip_segment(&mut self, _: &SkipSegment, window: &mut Window, cx: &mut Context<Self>) {
        let Some(seg) = self.current_segment().cloned() else { return };
        if self.segment_ends_file(&seg) {
            // fin de l'élément : le serveur le marque « vu », puis l'épisode suivant
            // démarre s'il y en a un, sinon on revient au catalogue
            let duration = self.st.duration;
            if let Some(j) = &mut self.jellyfin {
                j.last_pos = duration;
            }
            if let Some(next) = self.jellyfin.as_ref().and_then(|j| j.next_episode.clone()) {
                let start = if crate::prefs::get().resume { next.resume_secs() } else { 0. };
                self.play_jellyfin(next, start, window, cx);
                return;
            }
            self.close_media(&CloseMedia, window, cx);
            return;
        }
        if let Some(m) = &self.mpv {
            let _ = m.command(&["seek", &format!("{:.3}", seg.end()), "absolute"]);
        }
        let done = match seg.kind.as_str() {
            "Intro" => "Intro passée",
            "Recap" => "Résumé passé",
            _ => "Générique passé",
        };
        self.osd(done, cx);
    }

    /// Fin de lecture : position finale envoyée au serveur (il marque « vu » au-delà
    /// de 90 %), transcodage arrêté, puis l'accueil du catalogue est rafraîchi.
    pub(super) fn stop_jellyfin(&mut self, cx: &mut Context<Self>) {
        if let Some(m) = &self.mpv {
            m.set_freeze(false);
        }
        let Some(mut j) = self.jellyfin.take() else { return };
        if let Some(t) = j.trickplay.take() {
            self.images_to_drop.extend(t.take_all());
        }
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
