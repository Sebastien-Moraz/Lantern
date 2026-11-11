//! Objets renvoyés par l'API Jellyfin (seulement les champs utilisés).
//! Jellyfin écrit ses champs en PascalCase ; les absents prennent leur valeur par défaut.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// Durées Jellyfin : en « ticks » de 100 ns.
pub const TICKS_PER_SEC: f64 = 10_000_000.;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct User {
    pub id: String,
    pub name: String,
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
    pub display_title: Option<String>,
    pub is_external: bool,
    /// « External » : fichier séparé à `delivery_url` ; « Encode » : incrusté par le serveur.
    pub delivery_method: Option<String>,
    pub delivery_url: Option<String>,
    pub bit_rate: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// « Main 10 », « High »…
    pub profile: Option<String>,
    /// « SDR », « HDR10 », « DOVI »…
    pub video_range_type: Option<String>,
    pub real_frame_rate: Option<f32>,
    pub channel_layout: Option<String>,
    pub is_forced: bool,
    pub is_default: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct MediaSource {
    pub id: String,
    pub container: Option<String>,
    pub size: Option<u64>,
    pub bitrate: Option<u64>,
    /// Chemin du fichier sur le serveur.
    pub path: Option<String>,
    pub media_streams: Vec<MediaStream>,
    /// Flux HLS transcodé par le serveur (réponse de `PlaybackInfo`).
    pub transcoding_url: Option<String>,
}

impl MediaSource {
    pub fn video(&self) -> Option<&MediaStream> {
        self.media_streams.iter().find(|s| s.kind == "Video")
    }
    /// « 1080p », « 4K »… d'après la piste vidéo.
    pub fn resolution_label(&self) -> Option<String> {
        let v = self.video()?;
        Some(resolution_label(v.width.unwrap_or(0), v.height.unwrap_or(0)))
    }
}

/// Nom usuel d'une résolution (d'après la largeur : les films larges ont une hauteur réduite).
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

/// Qualité de lecture transcodée par le serveur (comme dans l'appli web Jellyfin).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quality {
    pub width: u32,
    pub height: u32,
    /// Débit total maximal, en bits/s.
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

/// Qualités proposées (de la meilleure à la plus légère).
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

/// Un élément du catalogue : bibliothèque, film, série, saison, épisode, dossier…
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Item {
    pub id: String,
    pub name: String,
    /// « Movie », « Series », « Season », « Episode », « CollectionFolder », « BoxSet »…
    #[serde(rename = "Type")]
    pub kind: String,
    /// Pour une bibliothèque : « movies », « tvshows », « music »…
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
    /// Nombre total d'éléments (épisodes d'une série).
    pub recursive_item_count: Option<u32>,
    pub is_folder: bool,
    /// Type d'image → tag (version de l'image, pour le cache).
    pub image_tags: HashMap<String, String>,
    pub backdrop_image_tags: Vec<String>,
    pub parent_backdrop_item_id: Option<String>,
    pub parent_backdrop_image_tags: Vec<String>,
    pub series_primary_image_tag: Option<String>,
    pub parent_thumb_item_id: Option<String>,
    pub primary_image_aspect_ratio: Option<f64>,
    pub user_data: Option<UserData>,
    pub media_sources: Vec<MediaSource>,
    /// Aperçus de la barre de progression : id du fichier → largeur → planches.
    pub trickplay: Option<HashMap<String, HashMap<String, TrickplayInfo>>>,
}

/// Planches d'aperçus (« trickplay ») : des JPEG de `tile_width` × `tile_height`
/// vignettes de `width` × `height` pixels, une toutes les `interval` ms.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct TrickplayInfo {
    pub width: u32,
    pub height: u32,
    pub tile_width: u32,
    pub tile_height: u32,
    pub thumbnail_count: u32,
    /// Intervalle entre deux vignettes, en millisecondes.
    pub interval: u32,
}

/// Passage repéré dans la vidéo (plugin « Intro Skipper » ou chapitres côté serveur).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct MediaSegment {
    /// « Intro », « Outro », « Recap », « Preview », « Commercial », « Unknown ».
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
    /// Aperçus du fichier `source_id`, dans la plus petite largeur d'au moins 240 px.
    pub fn trickplay_for(&self, source_id: &str) -> Option<TrickplayInfo> {
        let by_width = self.trickplay.as_ref()?.get(source_id)?;
        let mut v: Vec<TrickplayInfo> = by_width.values().copied().filter(|t| t.thumbnail_count > 0).collect();
        v.sort_by_key(|t| t.width);
        v.iter().find(|t| t.width >= 240).or(v.last()).copied()
    }

    pub fn is_playable(&self) -> bool {
        matches!(self.kind.as_str(), "Movie" | "Episode" | "Video" | "MusicVideo")
    }
    /// Durée en secondes.
    pub fn runtime_secs(&self) -> Option<f64> {
        self.run_time_ticks.map(|t| t as f64 / TICKS_PER_SEC)
    }
    /// Position de reprise en secondes (0 si rien à reprendre).
    pub fn resume_secs(&self) -> f64 {
        self.user_data.as_ref().map_or(0., |u| u.playback_position_ticks as f64 / TICKS_PER_SEC)
    }
    pub fn played(&self) -> bool {
        self.user_data.as_ref().is_some_and(|u| u.played)
    }
    /// Avancement 0..1 si la lecture a commencé.
    pub fn progress(&self) -> Option<f32> {
        let pct = self.user_data.as_ref()?.played_percentage?;
        (pct > 0.).then_some((pct / 100.) as f32)
    }
    /// « S01E03 » pour un épisode.
    pub fn episode_code(&self) -> Option<String> {
        Some(format!("S{:02}E{:02}", self.parent_index_number?, self.index_number?))
    }
}

/// Valeurs de filtres d'une bibliothèque (genres, années…).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct QueryFilters {
    pub genres: Vec<String>,
}

/// Tri d'une bibliothèque.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    #[default]
    Name,
    DateAdded,
    Year,
}

/// Requête de bibliothèque : tri, sens, filtres.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LibraryQuery {
    pub sort: Sort,
    /// Sens inverse du sens naturel (nom : A→Z ; date et année : récent d'abord).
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

/// Envoyé à Jellyfin pendant la lecture (début, progression, arrêt).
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
