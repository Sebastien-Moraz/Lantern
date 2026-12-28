//! Series, seasons, episodes, item detail pages, people, and playback pre-warming.

use super::*;

impl Browser {
    /// Opens a catalogue item: series → seasons, movie/episode → detail page,
    /// library → grid.
    pub(super) fn open(&mut self, item: Item, cx: &mut Context<Self>) {
        match item.kind.as_str() {
            "CollectionFolder"
            | "UserView"
            | "BoxSet"
            | "Folder"
            | "Playlist"
            | "PlaylistsFolder"
            | "ManualPlaylistsFolder" => self.open_library(item, cx),
            "Series" => self.open_series(item, cx),
            "Season" => {
                let Some(sid) = item.series_id.clone() else { return };
                let series = Item { id: sid, name: item.series_name.clone().unwrap_or_default(), ..Default::default() };
                self.open_series(series, cx)
            }
            "Person" => self.open_person(item, cx),
            _ => self.open_detail(item, cx),
        }
    }

    pub(super) fn open_series(&mut self, series: Item, cx: &mut Context<Self>) {
        let id = series.id.clone();
        self.push(
            Page::Series {
                tint: view::tint_of(&series),
                loading: true,
                series,
                seasons: Vec::new(),
                season: 0,
                episodes: Vec::new(),
                next_up: None,
                similar: Vec::new(),
            },
            cx,
        );
        self.load_similar(id.clone(), cx);
        self.load_series(id, cx);
    }

    /// First load of the series page on display.
    pub(super) fn load_series(&mut self, id: String, cx: &mut Context<Self>) {
        self.fetch(
            true,
            cx,
            move |c| Ok((c.item(&id)?, c.seasons(&id)?, c.series_next_up(&id).ok().flatten())),
            |this, r, cx| {
                let (full, seasons, next) = match r {
                    Ok(r) => r,
                    Err(e) => return this.episodes_failed(e),
                };
                if let Some(Page::Series { series, seasons: s, season, next_up, tint, .. }) = this.stack.last_mut() {
                    *tint = view::tint_of(&full);
                    *series = full;
                    // season of the next episode, otherwise the first one not fully watched
                    *season = next
                        .as_ref()
                        .and_then(|n| seasons.iter().position(|s| Some(&s.id) == n.season_id.as_ref()))
                        .or_else(|| seasons.iter().position(|s| !s.played()))
                        .unwrap_or(0);
                    *s = seasons;
                    *next_up = next;
                }
                this.load_episodes(cx);
            },
        );
    }

    pub(super) fn select_season(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(Page::Series { season, episodes, .. }) = self.stack.last_mut() {
            *season = index;
            episodes.clear();
        }
        self.load_episodes(cx);
    }

    pub(super) fn load_episodes(&mut self, cx: &mut Context<Self>) {
        let Some(Page::Series { series, seasons, season, loading, .. }) = self.stack.last_mut() else { return };
        let Some(s) = seasons.get(*season) else {
            *loading = false; // (a series without any season)
            return;
        };
        *loading = true;
        let (series_id, season_id) = (series.id.clone(), s.id.clone());
        let asked = season_id.clone();
        self.fetch(
            true,
            cx,
            move |c| c.episodes(&series_id, &season_id),
            move |this, r, _| {
                let Some(Page::Series { seasons, season, episodes, loading, .. }) = this.stack.last_mut() else {
                    return;
                };
                // (another season may have been picked meanwhile)
                if seasons.get(*season).is_none_or(|s| s.id != asked) {
                    return;
                }
                match r {
                    Ok(eps) => {
                        *episodes = eps;
                        *loading = false;
                    }
                    Err(e) => this.episodes_failed(e),
                }
            },
        );
    }

    /// The seasons or the episodes of the series on display did not come: nothing is awaited
    /// any more.
    pub(super) fn episodes_failed(&mut self, error: String) {
        if let Some(Page::Series { loading, .. }) = self.stack.last_mut() {
            *loading = false;
        }
        self.show_action_error(error);
    }

    pub(super) fn open_detail(&mut self, item: Item, cx: &mut Context<Self>) {
        let id = item.id.clone();
        // (an episode is in no saga; a title opened by its id has no kind yet)
        let film = item.kind != "Episode";
        let tint = view::tint_of(&item);
        self.push(Page::Detail { item, version: None, similar: Vec::new(), collections: Vec::new(), tint }, cx);
        self.show_offline_progress(cx);
        self.check_downloads(cx);
        self.load_similar(id.clone(), cx);
        if film {
            self.load_collections(id.clone(), cx);
        }
        self.fetch(
            true,
            cx,
            move |c| c.item(&id),
            |this, r, cx| {
                if let (Ok(full), Some(Page::Detail { item, tint, .. })) = (r, this.stack.last_mut()) {
                    *tint = view::tint_of(&full);
                    *item = full;
                    this.show_offline_progress(cx);
                    this.warm_detail();
                }
            },
        );
    }

    /// Another version was picked on the page of a film or an episode.
    pub(super) fn select_version(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(Page::Detail { item, version, .. }) = self.stack.last_mut() else { return };
        let shown = version.clone().or_else(|| self.offline.version(&self.session, &item.id));
        if item.source(shown.as_deref()).is_some_and(|s| s.id == id) {
            return;
        }
        *version = Some(id);
        // (the file of the version left is no longer needed)
        self.stop_warming();
        self.warm_detail();
        cx.notify();
    }

    /// Warms up the version shown on the page of a film or an episode.
    pub(super) fn warm_detail(&mut self) {
        let Some(Page::Detail { item, version, .. }) = self.stack.last() else { return };
        let (item, version) = (item.clone(), version.clone());
        // (a file of this computer needs no preparation)
        if self.downloaded(&item.id, version.as_deref()).is_some() {
            return;
        }
        self.warm(item.id.clone(), version, item.resume_secs(), Some(item));
    }

    /// Similar titles of the page just opened (apart: the page does not wait for them).
    pub(super) fn load_similar(&mut self, id: String, cx: &mut Context<Self>) {
        self.fetch(
            true,
            cx,
            move |c| c.similar(&id, 14),
            |this, r, _| {
                if let (Ok(found), Some(Page::Detail { similar, .. } | Page::Series { similar, .. })) =
                    (r, this.stack.last_mut())
                {
                    *similar = found;
                }
            },
        );
    }

    /// Collections of the film just opened (apart, as the similar titles).
    pub(super) fn load_collections(&mut self, id: String, cx: &mut Context<Self>) {
        self.fetch_long(
            true,
            cx,
            move |c, stop| c.collections_of(&id, stop),
            |this, r, _| {
                if let (Ok(found), Some(Page::Detail { collections, .. })) = (r, this.stack.last_mut()) {
                    *collections = found;
                }
            },
        );
    }

    /// Films and series of an actor or a director.
    pub(super) fn open_person(&mut self, person: Item, cx: &mut Context<Self>) {
        let id = person.id.clone();
        self.push(Page::Person { person, items: None }, cx);
        self.fetch(
            true,
            cx,
            move |c| c.person_items(&id),
            |this, r, _| {
                if let Some(Page::Person { items, .. }) = this.stack.last_mut() {
                    *items = Some(r.unwrap_or_default());
                }
            },
        );
    }

    /// Prepares playback: makes the server read the parts of the file needed at startup
    /// (see `Client::warm_up`), once in a while per item, `version` picked and position.
    pub(super) fn warm(&mut self, id: String, version: Option<String>, at: f64, full: Option<Item>) {
        let Some(client) = self.client() else { return };
        // (the first version has its own id, not always known yet: that of the item stands for it)
        let source = version.as_deref().or(full.as_ref().and_then(|i| i.source(None)).map(|s| s.id.as_str()));
        let key = WarmKey::new(source.unwrap_or(&id), at);
        let now = Instant::now();
        if is_warm(&self.warmed, &key, now) {
            return;
        }
        // one at a time: each reads several megabytes
        self.stop_warming();
        self.warmed.retain(|_, at| now.duration_since(*at) < WARM_FOR);
        self.warmed.insert(key.clone(), now);
        let stop = Arc::new(AtomicBool::new(false));
        self.warming = Some((key, stop.clone()));
        drop(self.workers.run(move || {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let Some(item) = full.or_else(|| client.files(&id).ok().flatten()) else { return };
            client.warm_up(&item, version.as_deref(), at, &stop);
        }));
    }

    /// Stops the warm-up under way; its item may be warmed up again later.
    pub(super) fn stop_warming(&mut self) {
        let Some((key, stop)) = self.warming.take() else { return };
        // (its task holds the other reference: none left, it had finished)
        if Arc::strong_count(&stop) > 1 {
            stop.store(true, Ordering::Relaxed);
            self.warmed.remove(&key);
        }
    }

    /// Hovering a playable card: warm-up if the mouse stays on it for 0.8 s.
    pub(super) fn hover_card(&mut self, item: &Item, hovered: bool, cx: &mut Context<Self>) {
        if !hovered {
            if self.hovered.as_deref() == Some(item.id.as_str()) {
                self.hovered = None;
            }
            if self.warming.as_ref().is_some_and(|(key, _)| key.id == item.id) {
                self.stop_warming();
            }
            return;
        }
        if !item.is_playable()
            || is_warm(&self.warmed, &WarmKey::new(&item.id, item.resume_secs()), Instant::now())
            || self.offline.version(&self.session, &item.id).is_some()
        {
            return;
        }
        let (id, at) = (item.id.clone(), item.resume_secs());
        self.hovered = Some(id.clone());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(800)).await;
            let _ = this.update(cx, |this, _| {
                if this.hovered.as_deref() == Some(id.as_str()) {
                    this.warm(id, None, at, None);
                }
            });
        })
        .detach();
    }
}
