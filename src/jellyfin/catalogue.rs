//! What the pages show: home rows, details, episodes, search, user marks and image addresses.

use super::library::{LIST_FIELDS, library_types};
use super::{Client, Item, ItemsResult, MediaSegment, MediaSegments, Person, Result, models};
use crate::i18n::tr;

/// For "Resume" and "Next up" (the first item serves as the home page's header).
const RESUME_FIELDS: &str = "PrimaryImageAspectRatio,ChildCount,Genres";
/// Episodes show their overview in the list.
const EPISODE_FIELDS: &str = "PrimaryImageAspectRatio,ChildCount,Overview";
/// Fields requested for a detail page.
const DETAIL_FIELDS: &str = "PrimaryImageAspectRatio,ChildCount,RecursiveItemCount,Overview,Genres,MediaSources,OfficialRating,Trickplay,Path,People,RemoteTrailers,Chapters,CanDownload";

impl Client {
    pub(super) fn user(&self) -> &str {
        &self.0.session.user_id
    }

    /// The user's libraries (Films, Series…).
    pub fn views(&self) -> Result<Vec<Item>> {
        Ok(self.get_json::<ItemsResult>("/UserViews", &[("userId", self.user())])?.items)
    }

    /// Currently being watched ("Resume").
    pub fn resume(&self, limit: u32) -> Result<Vec<Item>> {
        let limit = limit.to_string();
        let q = [("userId", self.user()), ("limit", &limit), ("fields", RESUME_FIELDS), ("mediaTypes", "Video")];
        Ok(self.get_json::<ItemsResult>("/UserItems/Resume", &q)?.items)
    }

    /// Next episodes of the series in progress ("Next up").
    pub fn next_up(&self, limit: u32) -> Result<Vec<Item>> {
        let limit = limit.to_string();
        let q = [("userId", self.user()), ("limit", &limit), ("fields", RESUME_FIELDS), ("enableResumable", "false")];
        Ok(self.get_json::<ItemsResult>("/Shows/NextUp", &q)?.items)
    }

    /// Latest additions to a library.
    pub fn latest(&self, library_id: &str, limit: u32) -> Result<Vec<Item>> {
        let limit = limit.to_string();
        let q = [("userId", self.user()), ("parentId", library_id), ("limit", &limit), ("fields", LIST_FIELDS)];
        self.get_json("/Items/Latest", &q)
    }

    /// The user's favorite films and series, by name.
    pub fn favorites(&self, limit: u32) -> Result<Vec<Item>> {
        let limit = limit.to_string();
        let q = [
            ("userId", self.user()),
            ("isFavorite", "true"),
            ("includeItemTypes", "Movie,Series"),
            ("recursive", "true"),
            ("sortBy", "SortName"),
            ("sortOrder", "Ascending"),
            ("limit", &limit),
            ("fields", LIST_FIELDS),
        ];
        Ok(self.get_json::<ItemsResult>("/Items", &q)?.items)
    }

    /// The titles `ids`, as a library lists them.
    pub fn items(&self, ids: &[String]) -> Result<Vec<Item>> {
        let ids = ids.join(",");
        let q = [("userId", self.user()), ("ids", &ids), ("fields", LIST_FIELDS)];
        Ok(self.get_json::<ItemsResult>("/Items", &q)?.items)
    }

    /// Number of titles in a library (films or series).
    pub fn library_count(&self, library: &Item) -> Result<u32> {
        let q = [
            ("userId", self.user()),
            ("parentId", library.id.as_str()),
            ("includeItemTypes", library_types(library)),
            ("recursive", "true"),
            ("limit", "0"),
            ("enableTotalRecordCount", "true"),
        ];
        Ok(self.get_json::<ItemsResult>("/Items", &q)?.total_record_count)
    }

    /// Is the item in an anime library (name containing "anim")?
    pub fn in_anime_library(&self, item_id: &str) -> bool {
        self.get_json::<Vec<Item>>(&format!("/Items/{item_id}/Ancestors"), &[("userId", self.user())])
            .map(|a| a.iter().any(|i| i.name.to_lowercase().contains("anim")))
            .unwrap_or(false)
    }

    /// Episode that follows `episode` in the series (next season included).
    pub fn next_episode(&self, episode: &Item) -> Result<Option<Item>> {
        let Some(series) = episode.series_id.as_deref() else { return Ok(None) };
        let q = [("userId", self.user()), ("adjacentTo", episode.id.as_str()), ("fields", LIST_FIELDS)];
        let items = self.get_json::<ItemsResult>(&format!("/Shows/{series}/Episodes"), &q)?.items;
        let pos = items.iter().position(|i| i.id == episode.id);
        Ok(pos.and_then(|p| items.into_iter().nth(p + 1)))
    }

    /// Next episode to watch in a series ("Resume S01E06").
    pub fn series_next_up(&self, series_id: &str) -> Result<Option<Item>> {
        let q = [("userId", self.user()), ("seriesId", series_id), ("limit", "1"), ("fields", LIST_FIELDS)];
        Ok(self.get_json::<ItemsResult>("/Shows/NextUp", &q)?.items.into_iter().next())
    }

    /// Intro, credits, recap… detected by the server, sorted by start.
    pub fn media_segments(&self, item_id: &str) -> Result<Vec<MediaSegment>> {
        let q = [("includeSegmentTypes", "Intro"), ("includeSegmentTypes", "Outro"), ("includeSegmentTypes", "Recap")];
        let mut v = self.get_json::<MediaSegments>(&format!("/MediaSegments/{item_id}"), &q)?.items;
        v.sort_by_key(|s| s.start_ticks);
        Ok(v)
    }

    /// Preview sheet no. `index` (JPEG).
    pub fn trickplay_sheet(&self, item_id: &str, source_id: &str, width: u32, index: u32) -> Result<Vec<u8>> {
        self.get_bytes(&self.url(&format!("/Videos/{item_id}/Trickplay/{width}/{index}.jpg?mediaSourceId={source_id}")))
    }

    /// Full record of an item (with its files and tracks).
    pub fn item(&self, id: &str) -> Result<Item> {
        self.get_json(&format!("/Items/{id}"), &[("userId", self.user()), ("fields", DETAIL_FIELDS)])
    }

    /// The files of a title, with little more (see `warm_up`).
    pub fn files(&self, id: &str) -> Result<Option<Item>> {
        let q = [
            ("userId", self.user()),
            ("ids", id),
            ("fields", "MediaSources"),
            ("enableImages", "false"),
            ("enableUserData", "false"),
            ("enableTotalRecordCount", "false"),
        ];
        Ok(self.get_json::<ItemsResult>("/Items", &q)?.items.into_iter().next())
    }

    pub fn seasons(&self, series_id: &str) -> Result<Vec<Item>> {
        let q = [("userId", self.user()), ("fields", LIST_FIELDS)];
        Ok(self.get_json::<ItemsResult>(&format!("/Shows/{series_id}/Seasons"), &q)?.items)
    }

    pub fn episodes(&self, series_id: &str, season_id: &str) -> Result<Vec<Item>> {
        let q = [("userId", self.user()), ("seasonId", season_id), ("fields", EPISODE_FIELDS)];
        Ok(self.get_json::<ItemsResult>(&format!("/Shows/{series_id}/Episodes"), &q)?.items)
    }

    /// Search for films, series and episodes.
    pub fn search(&self, term: &str, limit: u32) -> Result<Vec<Item>> {
        let limit = limit.to_string();
        let q = [
            ("userId", self.user()),
            ("searchTerm", term),
            ("includeItemTypes", "Movie,Series,Episode"),
            ("recursive", "true"),
            ("limit", &limit),
            ("fields", LIST_FIELDS),
        ];
        Ok(self.get_json::<ItemsResult>("/Items", &q)?.items)
    }

    /// Search for actors, directors… by name.
    pub fn search_people(&self, term: &str, limit: u32) -> Result<Vec<Person>> {
        let limit = limit.to_string();
        let q = [("searchTerm", term), ("limit", &limit), ("userId", self.user())];
        let items = self.get_json::<ItemsResult>("/Persons", &q)?.items;
        Ok(items.into_iter().map(Person::from_item).collect())
    }

    /// Titles close to `item_id`.
    pub fn similar(&self, item_id: &str, limit: u32) -> Result<Vec<Item>> {
        let limit = limit.to_string();
        let q = [("userId", self.user()), ("limit", &limit), ("fields", LIST_FIELDS)];
        Ok(self.get_json::<ItemsResult>(&format!("/Items/{item_id}/Similar"), &q)?.items)
    }

    /// Films and series of the catalogue a person took part in, newest first.
    pub fn person_items(&self, person_id: &str) -> Result<Vec<Item>> {
        let q = [
            ("userId", self.user()),
            ("personIds", person_id),
            ("includeItemTypes", "Movie,Series"),
            ("recursive", "true"),
            ("sortBy", "ProductionYear,SortName"),
            ("sortOrder", "Descending"),
            ("fields", LIST_FIELDS),
        ];
        Ok(self.get_json::<ItemsResult>("/Items", &q)?.items)
    }

    pub fn set_played(&self, item_id: &str, played: bool) -> Result<()> {
        let path = format!("/UserPlayedItems/{item_id}?userId={}", self.user());
        if played { self.post(&path, None) } else { self.delete(&path, tr("non vu", "unwatched")) }
    }

    /// Forgets the resume point of a title, without marking it as watched: it leaves what is
    /// in progress.
    pub fn clear_resume(&self, item_id: &str) -> Result<()> {
        let path = format!("/UserItems/{item_id}/UserData?userId={}", self.user());
        self.post(&path, Some(&serde_json::json!({ "PlaybackPositionTicks": 0, "Played": false })))
    }

    /// Adds an item to the user's favorites, or removes it.
    pub fn set_favorite(&self, item_id: &str, favorite: bool) -> Result<()> {
        let path = format!("/UserFavoriteItems/{item_id}?userId={}", self.user());
        if favorite { self.post(&path, None) } else { self.delete(&path, tr("favori", "favorite")) }
    }

    /// The signed-in user, as the server knows it now.
    pub fn current_user(&self) -> Result<models::User> {
        self.get_json(&format!("/Users/{}", self.user()), &[])
    }

    // ------------------------------------------------------------ images

    /// URL of an image (`kind`: "Primary", "Backdrop", "Thumb"…), in JPEG format,
    /// scaled down to `max_width` pixels wide.
    pub fn image_url(&self, item_id: &str, kind: &str, tag: Option<&str>, max_width: u32) -> String {
        let mut u = self.url(&format!("/Items/{item_id}/Images/{kind}?maxWidth={max_width}&quality=90&format=Jpg"));
        if let Some(t) = tag {
            u.push_str(&format!("&tag={t}"));
        }
        u
    }

    /// URL of an item's logo (stylised title), as PNG: it is transparent.
    pub fn logo_url(&self, item_id: &str, tag: &str, max_width: u32) -> String {
        self.url(&format!("/Items/{item_id}/Images/Logo?maxWidth={max_width}&format=Png&tag={tag}"))
    }
}
