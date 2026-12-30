//! Starting Jellyfin streams, pre-warming next episodes, and playback reporting setup.

use super::*;

impl Player {
    /// Plays `item` from `start` seconds, at the preferred quality. The full record is
    /// re-read first (file, tracks), then the stream is prepared (transcoding if needed).
    /// `source_id`: version to play (see `Item::source`).
    /// In a SyncPlay group, asks the server to play it for everyone instead.
    pub(in crate::player) fn play_jellyfin(
        &mut self,
        item: Item,
        source_id: Option<String>,
        start: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.play_with_tracks(item, source_id, start, Asked::default(), window, cx);
    }

    /// `play_jellyfin`, with the tracks `asked` for (a group chooses its own).
    pub(in crate::player) fn play_with_tracks(
        &mut self,
        item: Item,
        source_id: Option<String>,
        start: f64,
        asked: Asked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.launch_for_group(&item, source_id.clone(), start, cx) {
            self.open_jellyfin(item, source_id, start, asked, window, cx);
        }
    }

    /// `play_with_tracks`, on this player only.
    pub(in crate::player) fn open_jellyfin(
        &mut self,
        item: Item,
        source_id: Option<String>,
        start: f64,
        asked: Asked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.opening_rate = None;
        let Some(opening) = self.opening(item.clone(), source_id.clone(), start, asked, cx) else { return };
        let client = opening.client.clone();
        // (prepared already, or almost, if its card was shown)
        let early = self.next_up.take().filter(|n| n.is(&opening)).map(|n| n.ready);
        // (asked for by its id alone: the name is not known yet)
        let loading = if item.name.is_empty() {
            tr("Chargement…", "Loading…").into()
        } else {
            trf!("Chargement de « {} »…", "Loading “{}”…", item.name)
        };
        self.osd(loading, cx);
        // one episode after another: no catalogue in between
        self.preparing = self.jellyfin.is_some();
        self.play_seq += 1;
        let seq = self.play_seq;
        self.opening = Some(seq);
        // mpv's render context is created while the server prepares the stream
        self.idle_ticks = 0;
        if let Some(m) = &self.mpv {
            m.prepare_render();
        }
        let retry = Retry::Jellyfin(Box::new(item), source_id, start, asked);
        cx.spawn_in(window, async move |this, cx| {
            let early = match early {
                Some(ready) => ready.await.ok(),
                None => None,
            };
            let r = match early {
                Some(prepared) => Ok(prepared),
                None => cx.background_executor().spawn(async move { opening.resolve() }).await,
            };
            let _ = this.update_in(cx, |this, window, cx| match r {
                _ if this.play_seq != seq => {} // closed, or another title asked for meanwhile
                Ok((full, source, stream, local)) => {
                    this.opening = None;
                    this.chained = std::mem::take(&mut this.preparing);
                    this.start_stream(client, full, source, stream, local, start, window, cx)
                }
                Err(e) => {
                    this.opening = None;
                    this.preparing = false;
                    // the previous episode is closed on the server (watched mark)
                    this.stop_jellyfin(cx);
                    this.error = Some(e.into());
                    this.retry = Some(retry);
                    this.lost_group();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// `None` if nothing can be played (signed out).
    pub(super) fn opening(
        &self,
        item: Item,
        source_id: Option<String>,
        start: f64,
        asked: Asked,
        cx: &Context<Self>,
    ) -> Option<Opening> {
        let browser = self.browser.read(cx);
        let local = browser.downloaded(&item.id, source_id.as_deref());
        let client = match browser.client_for_playback() {
            Some(c) => c,
            // signed out: what is on this computer can still be played
            None if local.is_some() => Client::new(browser.session().clone()),
            None => return None,
        };
        let key = OpeningKey {
            item_id: item.id.clone(),
            source_id,
            start,
            quality: self.jellyfin_quality,
            carry: self.carry.clone(),
            asked,
            local: local.is_some(),
        };
        Some(Opening { client, offline: browser.offline().clone(), item, local, key })
    }

    /// Prepares the next episode while its card shows: it starts sooner. (not in a group: the
    /// server says what everyone plays, and from where)
    pub(super) fn prepare_next(&mut self, cx: &mut Context<Self>) {
        let Some(next) = self.jellyfin.as_ref().and_then(|j| j.next_episode.clone()) else { return };
        if self.sync.is_some() {
            return;
        }
        let start = start_of(&next);
        let Some(opening) = self.opening(next, None, start, Asked::default(), cx) else { return };
        if self.next_up.as_ref().is_some_and(|n| n.is(&opening)) {
            return; // the card shows again
        }
        let (client, key) = (opening.client.clone(), opening.key.clone());
        let c = client.clone();
        let ready = cx.background_executor().spawn(async move {
            let prepared = opening.resolve()?;
            let (item, source, stream, _) = &prepared;
            if stream.transcoded.is_none() && !stream.local {
                // the server reads the start of the file from its disk ahead of time
                let (item, source) = (item.clone(), source.id.clone());
                std::thread::spawn(move || c.warm_up(&item, Some(&source), start, &AtomicBool::new(false)));
            }
            Ok(prepared)
        });
        self.next_up = Some(NextUp { client, key, since: Instant::now(), ready });
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn start_stream(
        &mut self,
        client: Client,
        item: Item,
        source: MediaSource,
        mut stream: Stream,
        local: Option<(Offline, Download)>,
        start: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(m) = self.mpv.clone() else { return };
        self.stop_jellyfin(cx);
        // (a new playback: its own end may chain on again, even for an episode already seen)
        self.autoplayed_for = None;
        self.clear_frame(window, cx);
        let anime = if local.is_some() { stream.anime } else { self.anime.get(&item).unwrap_or(false) };
        let category = if anime { crate::shaders::Category::Anime } else { crate::shaders::Category::Other };
        self.apply_playback_prefs(&m, category, window, cx);
        let (loaded_gen, restart_gen) = (m.state().file_gen, m.state().restart_gen);
        self.ended_naturally = false;
        // (for a group: paused until everyone is ready)
        let grouped = self.opens_for_group();
        if let Some(rate) = self.opening_rate.take().filter(|_| !grouped) {
            m.set_f64("speed", rate);
        }
        if let Err(e) = load_into(&m, &item, &stream, start, grouped) {
            self.error = Some(trf!("mpv : {e}", "mpv: {e}").into());
            self.retry = Some(Retry::Jellyfin(
                Box::new(item),
                Some(source.id),
                start,
                Asked { audio: stream.pick.audio, subtitle: Some(stream.pick.subtitle.unwrap_or(NO_SUBTITLE)) },
            ));
            self.lost_group();
            cx.notify();
            return;
        }
        self.error = None;
        self.retry = None;
        self.mark_loading();
        if grouped {
            self.opened_for_group(restart_gen);
        }
        let report = self.new_report(&item, &source, &stream, start);
        self.send_start(&client, &report);
        let (trickplay, trickplay_task) = self.start_trickplay(&client, &item, &source, window, cx);
        if let Some((offline, _)) = &local {
            let (offline, id) = (offline.clone(), item.id.clone());
            self.disk.run(move || offline.set_playing(Some(&id)));
        } else {
            self.find_segments(&client, &item, &source, cx);
            self.find_library(&client, &item, cx);
        }
        self.find_next_episode(&client, &item, cx);
        self.jellyfin = Some(JellyfinPlayback {
            client,
            item,
            source,
            local,
            transcoded: stream.transcoded,
            transcoded_audio: stream.audio,
            burned: stream.burned,
            _relay: stream.relay.take(),
            sub_urls: stream.subtitles.iter().cloned().collect(),
            requested_subs: Default::default(),
            sub_by_hand: false,
            position_frozen: false,
            no_picture: None,
            post_load: PostLoad {
                loaded_gen,
                done: false,
                audio: stream.pick.audio,
                sub: stream.pick.subtitle.map_or(SubChoice::Off, SubChoice::Track),
            },
            frozen: false,
            reload_seq: 0,
            pending: None,
            fallback_tried: false,
            stopped: false,
            report,
            last_report: Instant::now(),
            last_pos: start,
            trickplay,
            segments: std::mem::take(&mut stream.segments),
            next_episode: stream.next_episode.take(),
            up_next: UpNext::default(),
            up_next_at: Instant::now(),
            shown_segment: None,
            skipped: Skipped::default(),
            _trickplay_task: trickplay_task,
        });
        self.close_menu();
        self.poke(cx);
        cx.notify();
    }

    /// Asks the server something about the title that has just started, while it already
    /// plays. `apply` gets the answer, unless it is no longer the title playing.
    pub(super) fn ask_for_playback<T: Send + 'static>(
        &self,
        cx: &mut Context<Self>,
        ask: impl FnOnce() -> T + Send + 'static,
        apply: impl FnOnce(&mut Self, T) + 'static,
    ) {
        let seq = self.play_seq;
        cx.spawn(async move |this, cx| {
            let answer = cx.background_executor().spawn(async move { ask() }).await;
            let _ = this.update(cx, |this, cx| {
                if this.play_seq == seq && this.jellyfin.is_some() {
                    apply(this, answer);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Intro, credits, recap. Optional: without a detection plugin, there are none.
    pub(super) fn find_segments(&self, client: &Client, item: &Item, source: &MediaSource, cx: &mut Context<Self>) {
        // (a version is an item of its own for the server: its cut has its own timings)
        let timed = if item.media_sources.len() > 1 { source.id.clone() } else { item.id.clone() };
        let c = client.clone();
        self.ask_for_playback(
            cx,
            move || c.media_segments(&timed).unwrap_or_default(),
            |this, segments| {
                if let Some(j) = &mut this.jellyfin {
                    j.segments = segments;
                }
            },
        );
    }

    /// Anime library or not: the shaders of the other kind, set meanwhile, are replaced.
    pub(super) fn find_library(&self, client: &Client, item: &Item, cx: &mut Context<Self>) {
        if self.anime.get(item).is_some() {
            return; // already set when the stream was opened
        }
        let (c, id, item) = (client.clone(), item.id.clone(), item.clone());
        let ask = move || {
            let anime = c.in_anime_library(&id);
            // ("no" is also what a failed request gives: only kept if the server does answer)
            (anime, anime || c.public_info().is_ok())
        };
        self.ask_for_playback(cx, ask, move |this, (anime, sure)| {
            if sure {
                this.anime.learn(&item, anime);
            }
            if anime
                && this.shader_category != crate::shaders::Category::Anime
                && let Some(m) = this.mpv.clone()
            {
                this.load_shaders(&m, crate::shaders::Category::Anime);
            }
        });
    }

    /// Next episode of the series. For a downloaded one, without an answer, it stays the
    /// downloaded one that follows, if there is one.
    pub(super) fn find_next_episode(&self, client: &Client, item: &Item, cx: &mut Context<Self>) {
        if !client.session().logged_in() || item.series_id.is_none() {
            return;
        }
        let (c, episode) = (client.clone(), item.clone());
        self.ask_for_playback(
            cx,
            move || c.next_episode(&episode),
            |this, next| {
                if let (Ok(next), Some(j)) = (next, &mut this.jellyfin) {
                    j.next_episode = next;
                }
            },
        );
    }

    /// Starts loading the previews; the task refreshes the bar when a thumbnail is ready
    /// and frees those evicted from the cache.
    pub(super) fn start_trickplay(
        &self,
        client: &Client,
        item: &Item,
        source: &MediaSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Option<Trickplay>, Option<gpui::Task<()>>) {
        let Some(info) = item.trickplay_for(&source.id) else { return (None, None) };
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<()>();
        let tp = Trickplay::new(client.clone(), item.id.clone(), source.id.clone(), info, move || {
            let _ = tx.unbounded_send(());
        });
        let task = cx.spawn_in(window, async move |this, cx| {
            while rx.next().await.is_some() {
                while rx.try_recv().is_ok() {}
                let r = this.update_in(cx, |this, window, cx| {
                    if let Some(t) = this.jellyfin.as_ref().and_then(|j| j.trickplay.as_ref()) {
                        for img in t.take_evicted() {
                            cx.drop_image(img, Some(window));
                        }
                    }
                    if this.seek_hover_x.is_some() {
                        cx.notify();
                    }
                });
                if r.is_err() {
                    break;
                }
            }
        });
        (Some(tp), Some(task))
    }

    pub(super) fn new_report(&self, item: &Item, source: &MediaSource, stream: &Stream, start: f64) -> PlaybackReport {
        PlaybackReport {
            item_id: item.id.clone(),
            media_source_id: source.id.clone(),
            play_session_id: stream.play_session_id.clone(),
            position_ticks: (start * TICKS_PER_SEC) as i64,
            can_seek: true,
            play_method: stream.play_method().into(),
            volume_level: self.st.volume as i32,
            audio_stream_index: stream.audio,
            subtitle_stream_index: stream.burned,
            ..Default::default()
        }
    }

    pub(super) fn send_start(&self, client: &Client, report: &PlaybackReport) {
        self.save_pending(client, report);
        self.reports.started(client, report);
    }

    /// Kept on disk: sent at the next launch if the app is killed. Not for a file of this
    /// computer, whose progress is kept with the download.
    pub(super) fn save_pending(&self, client: &Client, report: &PlaybackReport) {
        self.reports.keep(client, report, report.play_method != DIRECT_PLAY);
    }
}
