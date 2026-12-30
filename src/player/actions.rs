//! Player commands: keyboard shortcuts, mouse, menus.

use super::*;
use crate::i18n::tr;
use crate::jellyfin::live::RemoteCommand;

actions!(
    player,
    [
        PlayPause,
        SeekBack5,
        SeekFwd5,
        SeekBack10,
        SeekFwd10,
        VolumeUp,
        VolumeDown,
        ToggleMute,
        ToggleFullscreen,
        Escape,
        CycleSubs,
        SkipSegment,
        PreviousChapter,
        NextChapter,
        CloseMedia,
        Quit,
        ToggleStats,
        ShowHelp,
    ]
);

impl Player {
    pub(super) fn osd(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.osd = Some((text.into(), Instant::now()));
        cx.notify();
    }

    pub(super) fn flash(&mut self, kind: Flash, cx: &mut Context<Self>) {
        self.flash_seq += 1;
        self.flash = Some((self.flash_seq, kind, Instant::now()));
        cx.notify();
    }

    pub(super) fn seek_to_fraction(&mut self, f: f32, fast: bool) {
        if self.follows_group() {
            // (the group is not dragged along with the bar: only where it is released counts)
            if !fast {
                self.ask_seek(f as f64 * self.st.duration);
                self.hold_seek(f as f64 * self.st.duration);
            }
            return;
        }
        if !fast {
            self.hold_seek(f as f64 * self.st.duration);
        }
        if let Some(m) = &self.mpv {
            m.seek_percent(f as f64 * 100., fast);
        }
    }

    /// The position shown is `secs` until mpv is there (or `SEEK_HOLD`). To be called right
    /// before asking mpv, or the group, for the seek.
    pub(super) fn hold_seek(&mut self, secs: f64) {
        let Some(m) = &self.mpv else { return };
        let duration = self.st.duration;
        if self.st.idle || duration <= 0. {
            return;
        }
        let target = secs.clamp(0., duration);
        self.seek_hold = Some(SeekHold { target, restart_gen: m.state().restart_gen, at: Instant::now() });
        self.st.pos = target;
    }

    pub(super) fn fraction_at(bounds: Bounds<Pixels>, x: Pixels) -> f32 {
        if bounds.size.width <= px(0.) {
            return 0.;
        }
        ((x - bounds.origin.x) / bounds.size.width).clamp(0., 1.)
    }

    pub(super) fn set_volume(&mut self, v: f64, cx: &mut Context<Self>) {
        if let Some(m) = &self.mpv {
            let v = v.clamp(0., VOLUME_MAX);
            m.set_f64("volume", v);
            if v > 0. {
                m.set_flag("mute", false);
            }
            self.st.volume = v;
            self.st.muted = false;
            cx.notify();
        }
    }

    pub(super) fn play_pause(&mut self, _: &PlayPause, _: &mut Window, cx: &mut Context<Self>) {
        if self.st.idle {
            return;
        }
        if self.ask_pause(!self.st.paused) {
            return;
        }
        if let Some(m) = &self.mpv {
            m.toggle_pause();
            self.st.paused = !self.st.paused;
            let f = if self.st.paused { Flash::Pause } else { Flash::Play };
            self.flash(f, cx);
        }
    }

    /// Command of another Jellyfin client (web, phone) driving this one.
    pub(super) fn remote_command(&mut self, command: &RemoteCommand, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            RemoteCommand::Play { item_id, start_secs, media_source_id, audio_stream_index, subtitle_stream_index } => {
                let item = crate::jellyfin::Item { id: item_id.clone(), ..Default::default() };
                let asked =
                    crate::jellyfin::tracks::Asked { audio: *audio_stream_index, subtitle: *subtitle_stream_index };
                self.play_with_tracks(item, media_source_id.clone(), *start_secs, asked, window, cx);
                self.take_early_rate();
            }
            RemoteCommand::SetPlaybackRate(rate) => self.remote_rate(*rate, cx),
            RemoteCommand::SyncPlay(c) => self.sync_command(c, window, cx),
            RemoteCommand::SyncPlayUpdate(u) => self.sync_update(u, window, cx),
            RemoteCommand::SyncPlaySocial(e) => self.sync_social(e, cx),
            RemoteCommand::Reconnected => self.rejoin_group(),
            // (even idle: gives up a playback being prepared)
            RemoteCommand::Stop => self.close_media(&CloseMedia, window, cx),
            _ if self.st.idle => {}
            RemoteCommand::PlayPause => self.play_pause(&PlayPause, window, cx),
            RemoteCommand::Pause | RemoteCommand::Unpause => {
                let paused = *command == RemoteCommand::Pause;
                if !self.ask_pause(paused) {
                    self.set_paused(paused, cx);
                }
            }
            RemoteCommand::Seek(secs) => {
                self.seek_to(*secs);
                self.poke(cx);
            }
            RemoteCommand::NextTrack => {
                if let Some(next) = self.jellyfin.as_ref().and_then(|j| j.next_episode.clone()) {
                    self.play_next_episode(next, false, window, cx);
                }
            }
        }
    }

    /// Is there something for the "next" and "previous" media keys?
    pub(super) fn neighbours(&self) -> (bool, bool) {
        if self.st.idle {
            return (false, false);
        }
        let chapters = !self.chapters().is_empty();
        let j = self.jellyfin.as_ref();
        let next = j.is_some_and(|j| j.next_episode.is_some());
        (next || chapters, j.is_some_and(|j| j.item.kind == "Episode") || chapters)
    }

    /// "Next" media key: next episode, otherwise next chapter.
    pub(super) fn go_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.st.idle {
            return;
        }
        match self.jellyfin.as_ref().and_then(|j| j.next_episode.clone()) {
            Some(next) => self.play_next_episode(next, false, window, cx),
            None => self.jump_chapter(next_chapter, cx),
        }
    }

    /// "Previous" media key: previous episode (start of this one first, if it is under way),
    /// otherwise previous chapter.
    pub(super) fn go_previous(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.st.idle {
            return;
        }
        if self.jellyfin.as_ref().is_some_and(|j| j.item.kind == "Episode") {
            self.play_previous_episode(window, cx);
        } else {
            self.jump_chapter(previous_chapter, cx);
        }
    }

    /// Goes to a position (seconds), with the group if there is one.
    pub(super) fn seek_to(&mut self, secs: f64) {
        let grouped = self.ask_seek(secs);
        self.hold_seek(secs);
        if !grouped && let Some(m) = &self.mpv {
            let _ = m.command_async(&["seek", &format!("{secs:.3}"), "absolute"]);
        }
    }

    pub(super) fn set_speed(&mut self, speed: f64, cx: &mut Context<Self>) {
        if self.follows_group() {
            self.osd(tr("En groupe, la vitesse reste à 1×", "In a group, the speed stays at 1×"), cx);
            return;
        }
        if let Some(m) = &self.mpv {
            m.set_f64("speed", speed);
            self.st.speed = speed;
        }
        self.osd(trf!("Vitesse : {}", "Speed: {}", fmt_speed(speed)), cx);
    }

    pub(super) fn set_paused(&mut self, paused: bool, cx: &mut Context<Self>) {
        let Some(m) = &self.mpv else { return };
        m.set_flag("pause", paused);
        if self.st.paused != paused {
            self.st.paused = paused;
            self.flash(if paused { Flash::Pause } else { Flash::Play }, cx);
        }
    }

    pub(super) fn seek_by(&mut self, secs: f64, cx: &mut Context<Self>) {
        if self.st.idle {
            return;
        }
        if self.follows_group() {
            let target = self.seek_base() + secs;
            self.ask_seek(target);
            self.hold_seek(target);
            self.flash(if secs < 0. { Flash::Back } else { Flash::Fwd }, cx);
            self.poke(cx);
        } else if let Some(m) = self.mpv.clone() {
            self.hold_seek(self.st.pos + secs);
            m.seek_relative(secs);
            self.flash(if secs < 0. { Flash::Back } else { Flash::Fwd }, cx);
            self.poke(cx);
        }
    }

    /// Chapters of the video: the server's, or those mpv reads in a local file.
    /// Empty when chapters are turned off in preferences.
    pub(super) fn chapters(&self) -> &[Chapter] {
        if !crate::prefs::show_chapters() {
            return &[];
        }
        self.jellyfin.as_ref().map_or(&self.local_chapters, |j| &j.item.chapters)
    }

    pub(super) fn seek_to_chapter(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(start) = self.chapters().get(index).map(Chapter::start_secs) else { return };
        let label = chapter_label(self.chapters(), index);
        // (the position changes at once: pressing again before mpv is there goes one further)
        self.seek_to(start);
        self.osd(label, cx);
        self.poke(cx);
    }

    pub(super) fn go_to_previous_chapter(&mut self, _: &PreviousChapter, _: &mut Window, cx: &mut Context<Self>) {
        self.jump_chapter(previous_chapter, cx)
    }

    pub(super) fn go_to_next_chapter(&mut self, _: &NextChapter, _: &mut Window, cx: &mut Context<Self>) {
        self.jump_chapter(next_chapter, cx)
    }

    fn jump_chapter(&mut self, find: fn(&[Chapter], f64) -> Option<usize>, cx: &mut Context<Self>) {
        if self.st.idle {
            return;
        }
        if let Some(i) = find(self.chapters(), self.st.pos) {
            self.seek_to_chapter(i, cx);
        }
    }

    /// Opens a submenu of the settings.
    pub(super) fn open_menu(&mut self, menu: Menu, cx: &mut Context<Self>) {
        self.menu = menu;
        if menu == Menu::Devices {
            self.find_devices(cx);
        }
        if menu == Menu::Chapters {
            // the list can be long: opened on the current chapter (after the title)
            let current = current_chapter(self.chapters(), self.st.pos).unwrap_or(0);
            self.chapters_scroll.scroll_to_item(current + 1);
        }
        cx.notify();
    }

    /// "Recommencer depuis le début" (menu).
    pub(super) fn restart(&mut self, cx: &mut Context<Self>) {
        self.close_menu();
        self.seek_to(0.);
        self.osd(tr("Depuis le début", "From the beginning"), cx);
        cx.notify();
    }

    pub(super) fn seek_back5(&mut self, _: &SeekBack5, _: &mut Window, cx: &mut Context<Self>) {
        self.seek_by(-5., cx)
    }

    pub(super) fn seek_fwd5(&mut self, _: &SeekFwd5, _: &mut Window, cx: &mut Context<Self>) {
        self.seek_by(5., cx)
    }

    pub(super) fn seek_back10(&mut self, _: &SeekBack10, _: &mut Window, cx: &mut Context<Self>) {
        self.seek_by(-10., cx)
    }

    pub(super) fn seek_fwd10(&mut self, _: &SeekFwd10, _: &mut Window, cx: &mut Context<Self>) {
        self.seek_by(10., cx)
    }

    pub(super) fn volume_up(&mut self, _: &VolumeUp, _: &mut Window, cx: &mut Context<Self>) {
        self.set_volume(self.st.volume + 5., cx);
        self.osd(trf!("Volume {:.0} %", "Volume {:.0}%", self.st.volume), cx);
    }

    pub(super) fn volume_down(&mut self, _: &VolumeDown, _: &mut Window, cx: &mut Context<Self>) {
        self.set_volume(self.st.volume - 5., cx);
        self.osd(trf!("Volume {:.0} %", "Volume {:.0}%", self.st.volume), cx);
    }

    pub(super) fn toggle_mute(&mut self, _: &ToggleMute, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(m) = &self.mpv {
            self.st.muted = !self.st.muted;
            m.set_flag("mute", self.st.muted);
            self.osd(if self.st.muted { tr("Son coupé", "Sound off") } else { tr("Son activé", "Sound on") }, cx);
        }
    }

    pub(super) fn toggle_fullscreen(&mut self, _: &ToggleFullscreen, window: &mut Window, _: &mut Context<Self>) {
        window.toggle_fullscreen();
    }

    pub(super) fn escape(&mut self, _: &Escape, window: &mut Window, cx: &mut Context<Self>) {
        if self.error.is_some() {
            self.error = None;
            self.retry = None;
            cx.notify();
        } else if self.show_help {
            self.show_help = false;
            cx.notify();
        } else if self.st.idle && self.browser.update(cx, |b, cx| b.close_filters(cx)) {
            // (the filters panel of a library was open)
        } else if self.st.idle && !window.is_fullscreen() {
            // catalogue: previous page
            self.browser.update(cx, |b, cx| b.back(cx));
        } else if self.menu != Menu::Closed {
            self.close_menu();
            cx.notify();
        } else if window.is_fullscreen() {
            window.toggle_fullscreen();
        }
    }

    pub(super) fn cycle_subs(&mut self, _: &CycleSubs, window: &mut Window, cx: &mut Context<Self>) {
        if self.jellyfin.is_some() {
            return self.cycle_jellyfin_subs(window, cx);
        }
        let Some(m) = &self.mpv else { return };
        let _ = m.command(&["cycle", "sub"]);
        self.tracks = m.tracks();
        let label = self
            .tracks
            .iter()
            .find(|t| t.kind == TrackKind::Sub && t.selected)
            .map(|t| t.label.clone())
            .unwrap_or_else(|| tr("désactivés", "off").into());
        self.osd(trf!("Sous-titres : {label}", "Subtitles: {label}"), cx);
    }

    pub(super) fn close_media(&mut self, _: &CloseMedia, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_for_group();
        self.stop_playback(window, cx);
    }

    /// Stops the video here (the group, if any, is not told).
    pub(super) fn stop_playback(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(m) = &self.mpv {
            let _ = m.command(&["stop"]);
        }
        self.stop_jellyfin(cx);
        self.preparing = false;
        self.play_seq += 1; // an episode being prepared will not start
        self.st.idle = true;
        self.clear_frame(window, cx);
        cx.notify();
    }

    /// Changes an HDR → SDR setting: kept for the next videos, and applied at once.
    pub(super) fn change_hdr(&mut self, change: impl FnOnce(&mut crate::prefs::Prefs), cx: &mut Context<Self>) {
        let hdr = crate::prefs::update(change).hdr();
        if let Some(m) = &self.mpv {
            m.set_tone_mapping(hdr);
        }
        cx.notify();
    }

    /// Applies a shader chain, remembers it for this kind of video (anime or not)
    /// and announces it.
    pub(super) fn apply_shaders(&mut self, list: Vec<String>, cx: &mut Context<Self>) {
        if let Some(m) = &self.mpv {
            m.set_shaders(&list);
        }
        shaders::save(self.shader_category, &list);
        self.active_shaders = list;
        let label = self.shaders_label();
        self.osd(trf!("Shaders ({}) : {label}", "Shaders ({}): {label}", self.shader_category.label()), cx);
    }

    pub(super) fn shaders_label(&self) -> String {
        if !self.active_shaders.is_empty() && !self.mpv.as_ref().is_some_and(|m| m.supports_shaders()) {
            return tr("désactivés (rendu logiciel)", "disabled (software rendering)").into();
        }
        match (self.active_shaders.len(), shaders::preset_label(&self.active_shaders)) {
            (0, _) => tr("aucun", "none").into(),
            (_, Some(name)) => name.into(),
            (1, None) => shaders::short_name(&self.active_shaders[0]),
            (n, None) => trf!("combinaison de {n}", "combination of {n}"),
        }
    }

    pub(super) fn toggle_stats(&mut self, _: &ToggleStats, window: &mut Window, cx: &mut Context<Self>) {
        self.show_stats = !self.show_stats;
        if self.show_stats {
            self.restart_stats();
            self.update_stats(window, cx);
        }
        cx.notify();
    }

    /// Opens or closes the list of keyboard shortcuts.
    pub(super) fn toggle_help(&mut self, _: &ShowHelp, _: &mut Window, cx: &mut Context<Self>) {
        self.show_help = !self.show_help;
        self.close_menu();
        cx.notify();
    }

    pub(super) fn quit(&mut self, _: &Quit, _: &mut Window, cx: &mut Context<Self>) {
        cx.quit();
    }

    /// Keys not bound to an action: 0-9 (jump to 0-90 %), < and > (speed).
    pub(super) fn on_key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        if k.modifiers.control || k.modifiers.alt || k.modifiers.platform || self.st.idle {
            return;
        }
        let Some(ch) = k.key_char.as_deref().and_then(|c| c.chars().next()) else { return };
        match ch {
            '0'..='9' => {
                let f = ch.to_digit(10).unwrap() as f32 / 10.;
                self.seek_to_fraction(f, false);
                self.poke(cx);
            }
            '<' | '>' => {
                let i = SPEEDS.iter().position(|s| (s - self.st.speed).abs() < 1e-3).unwrap_or(3);
                let i = if ch == '<' { i.saturating_sub(1) } else { (i + 1).min(SPEEDS.len() - 1) };
                self.set_speed(SPEEDS[i], cx);
            }
            _ => {}
        }
    }

    /// Mouse moves / releases captured at the level of the whole window
    /// (even over the controls): activity, dragging the seek bar and the volume.
    pub(super) fn on_global_mouse_move(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        self.mouse_outside = false;
        self.poke(cx);
        if e.pressed_button != Some(MouseButton::Left) {
            return;
        }
        if self.scrubbing.is_some() {
            let f = Self::fraction_at(self.seek_bounds.get(), e.position.x);
            if self.scrubbing.is_some_and(|old| (old - f).abs() > 0.002) {
                self.scrubbing = Some(f);
                self.seek_hover_x = Some(e.position.x);
                self.seek_to_fraction(f, true);
                cx.notify();
            }
        } else if self.dragging_volume {
            let f = Self::fraction_at(self.vol_bounds.get(), e.position.x);
            self.set_volume(f as f64 * VOLUME_MAX, cx);
        }
    }

    /// The mouse leaves the window: the controls are hidden right away (unless a menu is
    /// open or a drag is in progress). A key press shows them again briefly.
    pub(super) fn on_mouse_exit(&mut self, cx: &mut Context<Self>) {
        self.mouse_outside = true;
        self.hovering_controls = false;
        self.seek_hover_x = None;
        self.last_activity = Instant::now() - hide_after();
        let visible = self.wants_controls();
        if visible != self.controls_visible {
            self.controls_visible = visible;
            cx.notify();
        }
    }

    pub(super) fn on_global_mouse_up(&mut self, e: &MouseUpEvent, cx: &mut Context<Self>) {
        if let Some(f) = self.scrubbing.take() {
            self.seek_to_fraction(f, false); // exact position on release
            // released outside the bar (dragged past one end): the bar is no longer hovered
            // and will not report it, so the preview must disappear here
            if !self.seek_bounds.get().contains(&e.position) {
                self.seek_hover_x = None;
            }
            cx.notify();
        }
        if self.dragging_volume {
            self.dragging_volume = false;
            cx.notify();
        }
        self.should_move = false;
    }
}
