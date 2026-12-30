//! Playback of a Jellyfin item: direct stream (original file) or transcoded by the
//! server at the chosen quality, audio and subtitle tracks (Jellyfin's names and languages),
//! resume, and playback reporting sent to the server (start, progress, stop).
//!
//! Quality change (or audio track change on a transcoded stream): Jellyfin's standard HLS
//! stream is reopened **right away, at the current position**. The server only converts from
//! there (see `jellyfin::hls`): the remaining delay is the time it needs to start; the last
//! frame stays on screen meanwhile.

mod handoff;
mod playback;
mod reporting;
mod streams;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Sender, channel};

use super::trickplay::Trickplay;
use super::up_next::{self, UpNext};
use super::*;
use crate::i18n::tr;
use crate::jellyfin::hls::Relay;
use crate::jellyfin::tracks::{self, Asked, Carry};
use crate::jellyfin::{
    Client, FALLBACK_QUALITY, Item, MediaSegment, MediaSource, MediaStream, NO_SUBTITLE, PlaybackReport, Quality,
    TICKS_PER_SEC,
};
use crate::mpv::{PlayerState, Track};
use crate::offline::{Download, Offline, subtitle_format};

/// Interval at which progress is sent to the server.
const REPORT_EVERY: Duration = Duration::from_secs(10);
/// 2 s HLS segments (3 s by default): the server delivers the first one sooner.
const SEGMENT_LENGTH: &str = "&SegmentLength=2";

/// Up to this position (seconds), playback starts from the beginning.
const START_FROM: f64 = 1.;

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
    asked: Asked,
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
        let pick = key.asked.over(pick, &source);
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
    /// Serves `url`, for a transcoded stream opened further than its beginning.
    relay: Option<Relay>,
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
    /// Serves the stream to mpv: kept as long as it plays.
    _relay: Option<Relay>,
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
        // (without it, the stream opens all the same, later)
        // FFmpeg would go through this proxy to reach the relay, on this very computer
        let proxied = std::env::var_os("http_proxy").is_some_and(|p| !p.is_empty());
        let relay = (start > START_FROM && !proxied)
            .then(|| Relay::new(client, &url, &session, start, source.container.as_deref()).ok())
            .flatten();
        let url = relay.as_ref().map_or(url, Relay::url);
        let audio = audio.or_else(|| streams(source, "Audio").first().map(|s| s.index));
        return Ok(Stream {
            url,
            relay,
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
            relay: None,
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
        relay: None,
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
    if start > START_FROM {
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
    /// A reload is under way: the last frame is on screen.
    pub(in crate::player) fn reloading(&self) -> bool {
        self.frozen
    }

    /// The reloaded stream has its picture (`shown`): the freeze ends. Not while it is still
    /// being prepared: `post_load` and the picture are then those of the previous stream.
    fn new_picture(&self, shown: bool) -> bool {
        self.frozen && self.pending.is_none() && self.post_load.done && shown
    }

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

    /// The tracks being played (or about to be), for another device or another try.
    pub(super) fn tracks_now(&self, tracks: &[Track]) -> Asked {
        Asked { audio: self.wanted(tracks).audio, subtitle: Some(self.chosen_sub(tracks).unwrap_or(NO_SUBTITLE)) }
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
            _relay: None,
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
    fn the_frame_stays_until_the_new_stream_has_its_picture() {
        let mut j = playback(None, None, SubChoice::Off);
        j.frozen = true;
        j.pending = Some(j.wanted(&[])); // the server is preparing: the old stream still plays
        assert!(!j.new_picture(true));
        j.pending = None;
        j.post_load.done = false; // `loadfile` sent
        assert!(!j.new_picture(true));
        j.post_load.done = true;
        assert!(!j.new_picture(false));
        assert!(j.new_picture(true));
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
    fn the_tracks_handed_off_are_those_chosen() {
        let now = |j: JellyfinPlayback, tracks: &[Track]| {
            let t = j.tracks_now(tracks);
            (t.audio, t.subtitle)
        };
        assert_eq!(now(playback(None, None, SubChoice::Off), &[]), (Some(1), Some(NO_SUBTITLE)));
        // still loading
        assert_eq!(now(playback(None, None, SubChoice::Track(3)), &[]), (Some(1), Some(3)));
        assert_eq!(now(playback(Some(Q), Some(2), SubChoice::Track(2)), &[]), (Some(1), Some(2)));
        // left to mpv
        assert_eq!(now(playback(None, None, SubChoice::Auto), &[sub_track(1, true)]), (Some(1), Some(2)));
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
