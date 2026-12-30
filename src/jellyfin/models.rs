//! Objects returned by the Jellyfin API (only the fields in use).
//! Jellyfin writes its fields in PascalCase; missing ones take their default value.

use crate::i18n::{Text, decimal};
use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// Jellyfin durations: in "ticks" of 100 ns.
pub const TICKS_PER_SEC: f64 = 10_000_000.;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct User {
    pub id: String,
    pub name: String,
    /// Version of the avatar; absent when the user has none.
    pub primary_image_tag: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct AuthResult {
    pub user: User,
    pub access_token: String,
    pub server_id: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct QuickConnect {
    pub authenticated: bool,
    pub secret: String,
    pub code: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct PublicInfo {
    pub server_name: String,
    pub version: String,
    pub id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct UserData {
    pub playback_position_ticks: i64,
    pub played_percentage: Option<f64>,
    pub played: bool,
    pub unplayed_item_count: Option<u32>,
    pub is_favorite: bool,
    /// Start of the last playback (ISO 8601, UTC).
    pub last_played_date: Option<String>,
}

impl UserData {
    /// Back to the beginning, watched or not.
    pub fn rewind(&mut self, played: bool) {
        self.playback_position_ticks = 0;
        self.played_percentage = None;
        self.played = played;
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct MediaStream {
    #[serde(rename = "Type")]
    pub kind: String,
    pub index: i32,
    pub codec: Option<String>,
    pub language: Option<String>,
    /// Title set in the file ("VFF", "FR Forced [ASS]"…).
    pub title: Option<String>,
    pub display_title: Option<String>,
    pub is_external: bool,
    /// "External": separate file at `delivery_url`; "Encode": burned in by the server.
    pub delivery_method: Option<String>,
    pub delivery_url: Option<String>,
    pub bit_rate: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// "Main 10", "High"…
    pub profile: Option<String>,
    /// "SDR", "HDR10", "DOVI"…
    pub video_range_type: Option<String>,
    pub real_frame_rate: Option<f32>,
    pub channel_layout: Option<String>,
    pub is_forced: bool,
    pub is_default: bool,
    pub is_hearing_impaired: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct MediaSource {
    pub id: String,
    /// Name of the version ("4K", "Director's Cut"…, or the file name).
    pub name: Option<String>,
    pub container: Option<String>,
    pub size: Option<u64>,
    pub bitrate: Option<u64>,
    /// Path of the file on the server.
    pub path: Option<String>,
    pub media_streams: Vec<MediaStream>,
    /// HLS stream transcoded by the server (response of `PlaybackInfo`).
    pub transcoding_url: Option<String>,
}

impl MediaSource {
    pub fn video(&self) -> Option<&MediaStream> {
        self.media_streams.iter().find(|s| s.kind == "Video")
    }
    /// "1080p", "4K"… from the video track.
    pub fn resolution_label(&self) -> Option<String> {
        let v = self.video()?;
        Some(resolution_label(v.width.unwrap_or(0), v.height.unwrap_or(0)))
    }

    /// "4K HEVC · 55,3 Go": what is known among resolution, codec and size.
    fn summary(&self) -> String {
        let known = self.video().is_some_and(|v| v.width.or(v.height).is_some_and(|n| n > 0));
        let resolution = self.resolution_label().filter(|_| known);
        let codec = self.video().and_then(|v| v.codec.as_ref()).map(|c| c.to_uppercase());
        let video = [resolution, codec].into_iter().flatten().collect::<Vec<_>>().join(" ");
        let size = self.size.filter(|s| *s > 0).map(|s| decimal(trf!("{:.1} Go", "{:.1} GB", s as f64 / 1e9)));
        [Some(video), size].into_iter().flatten().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · ")
    }
}

/// Label of each version of an item: its name, otherwise what is known of the file. Versions
/// that would read the same are told apart by their file, then by a number.
pub fn version_labels(sources: &[MediaSource]) -> Vec<String> {
    let repeated = |labels: &[String], l: &String| labels.iter().filter(|o| *o == l).count() > 1;
    let name = |s: &MediaSource| s.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).map(str::to_string);
    let short: Vec<String> = sources
        .iter()
        .map(|s| name(s).or(Some(s.summary()).filter(|t| !t.is_empty())).unwrap_or_else(|| "Version".into()))
        .collect();
    let detailed: Vec<String> = sources
        .iter()
        .zip(&short)
        .map(|(s, label)| {
            let summary = s.summary();
            if repeated(&short, label) && !summary.is_empty() && summary != *label {
                format!("{label} · {summary}")
            } else {
                label.clone()
            }
        })
        .collect();
    detailed
        .iter()
        .enumerate()
        .map(|(i, l)| if repeated(&detailed, l) { format!("{l} ({})", i + 1) } else { l.clone() })
        .collect()
}

/// Common name of a resolution (from the width: wide films have a reduced height).
pub fn resolution_label(width: u32, height: u32) -> String {
    match (width, height) {
        (w, _) if w >= 3800 => "4K".into(),
        (w, _) if w >= 2500 => "1440p".into(),
        (w, _) if w >= 1900 => "1080p".into(),
        (w, _) if w >= 1200 => "720p".into(),
        (w, _) if w >= 800 => "576p".into(),
        (_, h) => format!("{h}p"),
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct PlaybackInfo {
    pub media_sources: Vec<MediaSource>,
    pub play_session_id: Option<String>,
}

/// Playback quality transcoded by the server (as in the Jellyfin web app).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quality {
    pub width: u32,
    pub height: u32,
    /// Maximum total bitrate, in bits/s.
    pub bitrate: u64,
}

impl Quality {
    pub fn label(&self) -> String {
        format!("{} · {}", resolution_label(self.width, self.height), fmt_bitrate(self.bitrate))
    }
}

pub fn fmt_bitrate(bps: u64) -> String {
    if bps >= 1_000_000 { format!("{:.0} Mb/s", bps as f64 / 1e6) } else { format!("{} kb/s", bps / 1000) }
}

/// Qualities offered (from the best to the lightest).
pub const QUALITIES: &[Quality] = &[
    Quality { width: 3840, height: 2160, bitrate: 60_000_000 },
    Quality { width: 3840, height: 2160, bitrate: 40_000_000 },
    Quality { width: 1920, height: 1080, bitrate: 20_000_000 },
    Quality { width: 1920, height: 1080, bitrate: 10_000_000 },
    Quality { width: 1920, height: 1080, bitrate: 8_000_000 },
    Quality { width: 1280, height: 720, bitrate: 6_000_000 },
    Quality { width: 1280, height: 720, bitrate: 4_000_000 },
    Quality { width: 854, height: 480, bitrate: 2_000_000 },
    Quality { width: 640, height: 360, bitrate: 1_000_000 },
    Quality { width: 640, height: 360, bitrate: 420_000 },
];

/// Quality asked of the server when mpv cannot play the original file.
pub const FALLBACK_QUALITY: Quality = Quality { width: 1920, height: 1080, bitrate: 20_000_000 };

/// Someone who took part in a film or a series.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Person {
    pub id: String,
    pub name: String,
    /// Character played.
    pub role: Option<String>,
    /// "Actor", "GuestStar", "Director", "Writer", "Producer"…
    #[serde(rename = "Type")]
    pub kind: String,
    pub primary_image_tag: Option<String>,
    /// Blurred previews, as for an item.
    pub image_blur_hashes: Option<HashMap<String, HashMap<String, String>>>,
}

impl Person {
    /// The person as a catalogue item (their page, their portrait as its poster).
    pub fn as_item(&self) -> Item {
        Item {
            id: self.id.clone(),
            name: self.name.clone(),
            kind: "Person".into(),
            image_tags: self.primary_image_tag.iter().map(|t| ("Primary".to_string(), t.clone())).collect(),
            image_blur_hashes: self.image_blur_hashes.clone().unwrap_or_default(),
            ..Default::default()
        }
    }

    /// The person behind a catalogue item of type "Person" (search results).
    pub fn from_item(item: Item) -> Self {
        Self {
            primary_image_tag: item.image_tags.get("Primary").cloned(),
            image_blur_hashes: Some(item.image_blur_hashes),
            id: item.id,
            name: item.name,
            kind: item.kind,
            role: None,
        }
    }
}

/// A trailer on the web (YouTube, nearly always).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Trailer {
    pub url: String,
    pub name: Option<String>,
}

/// A chapter of the video (written in the file, or generated by the server).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Chapter {
    pub start_position_ticks: i64,
    pub name: Option<String>,
}

impl Chapter {
    pub fn start_secs(&self) -> f64 {
        self.start_position_ticks as f64 / TICKS_PER_SEC
    }
}

/// A seek to a chapter can land on the frame just before it: that is still this chapter.
const CHAPTER_TOLERANCE: f64 = 0.5;
/// Past this time in a chapter, "previous" goes back to its start rather than to the one before.
const CHAPTER_RESTART_AFTER: f64 = 3.;

/// Index of the chapter playing at `pos` seconds (`chapters` in file order), `None` before the first one.
pub fn current_chapter(chapters: &[Chapter], pos: f64) -> Option<usize> {
    chapters.iter().rposition(|c| c.start_secs() <= pos + CHAPTER_TOLERANCE)
}

/// Index of the chapter following `pos`, `None` in the last one.
pub fn next_chapter(chapters: &[Chapter], pos: f64) -> Option<usize> {
    chapters.iter().position(|c| c.start_secs() > pos + CHAPTER_TOLERANCE)
}

/// Index of the chapter to go back to from `pos`: the start of the current one, or the one
/// before when it has only just begun.
pub fn previous_chapter(chapters: &[Chapter], pos: f64) -> Option<usize> {
    let current = current_chapter(chapters, pos)?;
    let restart = pos - chapters[current].start_secs() > CHAPTER_RESTART_AFTER;
    Some(if restart { current } else { current.saturating_sub(1) })
}

/// Name of the chapter `index`, "Chapitre 3" if it has none.
pub fn chapter_label(chapters: &[Chapter], index: usize) -> String {
    let name = chapters.get(index).and_then(|c| c.name.as_deref()).map(str::trim).filter(|n| !n.is_empty());
    name.map_or_else(|| trf!("Chapitre {}", "Chapter {}", index + 1), str::to_string)
}

/// A catalogue item: library, film, series, season, episode, folder…
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Item {
    pub id: String,
    pub name: String,
    /// "Movie", "Series", "Season", "Episode", "CollectionFolder", "BoxSet"…
    #[serde(rename = "Type")]
    pub kind: String,
    /// For a library: "movies", "tvshows", "music"…
    pub collection_type: Option<String>,
    pub overview: Option<String>,
    pub production_year: Option<i32>,
    pub premiere_date: Option<String>,
    pub run_time_ticks: Option<i64>,
    pub community_rating: Option<f32>,
    pub official_rating: Option<String>,
    pub genres: Vec<String>,
    pub index_number: Option<i32>,
    pub parent_index_number: Option<i32>,
    pub series_id: Option<String>,
    pub series_name: Option<String>,
    pub season_id: Option<String>,
    pub child_count: Option<u32>,
    /// Total number of items (episodes of a series).
    pub recursive_item_count: Option<u32>,
    pub is_folder: bool,
    /// May this user download the title? Only in the full record (`Client::item`): the server
    /// takes its download permission into account.
    pub can_download: bool,
    /// Image type → tag (version of the image, for the cache).
    pub image_tags: HashMap<String, String>,
    /// Blurred previews: image type → tag → BlurHash (see `blurhash`).
    pub image_blur_hashes: HashMap<String, HashMap<String, String>>,
    pub backdrop_image_tags: Vec<String>,
    pub parent_backdrop_item_id: Option<String>,
    pub parent_backdrop_image_tags: Vec<String>,
    pub series_primary_image_tag: Option<String>,
    /// Logo (stylised title) inherited from the series, for an episode or a season.
    pub parent_logo_item_id: Option<String>,
    pub parent_logo_image_tag: Option<String>,
    pub parent_thumb_item_id: Option<String>,
    pub primary_image_aspect_ratio: Option<f64>,
    pub user_data: Option<UserData>,
    pub media_sources: Vec<MediaSource>,
    /// Progress bar previews: file id → width → sheets.
    pub trickplay: Option<HashMap<String, HashMap<String, TrickplayInfo>>>,
    pub people: Vec<Person>,
    pub remote_trailers: Vec<Trailer>,
    /// Chapters, in file order.
    pub chapters: Vec<Chapter>,
}

impl Item {
    /// Version (file) `id` of the item; the first one without `id`, or if it is gone.
    pub fn source(&self, id: Option<&str>) -> Option<&MediaSource> {
        id.and_then(|id| self.media_sources.iter().find(|s| s.id == id)).or_else(|| self.media_sources.first())
    }

    /// Who the page of the item shows: the actors, then the directors, each only once.
    pub fn cast(&self) -> Vec<&Person> {
        let actors = self.people.iter().filter(|p| matches!(p.kind.as_str(), "Actor" | "GuestStar")).take(20);
        let mut seen = std::collections::HashSet::new();
        actors
            .chain(self.people.iter().filter(|p| p.kind == "Director"))
            .filter(|p| seen.insert(p.id.as_str()))
            .collect()
    }

    /// Trailer to open: one dubbed in French if there is and `french`, otherwise the first one.
    pub fn trailer_url(&self, french: bool) -> Option<&str> {
        let links =
            || self.remote_trailers.iter().filter(|t| t.url.starts_with("https://") || t.url.starts_with("http://"));
        let dubbed = |t: &&Trailer| {
            let name = t.name.as_deref().unwrap_or_default().to_uppercase();
            name.split(|c: char| !c.is_ascii_alphabetic()).any(|w| w == "VF" || w == "VFF")
        };
        links().find(|t| french && dubbed(t)).or_else(|| links().next()).map(|t| t.url.as_str())
    }
}

/// Preview sheets ("trickplay"): JPEGs of `tile_width` × `tile_height`
/// thumbnails of `width` × `height` pixels, one every `interval` ms.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct TrickplayInfo {
    pub width: u32,
    pub height: u32,
    pub tile_width: u32,
    pub tile_height: u32,
    pub thumbnail_count: u32,
    /// Interval between two thumbnails, in milliseconds.
    pub interval: u32,
}

impl TrickplayInfo {
    /// Largest side of a JPEG: no sheet can be bigger.
    const MAX_SHEET_SIDE: u32 = 65_535;

    /// Thumbnails per sheet; `None` if the sizes given by the server make no sense (zero, or a
    /// sheet larger than any JPEG).
    pub fn per_sheet(&self) -> Option<u32> {
        let side_ok = |size: u32, count: u32| {
            size.checked_mul(count).is_some_and(|side| (1..=Self::MAX_SHEET_SIDE).contains(&side))
        };
        if !side_ok(self.width, self.tile_width) || !side_ok(self.height, self.tile_height) {
            return None;
        }
        self.tile_width.checked_mul(self.tile_height)
    }
}

/// Section detected in the video ("Intro Skipper" plugin or server-side chapters).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct MediaSegment {
    /// "Intro", "Outro", "Recap", "Preview", "Commercial", "Unknown".
    #[serde(rename = "Type")]
    pub kind: String,
    pub start_ticks: i64,
    pub end_ticks: i64,
}

impl MediaSegment {
    pub fn start(&self) -> f64 {
        self.start_ticks as f64 / TICKS_PER_SEC
    }
    pub fn end(&self) -> f64 {
        self.end_ticks as f64 / TICKS_PER_SEC
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct MediaSegments {
    pub items: Vec<MediaSegment>,
}

impl Item {
    /// Previews of the file `source_id`, in the smallest width of at least 240 px.
    pub fn trickplay_for(&self, source_id: &str) -> Option<TrickplayInfo> {
        let by_width = self.trickplay.as_ref()?.get(source_id)?;
        let usable = |t: &TrickplayInfo| t.thumbnail_count > 0 && t.per_sheet().is_some();
        let mut v: Vec<TrickplayInfo> = by_width.values().copied().filter(usable).collect();
        v.sort_by_key(|t| t.width);
        v.iter().find(|t| t.width >= 240).or(v.last()).copied()
    }

    pub fn is_playable(&self) -> bool {
        matches!(self.kind.as_str(), "Movie" | "Episode" | "Video" | "MusicVideo")
    }
    /// Duration in seconds.
    pub fn runtime_secs(&self) -> Option<f64> {
        self.run_time_ticks.map(|t| t as f64 / TICKS_PER_SEC)
    }
    /// Is one of the versions in HDR (HDR10, HLG, Dolby Vision…)? Needs the `MediaSources` field.
    pub fn is_hdr(&self) -> bool {
        self.media_sources
            .iter()
            .flat_map(|s| &s.media_streams)
            .filter(|s| s.kind == "Video")
            .any(|s| s.video_range_type.as_deref().is_some_and(|r| !["", "SDR", "Unknown"].contains(&r)))
    }
    /// Resume position in seconds (0 if nothing to resume).
    pub fn resume_secs(&self) -> f64 {
        self.user_data.as_ref().map_or(0., |u| u.playback_position_ticks as f64 / TICKS_PER_SEC)
    }
    pub fn played(&self) -> bool {
        self.user_data.as_ref().is_some_and(|u| u.played)
    }
    pub fn favorite(&self) -> bool {
        self.user_data.as_ref().is_some_and(|u| u.is_favorite)
    }
    /// Progress 0..1 if playback has started.
    pub fn progress(&self) -> Option<f32> {
        let pct = self.user_data.as_ref()?.played_percentage?;
        (pct > 0.).then_some((pct / 100.) as f32)
    }
    /// "S01E03" for an episode.
    pub fn episode_code(&self) -> Option<String> {
        Some(format!("S{:02}E{:02}", self.parent_index_number?, self.index_number?))
    }
}

/// Filter values of a library (genres, years…).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct QueryFilters {
    pub genres: Vec<String>,
    pub tags: Vec<String>,
    pub years: Vec<i32>,
}

/// First decade offered on its own: the films before it share one choice, [`BEFORE_DECADES`].
const FIRST_DECADE: i32 = 1980;
/// The "decade" of everything older than [`FIRST_DECADE`].
pub const BEFORE_DECADES: i32 = 0;
/// No film is older than that (years are sent one by one to the server).
const FIRST_FILM: i32 = 1870;

/// Decade of `year`, by its first year.
fn decade_of(year: i32) -> i32 {
    if year < FIRST_DECADE { BEFORE_DECADES } else { year / 10 * 10 }
}

/// All the years of a decade.
fn decade_years(decade: i32) -> std::ops::RangeInclusive<i32> {
    if decade == BEFORE_DECADES { FIRST_FILM..=FIRST_DECADE - 1 } else { decade..=decade + 9 }
}

/// "Années 2010", "Avant 1980".
pub fn decade_label(decade: i32) -> String {
    if decade == BEFORE_DECADES {
        trf!("Avant {FIRST_DECADE}", "Before {FIRST_DECADE}")
    } else {
        trf!("Années {decade}", "{decade}s")
    }
}

impl QueryFilters {
    /// Decades with at least one title, the latest first.
    pub fn decades(&self) -> Vec<i32> {
        let decades: std::collections::BTreeSet<i32> = self.years.iter().map(|y| decade_of(*y)).collect();
        decades.into_iter().rev().collect()
    }

    /// Years of `decade` with at least one title, the latest first.
    pub fn years_of(&self, decade: i32) -> Vec<i32> {
        let years: std::collections::BTreeSet<i32> =
            self.years.iter().copied().filter(|y| decade_of(*y) == decade).collect();
        years.into_iter().rev().collect()
    }
}

/// Genres TMDB does not offer for series (it has no "Romance", for instance), rebuilt
/// from their tags: shown name (the French one identifies it in the queries), then the tags
/// that put a series in it.
pub const TAG_GENRES: &[(Text, &[&str])] = &[
    (Text::same("Romance"), &["romance", "romcom", "high school romance", "adult romance"]),
    (Text::new("Tranche de vie", "Slice of life"), &["slice of life"]),
    (Text::new("École", "School"), &["school", "school life", "high school", "japanese high school", "middle school"]),
    (Text::same("Fantasy"), &["fantasy", "magic", "fantasy world", "witch", "elves"]),
    (Text::same("Isekai"), &["isekai", "parallel world", "another world", "reincarnation"]),
    (Text::new("Surnaturel", "Supernatural"), &["supernatural"]),
    (Text::new("Super-héros", "Superheroes"), &["superhero", "super power"]),
    (Text::new("Policier", "Crime"), &["crime investigation", "police procedural", "fbi"]),
    (Text::new("Médical", "Medical"), &["medical", "medical drama", "hospital"]),
    (Text::new("Historique", "Historical"), &["historical", "historical drama"]),
    (Text::new("Post-apocalyptique", "Post-apocalyptic"), &["post-apocalyptic future", "dystopia"]),
    (Text::new("Musique", "Music"), &["music"]),
];

/// Tags behind a genre rebuilt from tags, if `genre` is one.
pub fn tag_genre(genre: &str) -> Option<&'static [&'static str]> {
    TAG_GENRES.iter().find(|(name, _)| name.fr == genre).map(|(_, tags)| *tags)
}

/// Shown name of a genre: the server's own ones are left as they are.
pub fn genre_label(genre: &str) -> &str {
    TAG_GENRES.iter().find(|(name, _)| name.fr == genre).map_or(genre, |(name, _)| name.get())
}

/// Sort order of a library.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    #[default]
    Name,
    DateAdded,
    Year,
    Rating,
    Runtime,
    /// A new order at each request: see [`LibraryQuery::page_size`].
    Random,
}

/// Titles asked for at once when they cannot come page by page: in practice, the whole library.
const WHOLE_LIBRARY: u32 = 10_000;

/// Library query: sort, direction, filters.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LibraryQuery {
    pub sort: Sort,
    /// Opposite of the natural direction (name: A→Z; the others: most recent, best rated
    /// or longest first).
    pub reversed: bool,
    pub unplayed_only: bool,
    pub favorites_only: bool,
    pub only_4k: bool,
    /// Sorted out here, not by the server: see `Client::hdr_titles`.
    pub only_hdr: bool,
    /// Lowest community rating, out of 10.
    pub min_rating: Option<u32>,
    /// First year of a decade, or [`BEFORE_DECADES`].
    pub decade: Option<i32>,
    /// A single year of the decade.
    pub year: Option<i32>,
    /// Titles of any of these genres (empty: all).
    pub genres: Vec<String>,
}

impl LibraryQuery {
    /// Do the titles come all at once, rather than page by page? In random order, the server
    /// shuffles again at each request: pages would repeat some titles and miss others. The
    /// HDR titles are only known once the whole library has been looked through.
    pub fn in_one_go(&self) -> bool {
        self.sort == Sort::Random || self.only_hdr
    }

    /// Number of titles to ask for at once, `page` in general.
    pub fn page_size(&self, page: u32) -> u32 {
        if self.in_one_go() { WHOLE_LIBRARY } else { page }
    }

    /// Number of filters in use (each genre counts, a year goes with its decade).
    pub fn active_filter_count(&self) -> usize {
        let on = [
            self.unplayed_only,
            self.favorites_only,
            self.only_4k,
            self.only_hdr,
            self.min_rating.is_some(),
            self.decade.is_some() || self.year.is_some(),
        ];
        on.into_iter().filter(|on| *on).count() + self.genres.len()
    }

    /// Removes every filter; the sort stays.
    pub fn clear_filters(&mut self) {
        *self = Self { sort: self.sort, reversed: self.reversed, ..Default::default() };
    }

    /// Chooses a decade, any year of it (`None`: all of them).
    pub fn set_decade(&mut self, decade: Option<i32>) {
        self.decade = decade;
        self.year = None;
    }

    /// Production years wanted (empty: all).
    pub fn years(&self) -> Vec<i32> {
        match (self.year, self.decade) {
            (Some(year), _) => vec![year],
            (None, Some(decade)) => decade_years(decade).collect(),
            (None, None) => Vec::new(),
        }
    }

    /// Adds `genre` to the filter, or removes it.
    pub fn toggle_genre(&mut self, genre: &str) {
        match self.genres.iter().position(|g| g == genre) {
            Some(i) => drop(self.genres.remove(i)),
            None => self.genres.push(genre.to_string()),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct ItemsResult {
    pub items: Vec<Item>,
    pub total_record_count: u32,
}

/// Sent to Jellyfin during playback (start, progress, stop).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct PlaybackReport {
    pub item_id: String,
    pub media_source_id: String,
    pub play_session_id: String,
    pub position_ticks: i64,
    pub is_paused: bool,
    pub is_muted: bool,
    pub volume_level: i32,
    pub can_seek: bool,
    pub play_method: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_stream_index: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle_stream_index: Option<i32>,
}

// ------------------------------------------------------------ SyncPlay

/// A group of clients watching together (`/SyncPlay/List`, `GroupJoined`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct SyncPlayGroup {
    pub group_id: String,
    pub group_name: String,
    /// Names of the users in the group.
    pub participants: Vec<String>,
    /// "Idle", "Waiting" (somebody is loading), "Paused", "Playing".
    pub state: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum SyncPlayAction {
    Unpause,
    Pause,
    Stop,
    Seek,
}

/// What the server asks every player of the group to do, at the same moment.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct SyncPlayCommand {
    pub group_id: String,
    /// Entry of the group's queue the command is about.
    #[serde(default)]
    pub playlist_item_id: String,
    /// Moment to do it (UTC, clock of the server).
    pub when: String,
    /// Position of the group at that moment.
    pub position_ticks: Option<i64>,
    pub command: SyncPlayAction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum SyncPlayUpdateType {
    UserJoined,
    UserLeft,
    GroupJoined,
    GroupLeft,
    StateUpdate,
    PlayQueue,
    NotInGroup,
    GroupDoesNotExist,
    LibraryAccessDenied,
    #[serde(other)]
    Unknown,
}

/// News of the group. What `data` holds depends on `update_type`: a user name, a
/// `SyncPlayGroup`, a `SyncPlayQueue`…
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct SyncPlayGroupUpdate {
    #[serde(default)]
    pub group_id: String,
    #[serde(rename = "Type")]
    pub update_type: SyncPlayUpdateType,
    #[serde(default)]
    pub data: serde_json::Value,
}

/// The queue of the group (`PlayQueue` update).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct SyncPlayQueue {
    pub reason: String,
    pub playlist: Vec<SyncPlayQueueItem>,
    /// -1 without a current item.
    pub playing_item_index: i32,
    pub start_position_ticks: i64,
}

impl SyncPlayQueue {
    pub fn current(&self) -> Option<&SyncPlayQueueItem> {
        self.playlist.get(usize::try_from(self.playing_item_index).ok()?)
    }

    /// The group is (re)starting its current item, and waits for everyone to be ready;
    /// the other updates only rearrange what comes next.
    pub fn restarts(&self) -> bool {
        matches!(self.reason.as_str(), "NewPlaylist" | "SetCurrentItem" | "NextItem" | "PreviousItem")
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct SyncPlayQueueItem {
    pub item_id: String,
    pub playlist_item_id: String,
}

/// Answer of `/GetUtcTime`: when the request arrived, when the answer left.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct UtcTime {
    pub request_reception_time: String,
    pub response_transmission_time: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(id: &str, kind: &str) -> Person {
        Person { id: id.into(), kind: kind.into(), ..Default::default() }
    }

    #[test]
    fn previews_with_impossible_sizes_are_ignored() {
        let good =
            TrickplayInfo { width: 320, height: 180, tile_width: 10, tile_height: 10, thumbnail_count: 5, interval: 1 };
        assert_eq!(good.per_sheet(), Some(100));
        let bad = [
            TrickplayInfo { width: 0, ..good },
            TrickplayInfo { height: 0, ..good },
            TrickplayInfo { tile_width: 0, ..good },
            TrickplayInfo { tile_height: 0, ..good },
            TrickplayInfo { width: u32::MAX, ..good },
            TrickplayInfo { height: u32::MAX, ..good },
            TrickplayInfo { tile_width: u32::MAX, ..good },
            TrickplayInfo { tile_height: u32::MAX, ..good },
            TrickplayInfo { tile_width: 1 << 16, tile_height: 1 << 16, ..good },
        ];
        let item = |infos: &[TrickplayInfo]| {
            let by_width = infos.iter().enumerate().map(|(i, t)| (i.to_string(), *t)).collect();
            Item { trickplay: Some(HashMap::from([("s".to_string(), by_width)])), ..Default::default() }
        };
        for info in bad {
            assert_eq!(info.per_sheet(), None, "{info:?}");
            assert!(item(&[info]).trickplay_for("s").is_none(), "{info:?}");
            // the other sizes of the file remain usable
            assert_eq!(item(&[info, good]).trickplay_for("s").map(|t| t.tile_width), Some(10), "{info:?}");
        }
    }

    #[test]
    fn cast_has_actors_first_then_directors_each_once() {
        let people = [("d", "Director"), ("a", "Actor"), ("w", "Writer"), ("g", "GuestStar"), ("a", "Director")];
        let item = Item { people: people.iter().map(|(i, k)| person(i, k)).collect(), ..Default::default() };
        assert_eq!(item.cast().iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["a", "g", "d"]);
    }

    fn version(id: &str, name: Option<&str>, width: u32, size: u64) -> MediaSource {
        MediaSource {
            id: id.into(),
            name: name.map(Into::into),
            size: Some(size),
            media_streams: vec![MediaStream {
                kind: "Video".into(),
                codec: Some("hevc".into()),
                width: Some(width),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn version_name_is_read_from_the_server() {
        let s: MediaSource = serde_json::from_str(r#"{"Id":"a","Name":"Director's Cut"}"#).unwrap();
        assert_eq!(s.name.as_deref(), Some("Director's Cut"));
        assert_eq!(serde_json::from_str::<MediaSource>(r#"{"Id":"a","Name":null}"#).unwrap().name, None);
    }

    #[test]
    fn versions_are_labelled_by_name_or_by_file() {
        let sources = [
            version("a", Some("Director's Cut"), 3840, 55_300_000_000),
            version("b", None, 1920, 8_000_000_000),
            version("c", Some("  "), 1280, 0),
            MediaSource::default(),
        ];
        assert_eq!(version_labels(&sources), ["Director's Cut", "1080p HEVC · 8,0 Go", "720p HEVC", "Version"]);
    }

    #[test]
    fn versions_with_the_same_name_are_told_apart() {
        let film = Some("Film");
        let sources = [version("a", film, 3840, 50_000_000_000), version("b", film, 1920, 8_000_000_000)];
        assert_eq!(version_labels(&sources), ["Film · 4K HEVC · 50,0 Go", "Film · 1080p HEVC · 8,0 Go"]);
        let same = [version("a", film, 1920, 0), version("b", film, 1920, 0), version("c", Some("VO"), 1920, 0)];
        assert_eq!(version_labels(&same), ["Film · 1080p HEVC (1)", "Film · 1080p HEVC (2)", "VO"]);
        assert_eq!(version_labels(&[MediaSource::default(), MediaSource::default()]), ["Version (1)", "Version (2)"]);
    }

    #[test]
    fn source_is_found_by_id_otherwise_the_first_one() {
        let item = Item {
            media_sources: vec![version("a", None, 3840, 1), version("b", None, 1920, 1)],
            ..Default::default()
        };
        let id = |wanted| item.source(wanted).map(|s| s.id.as_str());
        assert_eq!(id(Some("b")), Some("b"));
        assert_eq!(id(None), Some("a"));
        assert_eq!(id(Some("gone")), Some("a"));
        assert!(Item::default().source(Some("a")).is_none());
    }

    #[test]
    fn genres_are_added_then_removed() {
        let mut query = LibraryQuery::default();
        query.toggle_genre("Drame");
        query.toggle_genre("Action");
        assert_eq!(query.genres, ["Drame", "Action"]);
        query.toggle_genre("Drame");
        assert_eq!(query.genres, ["Action"]);
    }

    #[test]
    fn random_order_is_asked_for_in_one_go() {
        let query = |sort| LibraryQuery { sort, ..Default::default() };
        assert_eq!(query(Sort::Rating).page_size(120), 120);
        assert_eq!(query(Sort::Random).page_size(120), WHOLE_LIBRARY);
        assert_eq!(LibraryQuery { only_hdr: true, ..Default::default() }.page_size(120), WHOLE_LIBRARY);
    }

    #[test]
    fn active_filters_are_counted_then_cleared() {
        let sorted = LibraryQuery { sort: Sort::Year, reversed: true, ..Default::default() };
        assert_eq!(sorted.active_filter_count(), 0);
        let mut query = LibraryQuery {
            unplayed_only: true,
            favorites_only: true,
            only_4k: true,
            only_hdr: true,
            min_rating: Some(7),
            decade: Some(2010),
            year: Some(2014),
            genres: vec!["Drame".into(), "Action".into()],
            ..sorted.clone()
        };
        assert_eq!(query.active_filter_count(), 8);
        query.clear_filters();
        assert_eq!(query, sorted);
    }

    #[test]
    fn a_decade_stands_for_its_years() {
        let mut query = LibraryQuery::default();
        assert!(query.years().is_empty());
        query.set_decade(Some(2020));
        assert_eq!(query.years(), (2020..=2029).collect::<Vec<_>>());
        query.year = Some(2023);
        assert_eq!(query.years(), [2023]);
        query.set_decade(Some(BEFORE_DECADES));
        let years = query.years();
        assert!(years.contains(&1895) && years.contains(&1979) && !years.contains(&1980));
    }

    #[test]
    fn only_decades_with_titles_are_offered() {
        let filters: QueryFilters =
            serde_json::from_str(r#"{"Genres":["Drame"],"Years":[1927,1979,1980,1999,2010,2014,2023]}"#).unwrap();
        assert_eq!(filters.genres, ["Drame"]);
        assert_eq!(filters.decades(), [2020, 2010, 1990, 1980, BEFORE_DECADES]);
        assert_eq!(filters.years_of(2010), [2014, 2010]);
        assert_eq!(filters.years_of(BEFORE_DECADES), [1979, 1927]);
        assert_eq!([decade_label(1990), decade_label(BEFORE_DECADES)], ["Années 1990", "Avant 1980"]);
        assert!(QueryFilters::default().decades().is_empty());
    }

    #[test]
    fn hdr_is_read_from_the_video_of_any_version() {
        let hdr = |ranges: &[Option<&str>]| {
            let source = |range: &Option<&str>| {
                let stream = |kind: &str, range: Option<&str>| MediaStream {
                    kind: kind.into(),
                    video_range_type: range.map(String::from),
                    ..Default::default()
                };
                let media_streams = vec![stream("Audio", Some("HDR10")), stream("Video", *range)];
                MediaSource { media_streams, ..Default::default() }
            };
            Item { media_sources: ranges.iter().map(source).collect(), ..Default::default() }.is_hdr()
        };
        for range in ["HDR10", "HDR10Plus", "HLG", "DOVI", "DOVIWithSDR"] {
            assert!(hdr(&[Some(range)]), "{range}");
        }
        assert!(hdr(&[Some("SDR"), Some("HDR10")]));
        for range in [None, Some(""), Some("SDR"), Some("Unknown")] {
            assert!(!hdr(&[range]), "{range:?}");
        }
        assert!(!hdr(&[]));
    }

    #[test]
    fn french_trailer_preferred_when_wanted() {
        let trailer = |url: &str, name: &str| Trailer { url: url.into(), name: Some(name.into()) };
        let mut item = Item {
            remote_trailers: vec![
                trailer("file:///etc/passwd", "VF"),
                trailer("https://y/1", "13 HOURS - Bande Annonce VOST"),
                trailer("https://y/2", "13 HOURS - Bande Annonce VF"),
            ],
            ..Default::default()
        };
        assert_eq!(item.trailer_url(true), Some("https://y/2"));
        assert_eq!(item.trailer_url(false), Some("https://y/1"));
        item.remote_trailers.truncate(1);
        assert_eq!(item.trailer_url(true), None); // not a web link
    }

    fn chapters() -> Vec<Chapter> {
        let json = r#"{"Id":"f","Chapters":[
            {"StartPositionTicks":0,"Name":"Prologue","ImageDateModified":"0001-01-01T00:00:00Z"},
            {"StartPositionTicks":1000000000,"Name":" "},
            {"StartPositionTicks":2005000000}]}"#;
        serde_json::from_str::<Item>(json).unwrap().chapters
    }

    #[test]
    fn reads_chapters() {
        let c = chapters();
        assert_eq!(c.iter().map(Chapter::start_secs).collect::<Vec<_>>(), [0., 100., 200.5]);
        let labels: Vec<_> = (0..3).map(|i| chapter_label(&c, i)).collect();
        assert_eq!(labels, ["Prologue", "Chapitre 2", "Chapitre 3"]);
        assert!(serde_json::from_str::<Item>(r#"{"Id":"f"}"#).unwrap().chapters.is_empty());
    }

    #[test]
    fn finds_the_chapters_around_a_position() {
        let c = chapters();
        let around = |pos| (previous_chapter(&c, pos), current_chapter(&c, pos), next_chapter(&c, pos));
        assert_eq!(around(0.), (Some(0), Some(0), Some(1)));
        assert_eq!(around(50.), (Some(0), Some(0), Some(1)));
        // just reached (or the frame before): the previous one, then back to its start
        assert_eq!(around(99.96), (Some(0), Some(1), Some(2)));
        assert_eq!(around(102.), (Some(0), Some(1), Some(2)));
        assert_eq!(around(110.), (Some(1), Some(1), Some(2)));
        assert_eq!(around(500.), (Some(2), Some(2), None));
        // nothing before a first chapter that starts late, nothing without chapters
        assert_eq!(previous_chapter(&c[1..], 20.), None);
        assert_eq!(next_chapter(&c[1..], 20.), Some(0));
        assert_eq!((previous_chapter(&[], 5.), current_chapter(&[], 5.), next_chapter(&[], 5.)), (None, None, None));
    }
}
