//! Settings menu: other devices, quality (Jellyfin), statistics, keyboard shortcuts, shaders, HDR → SDR,
//! speed, sound processing, audio tracks, subtitles and chapters.

use super::*;
use crate::i18n::tr;
use crate::keys::Shortcut;
use crate::prefs::{TargetPeak, ToneMapping};

impl Player {
    /// Closes the menu, if it is open. It goes away from under the mouse without a word: the
    /// controls would be believed hovered, and never hide again.
    pub(in crate::player) fn close_menu(&mut self) {
        if self.menu != Menu::Closed {
            self.menu = Menu::Closed;
            self.hovering_controls = false;
        }
    }

    pub(super) fn settings_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let item = |id: SharedString| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(10.))
                .min_h(px(44.))
                .px(px(10.))
                .py(px(6.))
                .rounded(px(8.))
                .cursor_pointer()
                .hover(|s| s.bg(white().opacity(0.08)))
        };
        let value = |t: String| {
            div().ml_auto().max_w(px(150.)).truncate().text_size(px(13.)).text_color(theme::c(theme::T2)).child(t)
        };
        let header = |title: &'static str, cx: &mut Context<Self>| {
            div()
                .id("menu-back")
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(2.))
                .pt(px(2.))
                .pb_2()
                .mb(px(6.))
                .border_b_1()
                .border_color(theme::c(theme::LINE))
                .text_size(px(15.))
                .font_weight(FontWeight::BOLD)
                .child(icon_button("menu-back-btn", Icon::ChevronLeft, false).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.menu = Menu::Main;
                        cx.notify();
                    },
                )))
                .child(title)
        };
        let check = |on: bool| {
            div().size(px(20.)).flex_none().children(on.then(|| icon(Icon::Check, 20.).text_color(accent())))
        };

        let section = |t: &'static str| {
            div()
                .px(px(10.))
                .pt(px(10.))
                .pb_1()
                .text_size(px(11.))
                .font_weight(FontWeight::BOLD)
                .text_color(theme::c(theme::T3))
                .child(t.to_uppercase())
                .into_any_element()
        };

        // tracks: Jellyfin's own (names, languages) during Jellyfin playback
        let current = |kind| {
            if self.jellyfin.is_some() {
                return self.jellyfin_track_label(kind);
            }
            self.tracks.iter().find(|t| t.kind == kind && t.selected).map(|t| t.label.clone())
        };
        let tracks_of = |kind| self.tracks.iter().filter(move |t| t.kind == kind).cloned().collect::<Vec<_>>();

        let body: Vec<AnyElement> = match self.menu {
            Menu::Closed => vec![],
            Menu::Main => {
                let row = |id: &'static str,
                           i: Icon,
                           label: &'static str,
                           value_text: String,
                           to: Menu,
                           cx: &mut Context<Self>| {
                    item(id.into())
                        .on_click(cx.listener(move |this, _, _, cx| this.open_menu(to, cx)))
                        .child(icon(i, 20.))
                        .child(div().flex_none().child(label))
                        .child(value(value_text))
                        .child(icon(Icon::ChevronRight, 16.).text_color(theme::c(theme::T2)))
                        .into_any_element()
                };
                let stats_row = item("m-stats".into())
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.close_menu();
                        this.toggle_stats(&ToggleStats, w, cx);
                    }))
                    .child(icon(Icon::Stats, 20.))
                    .child(div().flex_none().child(tr("Statistiques", "Statistics")))
                    .child(value(if self.show_stats {
                        tr("Affichées", "Shown").into()
                    } else {
                        tr("Masquées", "Hidden").into()
                    }))
                    .into_any_element();
                let shortcuts = crate::keys::table(&crate::prefs::get().shortcuts);
                let help_key = shortcuts[&Shortcut::ShowHelp].first().map(|k| crate::keys::format(k));
                let help_row = item("m-help".into())
                    .on_click(cx.listener(|this, _, w, cx| this.toggle_help(&ShowHelp, w, cx)))
                    .child(icon(Icon::Keyboard, 20.))
                    .child(div().flex_none().child(tr("Raccourcis clavier", "Keyboard shortcuts")))
                    .child(value(help_key.unwrap_or_default()))
                    .into_any_element();
                let restart_row = item("m-restart".into())
                    .on_click(cx.listener(|this, _, _, cx| this.restart(cx)))
                    .child(icon(Icon::Retry, 20.))
                    .child(div().flex_none().child(tr("Recommencer depuis le début", "Start over")))
                    .into_any_element();
                let quality_row = self.jellyfin.as_ref().map(|_| {
                    row("m-quality", Icon::Hd, tr("Qualité", "Quality"), self.quality_label(), Menu::Quality, cx)
                });
                let devices_row = self.can_hand_off().then(|| {
                    row("m-devices", Icon::Tv, tr("Continuer sur…", "Continue on…"), String::new(), Menu::Devices, cx)
                });
                let chapters = self.chapters();
                let chapters_row = (!chapters.is_empty()).then(|| {
                    let name = current_chapter(chapters, self.st.pos).map(|i| chapter_label(chapters, i));
                    row(
                        "m-chapters",
                        Icon::Chapters,
                        tr("Chapitres", "Chapters"),
                        name.unwrap_or("—".into()),
                        Menu::Chapters,
                        cx,
                    )
                });
                let group_row = self.group().map(|g| {
                    let value = format!("{} · {}", g.group_name, g.participants.len());
                    row("m-group", Icon::Users, "SyncPlay", value, Menu::Group, cx)
                });
                // order from the mockup: group (if any) or another device, quality, chapters, audio, subtitles, speed,
                // shaders, HDR → SDR, statistics, shortcuts, then starting over
                group_row
                    .into_iter()
                    .chain(devices_row)
                    .chain(quality_row)
                    .chain(chapters_row)
                    .chain([
                        row(
                            "m-audio",
                            Icon::Audio,
                            "Audio",
                            current(TrackKind::Audio).unwrap_or("—".into()),
                            Menu::Audio,
                            cx,
                        ),
                        row(
                            "m-subs",
                            Icon::Subtitles,
                            tr("Sous-titres", "Subtitles"),
                            current(TrackKind::Sub).unwrap_or(tr("Désactivés", "Off").into()),
                            Menu::Subs,
                            cx,
                        ),
                        row(
                            "m-sound",
                            Icon::Headphones,
                            tr("Son", "Sound"),
                            crate::prefs::sound().label(),
                            Menu::Sound,
                            cx,
                        ),
                        row("m-speed", Icon::Speed, tr("Vitesse", "Speed"), fmt_speed(self.st.speed), Menu::Speed, cx),
                        row("m-shaders", Icon::Wand, "Shaders", self.shaders_label(), Menu::Shaders, cx),
                        row(
                            "m-hdr",
                            Icon::Hd,
                            "HDR → SDR",
                            crate::prefs::hdr().tone_mapping.label().into(),
                            Menu::ToneMapping,
                            cx,
                        ),
                        stats_row,
                        help_row,
                        restart_row,
                    ])
                    .collect()
            }
            Menu::Quality => {
                let mut v = vec![header(tr("Qualité de lecture", "Playback quality"), cx).into_any_element()];
                if let Some(j) = &self.jellyfin {
                    let note = |t: String| div().text_size(px(12.)).text_color(theme::c(theme::T3)).child(t);
                    let orig = trf!("Originale · {}", "Original · {}", j.source.resolution_label().unwrap_or_default());
                    let orig_rate = j.source.bitrate.map(crate::jellyfin::fmt_bitrate).unwrap_or_default();
                    v.push(
                        item("q-orig".into())
                            .on_click(cx.listener(|this, _, w, cx| this.set_jellyfin_quality(None, w, cx)))
                            .child(check(j.transcoded.is_none()))
                            .child(div().flex_1().child(orig))
                            .child(note(trf!("{orig_rate} · direct", "{orig_rate} · direct")))
                            .into_any_element(),
                    );
                    for (i, q) in crate::jellyfin::QUALITIES
                        .iter()
                        .copied()
                        .filter(|q| j.transcoded == Some(*q) || jellyfin::needs_transcode(*q, &j.source))
                        .enumerate()
                    {
                        v.push(
                            item(format!("q-{i}").into())
                                .on_click(cx.listener(move |this, _, w, cx| this.set_jellyfin_quality(Some(q), w, cx)))
                                .child(check(j.transcoded == Some(q)))
                                .child(div().flex_1().child(q.label()))
                                .child(note(tr("transcodé", "transcoded").into()))
                                .into_any_element(),
                        );
                    }
                }
                v
            }
            Menu::Sound => {
                let sound = crate::prefs::sound();
                // a choice with its explanation; the setting is kept for the next videos
                let choice = |id: &'static str,
                              on: bool,
                              title: &'static str,
                              desc: &'static str,
                              change: fn(&mut crate::audio::Sound),
                              cx: &mut Context<Self>| {
                    item(id.into())
                        .on_click(cx.listener(move |_, _, _, cx| {
                            crate::prefs::update(|p| change(&mut p.sound));
                            cx.notify();
                        }))
                        .child(check(on))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(title)
                                .child(div().text_size(px(12.)).text_color(theme::c(theme::T3)).child(desc)),
                        )
                        .into_any_element()
                };
                use crate::audio::Output;
                let headphones = sound.output == Output::Headphones;
                let spatial = if self.spatial_available {
                    tr("Les pistes 5.1 et 7.1 sont placées autour de toi", "5.1 and 7.1 tracks are placed around you")
                } else {
                    tr(
                        "Spatialisation indisponible avec cette version de mpv",
                        "Spatialization is not available with this version of mpv",
                    )
                };
                vec![
                    header(tr("Son", "Sound"), cx).into_any_element(),
                    section(tr("SORTIE", "OUTPUT")),
                    choice(
                        "snd-spk",
                        !headphones,
                        tr("Enceintes", "Speakers"),
                        tr("Le son sort tel qu'il est", "The sound is played as it is"),
                        |s| s.output = Output::Speakers,
                        cx,
                    ),
                    choice(
                        "snd-hp",
                        headphones,
                        tr("Casque", "Headphones"),
                        spatial,
                        |s| s.output = Output::Headphones,
                        cx,
                    ),
                    section(tr("TRAITEMENTS", "PROCESSING")),
                    choice(
                        "snd-dialogue",
                        sound.dialogue,
                        tr("Renfort des dialogues", "Dialogue boost"),
                        tr(
                            "Les voix des pistes 5.1 et 7.1 ressortent davantage",
                            "Voices in 5.1 and 7.1 tracks stand out more",
                        ),
                        |s| s.dialogue = !s.dialogue,
                        cx,
                    ),
                    choice(
                        "snd-night",
                        sound.night,
                        tr("Mode nuit", "Night mode"),
                        tr(
                            "Moins d'écart entre passages faibles et forts",
                            "Less difference between quiet and loud passages",
                        ),
                        |s| s.night = !s.night,
                        cx,
                    ),
                    choice(
                        "snd-norm",
                        sound.normalize,
                        tr("Normalisation du volume", "Volume normalization"),
                        tr("Même niveau d'une vidéo à l'autre", "Same level from one video to the next"),
                        |s| s.normalize = !s.normalize,
                        cx,
                    ),
                ]
            }
            Menu::Chapters => {
                let chapters = self.chapters();
                let current = current_chapter(chapters, self.st.pos);
                let mut v = vec![header(tr("Chapitres", "Chapters"), cx).into_any_element()];
                for (i, c) in chapters.iter().enumerate() {
                    let on = current == Some(i);
                    v.push(
                        item(format!("chapter-{i}").into())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.close_menu();
                                this.seek_to_chapter(i, cx);
                            }))
                            .when(on, |d| d.font_weight(FontWeight::BOLD))
                            .child(check(on))
                            .child(div().flex_1().min_w_0().truncate().child(chapter_label(chapters, i)))
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(12.))
                                    .text_color(theme::c(theme::T3))
                                    .child(fmt_time(c.start_secs())),
                            )
                            .into_any_element(),
                    );
                }
                v
            }
            Menu::Group => {
                let mut v = vec![header("SyncPlay", cx).into_any_element()];
                if let Some(g) = self.group() {
                    let line = |t: String| div().px(px(10.)).py(px(6.)).truncate().child(t);
                    v.push(line(g.group_name.clone()).font_weight(FontWeight::BOLD).into_any_element());
                    v.push(section("PARTICIPANTS"));
                    v.extend(g.participants.iter().map(|p| line(p.clone()).into_any_element()));
                    v.push(
                        item("m-leave-group".into())
                            .mt(px(6.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.close_menu();
                                this.leave_group(cx);
                            }))
                            .child(icon(Icon::Close, 20.))
                            .child(tr("Quitter le groupe", "Leave the group"))
                            .into_any_element(),
                    );
                }
                v
            }
            Menu::Devices => {
                let mut v = vec![header(tr("Continuer sur…", "Continue on…"), cx).into_any_element()];
                let note = |t: String| {
                    div().px(px(10.)).py(px(6.)).text_color(theme::c(theme::T3)).child(t).into_any_element()
                };
                match &self.devices {
                    None => v.push(note(tr("Recherche des appareils…", "Looking for devices…").into())),
                    Some(Err(e)) => v.push(note(e.clone())),
                    Some(Ok(found)) if found.is_empty() => {
                        v.push(note(tr("Aucun autre appareil Lantern ouvert", "No other open device found").into()))
                    }
                    Some(Ok(found)) => v.extend(found.iter().enumerate().map(|(i, target)| {
                        let chosen = target.clone();
                        item(format!("device-{i}").into())
                            .on_click(cx.listener(move |this, _, w, cx| this.hand_off(chosen.clone(), w, cx)))
                            .child(icon(Icon::Tv, 20.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(div().truncate().child(target.device_name.clone()))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(12.))
                                            .text_color(theme::c(theme::T3))
                                            .child(target.client_name.clone()),
                                    ),
                            )
                            .into_any_element()
                    })),
                }
                v
            }
            Menu::Speed => {
                let mut v = vec![header(tr("Vitesse de lecture", "Playback speed"), cx).into_any_element()];
                for (i, s) in SPEEDS.into_iter().enumerate() {
                    let on = (s - self.st.speed).abs() < 1e-3;
                    v.push(
                        item(format!("speed-{i}").into())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_speed(s, cx);
                                this.close_menu();
                                cx.notify();
                            }))
                            .child(check(on))
                            .child(fmt_speed(s))
                            .into_any_element(),
                    );
                }
                v
            }
            Menu::Shaders => {
                let mut v = vec![header("Shaders", cx).into_any_element()];
                if !self.mpv.as_ref().is_some_and(|m| m.supports_shaders()) {
                    v.push(
                        div()
                            .px_4()
                            .py_2()
                            .text_color(rgb(0xffb86b))
                            .child(tr(
                                "Rendu logiciel actif : les shaders nécessitent le rendu GPU (OpenGL).",
                                "Software rendering is active: shaders require GPU rendering (OpenGL).",
                            ))
                            .into_any_element(),
                    );
                }
                v.push(section(tr("PRÉRÉGLAGES", "PRESETS")));
                v.push(
                    item("sh-none".into())
                        .on_click(cx.listener(|this, _, _, cx| this.apply_shaders(Vec::new(), cx)))
                        .child(check(self.active_shaders.is_empty()))
                        .child(tr("Aucun", "None"))
                        .into_any_element(),
                );
                for (i, p) in shaders::PRESETS.iter().enumerate() {
                    let missing = p.missing(&self.available_shaders);
                    let on = p.paths() == self.active_shaders;
                    let el = div()
                        .id(SharedString::from(format!("sh-preset-{i}")))
                        .flex()
                        .gap(px(10.))
                        .min_h(px(44.))
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(8.))
                        .child(check(on))
                        .child(div().flex_1().min_w_0().flex().flex_col().child(p.label.get()).child(
                            div().text_size(px(12.)).text_color(theme::c(theme::T3)).child(if missing.is_empty() {
                                p.desc.get().to_string()
                            } else {
                                trf!("Fichiers manquants : {}", "Missing files: {}", missing.join(", "))
                            }),
                        ));
                    v.push(if missing.is_empty() {
                        el.cursor_pointer()
                            .hover(|s| s.bg(white().opacity(0.08)))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.apply_shaders(shaders::PRESETS[i].paths(), cx)),
                            )
                            .into_any_element()
                    } else {
                        el.opacity(0.4).into_any_element()
                    });
                }
                v.push(section(tr("COMBINER : AJOUTER / RETIRER", "COMBINE: ADD / REMOVE")));
                if self.available_shaders.is_empty() {
                    v.push(
                        div()
                            .px_4()
                            .py_2()
                            .text_color(theme::c(theme::T3))
                            .child(tr(
                                "Aucun shader intégré (dossier shaders/ du projet vide)",
                                "No embedded shader (the project's shaders/ folder is empty)",
                            ))
                            .into_any_element(),
                    );
                }
                for (i, file) in self.available_shaders.iter().enumerate() {
                    let path = shaders::mpv_path(file);
                    let pos = self.active_shaders.iter().position(|a| *a == path);
                    v.push(
                        item(format!("sh-file-{i}").into())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let mut list = this.active_shaders.clone();
                                if let Some(p) = list.iter().position(|a| *a == path) {
                                    list.remove(p);
                                } else {
                                    list.push(path.clone());
                                }
                                this.apply_shaders(list, cx);
                            }))
                            // numbered checkbox: the order of application matters
                            .child(
                                div()
                                    .size(px(22.))
                                    .flex_none()
                                    .rounded(px(6.))
                                    .border(px(1.5))
                                    .border_color(theme::c(theme::T3))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::EXTRA_BOLD)
                                    .when_some(pos, |d, p| {
                                        d.bg(accent())
                                            .border_color(accent())
                                            .text_color(theme::on_accent())
                                            .child((p + 1).to_string())
                                    }),
                            )
                            .child(div().flex_1().min_w_0().truncate().child(shaders::short_name(file)))
                            .into_any_element(),
                    );
                }
                v
            }
            Menu::ToneMapping => {
                let hdr = crate::prefs::hdr();
                let mut v = vec![header(tr("Conversion HDR → SDR", "HDR → SDR tone-mapping"), cx).into_any_element()];
                if !self.mpv.as_ref().is_some_and(|m| m.supports_shaders()) {
                    v.push(
                        div()
                            .px_4()
                            .py_2()
                            .text_color(rgb(0xffb86b))
                            .child(tr(
                                "Rendu logiciel actif : ces réglages nécessitent le rendu GPU.",
                                "Software rendering is active: these settings require GPU rendering.",
                            ))
                            .into_any_element(),
                    );
                }
                v.push(section(tr("COURBE", "CURVE")));
                for (i, mode) in ToneMapping::ALL.into_iter().enumerate() {
                    v.push(
                        item(format!("hdr-curve-{i}").into())
                            .on_click(cx.listener(move |this, _, _, cx| this.change_hdr(|p| p.tone_mapping = mode, cx)))
                            .child(check(hdr.tone_mapping == mode))
                            .child(div().flex_1().min_w_0().flex().flex_col().child(mode.label()).child(
                                div().text_size(px(12.)).text_color(theme::c(theme::T3)).child(mode.description()),
                            ))
                            .into_any_element(),
                    );
                }
                // (with the conversion left to mpv, the two settings below are not used)
                if hdr.tone_mapping != ToneMapping::Off {
                    v.push(section(tr("LUMINOSITÉ CIBLE", "TARGET PEAK")));
                    for (i, peak) in TargetPeak::ALL.into_iter().enumerate() {
                        v.push(
                            item(format!("hdr-peak-{i}").into())
                                .on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.change_hdr(|p| p.hdr_target_peak = peak, cx)
                                    }),
                                )
                                .child(check(hdr.target_peak == peak))
                                .child(peak.label())
                                .into_any_element(),
                        );
                    }
                    v.push(section(tr("ANALYSE", "ANALYSIS")));
                    v.push(
                        item("hdr-compute-peak".into())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.change_hdr(|p| p.hdr_compute_peak = !p.hdr_compute_peak, cx)
                            }))
                            .child(check(hdr.compute_peak))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(tr("Luminosité par scène", "Per-scene brightness"))
                                    .child(div().text_size(px(12.)).text_color(theme::c(theme::T3)).child(tr(
                                        "Évite les scènes ternes ou délavées",
                                        "Avoids dim or washed-out scenes",
                                    ))),
                            )
                            .into_any_element(),
                    );
                }
                v
            }
            Menu::Audio | Menu::Subs if self.jellyfin.is_some() => {
                let (kind, title) = if self.menu == Menu::Audio {
                    (TrackKind::Audio, tr("Piste audio", "Audio track"))
                } else {
                    (TrackKind::Sub, tr("Sous-titres", "Subtitles"))
                };
                let list = self.jellyfin_tracks(kind);
                let mut v = vec![header(title, cx).into_any_element()];
                if kind == TrackKind::Sub {
                    let none = !list.iter().any(|t| t.selected);
                    v.push(
                        item("jf-sub-off".into())
                            .on_click(
                                cx.listener(|this, _, w, cx| this.select_jellyfin_track(TrackKind::Sub, None, w, cx)),
                            )
                            .child(check(none))
                            .child(tr("Désactivés", "Off"))
                            .into_any_element(),
                    );
                }
                for t in list {
                    let index = t.index;
                    v.push(
                        item(format!("jf-{title}-{index}").into())
                            .on_click(
                                cx.listener(move |this, _, w, cx| this.select_jellyfin_track(kind, Some(index), w, cx)),
                            )
                            .when(t.unavailable, |d| d.text_color(theme::c(theme::T3)))
                            .child(check(t.selected))
                            .child(div().flex_1().min_w_0().truncate().child(t.label))
                            .children(
                                t.note.map(|n| {
                                    div().flex_none().text_size(px(12.)).text_color(theme::c(theme::T3)).child(n)
                                }),
                            )
                            .into_any_element(),
                    );
                }
                v
            }
            Menu::Audio | Menu::Subs => {
                let (kind, prop, title) = if self.menu == Menu::Audio {
                    (TrackKind::Audio, "aid", tr("Piste audio", "Audio track"))
                } else {
                    (TrackKind::Sub, "sid", tr("Sous-titres", "Subtitles"))
                };
                let list = tracks_of(kind);
                let mut v = vec![header(title, cx).into_any_element()];
                if kind == TrackKind::Sub {
                    let none = !list.iter().any(|t| t.selected);
                    v.push(
                        item("sub-off".into())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(m) = &this.mpv {
                                    m.set_string("sid", "no");
                                    this.tracks = m.tracks();
                                }
                                this.close_menu();
                                cx.notify();
                            }))
                            .child(check(none))
                            .child(tr("Désactivés", "Off"))
                            .into_any_element(),
                    );
                }
                if list.is_empty() && kind == TrackKind::Audio {
                    v.push(
                        div()
                            .px_4()
                            .py_2()
                            .text_color(theme::c(theme::T3))
                            .child(tr("Aucune piste", "No track"))
                            .into_any_element(),
                    );
                }
                for t in list {
                    let id = t.id;
                    v.push(
                        item(format!("{prop}-{id}").into())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(m) = &this.mpv {
                                    m.set_string(prop, &id.to_string());
                                    this.tracks = m.tracks();
                                }
                                this.close_menu();
                                cx.notify();
                            }))
                            .child(check(t.selected))
                            .child(div().flex_1().min_w_0().truncate().child(t.label))
                            .into_any_element(),
                    );
                }
                v
            }
        };

        div()
            .id("menu")
            .occlude()
            .absolute()
            .bottom(px(112.))
            .right(px(24.))
            .w(px(if matches!(self.menu, Menu::Shaders | Menu::ToneMapping | Menu::Sound | Menu::Chapters) {
                360.
            } else {
                328.
            }))
            .max_h(px(match self.menu {
                Menu::Shaders | Menu::ToneMapping | Menu::Sound | Menu::Chapters => 520.,
                Menu::Main => 558., // all its rows, chapters included
                _ => 420.,
            }))
            .overflow_y_scroll()
            .when(self.menu == Menu::Chapters, |d| d.track_scroll(&self.chapters_scroll))
            .p_2()
            .rounded(px(12.))
            .bg(theme::c(theme::S1).opacity(0.97))
            .border_1()
            .border_color(theme::c(theme::LINE))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.hovering_controls = *h;
                cx.notify();
            }))
            .children(body)
    }
}
