//! Title, person, and subtitle quote search.

use super::*;

impl Browser {
    /// Runs the search 250 ms after the last keystroke.
    pub(super) fn search_soon(&mut self, cx: &mut Context<Self>) {
        self.search_seq += 1;
        let seq = self.search_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            let _ = this.update(cx, |this, cx| {
                if this.search_seq == seq {
                    this.run_search(cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |f, cx| f.set_text("", cx));
        if let Some(page) = self.search_results() {
            *page = SearchPage::default();
        }
        self.search.update(cx, |field, cx| field.focus(window, cx));
        cx.notify();
    }

    /// The search page, even under the page of one of its results.
    pub(super) fn search_results(&mut self) -> Option<&mut SearchPage> {
        self.stack.iter_mut().find_map(|p| if let Page::Search(s) = p { Some(s) } else { None })
    }

    /// The search page, if `term` is still what is searched for (late answers are dropped).
    pub(super) fn search_results_for(&mut self, term: &str, cx: &Context<Self>) -> Option<&mut SearchPage> {
        if self.search.read(cx).text.trim() != term {
            return None;
        }
        self.search_results()
    }

    /// Searches for the titles, the people and the lines of dialogue, each shown as soon as it arrives.
    pub(super) fn run_search(&mut self, cx: &mut Context<Self>) {
        // (Enter: the search awaiting the pause after the last keystroke is this one)
        self.search_seq += 1;
        let term = self.search.read(cx).text.trim().to_string();
        self.run_quote_search(&term, cx);
        let Some(page) = self.search_results() else { return };
        if term.is_empty() {
            *page = SearchPage::default();
            cx.notify();
            return;
        }
        page.loading = true;
        page.loading_people = true;
        let asked = term.clone();
        self.fetch(false, cx, move |c| c.search(&asked, 60), {
            let term = term.clone();
            move |this, r, cx| {
                let Some(page) = this.search_results_for(&term, cx) else { return };
                page.loading = false;
                page.results = r.unwrap_or_default();
                if matches!(this.stack.last(), Some(Page::Search(_))) {
                    this.reset_page_scroll(); // new results: back to the top
                }
            }
        });
        let asked = term.clone();
        self.fetch(
            false,
            cx,
            move |c| c.search_people(&asked, 20),
            move |this, r, cx| {
                let Some(page) = this.search_results_for(&term, cx) else { return };
                page.loading_people = false;
                page.people = r.unwrap_or_default();
                this.scroll_handle("people").set_offset(gpui::Point::default());
            },
        );
    }

    /// Searches for the lines of dialogue, if the server can; asks it first if need be. Nothing
    /// of it is ever an error on screen, nor the end of the session: the section is just absent.
    pub(super) fn run_quote_search(&mut self, term: &str, cx: &mut Context<Self>) {
        if self.client.is_none() {
            return;
        }
        if self.quote_search == QuoteSearch::Unknown {
            self.quote_search = QuoteSearch::Asking;
            self.fetch(
                false,
                cx,
                |c| Ok(c.quotes_supported()),
                |this, r, cx| {
                    this.quote_search = r.ok().flatten().map_or(QuoteSearch::Unknown, QuoteSearch::Known);
                    // the search on screen was waiting for it
                    if this.quote_search == QuoteSearch::Known(true) {
                        let term = this.search.read(cx).text.trim().to_string();
                        this.run_quote_search(&term, cx);
                    }
                },
            );
        }
        let wanted = self.quote_search == QuoteSearch::Known(true) && quotes::is_searchable(term);
        let Some(page) = self.search_results() else { return };
        page.loading_quotes = wanted;
        if !wanted {
            page.quotes.clear();
            return;
        }
        let term = term.to_string();
        let asked = term.clone();
        self.fetch(
            false,
            cx,
            move |c| Ok(c.search_quotes(&asked, QUOTES).unwrap_or_default()),
            move |this, r, cx| {
                let Some(page) = this.search_results_for(&term, cx) else { return };
                page.loading_quotes = false;
                page.quotes = r.unwrap_or_default();
                this.scroll_handle("quotes").set_offset(gpui::Point::default());
            },
        );
    }

    pub(super) fn play(&mut self, item: Item, start: f64, cx: &mut Context<Self>) {
        self.play_version(item, None, start, cx);
    }

    /// Plays the version `source` of `item` (its first one when `None`).
    pub(super) fn play_version(&mut self, item: Item, source: Option<String>, start: f64, cx: &mut Context<Self>) {
        self.card_menu = None;
        // (what it reads is needed now: leaving the card must not stop it)
        self.warming = None;
        cx.emit(BrowseEvent::Play { item: Box::new(item), source, start });
    }

    pub(super) fn set_played(&mut self, item: &Item, played: bool, cx: &mut Context<Self>) {
        let id = item.id.clone();
        // one request at a time per item: two could reach the server in the wrong order
        if !self.marking.insert(id.clone()) {
            return;
        }
        self.action_error = None;
        self.news.changed_here(Instant::now());
        // a downloaded title: recorded here first, the server may be out of reach
        let recorded = self.offline.record_played(&self.session, &id, played);
        self.show_offline_progress(cx);
        let before = self.home.before(item);
        self.home.mark_played(&id, played);
        cx.notify();
        let (offline, session) = (self.offline.clone(), self.session.clone());
        let (kept, marked) = (recorded.is_some(), id.clone());
        if self.client.is_none() {
            self.marking.remove(&marked); // (no answer will come: recorded here only)
            return;
        }
        self.fetch(
            false,
            cx,
            move |c| {
                c.set_played(&id, played)?;
                if let Some(progress) = recorded {
                    offline.mark_synced(&session, &id, &progress);
                }
                c.item(&id)
            },
            move |this, r, cx| {
                this.marking.remove(&marked);
                this.news.changed_here(Instant::now());
                // (a downloaded title keeps its mark here, sent later)
                match &r {
                    // (a refresh under way may have brought the old mark back)
                    Ok(_) => this.home.mark_played(&marked, played),
                    Err(_) if kept => {}
                    Err(e) => {
                        this.show_action_error(e.clone());
                        this.home.restore(before);
                    }
                }
                if let Ok(full) = r {
                    match this.stack.last_mut() {
                        Some(Page::Detail { item, .. }) if item.id == full.id => *item = full,
                        // an episode marked from its row: shown at once, then the counts and
                        // the next episode, without leaving the season
                        Some(Page::Series { episodes, .. }) => {
                            if let Some(e) = episodes.iter_mut().find(|e| e.id == full.id) {
                                *e = full;
                            }
                            this.reload_series(false, cx);
                        }
                        _ => {}
                    }
                }
                this.load_home_with(true, cx);
            },
        );
    }

    /// Tells, on the page of a title, that a change made there did not reach the server.
    pub(super) fn show_action_error(&mut self, error: String) {
        if matches!(self.stack.last(), Some(Page::Detail { .. } | Page::Series { .. })) {
            self.action_error = Some(error);
        }
    }

    /// Adds an item to the favorites, or removes it: shown at once, undone if the server
    /// refuses.
    pub(super) fn set_favorite(&mut self, item: &Item, favorite: bool, cx: &mut Context<Self>) {
        // one request at a time per item: two could reach the server in the wrong order
        if !self.favoriting.insert(item.id.clone()) {
            return;
        }
        self.show_favorite(item, favorite);
        cx.notify();
        let (item, item_id) = (item.clone(), item.id.clone());
        self.fetch(
            false,
            cx,
            move |c| c.set_favorite(&item_id, favorite),
            move |this, r, cx| {
                this.favoriting.remove(&item.id);
                this.news.changed_here(Instant::now());
                // (also when it worked: a refresh under way may have brought the old mark back)
                this.show_favorite(&item, if r.is_ok() { favorite } else { !favorite });
                if r.is_ok() {
                    this.mark_grids_stale();
                    this.load_home_with(true, cx);
                }
            },
        );
    }

    /// Favorite mark of an item, on the home and on the pages open on it.
    pub(super) fn show_favorite(&mut self, marked: &Item, favorite: bool) {
        self.home.mark_favorite(marked, favorite);
        for page in &mut self.stack {
            if let Page::Detail { item, .. } | Page::Series { series: item, .. } = page
                && item.id == marked.id
            {
                item.user_data.get_or_insert_default().is_favorite = favorite;
            }
        }
    }
}
