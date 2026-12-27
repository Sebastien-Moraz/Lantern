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

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Sender, channel};

use super::trickplay::Trickplay;
use super::up_next::{self, UpNext};
use super::*;
use crate::i18n::tr;
use crate::jellyfin::tracks::{self, Carry};
use crate::jellyfin::{
    Client, FALLBACK_QUALITY, Item, MediaSegment, MediaSource, MediaStream, PlaybackReport, Quality, TICKS_PER_SEC,
};
use crate::mpv::{PlayerState, Track};
use crate::offline::{Download, Offline, subtitle_format};

/// Interval at which progress is sent to the server.
const REPORT_EVERY: Duration = Duration::from_secs(10);
/// 2 s HLS segments (3 s by default): the server delivers the first one sooner.
const SEGMENT_LENGTH: &str = "&SegmentLength=2";

/// Play method reported for a file of this computer.
const DIRECT_PLAY: &str = "DirectPlay";

/// A file that is open, with its data there, but still without a picture after this long
/// cannot be decoded here: mpv does not always report it as an error.
const PICTURE_TIMEOUT: Duration = Duration::from_secs(4);

/// Whether the series played are in an anime library. The server is asked once for each.
#[derive(Default)]
pub(super) struct AnimeCache(HashMap<String, bool>);

impl AnimeCache {
    /// (a film is only asked about when it is played: nothing to keep)
    fn get(&self, item: &Item) -> Option<bool> {
        self.0.get(item.series_id.as_ref()?).copied()
    }

    fn learn(&mut self, item: &Item, anime: bool) {
        if let Some(series) = &item.series_id {
            self.0.insert(series.clone(), anime);
        }
    }
}

/// The "previous" media key goes to the start of the episode when more than this was played.
const PREVIOUS_RESTARTS_AFTER: f64 = 10.;
/// A next episode prepared longer ago (playback paused on its card) is prepared again.
const PREPARED_FOR: Duration = Duration::from_secs(5 * 60);

/// Position an episode that follows on starts from.
pub(super) fn start_of(episode: &Item) -> f64 {
    if crate::prefs::get().resume { episode.resume_secs() } else { 0. }
}

/// The subtitle after `current` among `choices`: each in turn, then none.
fn next_sub(choices: &[i32], current: Option<i32>) -> Option<i32> {
    match current.and_then(|c| choices.iter().position(|i| *i == c)) {
        Some(at) => choices.get(at + 1).copied(),
        None => choices.first().copied(),
    }
}

/// Episode before `id` in its season.
fn episode_before(mut episodes: Vec<Item>, id: &str) -> Option<Item> {
    let at = episodes.iter().position(|e| e.id == id)?.checked_sub(1)?;
    Some(episodes.swap_remove(at))
}

/// Segments already skipped in this playback (their start): going back into one is meant.
#[derive(Default)]
struct Skipped(HashSet<i64>);

impl Skipped {
    /// `true` the first time only.
    fn first_time(&mut self, segment: &MediaSegment) -> bool {
        self.0.insert(segment.start_ticks)
    }
}

/// A title ready to be given to mpv.
type Prepared = (Item, MediaSource, Stream, Option<(Offline, Download)>);

/// What a prepared title depends on.
#[derive(Clone, PartialEq)]
struct OpeningKey {
    item_id: String,
    source_id: Option<String>,
    start: f64,
    quality: Option<Quality>,
    carry: Option<(String, Carry)>,
    local: bool,
}

/// A title asked for, with all it takes to prepare it in the background.
struct Opening {
    client: Client,
    offline: Offline,
    item: Item,
    local: Option<Download>,
    key: OpeningKey,
}

impl Opening {
    /// Full record (file, tracks), then the stream, transcoded if needed. (blocking)
    fn resolve(self) -> Result<Prepared, String> {
        let Self { client: c, offline, item, local, key } = self;
        let (full, source, quality) = match &local {
            // nothing asked of the server, which may be out of reach
            Some(d) => (
                d.watched_item(),
                local_source(d)
                    .ok_or(tr("téléchargement illisible : supprime-le", "unreadable download: delete it"))?,
                None,
            ),
            None => {
                let full = c.item(&item.id)?;
                let source = full
                    .source(key.source_id.as_deref())
                    .ok_or(tr("aucun fichier lisible pour cet élément", "no playable file for this item"))?
                    .clone();
                let quality = key.quality.filter(|q| needs_transcode(*q, &source));
                (full, source, quality)
            }
        };
        let p = crate::prefs::get();
        let carry = key.carry.filter(|(series, _)| full.series_id.as_ref() == Some(series)).map(|(_, c)| c);
        let pick = tracks::pick(&source, p.audio_lang, p.subtitles, carry.as_ref(), quality.is_some());
        let sub = pick.subtitle.map_or(SubChoice::Off, SubChoice::Track);
        let wanted = Wanted { quality, audio: pick.audio, sub };
        let mut stream = prepare(&c, &full, &source, local.as_ref(), wanted, key.start)?;
        stream.pick = pick;
        let local = local.map(|d| {
            stream.next_episode = offline.next_episode(c.session(), &full);
            (offline, d)
        });
        Ok((full, source, stream, local))
    }
}

/// The next episode, prepared while its card shows.
pub(super) struct NextUp {
    client: Client,
    key: OpeningKey,
    since: Instant,
    ready: gpui::Task<Result<Prepared, String>>,
}

impl NextUp {
    fn is(&self, o: &Opening) -> bool {
        self.client.is(&o.client) && self.key == o.key && self.since.elapsed() < PREPARED_FOR
    }
}

/// mpv has what it needs to show the video track of the file (data past `from`, where it
/// starts) and no picture has come out.
fn picture_missing(ps: &PlayerState, has_video: bool, from: f64) -> bool {
    let waiting_for_data = ps.paused_for_cache || ps.seeking && ps.cache_end < from + 1.;
    ps.loaded && has_video && !ps.video_ready && !waiting_for_data
}

/// Wanted subtitle: let mpv choose (preferred languages), off, or a track.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum SubChoice {
    Auto,
    Off,
    Track(i32),
}

/// Quality and tracks of a stream asked of the server.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Wanted {
    /// `None`: original file.
    quality: Option<Quality>,
    audio: Option<i32>,
    sub: SubChoice,
}

impl Wanted {
    /// Subtitle the server has to draw into the picture: an image one, on a transcoded
    /// stream (mpv draws it itself over the original file).
    fn burn(&self, source: &MediaSource) -> Option<i32> {
        let SubChoice::Track(i) = self.sub else { return None };
        self.quality?;
        source.media_streams.iter().any(|s| s.kind == "Subtitle" && s.index == i && is_image_subtitle(s)).then_some(i)
    }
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
    /// Image subtitle drawn into the picture by the server (Jellyfin index).
    burned: Option<i32>,
    /// Intro, credits, recap (filled in on the first open only).
    segments: Vec<MediaSegment>,
    /// Next episode ("Épisode suivant" button).
    next_episode: Option<Item>,
    /// The item is in an anime library: Anime4K rather than FSRCNNX.
    anime: bool,
    /// Tracks to select once the file is open.
    pick: tracks::Pick,
    /// The downloaded file: nothing comes from the server.
    local: bool,
}

impl Stream {
    fn play_method(&self) -> &'static str {
        match self.transcoded {
            Some(_) => "Transcode",
            None if self.local => DIRECT_PLAY,
            None => "DirectStream",
        }
    }
}

/// Settings to apply once mpv has opened the file, then the last tracks chosen by hand.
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
    /// The item is on this computer: its file is the original quality, and what is watched
    /// is recorded here too.
    local: Option<(Offline, Download)>,
    /// Quality transcoded by the server, `None` for direct play.
    pub(super) transcoded: Option<Quality>,
    /// Audio track of the transcoded stream (Jellyfin index).
    transcoded_audio: Option<i32>,
    /// Image subtitle drawn into the transcoded picture by the server (Jellyfin index).
    burned: Option<i32>,
    /// Subtitles delivered separately: Jellyfin index → URL.
    sub_urls: HashMap<i32, String>,
    /// Those already requested from mpv (so they are not added twice).
    requested_subs: std::cell::RefCell<std::collections::HashSet<i32>>,
    post_load: PostLoad,
    /// Reload in progress: the last frame stays on screen until the new one.
    frozen: bool,
    /// Number of the last requested reload (an older response is ignored).
    reload_seq: u64,
    /// What the reload being prepared asks for: a further change starts from it.
    pending: Option<Wanted>,
    /// The server's conversion was already tried after mpv failed on the original file.
    fallback_tried: bool,
    /// mpv has stopped on an error and waits for that conversion.
    stopped: bool,
    pub(super) report: PlaybackReport,
    last_report: Instant,
    /// Last known position (mpv's position falls back to 0 on stop).
    pub(super) last_pos: f64,
    /// Start (ticks) of the segment whose "Passer" button is shown.
    shown_segment: Option<i64>,
    skipped: Skipped,
    /// Seek bar previews (if the server generated any).
    pub(super) trickplay: Option<Trickplay>,
    /// Intro, credits, recap detected by the server.
    pub(super) segments: Vec<MediaSegment>,
    /// Next episode of the series, if there is one.
    pub(super) next_episode: Option<Item>,
    /// Card announcing the next episode.
    pub(super) up_next: UpNext,
    /// Last time the countdown was advanced.
    up_next_at: Instant,
    _trickplay_task: Option<gpui::Task<()>>,
    /// A subtitle was chosen by hand: it no longer follows the audio track.
    sub_by_hand: bool,
    /// Leaving for the next episode: `last_pos` keeps the position to report.
    position_frozen: bool,
    /// No picture since then although there should be one, and the position at that moment.
    no_picture: Option<(Instant, f64)>,
}

/// Escaped mpv option value (`%length%text`): commas and `=` allowed.
fn quoted(v: &str) -> String {
    let v = v.replace('\0', ""); // (mpv would refuse the whole command)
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
    s.display_title.clone().or_else(|| s.language.clone()).unwrap_or_else(|| trf!("Piste {}", "Track {}", s.index))
}

use tracks::is_image as is_image_subtitle;

/// Prepares the stream of the version `source`: the original file without `quality`,
/// transcoded otherwise (blocking: call it in the background). The original file is the one
/// of this computer if it was downloaded (`local`): then without any request.
fn prepare(
    client: &Client,
    item: &Item,
    source: &MediaSource,
    local: Option<&Download>,
    wanted: Wanted,
    start: f64,
) -> Result<Stream, String> {
    if let Some(q) = wanted.quality {
        let (audio, burned) = (wanted.audio, wanted.burn(source));
        let (t, session) = client.transcode_info(&item.id, &source.id, q, start, audio, burned)?;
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
            burned,
            segments: Vec::new(),
            next_episode: None,
            anime: false,
            pick: Default::default(),
            local: false,
        });
    }
    let session = Client::new_play_session_id();
    if let Some(d) = local {
        let path = |p: &std::path::Path| p.to_string_lossy().into_owned();
        return Ok(Stream {
            url: path(&d.file_path),
            subtitles: d.subtitles.iter().map(|(index, _, p)| (*index, path(p))).collect(),
            play_session_id: session,
            transcoded: None,
            audio: None,
            burned: None,
            segments: d.segments.clone(),
            next_episode: None,
            anime: d.anime,
            pick: Default::default(),
            local: true,
        });
    }
    let subtitles = source
        .media_streams
        .iter()
        .filter(|s| s.kind == "Subtitle" && s.is_external)
        .map(|s| {
            let path = Client::subtitle_path(&item.id, &source.id, s.index, subtitle_format(s.codec.as_deref()));
            (s.index, client.absolute_url(&path))
        })
        .collect();
    Ok(Stream {
        url: client.stream_url(&item.id, &source.id, &session),
        subtitles,
        play_session_id: session,
        transcoded: None,
        audio: None,
        burned: None,
        segments: Vec::new(),
        next_episode: None,
        anime: false,
        pick: Default::default(),
        local: false,
    })
}

/// Version of a downloaded title as it can be played from here: without the external
/// subtitles that could not be downloaded.
fn local_source(d: &Download) -> Option<MediaSource> {
    let mut source = d.source()?.clone();
    let here = |s: &MediaStream| d.subtitles.iter().any(|(index, ..)| *index == s.index);
    source.media_streams.retain(|s| s.kind != "Subtitle" || !s.is_external || here(s));
    Some(source)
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
    burned: Option<i32>,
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
        if self.burned.is_some() {
            return self.burned; // part of the picture: mpv knows no track for it
        }
        let sel = tracks.iter().find(|t| t.kind == TrackKind::Sub && t.selected)?;
        streams(self.source, "Subtitle").iter().map(|s| s.index).find(|&jf| self.mpv_sub_id(jf, tracks) == Some(sel.id))
    }
}

impl JellyfinPlayback {
    /// How far a downloaded title was watched, to be written on disk.
    fn record(&self, duration: f64) -> Option<Record> {
        let (offline, _) = self.local.as_ref()?;
        Some(Record {
            offline: offline.clone(),
            session: self.client.session().clone(),
            item_id: self.item.id.clone(),
            position: self.last_pos,
            duration: self.item.runtime_secs().filter(|d| *d > 0.).unwrap_or(duration),
        })
    }

    /// Subtitle chosen last (Jellyfin index), even if it is not loaded yet.
    fn chosen_sub(&self, tracks: &[Track]) -> Option<i32> {
        match self.post_load.sub {
            SubChoice::Track(i) => Some(i),
            SubChoice::Off => None,
            SubChoice::Auto => self.current_sub(tracks),
        }
    }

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
            burned: self.burned,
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

    /// mpv has opened the stream asked for last.
    pub(super) fn opened(&self) -> bool {
        self.post_load.done
    }

    /// The position mpv gives is that of this stream (until it is open: the previous one's).
    fn position_known(&self, st: &Status) -> bool {
        self.post_load.done && st.duration > 0.
    }

    /// The next episode did not start: the position moves on again.
    pub(super) fn unfreeze_position(&mut self) {
        self.position_frozen = false;
    }

    /// Quality and tracks being played, or about to be: the start of any change.
    fn wanted(&self, tracks: &[Track]) -> Wanted {
        if let Some(w) = self.pending {
            return w;
        }
        let post = &self.post_load;
        if !post.done {
            // not opened yet (or never): `tracks` says nothing about this stream
            return Wanted { quality: self.transcoded, audio: post.audio, sub: post.sub };
        }
        let sub = match self.current_sub(tracks) {
            Some(i) => SubChoice::Track(i),
            None if tracks.iter().any(|t| t.kind == TrackKind::Sub) => SubChoice::Off,
            None => post.sub,
        };
        Wanted { quality: self.transcoded, audio: self.current_audio(tracks).or(post.audio), sub }
    }

    /// Conversion by the server to try after mpv failed on the original file: once per
    /// playback, and never for a stream that is already transcoded.
    fn take_fallback(&mut self, tracks: &[Track]) -> Option<Wanted> {
        if self.transcoded.is_some() || std::mem::replace(&mut self.fallback_tried, true) {
            return None;
        }
        let w = self.wanted(tracks);
        self.stopped = true;
        Some(Wanted { quality: w.quality.or(Some(FALLBACK_QUALITY)), ..w })
    }
}

/// Progress of a downloaded title to be written on disk.
struct Record {
    offline: Offline,
    session: crate::jellyfin::Session,
    item_id: String,
    position: f64,
    duration: f64,
}

impl Record {
    /// (blocking) To be settled once the server has it too.
    fn write(self) -> Option<Told> {
        let Self { offline, session, item_id, position, duration } = self;
        let progress = offline.record(&session, &item_id, position, duration)?;
        Some(Told { offline, session, item_id, progress })
    }
}

/// Progress of a downloaded title being sent to the server.
struct Told {
    offline: Offline,
    session: crate::jellyfin::Session,
    item_id: String,
    progress: crate::offline::Progress,
}

impl Told {
    /// The server has it.
    fn settle(self) {
        self.offline.mark_synced(&self.session, &self.item_id, &self.progress);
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
    /// Cannot be shown in the current mode.
    pub(super) unavailable: bool,
    pub(super) note: Option<&'static str>,
}

impl Player {
    /// Plays `item` from `start` seconds, at the preferred quality. The full record is
    /// re-read first (file, tracks), then the stream is prepared (transcoding if needed).
    /// `source_id`: version to play (see `Item::source`).
    /// In a SyncPlay group, asks the server to play it for everyone instead.
    pub(super) fn play_jellyfin(
        &mut self,
        item: Item,
        source_id: Option<String>,
        start: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.launch_for_group(&item, source_id.clone(), start, cx) {
            self.open_jellyfin(item, source_id, start, window, cx);
        }
    }

    /// `play_jellyfin`, on this player only.
    pub(super) fn open_jellyfin(
        &mut self,
        item: Item,
        source_id: Option<String>,
        start: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(opening) = self.opening(item.clone(), source_id.clone(), start, cx) else { return };
        let client = opening.client.clone();
        // (prepared already, or almost, if its card was shown)
        let early = self.next_up.take().filter(|n| n.is(&opening)).map(|n| n.ready);
        // (asked for by its id alone: the name is not known yet)
        let loading = if item.name.is_empty() {
            tr("Chargement…", "Loading…").into()
        } else {
            trf!("Chargement de « {} »…", "Loading “{}”…", item.name)
        };
        self.osd(loading, cx);
        // one episode after another: no catalogue in between
        self.preparing = self.jellyfin.is_some();
        self.play_seq += 1;
        let seq = self.play_seq;
        self.opening = Some(seq);
        // mpv's render context is created while the server prepares the stream
        self.idle_ticks = 0;
        if let Some(m) = &self.mpv {
            m.prepare_render();
        }
        let retry = Retry::Jellyfin(Box::new(item), source_id, start);
        cx.spawn_in(window, async move |this, cx| {
            let early = match early {
                Some(ready) => ready.await.ok(),
                None => None,
            };
            let r = match early {
                Some(prepared) => Ok(prepared),
                None => cx.background_executor().spawn(async move { opening.resolve() }).await,
            };
            let _ = this.update_in(cx, |this, window, cx| match r {
                _ if this.play_seq != seq => {} // closed, or another title asked for meanwhile
                Ok((full, source, stream, local)) => {
                    this.opening = None;
                    this.chained = std::mem::take(&mut this.preparing);
                    this.start_stream(client, full, source, stream, local, start, window, cx)
                }
                Err(e) => {
                    this.opening = None;
                    this.preparing = false;
                    // the previous episode is closed on the server (watched mark)
                    this.stop_jellyfin(cx);
                    this.error = Some(e.into());
                    this.retry = Some(retry);
                    this.lost_group();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// `None` if nothing can be played (signed out).
    fn opening(&self, item: Item, source_id: Option<String>, start: f64, cx: &Context<Self>) -> Option<Opening> {
        let browser = self.browser.read(cx);
        let local = browser.downloaded(&item.id, source_id.as_deref());
        let client = match browser.client_for_playback() {
            Some(c) => c,
            // signed out: what is on this computer can still be played
            None if local.is_some() => Client::new(browser.session().clone()),
            None => return None,
        };
        let key = OpeningKey {
            item_id: item.id.clone(),
            source_id,
            start,
            quality: self.jellyfin_quality,
            carry: self.carry.clone(),
            local: local.is_some(),
        };
        Some(Opening { client, offline: browser.offline().clone(), item, local, key })
    }

    /// Prepares the next episode while its card shows: it starts sooner. (not in a group: the
    /// server says what everyone plays, and from where)
    fn prepare_next(&mut self, cx: &mut Context<Self>) {
        let Some(next) = self.jellyfin.as_ref().and_then(|j| j.next_episode.clone()) else { return };
        if self.sync.is_some() {
            return;
        }
        let start = start_of(&next);
        let Some(opening) = self.opening(next, None, start, cx) else { return };
        if self.next_up.as_ref().is_some_and(|n| n.is(&opening)) {
            return; // the card shows again
        }
        let (client, key) = (opening.client.clone(), opening.key.clone());
        let c = client.clone();
        let ready = cx.background_executor().spawn(async move {
            let prepared = opening.resolve()?;
            let (item, source, stream, _) = &prepared;
            if stream.transcoded.is_none() && !stream.local {
                // the server reads the start of the file from its disk ahead of time
                let (item, source) = (item.clone(), source.id.clone());
                std::thread::spawn(move || c.warm_up(&item, Some(&source), start, &AtomicBool::new(false)));
            }
            Ok(prepared)
        });
        self.next_up = Some(NextUp { client, key, since: Instant::now(), ready });
    }

    #[allow(clippy::too_many_arguments)]
    fn start_stream(
        &mut self,
        client: Client,
        item: Item,
        source: MediaSource,
        mut stream: Stream,
        local: Option<(Offline, Download)>,
        start: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(m) = self.mpv.clone() else { return };
        self.stop_jellyfin(cx);
        // (a new playback: its own end may chain on again, even for an episode already seen)
        self.autoplayed_for = None;
        self.clear_frame(window, cx);
        let anime = if local.is_some() { stream.anime } else { self.anime.get(&item).unwrap_or(false) };
        let category = if anime { crate::shaders::Category::Anime } else { crate::shaders::Category::Other };
        self.apply_playback_prefs(&m, category, window);
        let (loaded_gen, restart_gen) = (m.state().file_gen, m.state().restart_gen);
        self.ended_naturally = false;
        // (for a group: paused until everyone is ready)
        let grouped = self.opens_for_group();
        if let Err(e) = load_into(&m, &item, &stream, start, grouped) {
            self.error = Some(trf!("mpv : {e}", "mpv: {e}").into());
            self.retry = Some(Retry::Jellyfin(Box::new(item), Some(source.id), start));
            self.lost_group();
            cx.notify();
            return;
        }
        self.error = None;
        self.retry = None;
        self.mark_loading();
        if grouped {
            self.opened_for_group(restart_gen);
        }
        let report = self.new_report(&item, &source, &stream, start);
        self.send_start(&client, &report);
        let (trickplay, trickplay_task) = self.start_trickplay(&client, &item, &source, window, cx);
        if let Some((offline, _)) = &local {
            let (offline, id) = (offline.clone(), item.id.clone());
            self.disk.run(move || offline.set_playing(Some(&id)));
        } else {
            self.find_segments(&client, &item, &source, cx);
            self.find_library(&client, &item, cx);
        }
        self.find_next_episode(&client, &item, cx);
        self.jellyfin = Some(JellyfinPlayback {
            client,
            item,
            source,
            local,
            transcoded: stream.transcoded,
            transcoded_audio: stream.audio,
            burned: stream.burned,
            sub_urls: stream.subtitles.iter().cloned().collect(),
            requested_subs: Default::default(),
            sub_by_hand: false,
            position_frozen: false,
            no_picture: None,
            post_load: PostLoad {
                loaded_gen,
                done: false,
                audio: stream.pick.audio,
                sub: stream.pick.subtitle.map_or(SubChoice::Off, SubChoice::Track),
            },
            frozen: false,
            reload_seq: 0,
            pending: None,
            fallback_tried: false,
            stopped: false,
            report,
            last_report: Instant::now(),
            last_pos: start,
            trickplay,
            segments: std::mem::take(&mut stream.segments),
            next_episode: stream.next_episode.take(),
            up_next: UpNext::default(),
            up_next_at: Instant::now(),
            shown_segment: None,
            skipped: Skipped::default(),
            _trickplay_task: trickplay_task,
        });
        self.close_menu();
        self.poke(cx);
        cx.notify();
    }

    /// Asks the server something about the title that has just started, while it already
    /// plays. `apply` gets the answer, unless it is no longer the title playing.
    fn ask_for_playback<T: Send + 'static>(
        &self,
        cx: &mut Context<Self>,
        ask: impl FnOnce() -> T + Send + 'static,
        apply: impl FnOnce(&mut Self, T) + 'static,
    ) {
        let seq = self.play_seq;
        cx.spawn(async move |this, cx| {
            let answer = cx.background_executor().spawn(async move { ask() }).await;
            let _ = this.update(cx, |this, cx| {
                if this.play_seq == seq && this.jellyfin.is_some() {
                    apply(this, answer);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Intro, credits, recap. Optional: without a detection plugin, there are none.
    fn find_segments(&self, client: &Client, item: &Item, source: &MediaSource, cx: &mut Context<Self>) {
        // (a version is an item of its own for the server: its cut has its own timings)
        let timed = if item.media_sources.len() > 1 { source.id.clone() } else { item.id.clone() };
        let c = client.clone();
        self.ask_for_playback(
            cx,
            move || c.media_segments(&timed).unwrap_or_default(),
            |this, segments| {
                if let Some(j) = &mut this.jellyfin {
                    j.segments = segments;
                }
            },
        );
    }

    /// Anime library or not: the shaders of the other kind, set meanwhile, are replaced.
    fn find_library(&self, client: &Client, item: &Item, cx: &mut Context<Self>) {
        if self.anime.get(item).is_some() {
            return; // already set when the stream was opened
        }
        let (c, id, item) = (client.clone(), item.id.clone(), item.clone());
        let ask = move || {
            let anime = c.in_anime_library(&id);
            // ("no" is also what a failed request gives: only kept if the server does answer)
            (anime, anime || c.public_info().is_ok())
        };
        self.ask_for_playback(cx, ask, move |this, (anime, sure)| {
            if sure {
                this.anime.learn(&item, anime);
            }
            if anime
                && this.shader_category != crate::shaders::Category::Anime
                && let Some(m) = this.mpv.clone()
            {
                this.load_shaders(&m, crate::shaders::Category::Anime);
            }
        });
    }

    /// Next episode of the series. For a downloaded one, without an answer, it stays the
    /// downloaded one that follows, if there is one.
    fn find_next_episode(&self, client: &Client, item: &Item, cx: &mut Context<Self>) {
        if !client.session().logged_in() || item.series_id.is_none() {
            return;
        }
        let (c, episode) = (client.clone(), item.clone());
        self.ask_for_playback(
            cx,
            move || c.next_episode(&episode),
            |this, next| {
                if let (Ok(next), Some(j)) = (next, &mut this.jellyfin) {
                    j.next_episode = next;
                }
            },
        );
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
            play_method: stream.play_method().into(),
            volume_level: self.st.volume as i32,
            audio_stream_index: stream.audio,
            subtitle_stream_index: stream.burned,
            ..Default::default()
        }
    }

    fn send_start(&self, client: &Client, report: &PlaybackReport) {
        self.save_pending(client, report);
        self.reports.started(client, report);
    }

    /// Kept on disk: sent at the next launch if the app is killed. Not for a file of this
    /// computer, whose progress is kept with the download.
    fn save_pending(&self, client: &Client, report: &PlaybackReport) {
        self.reports.keep(client, report, report.play_method != DIRECT_PLAY);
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
            .map(|s| {
                let embedded = kind == TrackKind::Sub && j.transcoded.is_some() && !j.sub_urls.contains_key(&s.index);
                let burned = embedded && is_image_subtitle(s);
                let unavailable = embedded && !burned;
                JfTrack {
                    index: s.index,
                    label: stream_label(s),
                    selected: current == Some(s.index),
                    unavailable,
                    note: if burned {
                        Some(tr("(incrusté par le serveur)", "(burned in by the server)"))
                    } else {
                        unavailable.then_some(tr("indisponible", "unavailable"))
                    },
                }
            })
            .collect()
    }

    /// Label of the current track (main menu).
    pub(super) fn jellyfin_track_label(&self, kind: TrackKind) -> Option<String> {
        self.jellyfin_tracks(kind).into_iter().find(|t| t.selected).map(|t| t.label)
    }

    /// Track chosen in the menu. Another audio track on a transcoded stream asks the
    /// server for a new stream: a seamless change, as for quality. The same goes for an
    /// image subtitle to burn in, or to remove from the picture.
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
        let Some(j) = &mut self.jellyfin else { return };
        let now = j.wanted(&self.tracks);
        // applied when the file opens if it is not open yet, and known if mpv loses its tracks
        match kind {
            TrackKind::Audio => j.post_load.audio = index.or(j.post_load.audio),
            TrackKind::Sub => j.post_load.sub = index.map_or(SubChoice::Off, SubChoice::Track),
        }
        if let Some(sub) = follow {
            j.post_load.sub = sub;
        }
        let sub_wanted = Wanted { sub: j.post_load.sub, ..now };
        let sub_burned = sub_wanted.burn(&j.source);
        let reloading = j.pending.is_some();
        match (kind, index) {
            (TrackKind::Sub, _) if reloading || sub_burned != j.burned => {
                if sub_wanted != now {
                    let notice = match (sub_burned, index) {
                        (Some(_), _) => {
                            tr("Sous-titres incrustés par le serveur…", "Subtitles burned in by the server…")
                        }
                        (None, None) => tr("Sous-titres désactivés…", "Turning subtitles off…"),
                        (None, Some(_)) => tr("Changement de sous-titres…", "Changing subtitles…"),
                    };
                    self.reload_jellyfin(sub_wanted, notice.into(), None, window, cx);
                }
            }
            (TrackKind::Sub, Some(_)) if sub_burned.is_some() => {} // already in the picture
            (TrackKind::Sub, None) => m.set_string("sid", "no"),
            (TrackKind::Sub, Some(i)) => self.show_subtitle(&m, i, cx),
            (TrackKind::Audio, Some(i)) if reloading || j.transcoded.is_some() => {
                if now.audio != Some(i) {
                    let label = self
                        .jellyfin_tracks(TrackKind::Audio)
                        .into_iter()
                        .find(|t| t.index == i)
                        .map(|t| t.label)
                        .unwrap_or_default();
                    let wanted = Wanted { audio: Some(i), sub: follow.unwrap_or(now.sub), ..now };
                    self.reload_jellyfin(
                        wanted,
                        trf!("Passage en {label}…", "Switching to {label}…"),
                        Some(label),
                        window,
                        cx,
                    );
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
        self.close_menu();
        cx.notify();
    }

    /// Subtitles that can be shown (Jellyfin index, name), and the one chosen.
    fn sub_choices(&self) -> (Vec<(i32, String)>, Option<i32>) {
        let tracks = self.jellyfin_tracks(TrackKind::Sub).into_iter().filter(|t| !t.unavailable);
        let choices: Vec<_> = tracks.map(|t| (t.index, t.label)).collect();
        let chosen = self.jellyfin.as_ref().and_then(|j| j.chosen_sub(&self.tracks));
        let chosen = chosen.filter(|c| choices.iter().any(|(i, _)| i == c));
        (choices, chosen)
    }

    /// The same, without the names (subtitles button).
    pub(super) fn jellyfin_subs(&self) -> (Vec<i32>, Option<i32>) {
        let (choices, chosen) = self.sub_choices();
        (choices.into_iter().map(|(i, _)| i).collect(), chosen)
    }

    /// Next subtitle of the item, then none (C key, subtitles button): chosen as in the menu,
    /// whether it is burned in by the server or still to be loaded.
    pub(super) fn cycle_jellyfin_subs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (choices, chosen) = self.sub_choices();
        let next = next_sub(&choices.iter().map(|(i, _)| *i).collect::<Vec<_>>(), chosen);
        if next != chosen {
            self.select_jellyfin_track(TrackKind::Sub, next, window, cx);
            if self.jellyfin.as_ref().is_some_and(|j| j.pending.is_some()) {
                return; // the server prepares another stream: said already
            }
        }
        let label = next.and_then(|n| choices.into_iter().find(|(i, _)| *i == n)).map(|(_, label)| label);
        let label = label.unwrap_or_else(|| tr("désactivés", "off").into());
        self.osd(trf!("Sous-titres : {label}", "Subtitles: {label}"), cx);
    }

    /// A subtitle loaded in the background selects itself when it arrives: the one chosen
    /// meanwhile takes its place back. To be called when mpv's tracks change.
    pub(super) fn settle_subtitle(&self, m: &Mpv) {
        let Some(j) = self.jellyfin.as_ref().filter(|j| j.post_load.done && j.pending.is_none()) else { return };
        let Some(late) = j.current_sub(&self.tracks).filter(|_| j.burned.is_none()) else { return };
        if j.post_load.sub == SubChoice::Auto
            || j.post_load.sub == SubChoice::Track(late)
            || !j.requested_subs.borrow().contains(&late)
        {
            return;
        }
        let chosen = j.chosen_sub(&self.tracks).and_then(|i| j.map().mpv_sub_id(i, &self.tracks));
        m.set_string("sid", &chosen.map_or("no".into(), |id| id.to_string()));
    }

    /// Shows the subtitle `i` (Jellyfin index), loading it if it is a separate file.
    fn show_subtitle(&mut self, m: &Mpv, i: i32, cx: &mut Context<Self>) {
        let Some(j) = &self.jellyfin else { return };
        match j.map().mpv_sub_id(i, &self.tracks) {
            Some(id) => m.set_string("sid", &id.to_string()),
            None if add_subtitle(m, &j.map(), i) => {
                self.osd(tr("Chargement des sous-titres…", "Loading subtitles…"), cx)
            }
            None => self.osd(
                tr(
                    "Ce sous-titre n'est disponible qu'en qualité originale",
                    "This subtitle is only available in original quality",
                ),
                cx,
            ),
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
        self.close_menu();
        let Some(j) = &self.jellyfin else { return };
        let now = j.wanted(&self.tracks);
        // (the quality of the fallback stays valid even if the original asks for less)
        let want = q.filter(|q| now.quality == Some(*q) || needs_transcode(*q, &j.source));
        if want == now.quality {
            return; // already at this quality
        }
        let label = match want {
            Some(q) => q.label(),
            None => trf!("Originale · {}", "Original · {}", j.source.resolution_label().unwrap_or_default()),
        };
        // (an image subtitle is burned in when leaving the original, given back to mpv on return)
        let wanted = Wanted { quality: want, ..now };
        self.reload_jellyfin(wanted, trf!("Passage en {label}…", "Switching to {label}…"), Some(label), window, cx);
    }

    /// mpv could not play the original file: asks the server to convert it. Returns `false`
    /// if that was already tried, or if the stream was already converted.
    pub(super) fn fall_back_to_transcode(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.preparing {
            return false; // already leaving for another episode
        }
        let Some(wanted) = self.jellyfin.as_mut().and_then(|j| j.take_fallback(&self.tracks)) else { return false };
        // mpv goes idle meanwhile: the player stays on screen
        self.preparing = true;
        // start again from `last_pos`: mpv's position may still be the one of the previous file
        self.st.pos = 0.;
        let notice = tr(
            "Format non lisible directement : conversion par le serveur",
            "This format cannot be played directly: converting on the server",
        );
        self.reload_jellyfin(wanted, notice.into(), Some(notice.into()), window, cx);
        true
    }

    /// Reopens the current item with the quality and tracks `wanted` at the current position,
    /// keeping pause. The last frame stays on screen. `notice` is shown right away, `done`
    /// once the new stream is ready.
    fn reload_jellyfin(
        &mut self,
        wanted: Wanted,
        notice: String,
        done: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(j), Some(m)) = (&mut self.jellyfin, self.mpv.clone()) else { return };
        j.pending = Some(wanted);
        let pos = if self.st.pos > 0. { self.st.pos } else { j.last_pos };
        j.reload_seq += 1;
        let seq = j.reload_seq;
        let play_seq = self.play_seq;
        let (client, item, source) = (j.client.clone(), j.item.clone(), j.source.clone());
        let local = j.local.as_ref().map(|(_, d)| d.clone());
        m.set_freeze(true);
        j.frozen = true;
        self.osd(notice, cx);
        cx.spawn_in(window, async move |this, cx| {
            let c = client.clone();
            let it = item.clone();
            let r = cx
                .background_executor()
                .spawn(async move { prepare(&c, &it, &source, local.as_ref(), wanted, pos) })
                .await;
            let _ = this.update_in(cx, |this, _, cx| {
                if this.play_seq != play_seq {
                    return; // closed, or another title asked for meanwhile
                }
                let paused = this.st.paused || this.held_by_group();
                let (Some(j), Some(m)) = (&mut this.jellyfin, this.mpv.clone()) else { return };
                if j.reload_seq != seq {
                    return; // another change was requested in the meantime
                }
                j.pending = None;
                // after a failure of the original file, nothing is playing any more
                let nothing_playing = std::mem::take(&mut j.stopped);
                if nothing_playing {
                    this.preparing = false;
                }
                let stream = match r {
                    Ok(s) => s,
                    Err(e) => {
                        m.set_freeze(false);
                        j.frozen = false;
                        if nothing_playing {
                            this.playback_failed(e, cx);
                        } else {
                            this.osd(trf!("Changement impossible : {e}", "Could not switch: {e}"), cx);
                        }
                        return;
                    }
                };
                // end of the old session on the server side
                let mut old = j.report.clone();
                old.position_ticks = (pos * TICKS_PER_SEC) as i64;
                this.reports.stopped(&j.client, &old, j.transcoded.is_some(), |_| {});
                let (loaded_gen, restart_gen) = (m.state().file_gen, m.state().restart_gen);
                if let Err(e) = load_into(&m, &item, &stream, pos, paused) {
                    m.set_freeze(false);
                    j.frozen = false;
                    if nothing_playing {
                        this.playback_failed(trf!("mpv : {e}", "mpv: {e}"), cx);
                    } else {
                        this.osd(trf!("mpv : {e}", "mpv: {e}"), cx);
                    }
                    return;
                }
                j.transcoded = stream.transcoded;
                j.transcoded_audio = stream.audio;
                j.burned = stream.burned;
                j.sub_urls = stream.subtitles.iter().cloned().collect();
                j.requested_subs = Default::default();
                j.post_load =
                    PostLoad { loaded_gen, done: false, audio: stream.audio.or(wanted.audio), sub: wanted.sub };
                j.report.play_session_id = stream.play_session_id.clone();
                j.report.play_method = stream.play_method().into();
                j.report.audio_stream_index = stream.audio;
                j.report.subtitle_stream_index = stream.burned;
                j.report.position_ticks = (pos * TICKS_PER_SEC) as i64;
                j.last_pos = pos;
                j.last_report = Instant::now();
                let (c, r) = (j.client.clone(), j.report.clone());
                if nothing_playing {
                    this.mark_loading();
                }
                this.send_start(&c, &r);
                this.reopened_in_group(restart_gen, pos);
                if let Some(done) = done {
                    this.osd(done, cx);
                }
            });
        })
        .detach();
    }

    // ------------------------------------------------------------ reporting

    /// Called regularly: subtitles of the opened file, preparation of a change,
    /// progress sent to the server (every 10 s, or right away on pause).
    pub(super) fn jellyfin_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
            if j.post_load.done {
                return; // just opened: `st`, read before, may still be about the previous file
            }
        }
        if self.picture_tick(window, cx) {
            return;
        }
        // new frame arrived: end of the frame freeze
        if let (Some(j), Some(m)) = (&mut self.jellyfin, &self.mpv)
            && j.frozen
            && j.post_load.done
            && (self.st.video_ready || self.st.audio_only())
        {
            m.set_freeze(false);
            j.frozen = false;
        }

        // entering / leaving a segment: shows or removes the "Passer" button
        // (even with the controls hidden, when the interface does not redraw)
        let segment = self.current_segment().map(|s| s.start_ticks);
        if let Some(j) = &mut self.jellyfin
            && j.position_known(&self.st)
            && j.shown_segment != segment
        {
            j.shown_segment = segment;
            cx.notify();
            // "Passer l'intro automatiquement" preference (intro and recap)
            if let Some(seg) = self.current_segment().cloned()
                && matches!(seg.kind.as_str(), "Intro" | "Recap")
                && crate::prefs::get().auto_skip_intro
                && self.drives_playback()
                && self.jellyfin.as_mut().is_some_and(|j| j.skipped.first_time(&seg))
            {
                self.seek_to(seg.end());
                self.osd(
                    if seg.kind == "Intro" {
                        tr("Intro passée", "Intro skipped")
                    } else {
                        tr("Résumé passé", "Recap skipped")
                    },
                    cx,
                );
            }
        }

        let (paused, muted, volume, pos, idle) =
            (self.st.paused, self.st.muted, self.st.volume, self.st.pos, self.st.idle);
        let Some(j) = &mut self.jellyfin else { return };
        if idle {
            return;
        }
        if pos > 0. && !j.position_frozen && j.position_known(&self.st) {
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
        // (stays to be sent until the end of the playback is known to the server)
        if let Some(record) = j.record(self.st.duration) {
            self.disk.run(move || drop(record.write()));
        }
        let (c, r) = (j.client.clone(), j.report.clone());
        self.save_pending(&c, &r);
        self.reports.progress(&c, &r);
    }

    /// The video of the original file does not come out although nothing is reported wrong:
    /// the server converts it, from where it started. Returns `true` if that was asked for.
    fn picture_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (Some(j), Some(m)) = (&mut self.jellyfin, self.mpv.clone()) else { return false };
        let direct = j.post_load.done && j.transcoded.is_none() && j.pending.is_none() && !j.fallback_tried;
        if !direct || self.st.video_ready {
            j.no_picture = None;
            return false;
        }
        let (since, from) = j.no_picture.unwrap_or((Instant::now(), j.last_pos));
        if !picture_missing(&m.state(), self.st.has_video, from) {
            j.no_picture = None;
            return false;
        }
        j.no_picture = Some((since, from));
        if since.elapsed() < PICTURE_TIMEOUT || self.preparing {
            return false;
        }
        j.no_picture = None;
        j.last_pos = from;
        if !self.fall_back_to_transcode(window, cx) {
            return false;
        }
        // (the sound may be playing alone)
        let _ = m.command(&["stop"]);
        true
    }

    // ------------------------------------------------------------ intro / credits

    /// Current skippable segment (intro, recap, credits).
    pub(super) fn current_segment(&self) -> Option<&MediaSegment> {
        let j = self.jellyfin.as_ref()?;
        let pos = self.st.pos;
        // (at 0 the position may not be known yet, when resuming further on)
        if self.st.idle || pos <= 0. || !j.position_known(&self.st) {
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
            "Intro" => tr("Passer l'intro", "Skip intro"),
            "Recap" => tr("Passer le résumé", "Skip recap"),
            _ if self.segment_ends_file(s) && self.jellyfin.as_ref().is_some_and(|j| j.next_episode.is_some()) => {
                tr("Épisode suivant", "Next episode")
            }
            _ if self.segment_ends_file(s) => tr("Passer le générique (terminer)", "Skip credits (finish)"),
            _ => tr("Passer le générique", "Skip credits"),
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
        let grouped = self.follows_group();
        if let Some(j) = &mut self.jellyfin {
            if finished && duration > 0. {
                j.last_pos = duration;
            }
            j.position_frozen = finished || !grouped;
            j.up_next.start();
        }
        // (the group plays on until the next one is launched for everyone)
        if !grouped && let Some(m) = &self.mpv {
            m.set_flag("pause", true);
        }
        let start = start_of(&next);
        self.play_jellyfin(next, None, start, window, cx);
    }

    /// Episode before this one in its season ("previous" media key), or the start of this one:
    /// if it is under way, or without anything before it.
    pub(super) fn play_previous_episode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(j) = &self.jellyfin else { return };
        let (Some(series), Some(season), true) =
            (j.item.series_id.clone(), j.item.season_id.clone(), self.st.pos <= PREVIOUS_RESTARTS_AFTER)
        else {
            return self.restart(cx);
        };
        let (c, id, seq) = (j.client.clone(), j.item.id.clone(), self.play_seq);
        cx.spawn_in(window, async move |this, cx| {
            let ask = async move { episode_before(c.episodes(&series, &season).ok()?, &id) };
            let previous = cx.background_executor().spawn(ask).await;
            let _ = this.update_in(cx, |this, window, cx| match previous {
                _ if this.play_seq != seq || this.jellyfin.is_none() => {} // something else meanwhile
                Some(episode) => this.play_next_episode(episode, false, window, cx),
                None => this.restart(cx),
            });
        })
        .detach();
    }

    /// Advances the "Épisode suivant" card (every `tick`): the next episode starts when
    /// its countdown runs out.
    pub(super) fn up_next_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let st = &self.st;
        let running = !st.paused
            && !st.buffering
            && self.error.is_none()
            && self.menu == Menu::Closed
            && self.scrubbing.is_none();
        let Some(j) = &mut self.jellyfin else { return };
        let dt = j.up_next_at.elapsed().as_secs_f64().min(1.);
        j.up_next_at = Instant::now();
        // until the file is open, the position is still the previous one's
        if st.idle || !j.post_load.done || st.duration <= 0. {
            return;
        }
        let trigger = (crate::prefs::get().autoplay_next && j.next_episode.is_some())
            .then(|| up_next::Trigger::new(st.duration, &j.segments))
            .flatten();
        let was_visible = j.up_next.visible();
        let start = j.up_next.tick(st.pos, trigger, dt, running);
        let visible = j.up_next.visible();
        // (also while paused: the thumbnail may just have arrived)
        if was_visible || visible {
            cx.notify();
        }
        if visible && !was_visible {
            self.prepare_next(cx);
        }
        // (in a group, one player asks for it for all)
        if start
            && let Some(next) = self.jellyfin.as_ref().and_then(|j| j.next_episode.clone())
            && self.drives_playback()
        {
            self.play_next_episode(next, true, window, cx);
        }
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
        if let Some(j) = &mut self.jellyfin {
            j.skipped.first_time(&seg);
        }
        self.seek_to(seg.end());
        let done = match seg.kind.as_str() {
            "Intro" => tr("Intro passée", "Intro skipped"),
            "Recap" => tr("Résumé passé", "Recap skipped"),
            _ => tr("Générique passé", "Credits skipped"),
        };
        self.osd(done, cx);
    }

    /// End of playback: final position sent to the server (it marks "watched" beyond
    /// 90 %), transcoding stopped, then the catalogue home is refreshed.
    pub(super) fn stop_jellyfin(&mut self, cx: &mut Context<Self>) {
        if let Some(m) = &self.mpv {
            m.set_freeze(false);
        }
        self.next_up = None;
        let Some(mut j) = self.jellyfin.take() else { return };
        if let Some(t) = j.trickplay.take() {
            self.images_to_drop.extend(t.take_all());
        }
        j.report.position_ticks = (j.last_pos * TICKS_PER_SEC) as i64;
        let told = self.write_record(&j, None);
        if let Some((offline, _)) = &j.local {
            let offline = offline.clone();
            self.disk.run(move || offline.set_playing(None));
        }
        self.save_pending(&j.client, &j.report);
        let (tx, answered) = futures::channel::oneshot::channel::<()>();
        self.reports.stopped(&j.client, &j.report, j.transcoded.is_some(), move |known| {
            // (written by now, or about to be: the page shown next needs it)
            let told = told.recv();
            if let Ok(told) = told
                && known
            {
                told.settle();
            }
            let _ = tx.send(());
        });
        let browser = self.browser.downgrade();
        cx.spawn(async move |_, cx| {
            let _ = answered.await;
            // watched mark, resume point: the page shown is up to date at once
            let _ = browser.update(cx, |b, cx| b.refresh(cx));
        })
        .detach();
    }

    /// Writes how far a downloaded title was watched, in the background. Received from there:
    /// what is to be settled once the server knows, or an error if there is nothing. `busy` is
    /// held until it is written.
    fn write_record(&self, j: &JellyfinPlayback, busy: Option<Sender<()>>) -> std::sync::mpsc::Receiver<Told> {
        let (tx, told) = channel();
        if let Some(record) = j.record(self.st.duration) {
            self.disk.run(move || {
                if let Some(t) = record.write() {
                    let _ = tx.send(t);
                }
                drop(busy);
            });
        }
        told
    }

    /// On app shutdown: the requests are sent at the same time, and `busy` is held until the
    /// server has answered. The final position is on disk first, in case there is no time.
    pub(super) fn stop_jellyfin_at_exit(&mut self, busy: &Sender<()>) {
        let Some(mut j) = self.jellyfin.take() else { return };
        j.report.position_ticks = (j.last_pos * TICKS_PER_SEC) as i64;
        let told = self.write_record(&j, Some(busy.clone()));
        self.save_pending(&j.client, &j.report);
        let reporting = busy.clone();
        self.reports.stopped(&j.client, &j.report, false, move |known| {
            if known && let Ok(told) = told.recv() {
                told.settle();
            }
            drop(reporting);
        });
        if j.transcoded.is_some() {
            let (client, session, busy) = (j.client.clone(), j.report.play_session_id.clone(), busy.clone());
            std::thread::spawn(move || {
                client.stop_transcoding(&session);
                drop(busy);
            });
        }
    }

    /// Label of the current quality (settings menu).
    pub(super) fn quality_label(&self) -> String {
        match &self.jellyfin {
            Some(j) => match j.transcoded {
                Some(q) => q.label(),
                None => {
                    let origin =
                        if j.local.is_some() { tr("Hors-ligne", "Offline") } else { tr("Originale", "Original") };
                    format!("{origin} · {}", j.source.resolution_label().unwrap_or_default())
                }
            },
            None => "—".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const Q: Quality = Quality { width: 1280, height: 720, bitrate: 4_000_000 };

    /// Audio 1, PGS subtitle 2, text subtitle 3.
    fn source() -> MediaSource {
        let stream = |kind: &str, index, codec: &str| MediaStream {
            kind: kind.into(),
            index,
            codec: Some(codec.into()),
            ..Default::default()
        };
        MediaSource {
            media_streams: vec![
                stream("Audio", 1, "aac"),
                stream("Subtitle", 2, "PGSSUB"),
                stream("Subtitle", 3, "subrip"),
            ],
            ..Default::default()
        }
    }

    fn playback(transcoded: Option<Quality>, burned: Option<i32>, sub: SubChoice) -> JellyfinPlayback {
        JellyfinPlayback {
            client: Client::new(Default::default()),
            item: Item::default(),
            source: source(),
            local: None,
            transcoded,
            transcoded_audio: transcoded.map(|_| 1),
            burned,
            sub_urls: HashMap::new(),
            requested_subs: Default::default(),
            post_load: PostLoad { loaded_gen: 0, done: true, audio: Some(1), sub },
            frozen: false,
            reload_seq: 0,
            pending: None,
            fallback_tried: false,
            stopped: false,
            report: PlaybackReport::default(),
            last_report: Instant::now(),
            last_pos: 0.,
            shown_segment: None,
            skipped: Skipped::default(),
            trickplay: None,
            segments: Vec::new(),
            next_episode: None,
            up_next: UpNext::default(),
            up_next_at: Instant::now(),
            _trickplay_task: None,
            sub_by_hand: false,
            position_frozen: false,
            no_picture: None,
        }
    }

    fn sub_track(id: i64, selected: bool) -> Track {
        Track { kind: TrackKind::Sub, id, label: String::new(), selected, external: None }
    }

    #[test]
    fn the_position_only_counts_once_the_stream_is_open() {
        let mut j = playback(None, None, SubChoice::Off);
        let status = |duration| Status { pos: 30., duration, ..Default::default() };
        assert!(j.position_known(&status(1200.)));
        assert!(!j.position_known(&status(0.)));
        j.post_load.done = false; // the position is still the previous file's
        assert!(!j.position_known(&status(1200.)));
    }

    #[test]
    fn a_missing_picture_is_not_a_slow_network() {
        let ps = PlayerState { loaded: true, seeking: true, cache_end: 640., ..Default::default() };
        assert!(picture_missing(&ps, true, 600.));
        assert!(picture_missing(&PlayerState { seeking: false, cache_end: 0., ..ps.clone() }, true, 600.));
        assert!(!picture_missing(&ps, false, 600.)); // sound only
        assert!(!picture_missing(&PlayerState { video_ready: true, ..ps.clone() }, true, 600.));
        assert!(!picture_missing(&PlayerState { loaded: false, ..ps.clone() }, true, 600.));
        assert!(!picture_missing(&PlayerState { cache_end: 0., ..ps.clone() }, true, 600.));
        assert!(!picture_missing(&PlayerState { paused_for_cache: true, ..ps }, true, 600.));
    }

    #[test]
    fn the_library_of_a_series_is_asked_once() {
        let episode = |id: &str, series: Option<&str>| Item {
            id: id.into(),
            series_id: series.map(Into::into),
            ..Default::default()
        };
        let mut cache = AnimeCache::default();
        assert_eq!(cache.get(&episode("e1", Some("s1"))), None);
        cache.learn(&episode("e1", Some("s1")), true);
        cache.learn(&episode("x1", Some("s2")), false);
        assert_eq!(cache.get(&episode("e2", Some("s1"))), Some(true));
        assert_eq!(cache.get(&episode("x2", Some("s2"))), Some(false));
        cache.learn(&episode("film", None), true);
        assert_eq!(cache.get(&episode("film", None)), None);
    }

    #[test]
    fn a_segment_is_skipped_by_itself_once() {
        let at = |start_ticks| MediaSegment { kind: "Intro".into(), start_ticks, end_ticks: start_ticks + 10 };
        let mut skipped = Skipped::default();
        assert!(skipped.first_time(&at(100)));
        assert!(!skipped.first_time(&at(100))); // gone back into it
        assert!(skipped.first_time(&at(900)));
    }

    #[test]
    fn subtitles_are_cycled_through_then_turned_off() {
        assert_eq!(next_sub(&[2, 3], None), Some(2));
        assert_eq!(next_sub(&[2, 3], Some(2)), Some(3));
        assert_eq!(next_sub(&[2, 3], Some(3)), None);
        assert_eq!(next_sub(&[2, 3], Some(9)), Some(2)); // no longer there
        assert_eq!(next_sub(&[], None), None);
    }

    #[test]
    fn the_subtitle_chosen_counts_before_it_is_loaded() {
        let j = playback(None, None, SubChoice::Track(3));
        assert_eq!(j.chosen_sub(&[]), Some(3));
        assert_eq!(playback(None, None, SubChoice::Off).chosen_sub(&[sub_track(1, true)]), None);
        assert_eq!(playback(None, None, SubChoice::Auto).chosen_sub(&[sub_track(1, true)]), Some(2));
    }

    #[test]
    fn the_previous_episode_is_the_one_before_in_the_season() {
        let season = || ["a", "b", "c"].map(|id| Item { id: id.into(), ..Default::default() }).to_vec();
        assert_eq!(episode_before(season(), "c").map(|e| e.id).as_deref(), Some("b"));
        assert!(episode_before(season(), "a").is_none());
        assert!(episode_before(season(), "x").is_none());
    }

    #[test]
    fn a_title_never_holds_a_nul() {
        assert_eq!(quoted("a\0b"), "%2%ab");
    }

    #[test]
    fn only_an_image_subtitle_of_a_transcoded_stream_is_burned_in() {
        let burn = |quality, sub| Wanted { quality, audio: None, sub }.burn(&source());
        assert_eq!(burn(Some(Q), SubChoice::Track(2)), Some(2));
        assert_eq!(burn(Some(Q), SubChoice::Track(3)), None); // text: separate file
        assert_eq!(burn(Some(Q), SubChoice::Off), None);
        assert_eq!(burn(Some(Q), SubChoice::Track(1)), None); // not a subtitle
        assert_eq!(burn(None, SubChoice::Track(2)), None); // original: drawn by mpv
    }

    #[test]
    fn burned_subtitle_is_the_current_one_and_survives_a_quality_change() {
        let j = playback(Some(Q), Some(2), SubChoice::Track(2));
        assert_eq!(j.current_sub(&[]), Some(2));
        let now = j.wanted(&[]);
        assert_eq!(now, Wanted { quality: Some(Q), audio: Some(1), sub: SubChoice::Track(2) });
        // back to the original: same subtitle, but no longer burned in
        assert_eq!(Wanted { quality: None, ..now }.burn(&j.source), None);
    }

    #[test]
    fn image_subtitle_of_the_original_is_burned_in_when_transcoding() {
        let j = playback(None, None, SubChoice::Off);
        let now = j.wanted(&[sub_track(1, true), sub_track(2, false)]);
        assert_eq!(now.sub, SubChoice::Track(2));
        assert_eq!(Wanted { quality: Some(Q), ..now }.burn(&j.source), Some(2));
    }

    #[test]
    fn a_change_starts_from_the_reload_being_prepared() {
        let mut j = playback(Some(Q), None, SubChoice::Off);
        let pending = Wanted { quality: Some(Q), audio: Some(1), sub: SubChoice::Track(2) };
        j.pending = Some(pending);
        assert_eq!(j.wanted(&[]), pending);
    }

    #[test]
    fn fallback_is_tried_once_and_only_from_the_original() {
        // never opened: the tracks picked at the start are kept
        let mut j = playback(None, None, SubChoice::Track(2));
        j.post_load.done = false;
        let w = j.take_fallback(&[]).unwrap();
        assert_eq!(w, Wanted { quality: Some(FALLBACK_QUALITY), audio: Some(1), sub: SubChoice::Track(2) });
        assert_eq!(j.take_fallback(&[]), None);

        assert_eq!(playback(Some(Q), None, SubChoice::Off).take_fallback(&[]), None);
    }
}
