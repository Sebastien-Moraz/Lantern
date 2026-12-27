//! Objects returned by the Jellyfin API (only the fields in use).
//! Jellyfin writes its fields in PascalCase; missing ones take their default value.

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

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct UserData {
    pub playback_position_ticks: i64,
    pub played_percentage: Option<f64>,
    pub played: bool,
    pub unplayed_item_count: Option<u32>,
    pub is_favorite: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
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

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct MediaSource {
    pub id: String,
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
#[derive(Debug, Clone, Default, Deserialize)]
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
}

/// A trailer on the web (YouTube, nearly always).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Trailer {
    pub url: String,
    pub name: Option<String>,
}

/// A catalogue item: library, film, series, season, episode, folder…
#[derive(Debug, Clone, Default, Deserialize)]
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
}

impl Item {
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
#[derive(Debug, Clone, Copy, Default, Deserialize)]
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

/// Section detected in the video ("Intro Skipper" plugin or server-side chapters).
#[derive(Debug, Clone, Default, Deserialize)]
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
        let mut v: Vec<TrickplayInfo> = by_width.values().copied().filter(|t| t.thumbnail_count > 0).collect();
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
    /// Resume position in seconds (0 if nothing to resume).
    pub fn resume_secs(&self) -> f64 {
        self.user_data.as_ref().map_or(0., |u| u.playback_position_ticks as f64 / TICKS_PER_SEC)
    }
    pub fn played(&self) -> bool {
        self.user_data.as_ref().is_some_and(|u| u.played)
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
}

/// Genres TMDB does not offer for series (it has no "Romance", for instance), rebuilt
/// from their tags: shown name, then the tags that put a series in it.
pub const TAG_GENRES: &[(&str, &[&str])] = &[
    ("Romance", &["romance", "romcom", "high school romance", "adult romance"]),
    ("Tranche de vie", &["slice of life"]),
    ("École", &["school", "school life", "high school", "japanese high school", "middle school"]),
    ("Fantasy", &["fantasy", "magic", "fantasy world", "witch", "elves"]),
    ("Isekai", &["isekai", "parallel world", "another world", "reincarnation"]),
    ("Surnaturel", &["supernatural"]),
    ("Super-héros", &["superhero", "super power"]),
    ("Policier", &["crime investigation", "police procedural", "fbi"]),
    ("Médical", &["medical", "medical drama", "hospital"]),
    ("Historique", &["historical", "historical drama"]),
    ("Post-apocalyptique", &["post-apocalyptic future", "dystopia"]),
    ("Musique", &["music"]),
];

/// Tags behind a genre rebuilt from tags, if `genre` is one.
pub fn tag_genre(genre: &str) -> Option<&'static [&'static str]> {
    TAG_GENRES.iter().find(|(name, _)| *name == genre).map(|(_, tags)| *tags)
}

/// Sort order of a library.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    #[default]
    Name,
    DateAdded,
    Year,
}

/// Library query: sort, direction, filters.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LibraryQuery {
    pub sort: Sort,
    /// Opposite of the natural direction (name: A→Z; date and year: most recent first).
    pub reversed: bool,
    pub unplayed_only: bool,
    pub genre: Option<String>,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn person(id: &str, kind: &str) -> Person {
        Person { id: id.into(), kind: kind.into(), ..Default::default() }
    }

    #[test]
    fn cast_has_actors_first_then_directors_each_once() {
        let people = [("d", "Director"), ("a", "Actor"), ("w", "Writer"), ("g", "GuestStar"), ("a", "Director")];
        let item = Item { people: people.iter().map(|(i, k)| person(i, k)).collect(), ..Default::default() };
        assert_eq!(item.cast().iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["a", "g", "d"]);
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
}
