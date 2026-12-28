//! Offline downloads and unreachable-server retry handling.

use super::*;

impl Browser {
    /// Retries the home in 15 s (countdown displayed).
    pub(super) fn schedule_retry(&mut self, cx: &mut Context<Self>) {
        const DELAY: Duration = Duration::from_secs(15);
        let at = Instant::now() + DELAY;
        self.retry_at = Some(at);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let go = this.update(cx, |this, cx| {
                    if this.retry_at != Some(at) {
                        return None; // cancelled or replaced
                    }
                    cx.notify(); // countdown
                    Some(Instant::now() >= at)
                });
                match go {
                    Ok(Some(true)) => {
                        let _ = this.update(cx, |this, cx| this.retry_now(cx));
                        return;
                    }
                    Ok(Some(false)) => {}
                    _ => return,
                }
            }
        })
        .detach();
    }

    pub(super) fn retry_now(&mut self, cx: &mut Context<Self>) {
        self.retry_at = None;
        self.home.error = None;
        self.home.loaded = false;
        self.load_home(cx);
        cx.notify();
    }

    /// Marks a whole season as watched (or unwatched), then reloads the series.
    pub(super) fn set_season_played(&mut self, season_id: String, played: bool, cx: &mut Context<Self>) {
        if self.client.is_none() || !self.marking.insert(season_id.clone()) {
            return;
        }
        self.action_error = None;
        self.news.changed_here(Instant::now());
        let marked = season_id.clone();
        // (not bound to the page: the change is made even if it is left)
        self.fetch(
            false,
            cx,
            move |c| c.set_played(&season_id, played),
            move |this, r, cx| {
                this.marking.remove(&marked);
                this.news.changed_here(Instant::now());
                match r {
                    Ok(()) => {
                        this.reload_series(false, cx);
                        this.load_home_with(true, cx);
                    }
                    Err(e) => this.show_action_error(e),
                }
            },
        );
    }

    /// Title of the displayed page (window title bar).
    pub fn page_title(&self) -> String {
        if self.adding || (self.client.is_none() && !self.local_only) {
            return tr("Connexion", "Sign in").into();
        }
        if self.home.error.is_some() && self.stack.is_empty() {
            return tr("Serveur injoignable", "Server unreachable").into();
        }
        match self.stack.last() {
            None => tr("Accueil", "Home").into(),
            Some(Page::Library { lib, .. }) => lib.name.clone(),
            Some(Page::Series { series, .. }) => series.name.clone(),
            Some(Page::Detail { item, .. }) => item.name.clone(),
            Some(Page::Person { person, .. }) => person.name.clone(),
            Some(Page::Search(_)) => tr("Rechercher", "Search").into(),
            Some(Page::Downloads) => tr("Téléchargements", "Downloads").into(),
            Some(Page::SyncPlay) => "SyncPlay".into(),
            Some(Page::Local) => tr("Fichiers locaux", "Local files").into(),
            Some(Page::Prefs) => tr("Préférences", "Preferences").into(),
        }
    }

    // ------------------------------------------------------------ downloads

    pub fn offline(&self) -> &Offline {
        &self.offline
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    /// The title on this computer, if its file is still there: the version `source`, any
    /// without it.
    pub fn downloaded(&self, item_id: &str, source: Option<&str>) -> Option<Download> {
        self.offline.find(&self.session, item_id, source).filter(|d| d.file_path.is_file())
    }

    /// The server cannot be asked anything for now.
    pub(super) fn is_offline(&self) -> bool {
        self.client.is_none() || self.home.error.is_some()
    }

    pub(super) fn show_downloads(&mut self, cx: &mut Context<Self>) {
        self.offline_error = None;
        self.check_downloads(cx);
        self.stack.push(Page::Downloads);
        self.watch_downloads(cx);
    }

    /// The page of a title shows what was watched here, even if the server does not know yet.
    pub(super) fn show_offline_progress(&mut self, cx: &mut Context<Self>) {
        let Some(Page::Detail { item, .. }) = self.stack.last_mut() else { return };
        let before = (item.resume_secs(), item.played());
        self.offline.overlay(&self.session, item);
        if (item.resume_secs(), item.played()) != before {
            cx.notify();
        }
    }

    /// Looks in the background for the files of the downloads: one may have been deleted by
    /// something else.
    pub(super) fn check_downloads(&mut self, cx: &mut Context<Self>) {
        let offline = self.offline.clone();
        let checked = self.workers.run(move || offline.check_files());
        cx.spawn(async move |this, cx| {
            if checked.await == Ok(true) {
                let _ = this.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
    }

    pub(super) fn start_download(&mut self, item: &Item, source_id: &str, cx: &mut Context<Self>) {
        let Some(client) = self.client() else { return };
        self.offline.start(&client, item, source_id);
        self.watch_downloads(cx);
        cx.notify();
    }

    pub(super) fn cancel_download(&mut self, key: &Key, cx: &mut Context<Self>) {
        self.offline.cancel(key);
        cx.notify();
    }

    pub(super) fn delete_download(&mut self, key: &Key, cx: &mut Context<Self>) {
        self.offline_error = None;
        // hidden at once; its files (gigabytes) and the index are changed in the background
        self.offline.delete_soon(key);
        let (offline, key) = (self.offline.clone(), key.clone());
        let deleted = self.workers.run(move || offline.delete(&key));
        cx.spawn(async move |this, cx| {
            if let Ok(Err(e)) = deleted.await {
                let _ = this.update(cx, |this, cx| {
                    this.offline_error = Some(e.clone());
                    this.show_action_error(e);
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// Redraws twice a second as long as a download is under way.
    pub(super) fn watch_downloads(&mut self, cx: &mut Context<Self>) {
        if self.watching_downloads || !self.offline.busy() {
            return;
        }
        self.watching_downloads = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                let busy = this.update(cx, |this, cx| {
                    // (one last time once they are all over)
                    cx.notify();
                    this.watching_downloads = this.offline.busy();
                    this.watching_downloads
                });
                if !busy.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    pub fn client_for_playback(&self) -> Option<Client> {
        self.client.clone()
    }
}
