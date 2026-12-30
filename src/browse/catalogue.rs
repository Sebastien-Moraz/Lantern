//! Home loading, live server refresh, library grids, filters, and page stack.

use super::*;

impl Browser {
    /// (Re)loads the home: libraries, resume, next up, recently added.
    pub fn load_home(&mut self, cx: &mut Context<Self>) {
        self.load_home_with(false, cx);
    }

    /// The avatar may have been changed, added or removed since the sign-in.
    pub(super) fn refresh_avatar(&mut self, cx: &mut Context<Self>) {
        self.fetch(
            false,
            cx,
            |c| c.current_user(),
            |this, r, _| {
                let Ok(user) = r else { return };
                if this.session.primary_image_tag != user.primary_image_tag {
                    this.session.primary_image_tag = user.primary_image_tag;
                    this.session.save();
                    crate::jellyfin::accounts::add(&mut this.accounts, &this.session);
                    crate::jellyfin::accounts::save(&this.accounts);
                }
            },
        );
    }

    /// `quiet`: a failure keeps the home already shown (background refresh) rather
    /// than showing the "server unreachable" page.
    pub(super) fn load_home_with(&mut self, quiet: bool, cx: &mut Context<Self>) {
        self.refresh_avatar(cx);
        let offline = self.offline.clone();
        self.fetch(
            false,
            cx,
            move |c| {
                // playback interrupted last time (app killed): finish it first
                crate::jellyfin::pending::flush_at_startup();
                // watched without the server: it has to know before it says what to resume
                let unsent = offline.has_unsent(c.session());
                if unsent {
                    let _ = offline.sync(&c);
                }
                // everything asked at once: one after the other, the requests take three times longer
                std::thread::scope(|s| {
                    if !unsent {
                        s.spawn(|| offline.sync(&c)); // (what was watched elsewhere)
                    }
                    let resume = s.spawn(|| c.resume(20));
                    let next_up = s.spawn(|| c.next_up(20));
                    let favorites = s.spawn(|| c.favorites(20));
                    let views = c.views()?;
                    let (latest, counts) = std::thread::scope(|s| {
                        let c = &c;
                        let latest: Vec<_> = views
                            .iter()
                            .filter(|v| matches!(v.collection_type.as_deref(), Some("movies" | "tvshows") | None))
                            .map(|v| s.spawn(move || Some((v.clone(), c.latest(&v.id, 20).ok()?))))
                            .collect();
                        let counts: Vec<_> = views
                            .iter()
                            .map(|v| s.spawn(move || Some((v.id.clone(), c.library_count(v).ok()?))))
                            .collect();
                        (
                            latest.into_iter().filter_map(|t| t.join().ok().flatten()).collect(),
                            counts.into_iter().filter_map(|t| t.join().ok().flatten()).collect(),
                        )
                    });
                    let resume = resume.join().map_err(|_| tr("requête interrompue", "request interrupted"))??;
                    let next_up = next_up.join().ok().and_then(|r| r.ok()).unwrap_or_default();
                    let favorites = favorites.join().ok().and_then(|r| r.ok()).unwrap_or_default();
                    Ok(Home { views, resume, next_up, favorites, latest, counts, loaded: true, error: None })
                })
            },
            move |this, r, cx| match r {
                Ok(h) => {
                    this.home = h;
                    this.retry_at = None;
                    this.open_start_page(cx);
                }
                Err(_) if quiet && this.home.loaded => {}
                Err(e) => {
                    this.home.error = Some(e);
                    this.schedule_retry(cx);
                }
            },
        );
    }

    /// Follows the server's news: the catalogue catches up as soon as something changes
    /// there (once no video plays: `idle`). Returns `true` when the news do not arrive
    /// (not connected): the catalogue is then polled every minute.
    /// The commands of other clients, received the same way, are passed on to the player.
    pub fn follow_server(&mut self, idle: bool, cx: &mut Context<Self>) -> bool {
        // what the client keeps of the catalogue, when no news tell that it changed
        const UNFOLLOWED: Duration = Duration::from_secs(5 * 60);
        let now = Instant::now();
        if idle && !self.was_idle {
            // a playback has just ended: the player asks for a refresh once the server knows
            self.news.changed_here(now);
            self.news.played = true;
        }
        self.was_idle = idle;
        let Some(live) = &self.live else { return true };
        let polled = !live.connected();
        let library = live.take_library_changed();
        self.news.add(library, live.take_user_data_changed(), now);
        for command in live.take_commands() {
            cx.emit(BrowseEvent::Remote(command));
        }
        if !polled {
            self.unfollowed_since = now;
        }
        if library || now.duration_since(self.unfollowed_since) >= UNFOLLOWED {
            self.unfollowed_since = now;
            if let Some(client) = &self.client {
                client.forget_catalogue();
            }
        }
        self.follow_groups(idle, cx);
        // (while a change made here is on its way, a refresh could still bring the old state)
        let idle = idle && !self.news.echoing(now);
        if idle && self.news.library && self.refreshed_at.elapsed() >= REFRESH_EVERY {
            self.refresh(cx);
        } else if idle && self.news.user_data && self.progress_at.elapsed() >= REFRESH_EVERY {
            self.refresh_user_data(cx);
        }
        polled
    }

    /// Watched marks, resume points or favorites changed elsewhere: only the rows made of them
    /// and the title on display are loaded again.
    pub(super) fn refresh_user_data(&mut self, cx: &mut Context<Self>) {
        self.progress_at = Instant::now();
        self.news.user_data = false;
        if !self.home.loaded {
            return; // (the home is on its way, or cannot be reached)
        }
        let offline = self.offline.clone();
        self.fetch(
            false,
            cx,
            move |c| {
                // (what was watched elsewhere, for the downloads)
                let _ = offline.sync(&c);
                std::thread::scope(|s| {
                    let next_up = s.spawn(|| c.next_up(20));
                    let favorites = s.spawn(|| c.favorites(20));
                    let resume = c.resume(20)?;
                    Ok((resume, next_up.join().ok().and_then(|r| r.ok()), favorites.join().ok().and_then(|r| r.ok())))
                })
            },
            |this, r, cx| {
                let Ok((resume, next_up, favorites)) = r else { return };
                let home = &mut this.home;
                for (row, fresh) in
                    [(&mut home.resume, Some(resume)), (&mut home.next_up, next_up), (&mut home.favorites, favorites)]
                {
                    // (a failure keeps what is shown)
                    if let Some(fresh) = fresh {
                        *row = fresh;
                    }
                }
                this.show_offline_progress(cx);
            },
        );
        self.refresh_title(cx);
    }

    /// Reloads the home and the displayed page without emptying them: new series and
    /// episodes, watched marks, resume points appear without leaving the page, which
    /// keeps its scroll position. Called after a playback, when the window comes back
    /// to the front, and every minute while the catalogue is shown without the server's news.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.show_offline_progress(cx);
        // with the server's news, nothing else needs to be asked for between two of them
        const WHOLE_EVERY: Duration = Duration::from_secs(10 * 60);
        if self.client.is_none() || self.refreshed_at.elapsed() < REFRESH_EVERY {
            return;
        }
        let followed = self.live.as_ref().is_some_and(|l| l.connected());
        let whole = self.news.library || self.news.played || self.refreshed_at.elapsed() >= WHOLE_EVERY;
        if followed && self.home.loaded && !whole {
            if self.progress_at.elapsed() >= REFRESH_EVERY {
                self.refresh_user_data(cx);
            }
            return;
        }
        self.refreshed_at = Instant::now();
        self.progress_at = self.refreshed_at;
        self.news = News { echo_until: self.news.echo_until, ..Default::default() };
        self.load_home_with(true, cx);
        self.mark_grids_stale();
        self.check_downloads(cx);
        cx.notify();
        if let Some(Page::Library { items, loading: false, .. }) = self.stack.last()
            && items.is_empty()
        {
            self.reload_library(cx);
        }
        self.refresh_title(cx);
    }

    /// Reloads the page of a title, if one is displayed, without emptying it.
    pub(super) fn refresh_title(&mut self, cx: &mut Context<Self>) {
        match self.stack.last() {
            Some(Page::Series { .. }) => self.reload_series(true, cx),
            Some(Page::Detail { item, .. }) => {
                let id = item.id.clone();
                self.fetch(
                    true,
                    cx,
                    move |c| c.item(&id),
                    |this, r, cx| {
                        if let (Ok(full), Some(Page::Detail { item, tint, .. })) = (r, this.stack.last_mut()) {
                            *tint = view::tint_of(&full);
                            *item = full;
                            this.show_offline_progress(cx);
                        }
                    },
                );
            }
            // (search results: left as they are, rerunning would scroll back to the top)
            Some(
                Page::Library { .. }
                | Page::Search(_)
                | Page::Person { .. }
                | Page::Downloads
                | Page::SyncPlay
                | Page::Local
                | Page::Prefs,
            )
            | None => {}
        }
    }

    /// Reloads the series page on display without emptying it. `follow`: the season shown
    /// moves on with the next episode to watch.
    pub(super) fn reload_series(&mut self, follow: bool, cx: &mut Context<Self>) {
        let Some(Page::Series { series, seasons, season, next_up, .. }) = self.stack.last() else { return };
        let id = series.id.clone();
        let season_id = seasons.get(*season).map(|s| s.id.clone());
        // the season shown is the one of the next episode (not picked by hand):
        // it follows if the next episode is now in another season
        let follows_next =
            follow && next_up.as_ref().is_some_and(|n| n.season_id.is_some() && n.season_id == season_id);
        self.fetch(
            true,
            cx,
            move |c| {
                let full = c.item(&id)?;
                let seasons = c.seasons(&id)?;
                let next = c.series_next_up(&id).ok().flatten();
                let eps = match &season_id {
                    Some(s) => Some(c.episodes(&id, s)?),
                    None => None,
                };
                Ok((full, seasons, next, eps, season_id))
            },
            move |this, r, cx| {
                let Some(Page::Series { series, seasons, season, episodes, next_up, loading, tint, .. }) =
                    this.stack.last_mut()
                else {
                    return;
                };
                if seasons.is_empty() {
                    return; // the page's first load is still on its way
                }
                let Ok((full, new_seasons, next, eps, season_id)) = r else {
                    *loading = false;
                    return;
                };
                *tint = view::tint_of(&full);
                *series = full;
                *next_up = next;
                let active = seasons.get(*season).map(|s| s.id.clone());
                let next = next_up.as_ref().and_then(|n| n.season_id.as_deref()).filter(|_| follows_next);
                let (index, own) = season_after_reload(&new_seasons, active.as_deref(), season_id.as_deref(), next);
                *seasons = new_seasons;
                *season = index;
                match eps {
                    Some(eps) if own => {
                        *episodes = eps;
                        *loading = false;
                    }
                    _ => this.load_episodes(cx),
                }
            },
        );
    }

    pub(super) fn push(&mut self, page: Page, cx: &mut Context<Self>) {
        self.close_filters(cx);
        self.leave_page();
        self.stack.push(page);
        self.reset_page_scroll();
        cx.notify();
    }

    /// The grids, even under another page, date from before a change of the catalogue: only
    /// what they show is loaded again.
    pub(super) fn mark_grids_stale(&mut self) {
        for page in &mut self.stack {
            if let Page::Library { items, stale, exhausted, .. } = page {
                *stale = (0..items.len().div_ceil(PAGE as usize)).collect();
                *exhausted = false;
            }
        }
        if let Some(client) = &self.client {
            client.forget_playlist();
        }
    }

    /// Previous page. Returns `false` if we were already on the home.
    pub fn back(&mut self, cx: &mut Context<Self>) -> bool {
        if self.adding {
            self.cancel_adding(cx);
            return true;
        }
        if self.stack.pop().is_none() {
            return false;
        }
        self.leave_page();
        // (the page that was loading when the grid was left has been given up)
        if matches!(self.stack.last(), Some(Page::Library { loading: true, .. })) {
            self.load_library_page(cx);
        }
        if matches!(self.stack.last(), Some(Page::Library { filters_loading: true, .. })) {
            self.load_filters(cx);
        }
        match self.stack.last() {
            // (left before its seasons came: they have been given up too)
            Some(Page::Series { series, seasons, loading: true, .. }) if seasons.is_empty() => {
                let id = series.id.clone();
                self.load_series(id, cx);
            }
            // (an episode may have been watched or marked on the page just left)
            _ => self.reload_series(true, cx),
        }
        cx.notify();
        true
    }

    pub(super) fn open_library(&mut self, lib: Item, cx: &mut Context<Self>) {
        if crate::prefs::get().last_library.as_deref() != Some(lib.id.as_str()) {
            crate::prefs::update(|p| p.last_library = Some(lib.id.clone()));
        }
        self.reset_grid_scroll();
        self.push(
            Page::Library {
                lib,
                items: Vec::new(),
                total: 0,
                loading: true,
                load_error: None,
                exhausted: false,
                query: LibraryQuery::default(),
                filters: QueryFilters::default(),
                filters_loading: true,
                filters_open: false,
                stale: Default::default(),
            },
            cx,
        );
        self.load_library_page(cx);
        self.load_filters(cx);
    }

    /// Asks what the displayed library can be filtered on.
    pub(super) fn load_filters(&mut self, cx: &mut Context<Self>) {
        let Some(Page::Library { lib, .. }) = self.stack.last() else { return };
        let lib = lib.clone();
        self.fetch(
            true,
            cx,
            move |c| c.library_filters(&lib),
            |this, r, _| {
                if let Some(Page::Library { filters, filters_loading, .. }) = this.stack.last_mut() {
                    *filters_loading = false;
                    if let Ok(f) = r {
                        *filters = f;
                    }
                }
            },
        );
    }

    /// Opens the filters panel of the displayed library, or closes it.
    pub(super) fn toggle_filters(&mut self, cx: &mut Context<Self>) {
        if let Some(Page::Library { filters_open, .. }) = self.stack.last_mut() {
            *filters_open = !*filters_open;
            cx.notify();
        }
    }

    /// Closes what is open over the page: the menu of a card, or the filters panel. Returns
    /// `false` if nothing was.
    pub fn close_filters(&mut self, cx: &mut Context<Self>) -> bool {
        if self.close_card_menu(cx) {
            return true;
        }
        let Some(Page::Library { filters_open, .. }) = self.stack.last_mut() else { return false };
        cx.notify();
        std::mem::take(filters_open)
    }

    /// Changes the filters of the displayed library: it is reloaded only if they do change.
    pub(super) fn set_filters(&mut self, change: impl FnOnce(&mut LibraryQuery), cx: &mut Context<Self>) {
        let Some(Page::Library { query, .. }) = self.stack.last() else { return };
        let mut new = query.clone();
        change(&mut new);
        if new != *query {
            self.set_library_query(|q| *q = new, cx);
        }
    }

    /// Changes the sort or filters of the displayed library and reloads it.
    pub(super) fn set_library_query(&mut self, change: impl FnOnce(&mut LibraryQuery), cx: &mut Context<Self>) {
        let Some(Page::Library { items, total, query, stale, filters_loading, .. }) = self.stack.last_mut() else {
            return;
        };
        let filters_loading = *filters_loading;
        change(query);
        items.clear();
        stale.clear();
        self.grid_scroll.0.borrow().base_handle.set_offset(gpui::Point::default());
        *total = 0;
        self.leave_page(); // ignore pages still on their way for the old query
        self.load_library_page(cx);
        if filters_loading {
            self.load_filters(cx); // (given up with them)
        }
        cx.notify();
    }

    /// Loads the next page of the displayed library.
    pub(super) fn load_library_page(&mut self, cx: &mut Context<Self>) {
        let Some(Page::Library { lib, items, query, loading, load_error, exhausted, .. }) = self.stack.last_mut()
        else {
            return;
        };
        let (lib, start, query) = (lib.clone(), items.len() as u32, query.clone());
        *loading = true;
        *load_error = None;
        *exhausted = false;
        self.fetch_long(
            true,
            cx,
            move |c, stop| c.library_until(&lib, &query, start, query.page_size(PAGE), stop),
            |this, r, _| {
                if let Some(Page::Library { items, total, loading, load_error, exhausted, .. }) = this.stack.last_mut()
                {
                    *loading = false;
                    match r {
                        Ok(r) => {
                            *total = r.total_record_count;
                            *exhausted = !append_titles(items, r.items);
                        }
                        Err(e) => *load_error = Some(e),
                    }
                }
            },
        );
    }

    /// The titles `shown` are on screen: those loaded before the last change of the
    /// catalogue are loaded again, in place. If titles were added, removed or moved, the
    /// whole grid is (`reload_library`). Those that came in one go are asked for one by one
    /// instead: the same request would shuffle them again (random order), or look through
    /// the whole library (HDR).
    pub(super) fn refresh_shown(&mut self, shown: std::ops::Range<usize>, cx: &mut Context<Self>) {
        let Some(Page::Library { lib, items, query, stale, .. }) = self.stack.last_mut() else { return };
        if shown.is_empty() || stale.is_empty() {
            return;
        }
        let page = PAGE as usize;
        let blocks: Vec<usize> = (shown.start / page..=(shown.end - 1) / page).filter(|b| stale.remove(b)).collect();
        if query.in_one_go() {
            let ids: Vec<Vec<String>> = blocks
                .iter()
                .filter_map(|b| items.chunks(page).nth(*b))
                .map(|block| block.iter().map(|i| i.id.clone()).collect())
                .collect();
            for ids in ids {
                self.fetch(
                    true,
                    cx,
                    move |c| c.items(&ids),
                    |this, r, _| {
                        if let (Ok(fresh), Some(Page::Library { items, .. })) = (r, this.stack.last_mut()) {
                            replace_titles(items, fresh);
                        }
                    },
                );
            }
            return;
        }
        let (lib, query) = (lib.clone(), query.clone());
        for block in blocks {
            let (lib, query) = (lib.clone(), query.clone());
            self.fetch(
                true,
                cx,
                move |c| c.library(&lib, &query, block as u32 * PAGE, PAGE),
                move |this, r, cx| {
                    let Ok(r) = r else { return };
                    let Some(Page::Library { items, total, .. }) = this.stack.last_mut() else { return };
                    if *total != r.total_record_count || !replace_block(items, block * page, r.items) {
                        this.reload_library(cx);
                    }
                },
            );
        }
    }

    /// Loads again every title of the grid loaded so far, and the filters offered.
    pub(super) fn reload_library(&mut self, cx: &mut Context<Self>) {
        let Some(Page::Library { lib, items, query, stale, .. }) = self.stack.last_mut() else { return };
        stale.clear();
        let n = (items.len() as u32).max(query.page_size(PAGE));
        let (lib, query) = (lib.clone(), query.clone());
        self.fetch_long(
            true,
            cx,
            move |c, stop| c.library_until(&lib, &query, 0, n, stop),
            move |this, r, _| {
                let Some(Page::Library { items, total, load_error, exhausted, .. }) = this.stack.last_mut() else {
                    return;
                };
                let r = match r {
                    Ok(r) => r,
                    Err(e) => {
                        // (titles are shown: they stay, the next refresh tries again)
                        if items.is_empty() {
                            *load_error = Some(e);
                        }
                        return;
                    }
                };
                (*load_error, *exhausted) = (None, false);
                // pages loaded meanwhile by scrolling are kept after the fresh ones
                let tail = if items.len() > n as usize { items.split_off(n as usize) } else { Vec::new() };
                *items = r.items;
                if !tail.is_empty() {
                    append_titles(items, tail);
                }
                *total = r.total_record_count;
            },
        );
        self.load_filters(cx);
    }
}
