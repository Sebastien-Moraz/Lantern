//! Contents of libraries, playlists and collections, and what is kept of them between requests.

use std::collections::{HashMap, HashSet};
use std::sync::{
    Arc, Mutex, MutexGuard,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

use super::{Client, Item, ItemsResult, LibraryQuery, QueryFilters, Result, Sort, TAG_GENRES, genre_label, tag_genre};
use crate::i18n::tr;

/// Fields requested for lists (posters, progress): without the overviews, which the
/// grids do not show (a library of 1,000 films weighs far less).
pub(super) const LIST_FIELDS: &str = "PrimaryImageAspectRatio,ChildCount";
/// For the HDR filter: the files too, far heavier.
const HDR_FIELDS: &str = "PrimaryImageAspectRatio,ChildCount,MediaSources";
/// Titles asked for at once with `HDR_FIELDS`.
const HDR_BATCH: u32 = 200;
/// Titles asked for at once when the HDR ones are already known.
const LIST_BATCH: u32 = 500;
/// Batches of a library asked for at the same time.
const BATCH_THREADS: usize = 4;

/// Collections queried at the same time when looking for those of a film.
const COLLECTION_THREADS: usize = 6;

/// Item types listed in a library.
pub(super) fn library_types(library: &Item) -> &'static str {
    match library.collection_type.as_deref() {
        Some("movies") => "Movie",
        Some("tvshows") => "Series",
        Some("boxsets") => "BoxSet",
        Some("playlists") => "Playlist",
        _ => "Movie,Series,Video,Folder,BoxSet",
    }
}

/// Can the titles of a library be filtered by resolution? The server only looks at the
/// files of the titles themselves: a series or a collection has none, nothing would be left.
pub fn has_resolution_filter(library: &Item) -> bool {
    library_types(library).contains("Movie")
}

/// Keeps each title once: the grids tell titles apart by their id.
fn without_duplicates(items: &mut Vec<Item>) {
    let mut seen = HashSet::new();
    items.retain(|i| seen.insert(i.id.clone()));
}

/// The titles `start..start + limit` of a list known whole.
fn page_of(all: &[Item], start: u32, limit: u32) -> ItemsResult {
    let items = all.iter().skip(start as usize).take(limit as usize).cloned().collect();
    ItemsResult { items, total_record_count: all.len() as u32 }
}

/// Runs `job` on each of the `items`, by at most `threads` at the same time; the results are in
/// their order, `None` for those left out once `stop` is raised.
pub(super) fn parallel<T: Sync, R: Send>(
    threads: usize,
    items: &[T],
    stop: &AtomicBool,
    job: impl Fn(&T) -> R + Sync,
) -> Vec<Option<R>> {
    let next = AtomicUsize::new(0);
    let results: Vec<Mutex<Option<R>>> = items.iter().map(|_| Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..threads.min(items.len()) {
            s.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(i) else { return };
                    *lock(&results[i]) = Some(job(item));
                }
            });
        }
    });
    results.into_iter().map(|r| r.into_inner().unwrap_or_else(|e| e.into_inner())).collect()
}

pub(super) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Collections by the id of each title they hold, from those of a server and their contents.
fn index_collections(collections: &[Item], contents: &HashMap<String, Vec<String>>) -> HashMap<String, Vec<Item>> {
    let mut index: HashMap<String, Vec<Item>> = HashMap::new();
    for collection in collections {
        let titles: HashSet<&String> = contents.get(&collection.id).into_iter().flatten().collect();
        for title in titles {
            index.entry(title.clone()).or_default().push(collection.clone());
        }
    }
    index
}

/// What was learnt of the catalogue at the cost of many requests: kept until the library
/// changes (`Client::forget_catalogue`), and as long as the client, so for one account.
#[derive(Default)]
pub(super) struct Known {
    /// Number of times it was forgotten: what was asked for before is not kept.
    pub(super) generation: u64,
    /// Collections by the id of each title they hold.
    pub(super) collections: Option<Arc<HashMap<String, Vec<Item>>>>,
    /// Ids of the titles of each collection, while `collections` is being put together: a
    /// search given up halfway is not lost.
    contents: HashMap<String, Vec<String>>,
    /// Is a title in HDR? By library.
    pub(super) hdr: HashMap<String, Arc<HashMap<String, bool>>>,
    /// The playlist on display, whole.
    playlist: Option<(String, Arc<Vec<Item>>)>,
}

/// Error of a request given up; never shown, its page is gone.
fn given_up() -> String {
    tr("requête interrompue", "request interrupted").into()
}

impl Client {
    pub(super) fn known(&self) -> MutexGuard<'_, Known> {
        lock(&self.0.known)
    }

    /// Titles were added, removed or modified on the server: what was kept is asked for again.
    pub fn forget_catalogue(&self) {
        let mut known = self.known();
        *known = Known { generation: known.generation + 1, ..Default::default() };
    }

    /// Keeps something learnt since `generation`, unless the library changed meanwhile.
    pub(super) fn learn(&self, generation: u64, change: impl FnOnce(&mut Known)) {
        let mut known = self.known();
        if known.generation == generation {
            change(&mut known);
        }
    }

    /// The titles of a playlist, whole: the server gives them in one go. Kept for the next
    /// pages; asked for again by the first one (`start` 0).
    fn playlist(&self, id: &str, start: u32) -> Result<Arc<Vec<Item>>> {
        let generation = {
            let known = self.known();
            match &known.playlist {
                Some((kept, all)) if start > 0 && kept == id => return Ok(all.clone()),
                _ => known.generation,
            }
        };
        let q = [("userId", self.user()), ("fields", LIST_FIELDS)];
        let mut all = self.get_json::<ItemsResult>(&format!("/Playlists/{id}/Items"), &q)?.items;
        without_duplicates(&mut all);
        let all = Arc::new(all);
        self.learn(generation, |known| known.playlist = Some((id.to_string(), all.clone())));
        Ok(all)
    }

    /// The playlist on display is asked for again at its next page (watched marks changed).
    pub fn forget_playlist(&self) {
        self.known().playlist = None;
    }

    /// Contents of a library, with the sort and the filters of `query`. A playlist keeps its
    /// own order, without sort nor filters.
    pub fn library(&self, library: &Item, query: &LibraryQuery, start: u32, limit: u32) -> Result<ItemsResult> {
        self.library_until(library, query, start, limit, &AtomicBool::new(false))
    }

    /// `library`, given up as soon as `stop` is set.
    pub fn library_until(
        &self,
        library: &Item,
        query: &LibraryQuery,
        start: u32,
        limit: u32,
        stop: &AtomicBool,
    ) -> Result<ItemsResult> {
        if library.kind == "Playlist" {
            return Ok(page_of(&self.playlist(&library.id, start)?, start, limit));
        }
        let (sort_by, natural_ascending) = match query.sort {
            Sort::Name => ("SortName", true),
            Sort::DateAdded => ("DateCreated,SortName", false),
            Sort::Year => ("ProductionYear,PremiereDate,SortName", false),
            Sort::Rating => ("CommunityRating,SortName", false),
            Sort::Runtime => ("Runtime,SortName", false),
            // (HDR titles come in batches: shuffled once they are all there)
            Sort::Random if query.only_hdr => ("SortName", true),
            Sort::Random => ("Random", true),
        };
        let ascending = natural_ascending != query.reversed;
        let mut q = vec![
            ("userId", self.user()),
            ("parentId", library.id.as_str()),
            ("includeItemTypes", library_types(library)),
            // a collection links to its titles: they are its children, not its descendants
            ("recursive", if library.kind == "BoxSet" { "false" } else { "true" }),
            ("sortBy", sort_by),
            ("sortOrder", if ascending { "Ascending" } else { "Descending" }),
        ];
        if query.unplayed_only {
            q.push(("isPlayed", "false"));
        }
        if query.favorites_only {
            q.push(("isFavorite", "true"));
        }
        if query.only_4k {
            q.push(("is4K", "true"));
        }
        let min_rating = query.min_rating.map(|r| r.to_string());
        if let Some(rating) = &min_rating {
            q.push(("minCommunityRating", rating));
        }
        let years = query.years().iter().map(i32::to_string).collect::<Vec<_>>().join(",");
        if !years.is_empty() {
            q.push(("years", &years));
        }
        // Any of the genres (Jellyfin reads "|" as "or"), any of their tags for those rebuilt
        // from tags. (With both kinds, the server wants one of the genres and one of the tags.)
        let (mut genres, mut tags) = (Vec::new(), Vec::new());
        for g in &query.genres {
            match tag_genre(g).filter(|_| library_types(library) == "Series") {
                Some(t) => tags.extend_from_slice(t),
                None => genres.push(g.as_str()),
            }
        }
        let (genres, tags) = (genres.join("|"), tags.join("|"));
        if !genres.is_empty() {
            q.push(("genres", &genres));
        }
        if !tags.is_empty() {
            q.push(("tags", &tags));
        }
        if query.only_hdr {
            let mut found = self.hdr_titles(&library.id, &q, stop)?;
            if query.sort == Sort::Random {
                use std::hash::BuildHasher;
                let seed = std::collections::hash_map::RandomState::new();
                found.sort_by_cached_key(|i| seed.hash_one(&i.id));
            }
            return Ok(page_of(&found, start, limit));
        }
        let (start, limit) = (start.to_string(), limit.to_string());
        q.extend([
            ("enableTotalRecordCount", "true"),
            ("fields", LIST_FIELDS),
            ("startIndex", start.as_str()),
            ("limit", limit.as_str()),
        ]);
        self.get_json("/Items", &q)
    }

    /// All the titles of the `/Items` request `query`, in order. The first batch tells how
    /// many there are, the others are then asked for a few at a time.
    fn all_titles(
        &self,
        query: &[(&str, &str)],
        fields: &str,
        batch: u32,
        max_bytes: u64,
        stop: &AtomicBool,
        sort_out: impl Fn(Vec<Item>) -> Vec<Item> + Sync,
    ) -> Result<Vec<Item>> {
        let limit = batch.to_string();
        let ask = |start: u32| -> Result<ItemsResult> {
            if stop.load(Ordering::Relaxed) {
                return Err(given_up());
            }
            let first = if start == 0 { "true" } else { "false" };
            let start = start.to_string();
            let mut q = query.to_vec();
            q.extend([
                ("enableTotalRecordCount", first),
                ("fields", fields),
                ("startIndex", start.as_str()),
                ("limit", limit.as_str()),
            ]);
            self.get_json_up_to(max_bytes, "/Items", &q)
        };
        let ItemsResult { items, total_record_count } = ask(0)?;
        // (a server may give fewer titles at once than asked)
        let starts: Vec<u32> = match items.len() {
            0 => Vec::new(),
            step => (step as u32..total_record_count).step_by(step).collect(),
        };
        let mut all = sort_out(items);
        for page in parallel(BATCH_THREADS, &starts, stop, |start| ask(*start).map(|r| sort_out(r.items))) {
            all.extend(page.ok_or_else(given_up)??);
        }
        // (a title added meanwhile shifts the next ones)
        without_duplicates(&mut all);
        Ok(all)
    }

    /// The HDR titles among all those of the `/Items` request `query`. That request has no HDR
    /// filter (checked in Jellyfin 10.10: `isHd` and `is4K` only, an unknown parameter is
    /// ignored): the files of every title are looked at here, batch by batch. Once this is
    /// known, a mere list is asked for, as long as it holds no title never seen.
    fn hdr_titles(&self, library: &str, query: &[(&str, &str)], stop: &AtomicBool) -> Result<Vec<Item>> {
        let (generation, known) = {
            let known = self.known();
            (known.generation, known.hdr.get(library).cloned())
        };
        if let Some(known) = &known {
            let mut all = self.all_titles(query, LIST_FIELDS, LIST_BATCH, 10 << 20, stop, |items| items)?;
            if all.iter().all(|i| known.contains_key(&i.id)) {
                all.retain(|i| known[&i.id]);
                return Ok(all);
            }
        }
        let seen = Mutex::new(known.map(Arc::unwrap_or_clone).unwrap_or_default());
        let found = self.all_titles(query, HDR_FIELDS, HDR_BATCH, 64 << 20, stop, |items| {
            lock(&seen).extend(items.iter().map(|i| (i.id.clone(), i.is_hdr())));
            // (as light as in any list once sorted out)
            items.into_iter().filter(Item::is_hdr).map(|i| Item { media_sources: Vec::new(), ..i }).collect()
        })?;
        let seen = Arc::new(seen.into_inner().unwrap_or_else(|e| e.into_inner()));
        self.learn(generation, |known| {
            known.hdr.insert(library.to_string(), seen);
        });
        Ok(found)
    }

    /// Genres and years present in a library (filters offered). For series, adds the genres
    /// rebuilt from tags (see [`TAG_GENRES`]) that at least one series carries.
    pub fn library_filters(&self, library: &Item) -> Result<QueryFilters> {
        if library.kind == "Playlist" {
            return Ok(QueryFilters::default()); // (no filters on a playlist)
        }
        let types = library_types(library);
        let q = [("userId", self.user()), ("parentId", library.id.as_str()), ("includeItemTypes", types)];
        let QueryFilters { mut genres, tags, years } = self.get_json("/Items/Filters", &q)?;
        if types == "Series" {
            for (name, wanted) in TAG_GENRES {
                let present = tags.iter().any(|t| wanted.iter().any(|w| t.eq_ignore_ascii_case(w)));
                if present && !genres.iter().any(|g| name.is(g)) {
                    genres.push(name.fr.to_string());
                }
            }
            // alphabetical, accents ignored ("École" between "Drame" and "Fantasy")
            genres.sort_by_key(|g| genre_label(g).to_lowercase().replace(['é', 'è', 'ê'], "e"));
        }
        Ok(QueryFilters { genres, tags, years })
    }

    /// Collections (sagas) the film `item_id` belongs to. Jellyfin has no request for that,
    /// and a collection is not an ancestor of its films (it only links to them): the
    /// contents of each collection are looked through, once for all the films.
    /// `stop`: gives up as soon as it is set; the next search goes on from there.
    pub fn collections_of(&self, item_id: &str, stop: &AtomicBool) -> Result<Vec<Item>> {
        let generation = {
            let known = self.known();
            if let Some(index) = &known.collections {
                return Ok(index.get(item_id).cloned().unwrap_or_default());
            }
            known.generation
        };
        let q = [
            ("userId", self.user()),
            ("includeItemTypes", "BoxSet"),
            ("recursive", "true"),
            ("sortBy", "SortName"),
            ("fields", LIST_FIELDS),
        ];
        let all = self.get_json::<ItemsResult>("/Items", &q)?.items;
        let mut contents = self.known().contents.clone();
        let missing: Vec<&Item> = all.iter().filter(|c| !contents.contains_key(&c.id)).collect();
        let asked = parallel(COLLECTION_THREADS, &missing, stop, |collection| {
            let q = [
                ("userId", self.user()),
                ("parentId", collection.id.as_str()),
                ("enableImages", "false"),
                ("enableUserData", "false"),
                ("enableTotalRecordCount", "false"),
            ];
            let items = self.get_json::<ItemsResult>("/Items", &q).ok()?.items;
            let ids: Vec<String> = items.into_iter().map(|i| i.id).collect();
            self.learn(generation, |known| {
                known.contents.insert(collection.id.clone(), ids.clone());
            });
            Some(ids)
        });
        if stop.load(Ordering::Relaxed) {
            return Err(given_up());
        }
        let mut whole = true;
        for (collection, ids) in missing.iter().zip(asked) {
            match ids.flatten() {
                Some(ids) => drop(contents.insert(collection.id.clone(), ids)),
                // (asked for again next time)
                None => whole = false,
            }
        }
        let index = index_collections(&all, &contents);
        let found = index.get(item_id).cloned().unwrap_or_default();
        if whole {
            self.learn(generation, |known| {
                known.collections = Some(Arc::new(index));
                known.contents.clear();
            });
        }
        Ok(found)
    }
}
