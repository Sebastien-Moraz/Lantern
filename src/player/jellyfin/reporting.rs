//! Periodic progress reporting, intro/credits skipping, episode chaining, and stop/exit.

use super::*;

impl Player {
    /// Called regularly: subtitles of the opened file, preparation of a change,
    /// progress sent to the server (every 10 s, or right away on pause).
    pub(in crate::player) fn jellyfin_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let (Some(j), Some(m)) = (&mut self.jellyfin, &self.mpv)
            && !j.post_load.done
        {
            let mut post = std::mem::replace(
                &mut j.post_load,
                PostLoad { loaded_gen: 0, done: true, audio: None, sub: SubChoice::Auto },
            );
            if Self::apply_post_load(m, &j.map(), &mut post) {
                self.tracks = m.tracks();
            }
            j.post_load = post;
            if j.post_load.done {
                return; // just opened: `st`, read before, may still be about the previous file
            }
        }
        if self.picture_tick(window, cx) {
            return;
        }
        // new frame arrived: end of the frame freeze
        if let (Some(j), Some(m)) = (&mut self.jellyfin, &self.mpv)
            && j.new_picture(self.st.video_ready || self.st.audio_only())
        {
            m.set_freeze(false);
            j.frozen = false;
        }

        // entering / leaving a segment: shows or removes the "Passer" button
        // (even with the controls hidden, when the interface does not redraw)
        let segment = self.current_segment().map(|s| s.start_ticks);
        if let Some(j) = &mut self.jellyfin
            && j.position_known(&self.st)
            && j.shown_segment != segment
        {
            j.shown_segment = segment;
            cx.notify();
            // "Passer l'intro automatiquement" preference (intro and recap)
            if let Some(seg) = self.current_segment().cloned()
                && matches!(seg.kind.as_str(), "Intro" | "Recap")
                && crate::prefs::get().auto_skip_intro
                && self.drives_playback()
                && self.jellyfin.as_mut().is_some_and(|j| j.skipped.first_time(&seg))
            {
                self.seek_to(seg.end());
                self.osd(
                    if seg.kind == "Intro" {
                        tr("Intro passée", "Intro skipped")
                    } else {
                        tr("Résumé passé", "Recap skipped")
                    },
                    cx,
                );
            }
        }

        self.report_progress(false);
    }

    /// Notes the position, and sends it to the server when it is time to (or `now`).
    pub(super) fn report_progress(&mut self, now: bool) {
        let (paused, muted, volume, pos, idle) =
            (self.st.paused, self.st.muted, self.st.volume, self.st.pos, self.st.idle);
        let Some(j) = &mut self.jellyfin else { return };
        if idle {
            return;
        }
        if pos > 0. && !j.position_frozen && j.position_known(&self.st) {
            j.last_pos = pos;
        }
        if !now && j.last_report.elapsed() < REPORT_EVERY && paused == j.report.is_paused {
            return;
        }
        j.last_report = Instant::now();
        j.report.position_ticks = (j.last_pos * TICKS_PER_SEC) as i64;
        j.report.is_paused = paused;
        j.report.is_muted = muted;
        j.report.volume_level = volume as i32;
        // (stays to be sent until the end of the playback is known to the server)
        if let Some(record) = j.record(self.st.duration) {
            self.disk.run(move || drop(record.write()));
        }
        let (c, r) = (j.client.clone(), j.report.clone());
        self.save_pending(&c, &r);
        self.reports.progress(&c, &r);
    }

    /// The video of the original file does not come out although nothing is reported wrong:
    /// the server converts it, from where it started. Returns `true` if that was asked for.
    pub(super) fn picture_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (Some(j), Some(m)) = (&mut self.jellyfin, self.mpv.clone()) else { return false };
        let direct = j.post_load.done && j.transcoded.is_none() && j.pending.is_none() && !j.fallback_tried;
        if !direct || self.st.video_ready {
            j.no_picture = None;
            return false;
        }
        let (since, from) = j.no_picture.unwrap_or((Instant::now(), j.last_pos));
        if !picture_missing(&m.state(), self.st.has_video, from) {
            j.no_picture = None;
            return false;
        }
        j.no_picture = Some((since, from));
        if since.elapsed() < PICTURE_TIMEOUT || self.preparing {
            return false;
        }
        j.no_picture = None;
        j.last_pos = from;
        if !self.fall_back_to_transcode(window, cx) {
            return false;
        }
        // (the sound may be playing alone)
        let _ = m.command(&["stop"]);
        true
    }

    // ------------------------------------------------------------ intro / credits

    /// Current skippable segment (intro, recap, credits).
    pub(in crate::player) fn current_segment(&self) -> Option<&MediaSegment> {
        let j = self.jellyfin.as_ref()?;
        let pos = self.st.pos;
        // (at 0 the position may not be known yet, when resuming further on)
        if self.st.idle || pos <= 0. || !j.position_known(&self.st) {
            return None;
        }
        j.segments
            .iter()
            .find(|s| matches!(s.kind.as_str(), "Intro" | "Outro" | "Recap") && pos >= s.start() && pos < s.end() - 1.)
    }

    /// The credits run to the end of the file: skipping them ends playback.
    pub(in crate::player) fn segment_ends_file(&self, s: &MediaSegment) -> bool {
        s.kind == "Outro" && self.st.duration > 0. && s.end() >= self.st.duration - 3.
    }

    pub(in crate::player) fn segment_label(&self, s: &MediaSegment) -> &'static str {
        match s.kind.as_str() {
            "Intro" => tr("Passer l'intro", "Skip intro"),
            "Recap" => tr("Passer le résumé", "Skip recap"),
            _ if self.segment_ends_file(s) && self.jellyfin.as_ref().is_some_and(|j| j.next_episode.is_some()) => {
                tr("Épisode suivant", "Next episode")
            }
            _ if self.segment_ends_file(s) => tr("Passer le générique (terminer)", "Skip credits (finish)"),
            _ => tr("Passer le générique", "Skip credits"),
        }
    }

    /// Goes on to the next episode ("Épisode suivant" button). `finished`: the current one
    /// reached its credits, it is reported as watched to the end. It is paused while the
    /// next one is prepared, and its position no longer moves.
    pub(in crate::player) fn play_next_episode(
        &mut self,
        next: Item,
        finished: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let duration = self.st.duration;
        let grouped = self.follows_group();
        if let Some(j) = &mut self.jellyfin {
            if finished && duration > 0. {
                j.last_pos = duration;
            }
            j.position_frozen = finished || !grouped;
            j.up_next.start();
        }
        // (the group plays on until the next one is launched for everyone)
        if !grouped && let Some(m) = &self.mpv {
            m.set_flag("pause", true);
        }
        let start = start_of(&next);
        self.play_jellyfin(next, None, start, window, cx);
    }

    /// Episode before this one in its season ("previous" media key), or the start of this one:
    /// if it is under way, or without anything before it.
    pub(in crate::player) fn play_previous_episode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(j) = &self.jellyfin else { return };
        let (Some(series), Some(season), true) =
            (j.item.series_id.clone(), j.item.season_id.clone(), self.st.pos <= PREVIOUS_RESTARTS_AFTER)
        else {
            return self.restart(cx);
        };
        let (c, id, seq) = (j.client.clone(), j.item.id.clone(), self.play_seq);
        cx.spawn_in(window, async move |this, cx| {
            let ask = async move { episode_before(c.episodes(&series, &season).ok()?, &id) };
            let previous = cx.background_executor().spawn(ask).await;
            let _ = this.update_in(cx, |this, window, cx| match previous {
                _ if this.play_seq != seq || this.jellyfin.is_none() => {} // something else meanwhile
                Some(episode) => this.play_next_episode(episode, false, window, cx),
                None => this.restart(cx),
            });
        })
        .detach();
    }

    /// Advances the "Épisode suivant" card (every `tick`): the next episode starts when
    /// its countdown runs out.
    pub(in crate::player) fn up_next_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let st = &self.st;
        let running = !st.paused
            && !st.buffering
            && self.error.is_none()
            && self.menu == Menu::Closed
            && self.scrubbing.is_none();
        let Some(j) = &mut self.jellyfin else { return };
        let dt = j.up_next_at.elapsed().as_secs_f64().min(1.);
        j.up_next_at = Instant::now();
        // until the file is open, the position is still the previous one's
        if st.idle || !j.post_load.done || st.duration <= 0. {
            return;
        }
        let trigger = (crate::prefs::get().autoplay_next && j.next_episode.is_some())
            .then(|| up_next::Trigger::new(st.duration, &j.segments))
            .flatten();
        let was_visible = j.up_next.visible();
        let start = j.up_next.tick(st.pos, trigger, dt, running);
        let visible = j.up_next.visible();
        // (also while paused: the thumbnail may just have arrived)
        if was_visible || visible {
            cx.notify();
        }
        if visible && !was_visible {
            self.prepare_next(cx);
        }
        // (in a group, one player asks for it for all)
        if start
            && let Some(next) = self.jellyfin.as_ref().and_then(|j| j.next_episode.clone())
            && self.drives_playback()
        {
            self.play_next_episode(next, true, window, cx);
        }
    }

    /// Jumps to the end of the current segment ("Passer…" button or S key).
    pub(in crate::player) fn skip_segment(&mut self, _: &SkipSegment, window: &mut Window, cx: &mut Context<Self>) {
        let Some(seg) = self.current_segment().cloned() else { return };
        if self.segment_ends_file(&seg) {
            // end of the item: the server marks it "watched", then the next episode
            // starts if there is one, otherwise we go back to the catalogue
            if let Some(next) = self.jellyfin.as_ref().and_then(|j| j.next_episode.clone()) {
                self.play_next_episode(next, true, window, cx);
                return;
            }
            let duration = self.st.duration;
            if let Some(j) = &mut self.jellyfin {
                j.last_pos = duration;
            }
            self.close_media(&CloseMedia, window, cx);
            return;
        }
        if let Some(j) = &mut self.jellyfin {
            j.skipped.first_time(&seg);
        }
        self.seek_to(seg.end());
        let done = match seg.kind.as_str() {
            "Intro" => tr("Intro passée", "Intro skipped"),
            "Recap" => tr("Résumé passé", "Recap skipped"),
            _ => tr("Générique passé", "Credits skipped"),
        };
        self.osd(done, cx);
    }

    /// End of playback: final position sent to the server (it marks "watched" beyond
    /// 90 %), transcoding stopped, then the catalogue home is refreshed.
    pub(in crate::player) fn stop_jellyfin(&mut self, cx: &mut Context<Self>) {
        if let Some(m) = &self.mpv {
            m.set_freeze(false);
        }
        self.next_up = None;
        let Some(mut j) = self.jellyfin.take() else { return };
        if let Some(t) = j.trickplay.take() {
            self.images_to_drop.extend(t.take_all());
        }
        j.report.position_ticks = (j.last_pos * TICKS_PER_SEC) as i64;
        let told = self.write_record(&j, None);
        if let Some((offline, _)) = &j.local {
            let offline = offline.clone();
            self.disk.run(move || offline.set_playing(None));
        }
        self.save_pending(&j.client, &j.report);
        let (tx, answered) = futures::channel::oneshot::channel::<()>();
        self.reports.stopped(&j.client, &j.report, j.transcoded.is_some(), move |known| {
            // (written by now, or about to be: the page shown next needs it)
            let told = told.recv();
            if let Ok(told) = told
                && known
            {
                told.settle();
            }
            let _ = tx.send(());
        });
        let browser = self.browser.downgrade();
        cx.spawn(async move |_, cx| {
            let _ = answered.await;
            // watched mark, resume point: the page shown is up to date at once
            let _ = browser.update(cx, |b, cx| b.refresh(cx));
        })
        .detach();
    }

    /// Writes how far a downloaded title was watched, in the background. Received from there:
    /// what is to be settled once the server knows, or an error if there is nothing. `busy` is
    /// held until it is written.
    pub(super) fn write_record(
        &self,
        j: &JellyfinPlayback,
        busy: Option<Sender<()>>,
    ) -> std::sync::mpsc::Receiver<Told> {
        let (tx, told) = channel();
        if let Some(record) = j.record(self.st.duration) {
            self.disk.run(move || {
                if let Some(t) = record.write() {
                    let _ = tx.send(t);
                }
                drop(busy);
            });
        }
        told
    }

    /// On app shutdown: the requests are sent at the same time, and `busy` is held until the
    /// server has answered. The final position is on disk first, in case there is no time.
    pub(in crate::player) fn stop_jellyfin_at_exit(&mut self, busy: &Sender<()>) {
        let Some(mut j) = self.jellyfin.take() else { return };
        j.report.position_ticks = (j.last_pos * TICKS_PER_SEC) as i64;
        let told = self.write_record(&j, Some(busy.clone()));
        self.save_pending(&j.client, &j.report);
        let reporting = busy.clone();
        self.reports.stopped(&j.client, &j.report, false, move |known| {
            if known && let Ok(told) = told.recv() {
                told.settle();
            }
            drop(reporting);
        });
        if j.transcoded.is_some() {
            let (client, session, busy) = (j.client.clone(), j.report.play_session_id.clone(), busy.clone());
            std::thread::spawn(move || {
                client.stop_transcoding(&session);
                drop(busy);
            });
        }
    }

    /// Label of the current quality (settings menu).
    pub(in crate::player) fn quality_label(&self) -> String {
        match &self.jellyfin {
            Some(j) => match j.transcoded {
                Some(q) => q.label(),
                None => {
                    let origin =
                        if j.local.is_some() { tr("Hors-ligne", "Offline") } else { tr("Originale", "Original") };
                    format!("{origin} · {}", j.source.resolution_label().unwrap_or_default())
                }
            },
            None => "—".into(),
        }
    }
}
