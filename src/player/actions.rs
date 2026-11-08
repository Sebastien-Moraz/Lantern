//! Commandes du lecteur : raccourcis clavier, souris, menus.

use super::*;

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
        OpenFile,
        PasteUrl,
        CloseMedia,
        Quit,
        ToggleStats,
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
        if let Some(m) = &self.mpv {
            m.seek_percent(f as f64 * 100., fast);
        }
    }

    pub(super) fn fraction_at(bounds: Bounds<Pixels>, x: Pixels) -> f32 {
        if bounds.size.width <= px(0.) {
            return 0.;
        }
        ((x - bounds.origin.x) / bounds.size.width).clamp(0., 1.)
    }

    pub(super) fn set_volume(&mut self, v: f64, cx: &mut Context<Self>) {
        if let Some(m) = &self.mpv {
            let v = v.clamp(0., 130.);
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
        if let Some(m) = &self.mpv {
            m.toggle_pause();
            self.st.paused = !self.st.paused;
            let f = if self.st.paused { Flash::Pause } else { Flash::Play };
            self.flash(f, cx);
        }
    }

    pub(super) fn seek_by(&mut self, secs: f64, cx: &mut Context<Self>) {
        if self.st.idle {
            return;
        }
        if let Some(m) = &self.mpv {
            m.seek_relative(secs);
            self.flash(if secs < 0. { Flash::Back } else { Flash::Fwd }, cx);
            self.poke(cx);
        }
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
        self.osd(format!("Volume {:.0} %", self.st.volume), cx);
    }

    pub(super) fn volume_down(&mut self, _: &VolumeDown, _: &mut Window, cx: &mut Context<Self>) {
        self.set_volume(self.st.volume - 5., cx);
        self.osd(format!("Volume {:.0} %", self.st.volume), cx);
    }

    pub(super) fn toggle_mute(&mut self, _: &ToggleMute, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(m) = &self.mpv {
            self.st.muted = !self.st.muted;
            m.set_flag("mute", self.st.muted);
            self.osd(if self.st.muted { "Son coupé" } else { "Son activé" }, cx);
        }
    }

    pub(super) fn toggle_fullscreen(&mut self, _: &ToggleFullscreen, window: &mut Window, _: &mut Context<Self>) {
        window.toggle_fullscreen();
    }

    pub(super) fn escape(&mut self, _: &Escape, window: &mut Window, cx: &mut Context<Self>) {
        if self.st.idle && !window.is_fullscreen() {
            // catalogue : page précédente
            if self.show_local {
                self.show_local = false;
                cx.notify();
            } else {
                self.browser.update(cx, |b, cx| b.back(cx));
            }
        } else if self.menu != Menu::Closed {
            self.menu = Menu::Closed;
            cx.notify();
        } else if window.is_fullscreen() {
            window.toggle_fullscreen();
        }
    }

    pub(super) fn cycle_subs(&mut self, _: &CycleSubs, _: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = &self.mpv else { return };
        let _ = m.command(&["cycle", "sub"]);
        self.tracks = m.tracks();
        let label = self
            .tracks
            .iter()
            .find(|t| t.kind == TrackKind::Sub && t.selected)
            .map(|t| t.label.clone())
            .unwrap_or_else(|| "désactivés".into());
        self.osd(format!("Sous-titres : {label}"), cx);
    }

    pub(super) fn open_file(&mut self, _: &OpenFile, window: &mut Window, cx: &mut Context<Self>) {
        // Sous Wayland, passe par le portail XDG (sélecteur de fichiers du bureau).
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Ouvrir une vidéo".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await
                && let Some(path) = paths.first()
            {
                let path = path.to_string_lossy().into_owned();
                let _ = this.update_in(cx, |this, window, cx| this.load(&path, window, cx));
            }
        })
        .detach();
    }

    /// GPUI n'a pas de champ texte prêt à l'emploi : on lit l'URL du presse-papiers.
    pub(super) fn paste_url(&mut self, _: &PasteUrl, window: &mut Window, cx: &mut Context<Self>) {
        let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
        let url = text.trim().to_string();
        if url.is_empty() || url.contains('\n') {
            self.osd("Copie d'abord une URL (YouTube, lien direct…)", cx);
        } else {
            self.load(&url, window, cx);
        }
    }

    pub(super) fn close_media(&mut self, _: &CloseMedia, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(m) = &self.mpv {
            m.save_position();
            let _ = m.command(&["stop"]);
        }
        self.stop_jellyfin(cx);
        self.st.idle = true;
        self.recents = recent::load();
        self.clear_frame(window, cx);
        cx.notify();
    }

    /// Applique une chaîne de shaders, la mémorise et l'annonce.
    pub(super) fn apply_shaders(&mut self, list: Vec<String>, cx: &mut Context<Self>) {
        if let Some(m) = &self.mpv {
            m.set_shaders(&list);
        }
        shaders::save_active(&list);
        self.active_shaders = list;
        let label = self.shaders_label();
        self.osd(format!("Shaders : {label}"), cx);
    }

    pub(super) fn shaders_label(&self) -> String {
        match (self.active_shaders.len(), shaders::preset_name(&self.active_shaders)) {
            (0, _) => "aucun".into(),
            (_, Some(name)) => name.into(),
            (1, None) => shaders::short_name(&self.active_shaders[0]),
            (n, None) => format!("combinaison de {n}"),
        }
    }

    pub(super) fn toggle_stats(&mut self, _: &ToggleStats, window: &mut Window, cx: &mut Context<Self>) {
        self.show_stats = !self.show_stats;
        if self.show_stats {
            self.stat_sample = None;
            self.update_stats(window);
        }
        cx.notify();
    }

    pub(super) fn quit(&mut self, _: &Quit, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(m) = &self.mpv {
            m.save_position();
        }
        cx.quit();
    }

    /// Touches non liées à une action : 0-9 (aller à 0-90 %), < et > (vitesse).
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
                if let Some(m) = &self.mpv {
                    m.set_f64("speed", SPEEDS[i]);
                    self.st.speed = SPEEDS[i];
                }
                self.osd(format!("Vitesse : {}", fmt_speed(SPEEDS[i])), cx);
            }
            _ => {}
        }
    }

    /// Mouvements / relâchements de souris captés au niveau de la fenêtre entière
    /// (même au-dessus des contrôles) : activité, glisser de la barre et du volume.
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
            self.set_volume(f as f64 * 100., cx);
        }
    }

    /// La souris quitte la fenêtre : on masque les contrôles tout de suite (sauf menu
    /// ouvert ou glisser en cours). Une touche du clavier les réaffiche brièvement.
    pub(super) fn on_mouse_exit(&mut self, cx: &mut Context<Self>) {
        self.mouse_outside = true;
        self.hovering_controls = false;
        self.seek_hover_x = None;
        self.last_activity = Instant::now() - HIDE_AFTER;
        let visible = self.wants_controls();
        if visible != self.controls_visible {
            self.controls_visible = visible;
            cx.notify();
        }
    }

    pub(super) fn on_global_mouse_up(&mut self, _: &MouseUpEvent, cx: &mut Context<Self>) {
        if let Some(f) = self.scrubbing.take() {
            self.seek_to_fraction(f, false); // position exacte au relâchement
            self.st.pos = f as f64 * self.st.duration;
            cx.notify();
        }
        if self.dragging_volume {
            self.dragging_volume = false;
            cx.notify();
        }
        self.should_move = false;
    }
}
