//! Audio/subtitle track selection, post-load application, and quality/transcoding reloads.

use super::*;

impl Player {
    /// Audio or subtitle tracks of the item being played, with the current selection.
    pub(in crate::player) fn jellyfin_tracks(&self, kind: TrackKind) -> Vec<JfTrack> {
        let Some(j) = &self.jellyfin else { return Vec::new() };
        let (name, current) = match kind {
            TrackKind::Audio => ("Audio", j.current_audio(&self.tracks)),
            TrackKind::Sub => ("Subtitle", j.current_sub(&self.tracks)),
        };
        streams(&j.source, name)
            .into_iter()
            .map(|s| {
                let embedded = kind == TrackKind::Sub && j.transcoded.is_some() && !j.sub_urls.contains_key(&s.index);
                let burned = embedded && is_image_subtitle(s);
                let unavailable = embedded && !burned;
                JfTrack {
                    index: s.index,
                    label: stream_label(s),
                    selected: current == Some(s.index),
                    unavailable,
                    note: if burned {
                        Some(tr("(incrusté par le serveur)", "(burned in by the server)"))
                    } else {
                        unavailable.then_some(tr("indisponible", "unavailable"))
                    },
                }
            })
            .collect()
    }

    /// Label of the current track (main menu).
    pub(in crate::player) fn jellyfin_track_label(&self, kind: TrackKind) -> Option<String> {
        self.jellyfin_tracks(kind).into_iter().find(|t| t.selected).map(|t| t.label)
    }

    /// Track chosen in the menu. Another audio track on a transcoded stream asks the
    /// server for a new stream: a seamless change, as for quality. The same goes for an
    /// image subtitle to burn in, or to remove from the picture.
    pub(in crate::player) fn select_jellyfin_track(
        &mut self,
        kind: TrackKind,
        index: Option<i32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(m) = self.mpv.clone() else { return };
        if self.jellyfin.is_none() {
            return;
        }
        self.remember_choice(kind, index);
        let Some(j) = &mut self.jellyfin else { return };
        if kind == TrackKind::Sub {
            j.sub_by_hand = true;
        }
        // subtitles follow the audio (forced ones for French audio, full ones
        // otherwise), unless they were chosen by hand
        let follow = match (kind, index) {
            (TrackKind::Audio, Some(i)) if !j.sub_by_hand => Some(j.subtitle_for_audio(i)),
            _ => None,
        };
        let Some(j) = &mut self.jellyfin else { return };
        let now = j.wanted(&self.tracks);
        // applied when the file opens if it is not open yet, and known if mpv loses its tracks
        match kind {
            TrackKind::Audio => j.post_load.audio = index.or(j.post_load.audio),
            TrackKind::Sub => j.post_load.sub = index.map_or(SubChoice::Off, SubChoice::Track),
        }
        if let Some(sub) = follow {
            j.post_load.sub = sub;
        }
        let sub_wanted = Wanted { sub: j.post_load.sub, ..now };
        let sub_burned = sub_wanted.burn(&j.source);
        let reloading = j.pending.is_some();
        match (kind, index) {
            (TrackKind::Sub, _) if reloading || sub_burned != j.burned => {
                if sub_wanted != now {
                    let notice = match (sub_burned, index) {
                        (Some(_), _) => {
                            tr("Sous-titres incrustés par le serveur…", "Subtitles burned in by the server…")
                        }
                        (None, None) => tr("Sous-titres désactivés…", "Turning subtitles off…"),
                        (None, Some(_)) => tr("Changement de sous-titres…", "Changing subtitles…"),
                    };
                    self.reload_jellyfin(sub_wanted, notice.into(), None, window, cx);
                }
            }
            (TrackKind::Sub, Some(_)) if sub_burned.is_some() => {} // already in the picture
            (TrackKind::Sub, None) => m.set_string("sid", "no"),
            (TrackKind::Sub, Some(i)) => self.show_subtitle(&m, i, cx),
            (TrackKind::Audio, Some(i)) if reloading || j.transcoded.is_some() => {
                if now.audio != Some(i) {
                    let label = self
                        .jellyfin_tracks(TrackKind::Audio)
                        .into_iter()
                        .find(|t| t.index == i)
                        .map(|t| t.label)
                        .unwrap_or_default();
                    let wanted = Wanted { audio: Some(i), sub: follow.unwrap_or(now.sub), ..now };
                    self.reload_jellyfin(
                        wanted,
                        trf!("Passage en {label}…", "Switching to {label}…"),
                        Some(label),
                        window,
                        cx,
                    );
                }
            }
            (TrackKind::Audio, Some(i)) => {
                if let Some(id) = j.map().mpv_audio_id(i, &self.tracks) {
                    m.set_string("aid", &id.to_string());
                }
                match follow {
                    Some(SubChoice::Track(s)) => self.show_subtitle(&m, s, cx),
                    Some(SubChoice::Off) => m.set_string("sid", "no"),
                    _ => {}
                }
            }
            (TrackKind::Audio, None) => {}
        }
        self.tracks = m.tracks();
        self.close_menu();
        cx.notify();
    }

    /// Subtitles that can be shown (Jellyfin index, name), and the one chosen.
    pub(super) fn sub_choices(&self) -> (Vec<(i32, String)>, Option<i32>) {
        let tracks = self.jellyfin_tracks(TrackKind::Sub).into_iter().filter(|t| !t.unavailable);
        let choices: Vec<_> = tracks.map(|t| (t.index, t.label)).collect();
        let chosen = self.jellyfin.as_ref().and_then(|j| j.chosen_sub(&self.tracks));
        let chosen = chosen.filter(|c| choices.iter().any(|(i, _)| i == c));
        (choices, chosen)
    }

    /// The same, without the names (subtitles button).
    pub(in crate::player) fn jellyfin_subs(&self) -> (Vec<i32>, Option<i32>) {
        let (choices, chosen) = self.sub_choices();
        (choices.into_iter().map(|(i, _)| i).collect(), chosen)
    }

    /// Next subtitle of the item, then none (C key, subtitles button): chosen as in the menu,
    /// whether it is burned in by the server or still to be loaded.
    pub(in crate::player) fn cycle_jellyfin_subs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (choices, chosen) = self.sub_choices();
        let next = next_sub(&choices.iter().map(|(i, _)| *i).collect::<Vec<_>>(), chosen);
        if next != chosen {
            self.select_jellyfin_track(TrackKind::Sub, next, window, cx);
            if self.jellyfin.as_ref().is_some_and(|j| j.pending.is_some()) {
                return; // the server prepares another stream: said already
            }
        }
        let label = next.and_then(|n| choices.into_iter().find(|(i, _)| *i == n)).map(|(_, label)| label);
        let label = label.unwrap_or_else(|| tr("désactivés", "off").into());
        self.osd(trf!("Sous-titres : {label}", "Subtitles: {label}"), cx);
    }

    /// A subtitle loaded in the background selects itself when it arrives: the one chosen
    /// meanwhile takes its place back. To be called when mpv's tracks change.
    pub(in crate::player) fn settle_subtitle(&self, m: &Mpv) {
        let Some(j) = self.jellyfin.as_ref().filter(|j| j.post_load.done && j.pending.is_none()) else { return };
        let Some(late) = j.current_sub(&self.tracks).filter(|_| j.burned.is_none()) else { return };
        if j.post_load.sub == SubChoice::Auto
            || j.post_load.sub == SubChoice::Track(late)
            || !j.requested_subs.borrow().contains(&late)
        {
            return;
        }
        let chosen = j.chosen_sub(&self.tracks).and_then(|i| j.map().mpv_sub_id(i, &self.tracks));
        m.set_string("sid", &chosen.map_or("no".into(), |id| id.to_string()));
    }

    /// Shows the subtitle `i` (Jellyfin index), loading it if it is a separate file.
    pub(super) fn show_subtitle(&mut self, m: &Mpv, i: i32, cx: &mut Context<Self>) {
        let Some(j) = &self.jellyfin else { return };
        match j.map().mpv_sub_id(i, &self.tracks) {
            Some(id) => m.set_string("sid", &id.to_string()),
            None if add_subtitle(m, &j.map(), i) => {
                self.osd(tr("Chargement des sous-titres…", "Loading subtitles…"), cx)
            }
            None => self.osd(
                tr(
                    "Ce sous-titre n'est disponible qu'en qualité originale",
                    "This subtitle is only available in original quality",
                ),
                cx,
            ),
        }
    }

    /// A track chosen by hand: kept for the next episodes of the series (same
    /// language, forced or full subtitles), as long as the player stays open.
    pub(super) fn remember_choice(&mut self, kind: TrackKind, index: Option<i32>) {
        let Some(j) = &self.jellyfin else { return };
        let Some(series) = j.item.series_id.clone() else { return };
        let stream =
            |kind: &str| index.and_then(|i| j.source.media_streams.iter().find(|s| s.kind == kind && s.index == i));
        let mut carry = match self.carry.take() {
            Some((s, c)) if s == series => c,
            _ => Carry::default(),
        };
        match kind {
            TrackKind::Audio => carry.audio = stream("Audio").and_then(tracks::lang).or(carry.audio),
            TrackKind::Sub => carry.sub = Some(Carry::sub_of(stream("Subtitle"))),
        }
        self.carry = Some((series, carry));
    }

    /// Adds the subtitles (with their name and language) and restores the wanted tracks,
    /// once `m` has opened the file.
    pub(super) fn apply_post_load(m: &Mpv, map: &TrackMap, post: &mut PostLoad) -> bool {
        if post.done || m.state().file_gen <= post.loaded_gen {
            return post.done;
        }
        post.done = true;
        let tracks = m.tracks();
        if let Some(a) = post.audio
            && let Some(id) = map.mpv_audio_id(a, &tracks)
        {
            m.set_string("aid", &id.to_string());
        }
        match post.sub {
            SubChoice::Auto => {}
            SubChoice::Off => m.set_string("sid", "no"),
            SubChoice::Track(i) => match map.mpv_sub_id(i, &tracks) {
                Some(id) => m.set_string("sid", &id.to_string()),
                // separate subtitle: loaded in the background, selected when it arrives
                None if add_subtitle(m, map, i) => {}
                None => m.set_string("sid", "no"),
            },
        }
        true
    }

    // ------------------------------------------------------------ quality

    /// Changes the quality: the stream is reopened at the current position.
    pub(in crate::player) fn set_jellyfin_quality(
        &mut self,
        q: Option<Quality>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.jellyfin_quality = q;
        crate::jellyfin::save_quality(q);
        self.close_menu();
        let Some(j) = &self.jellyfin else { return };
        let now = j.wanted(&self.tracks);
        // (the quality of the fallback stays valid even if the original asks for less)
        let want = q.filter(|q| now.quality == Some(*q) || needs_transcode(*q, &j.source));
        if want == now.quality {
            return; // already at this quality
        }
        let label = match want {
            Some(q) => q.label(),
            None => trf!("Originale · {}", "Original · {}", j.source.resolution_label().unwrap_or_default()),
        };
        // (an image subtitle is burned in when leaving the original, given back to mpv on return)
        let wanted = Wanted { quality: want, ..now };
        self.reload_jellyfin(wanted, trf!("Passage en {label}…", "Switching to {label}…"), Some(label), window, cx);
    }

    /// mpv could not play the original file: asks the server to convert it. Returns `false`
    /// if that was already tried, or if the stream was already converted.
    pub(in crate::player) fn fall_back_to_transcode(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.preparing {
            return false; // already leaving for another episode
        }
        let Some(wanted) = self.jellyfin.as_mut().and_then(|j| j.take_fallback(&self.tracks)) else { return false };
        // mpv goes idle meanwhile: the player stays on screen
        self.preparing = true;
        // start again from `last_pos`: mpv's position may still be the one of the previous file
        self.st.pos = 0.;
        let notice = tr(
            "Format non lisible directement : conversion par le serveur",
            "This format cannot be played directly: converting on the server",
        );
        self.reload_jellyfin(wanted, notice.into(), Some(notice.into()), window, cx);
        true
    }

    /// Reopens the current item with the quality and tracks `wanted` at the current position,
    /// keeping pause. The last frame stays on screen. `notice` is shown right away, `done`
    /// once the new stream is ready.
    pub(super) fn reload_jellyfin(
        &mut self,
        wanted: Wanted,
        notice: String,
        done: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(j), Some(m)) = (&mut self.jellyfin, self.mpv.clone()) else { return };
        j.pending = Some(wanted);
        let pos = if self.st.pos > 0. { self.st.pos } else { j.last_pos };
        j.reload_seq += 1;
        let seq = j.reload_seq;
        let play_seq = self.play_seq;
        let (client, item, source) = (j.client.clone(), j.item.clone(), j.source.clone());
        let local = j.local.as_ref().map(|(_, d)| d.clone());
        m.set_freeze(true);
        j.frozen = true;
        self.osd(notice, cx);
        cx.spawn_in(window, async move |this, cx| {
            let c = client.clone();
            let it = item.clone();
            let r = cx
                .background_executor()
                .spawn(async move { prepare(&c, &it, &source, local.as_ref(), wanted, pos) })
                .await;
            let _ = this.update_in(cx, |this, _, cx| {
                if this.play_seq != play_seq {
                    return; // closed, or another title asked for meanwhile
                }
                let paused = this.st.paused || this.held_by_group();
                let (Some(j), Some(m)) = (&mut this.jellyfin, this.mpv.clone()) else { return };
                if j.reload_seq != seq {
                    return; // another change was requested in the meantime
                }
                j.pending = None;
                // after a failure of the original file, nothing is playing any more
                let nothing_playing = std::mem::take(&mut j.stopped);
                if nothing_playing {
                    this.preparing = false;
                }
                let mut stream = match r {
                    Ok(s) => s,
                    Err(e) => {
                        m.set_freeze(false);
                        j.frozen = false;
                        if nothing_playing {
                            this.playback_failed(e, cx);
                        } else {
                            this.osd(trf!("Changement impossible : {e}", "Could not switch: {e}"), cx);
                        }
                        return;
                    }
                };
                // end of the old session on the server side
                let mut old = j.report.clone();
                old.position_ticks = (pos * TICKS_PER_SEC) as i64;
                this.reports.stopped(&j.client, &old, j.transcoded.is_some(), |_| {});
                let (loaded_gen, restart_gen) = (m.state().file_gen, m.state().restart_gen);
                if let Err(e) = load_into(&m, &item, &stream, pos, paused) {
                    m.set_freeze(false);
                    j.frozen = false;
                    if nothing_playing {
                        this.playback_failed(trf!("mpv : {e}", "mpv: {e}"), cx);
                    } else {
                        this.osd(trf!("mpv : {e}", "mpv: {e}"), cx);
                    }
                    return;
                }
                j.transcoded = stream.transcoded;
                j.transcoded_audio = stream.audio;
                j.burned = stream.burned;
                j._relay = stream.relay.take();
                j.sub_urls = stream.subtitles.iter().cloned().collect();
                j.requested_subs = Default::default();
                j.post_load =
                    PostLoad { loaded_gen, done: false, audio: stream.audio.or(wanted.audio), sub: wanted.sub };
                j.report.play_session_id = stream.play_session_id.clone();
                j.report.play_method = stream.play_method().into();
                j.report.audio_stream_index = stream.audio;
                j.report.subtitle_stream_index = stream.burned;
                j.report.position_ticks = (pos * TICKS_PER_SEC) as i64;
                j.last_pos = pos;
                j.last_report = Instant::now();
                let (c, r) = (j.client.clone(), j.report.clone());
                if nothing_playing {
                    this.mark_loading();
                }
                this.send_start(&c, &r);
                this.reopened_in_group(restart_gen, pos);
                if let Some(done) = done {
                    this.osd(done, cx);
                }
            });
        })
        .detach();
    }
}
