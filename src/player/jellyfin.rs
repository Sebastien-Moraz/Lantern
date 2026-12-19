//! Playback of a Jellyfin item: direct stream (original file) or transcoded by the
//! server at the chosen quality, audio and subtitle tracks (Jellyfin's names and languages),
//! resume, and playback reporting sent to the server (start, progress, stop).
//!
//! Quality change (or audio track change on a transcoded stream): Jellyfin's standard HLS
//! stream is reopened **right away, at the current position**. It is the only method
//! measured as frame-exact: a shortened segment list opens faster but drifts by several
//! seconds (the server restarts from the next keyframe without correcting its
//! timestamps). The remaining delay (≈ 2 to 5 s) is the time the server needs to start
//! transcoding; the last frame stays on screen meanwhile.

use std::collections::HashMap;

use super::trickplay::Trickplay;
use super::*;
use crate::jellyfin::tracks::{self, Carry};
use crate::jellyfin::{Client, Item, MediaSegment, MediaSource, MediaStream, PlaybackReport, Quality, TICKS_PER_SEC};
use crate::mpv::Track;

/// Interval at which progress is sent to the server.
const REPORT_EVERY: Duration = Duration::from_secs(10);
/// 2 s HLS segments (3 s by default): the server delivers the first one sooner.
const SEGMENT_LENGTH: &str = "&SegmentLength=2";

/// Wanted subtitle: let mpv choose (preferred languages), off, or a track.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum SubChoice {
    Auto,
    Off,
    Track(i32),
}

/// What mpv must be given to play the item.
struct Stream {
    url: String,
    /// External subtitles: Jellyfin index → URL.
    subtitles: Vec<(i32, String)>,
    play_session_id: String,
    transcoded: Option<Quality>,
    /// Transcoded audio track (a single track in the stream), Jellyfin index.
    audio: Option<i32>,
    /// Intro, credits, recap (filled in on the first open only).
    segments: Vec<MediaSegment>,
    /// Next episode ("Épisode suivant" button).
    next_episode: Option<Item>,
    /// The item is in an anime library: Anime4K rather than FSRCNNX.
    anime: bool,
    /// Tracks to select once the file is open.
    pick: tracks::Pick,
}

/// Settings to apply once mpv has opened the file.
struct PostLoad {
    /// The player's `file_gen` at the time of the `loadfile`: applied once it increases.
    loaded_gen: u64,
    done: bool,
    audio: Option<i32>,
    sub: SubChoice,
}

pub(super) struct JellyfinPlayback {
    pub(super) client: Client,
    /// Full record of the item being played.
    pub(super) item: Item,
    /// Original file (resolution, bitrate, tracks).
    pub(super) source: MediaSource,
    /// Quality transcoded by the server, `None` for direct play.
    pub(super) transcoded: Option<Quality>,
    /// Audio track of the transcoded stream (Jellyfin index).
    transcoded_audio: Option<i32>,
    /// Subtitles delivered separately: Jellyfin index → URL.
    sub_urls: HashMap<i32, String>,
    /// Those already requested from mpv (so they are not added twice).
    requested_subs: std::cell::RefCell<std::collections::HashSet<i32>>,
    post_load: PostLoad,
    /// Reload in progress: the last frame stays on screen until the new one.
    frozen: bool,
    /// Number of the last requested reload (an older response is ignored).
    reload_seq: u64,
    pub(super) report: PlaybackReport,
    last_report: Instant,
    /// Last known position (mpv's position falls back to 0 on stop).
    pub(super) last_pos: f64,
    /// Start (ticks) of the segment whose "Passer" button is shown.
    shown_segment: Option<i64>,
    /// Seek bar previews (if the server generated any).
    pub(super) trickplay: Option<Trickplay>,
    /// Intro, credits, recap detected by the server.
    pub(super) segments: Vec<MediaSegment>,
    /// Next episode of the series, if there is one.
    pub(super) next_episode: Option<Item>,
    _trickplay_task: Option<gpui::Task<()>>,
    /// A subtitle was chosen by hand: it no longer follows the audio track.
    sub_by_hand: bool,
    /// Leaving for the next episode: `last_pos` keeps the position to report.
    position_frozen: bool,
}

/// Escaped mpv option value (`%length%text`): commas and `=` allowed.
fn quoted(v: &str) -> String {
    format!("%{}%{v}", v.len())
}

/// Displayed title (title bar, MPRIS): "Series — S01E03 · Episode" or the film.
fn display_title(item: &Item) -> String {
    match (item.kind.as_str(), &item.series_name) {
        ("Episode", Some(s)) => format!("{s} — {} · {}", item.episode_code().unwrap_or_default(), item.name),
        _ => match item.production_year {
            Some(y) => format!("{} ({y})", item.name),
            None => item.name.clone(),
        },
    }
}

/// File format of an external subtitle, from its codec.
fn subtitle_format(codec: Option<&str>) -> &'static str {
    match codec.unwrap_or("") {
        "ass" | "ssa" => "ass",
        "webvtt" | "vtt" => "vtt",
        _ => "srt",
    }
}

/// Transcoding only makes sense if the requested quality is below the original.
pub(super) fn needs_transcode(q: Quality, source: &MediaSource) -> bool {
    let w = source.video().and_then(|v| v.width).unwrap_or(u32::MAX);
    let bitrate = source.bitrate.unwrap_or(u64::MAX);
    q.width < w || q.bitrate < bitrate
}

/// Tracks of one kind, in file order (mpv's order for embedded tracks).
fn streams<'a>(source: &'a MediaSource, kind: &str) -> Vec<&'a MediaStream> {
    let mut v: Vec<_> = source.media_streams.iter().filter(|s| s.kind == kind).collect();
    v.sort_by_key(|s| (s.is_external, s.index));
    v
}

fn stream_label(s: &MediaStream) -> String {
    s.display_title.clone().or_else(|| s.language.clone()).unwrap_or_else(|| format!("Piste {}", s.index))
}

use tracks::is_image as is_image_subtitle;

/// Prepares the stream (blocking: call it in the background).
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
            pick: Default::default(),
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
        pick: Default::default(),
    })
}

/// Starts the file in `m` (without selecting it until `post_load` has been applied).
fn load_into(m: &Mpv, item: &Item, stream: &Stream, start: f64, paused: bool) -> Result<(), String> {
    let mut opts = vec![
        format!("force-media-title={}", quoted(&display_title(item))),
        format!("pause={}", if paused { "yes" } else { "no" }),
    ];
    if start > 1. {
        opts.push(format!("start={start:.2}"));
    }
    m.load_with(&stream.url, &opts.join(","))
}

/// Mapping between Jellyfin tracks and those of an mpv player, for a given stream
/// (direct: all the tracks of the file; transcoded: one audio track, and the
/// subtitles added separately).
struct TrackMap<'a> {
    source: &'a MediaSource,
    transcoded: Option<Quality>,
    transcoded_audio: Option<i32>,
    sub_urls: &'a HashMap<i32, String>,
    /// Separate subtitles already requested from mpv (loading in progress or finished).
    requested: &'a std::cell::RefCell<std::collections::HashSet<i32>>,
}

impl TrackMap<'_> {
    /// Jellyfin index → mpv track id, and the reverse.
    fn mpv_audio_id(&self, jf: i32, tracks: &[Track]) -> Option<i64> {
        let mpv_audio: Vec<&Track> = tracks.iter().filter(|t| t.kind == TrackKind::Audio).collect();
        if self.transcoded.is_some() {
            // a single track: the one requested from the server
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
            return None; // embedded tracks are absent from the transcoded stream
        }
        let pos =
            streams(self.source, "Subtitle").into_iter().filter(|s| !s.is_external).position(|s| s.index == jf)?;
        tracks.iter().filter(|t| t.kind == TrackKind::Sub && t.external.is_none()).nth(pos).map(|t| t.id)
    }

    /// Current audio track (Jellyfin index).
    fn current_audio(&self, tracks: &[Track]) -> Option<i32> {
        if self.transcoded.is_some() {
            return self.transcoded_audio;
        }
        let sel = tracks.iter().find(|t| t.kind == TrackKind::Audio && t.selected)?;
        streams(self.source, "Audio").iter().map(|s| s.index).find(|&jf| self.mpv_audio_id(jf, tracks) == Some(sel.id))
    }

    /// Current subtitle (Jellyfin index), `None` if off.
    fn current_sub(&self, tracks: &[Track]) -> Option<i32> {
        let sel = tracks.iter().find(|t| t.kind == TrackKind::Sub && t.selected)?;
        streams(self.source, "Subtitle").iter().map(|s| s.index).find(|&jf| self.mpv_sub_id(jf, tracks) == Some(sel.id))
    }
}

impl JellyfinPlayback {
    /// Subtitle going with the audio track `audio` (the rule of `tracks::pick`).
    fn subtitle_for_audio(&self, audio: i32) -> SubChoice {
        let p = crate::prefs::get();
        let lang =
            self.source.media_streams.iter().find(|s| s.kind == "Audio" && s.index == audio).and_then(tracks::lang);
        let carry = Carry { audio: lang, sub: None };
        let pick = tracks::pick(&self.source, p.audio_lang, p.subtitles, Some(&carry), self.transcoded.is_some());
        pick.subtitle.map_or(SubChoice::Off, SubChoice::Track)
    }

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

/// Adds a separately delivered subtitle (`sub_urls`) to mpv and selects it when it
/// arrives. Asynchronous: the server can take a long time to provide it (extraction
/// from the video file, 25 s measured the first time), the interface does not wait.
/// Returns `false` if this subtitle is not available as a separate file.
fn add_subtitle(m: &Mpv, map: &TrackMap, index: i32) -> bool {
    let Some(url) = map.sub_urls.get(&index) else { return false };
    if !map.requested.borrow_mut().insert(index) {
        return true; // already loading
    }
    let s = map.source.media_streams.iter().find(|s| s.kind == "Subtitle" && s.index == index);
    let title = s.map(stream_label).unwrap_or_default();
    let lang = s.and_then(|s| s.language.clone()).unwrap_or_default();
    m.command_async(&["sub-add", url, "select", &title, &lang]).is_ok()
}

/// Tracks shown in the menus (from Jellyfin).
pub(super) struct JfTrack {
    pub(super) index: i32,
    pub(super) label: String,
    pub(super) selected: bool,
    /// Unavailable in the current mode (image subtitle during a transcode).
    pub(super) note: Option<&'static str>,
}

impl Player {
    /// Plays `item` from `start` seconds, at the preferred quality. The full record is
    /// re-read first (file, tracks), then the stream is prepared (transcoding if needed).
    pub(super) fn play_jellyfin(&mut self, item: Item, start: f64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.browser.read(cx).client_for_playback() else { return };
        self.osd(format!("Chargement de « {} »…", item.name), cx);
        // one episode after another: no catalogue in between
        self.preparing = self.jellyfin.is_some();
        self.play_seq += 1;
        let seq = self.play_seq;
        // mpv's render context is created while the server prepares the stream
        self.idle_ticks = 0;
        if let Some(m) = &self.mpv {
            m.prepare_render();
        }
        let quality = self.jellyfin_quality;
        let carry = self.carry.clone();
        let retry_item = item.clone();
        let c = client.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move {
                    let full = c.item(&item.id)?;
                    let source = full.media_sources.first().ok_or("aucun fichier lisible pour cet élément")?;
                    let transcoded = quality.is_some_and(|q| needs_transcode(q, source));
                    let p = crate::prefs::get();
                    let carry = carry.filter(|(series, _)| full.series_id.as_ref() == Some(series)).map(|(_, c)| c);
                    let pick = tracks::pick(source, p.audio_lang, p.subtitles, carry.as_ref(), transcoded);
                    let mut stream = prepare(&c, &full, quality, start, pick.audio)?;
                    stream.pick = pick;
                    // optional: without a detection plugin, no segments
                    stream.segments = c.media_segments(&full.id).unwrap_or_default();
                    stream.next_episode = c.next_episode(&full).ok().flatten();
                    stream.anime = c.in_anime_library(&full.id);
                    Ok::<_, String>((full, stream))
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match r {
                _ if this.play_seq != seq => {} // closed, or another title asked for meanwhile
                Ok((full, stream)) => {
                    this.chained = std::mem::take(&mut this.preparing);
                    this.start_stream(client, full, stream, start, window, cx)
                }
                Err(e) => {
                    this.preparing = false;
                    // the previous episode is closed on the server (watched mark)
                    this.stop_jellyfin(cx);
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
        // (a new playback: its own end may chain on again, even for an episode already seen)
        self.autoplayed_for = None;
        self.clear_frame(window, cx);
        let category = if stream.anime { crate::shaders::Category::Anime } else { crate::shaders::Category::Other };
        self.apply_playback_prefs(&m, category, window);
        let loaded_gen = m.state().file_gen;
        self.ended_naturally = false;
        if let Err(e) = load_into(&m, &item, &stream, start, false) {
            self.error = Some(format!("mpv : {e}").into());
            self.retry = Some(Retry::Jellyfin(Box::new(item), start));
            cx.notify();
            return;
        }
        self.error = None;
        self.retry = None;
        self.mark_loading();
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
            sub_by_hand: false,
            position_frozen: false,
            post_load: PostLoad {
                loaded_gen,
                done: false,
                audio: stream.pick.audio,
                sub: stream.pick.subtitle.map_or(SubChoice::Off, SubChoice::Track),
            },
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

    /// Starts loading the previews; the task refreshes the bar when a thumbnail is ready
    /// and frees those evicted from the cache.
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
                    eprintln!("Jellyfin: {e}");
                }
            })
            .detach();
        crate::jellyfin::pending::save(client.session(), report);
    }

    // ------------------------------------------------------------ tracks

    /// Audio or subtitle tracks of the item being played, with the current selection.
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

    /// Label of the current track (main menu).
    pub(super) fn jellyfin_track_label(&self, kind: TrackKind) -> Option<String> {
        self.jellyfin_tracks(kind).into_iter().find(|t| t.selected).map(|t| t.label)
    }

    /// Track chosen in the menu. Another audio track on a transcoded stream asks the
    /// server for a new stream: a seamless change, as for quality.
    pub(super) fn select_jellyfin_track(
        &mut self,
        kind: TrackKind,
        index: Option<i32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(m) = self.mpv.clone() else { return };
        if self.jellyfin.is_none() {
            return;
        }
        self.remember_choice(kind, index);
        let Some(j) = &mut self.jellyfin else { return };
        if kind == TrackKind::Sub {
            j.sub_by_hand = true;
        }
        // subtitles follow the audio (forced ones for French audio, full ones
        // otherwise), unless they were chosen by hand
        let follow = match (kind, index) {
            (TrackKind::Audio, Some(i)) if !j.sub_by_hand => Some(j.subtitle_for_audio(i)),
            _ => None,
        };
        let Some(j) = &self.jellyfin else { return };
        match (kind, index) {
            (TrackKind::Sub, None) => m.set_string("sid", "no"),
            (TrackKind::Sub, Some(i)) => self.show_subtitle(&m, i, cx),
            (TrackKind::Audio, Some(i)) if j.transcoded.is_some() => {
                if j.transcoded_audio != Some(i) {
                    let q = j.transcoded;
                    let label =
                        self.jellyfin_tracks(TrackKind::Audio).into_iter().find(|t| t.index == i).map(|t| t.label);
                    self.reload_jellyfin_with(q, Some(i), follow, label.unwrap_or_default(), window, cx);
                }
            }
            (TrackKind::Audio, Some(i)) => {
                if let Some(id) = j.map().mpv_audio_id(i, &self.tracks) {
                    m.set_string("aid", &id.to_string());
                }
                match follow {
                    Some(SubChoice::Track(s)) => self.show_subtitle(&m, s, cx),
                    Some(SubChoice::Off) => m.set_string("sid", "no"),
                    _ => {}
                }
            }
            (TrackKind::Audio, None) => {}
        }
        self.tracks = m.tracks();
        self.menu = Menu::Closed;
        cx.notify();
    }

    /// Shows the subtitle `i` (Jellyfin index), loading it if it is a separate file.
    fn show_subtitle(&mut self, m: &Mpv, i: i32, cx: &mut Context<Self>) {
        let Some(j) = &self.jellyfin else { return };
        match j.map().mpv_sub_id(i, &self.tracks) {
            Some(id) => m.set_string("sid", &id.to_string()),
            None if add_subtitle(m, &j.map(), i) => self.osd("Chargement des sous-titres…", cx),
            None => self.osd("Ce sous-titre n'est disponible qu'en qualité originale", cx),
        }
    }

    /// A track chosen by hand: kept for the next episodes of the series (same
    /// language, forced or full subtitles), as long as the player stays open.
    fn remember_choice(&mut self, kind: TrackKind, index: Option<i32>) {
        let Some(j) = &self.jellyfin else { return };
        let Some(series) = j.item.series_id.clone() else { return };
        let stream =
            |kind: &str| index.and_then(|i| j.source.media_streams.iter().find(|s| s.kind == kind && s.index == i));
        let mut carry = match self.carry.take() {
            Some((s, c)) if s == series => c,
            _ => Carry::default(),
        };
        match kind {
            TrackKind::Audio => carry.audio = stream("Audio").and_then(tracks::lang).or(carry.audio),
            TrackKind::Sub => carry.sub = Some(Carry::sub_of(stream("Subtitle"))),
        }
        self.carry = Some((series, carry));
    }

    /// Adds the subtitles (with their name and language) and restores the wanted tracks,
    /// once `m` has opened the file.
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
                // separate subtitle: loaded in the background, selected when it arrives
                None if add_subtitle(m, map, i) => {}
                None => m.set_string("sid", "no"),
            },
        }
        true
    }

    // ------------------------------------------------------------ quality

    /// Changes the quality: the stream is reopened at the current position.
    pub(super) fn set_jellyfin_quality(&mut self, q: Option<Quality>, window: &mut Window, cx: &mut Context<Self>) {
        self.jellyfin_quality = q;
        crate::jellyfin::save_quality(q);
        self.menu = Menu::Closed;
        let Some(j) = &self.jellyfin else { return };
        let want = q.filter(|q| needs_transcode(*q, &j.source));
        if want == j.transcoded {
            return; // already at this quality
        }
        let label = match want {
            Some(q) => q.label(),
            None => format!("Originale · {}", j.source.resolution_label().unwrap_or_default()),
        };
        let audio = j.current_audio(&self.tracks);
        self.reload_jellyfin(want, audio, label, window, cx);
    }

    /// Reopens the current item (quality `q`, audio track `audio`) at the current position,
    /// keeping pause, subtitles and audio track. The last frame stays on screen.
    fn reload_jellyfin(
        &mut self,
        q: Option<Quality>,
        audio: Option<i32>,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reload_jellyfin_with(q, audio, None, label, window, cx);
    }

    /// Same, with the subtitle `sub` rather than the current one.
    fn reload_jellyfin_with(
        &mut self,
        q: Option<Quality>,
        audio: Option<i32>,
        sub: Option<SubChoice>,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(j), Some(m)) = (&mut self.jellyfin, self.mpv.clone()) else { return };
        let sub = sub.unwrap_or(match j.current_sub(&self.tracks) {
            Some(i) => SubChoice::Track(i),
            None if self.tracks.iter().any(|t| t.kind == TrackKind::Sub) => SubChoice::Off,
            None => SubChoice::Auto,
        });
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
                    return; // another change was requested in the meantime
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
                // end of the old session on the server side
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

    // ------------------------------------------------------------ reporting

    /// Called regularly: subtitles of the opened file, preparation of a change,
    /// progress sent to the server (every 10 s, or right away on pause).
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
        // new frame arrived: end of the frame freeze
        if let (Some(j), Some(m)) = (&mut self.jellyfin, &self.mpv)
            && j.frozen
            && j.post_load.done
            && self.st.video_ready
        {
            m.set_freeze(false);
            j.frozen = false;
        }

        // entering / leaving a segment: shows or removes the "Passer" button
        // (even with the controls hidden, when the interface does not redraw)
        let segment = self.current_segment().map(|s| s.start_ticks);
        if let Some(j) = &mut self.jellyfin
            && j.shown_segment != segment
        {
            j.shown_segment = segment;
            cx.notify();
            // "Passer l'intro automatiquement" preference (intro and recap)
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
        if pos > 0. && !j.position_frozen {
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
        // kept on disk: sent at the next launch if the app is killed
        crate::jellyfin::pending::save(j.client.session(), &j.report);
        let (c, r) = (j.client.clone(), j.report.clone());
        cx.background_executor().spawn(async move { c.report_progress(&r) }).detach();
    }

    // ------------------------------------------------------------ intro / credits

    /// Current skippable segment (intro, recap, credits).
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

    /// The credits run to the end of the file: skipping them ends playback.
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

    /// Goes on to the next episode ("Épisode suivant" button). `finished`: the current one
    /// reached its credits, it is reported as watched to the end. It is paused while the
    /// next one is prepared, and its position no longer moves.
    pub(super) fn play_next_episode(
        &mut self,
        next: Item,
        finished: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let duration = self.st.duration;
        if let Some(j) = &mut self.jellyfin {
            if finished && duration > 0. {
                j.last_pos = duration;
            }
            j.position_frozen = true;
        }
        if let Some(m) = &self.mpv {
            m.set_flag("pause", true);
        }
        let start = if crate::prefs::get().resume { next.resume_secs() } else { 0. };
        self.play_jellyfin(next, start, window, cx);
    }

    /// Jumps to the end of the current segment ("Passer…" button or S key).
    pub(super) fn skip_segment(&mut self, _: &SkipSegment, window: &mut Window, cx: &mut Context<Self>) {
        let Some(seg) = self.current_segment().cloned() else { return };
        if self.segment_ends_file(&seg) {
            // end of the item: the server marks it "watched", then the next episode
            // starts if there is one, otherwise we go back to the catalogue
            if let Some(next) = self.jellyfin.as_ref().and_then(|j| j.next_episode.clone()) {
                self.play_next_episode(next, true, window, cx);
                return;
            }
            let duration = self.st.duration;
            if let Some(j) = &mut self.jellyfin {
                j.last_pos = duration;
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

    /// End of playback: final position sent to the server (it marks "watched" beyond
    /// 90 %), transcoding stopped, then the catalogue home is refreshed.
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
            // watched mark, resume point: the page shown is up to date at once
            let _ = browser.update(cx, |b, cx| b.refresh(cx));
        })
        .detach();
    }

    /// On app shutdown: blocking send (the process is about to stop).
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

    /// Label of the current quality (settings menu).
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
