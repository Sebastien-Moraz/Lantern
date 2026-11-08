//! Menu des réglages : qualité (Jellyfin), statistiques, shaders, vitesse, pistes audio
//! et sous-titres.

use super::*;

impl Player {
    pub(super) fn settings_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let item = |id: SharedString| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_3()
                .px_4()
                .py_2()
                .cursor_pointer()
                .hover(|s| s.bg(white().opacity(0.1)))
        };
        let header = |title: &'static str, cx: &mut Context<Self>| {
            item("menu-back".into())
                .border_b_1()
                .border_color(white().opacity(0.12))
                .mb_1()
                .font_weight(FontWeight::SEMIBOLD)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.menu = Menu::Main;
                    cx.notify();
                }))
                .child(icon(Icon::ChevronLeft, 20.))
                .child(title)
        };
        let check = |on: bool| div().size(px(20.)).flex_none().children(on.then(|| icon(Icon::Check, 20.)));

        // pistes : celles de Jellyfin (noms, langues) pendant une lecture Jellyfin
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
                           value: String,
                           to: Menu,
                           cx: &mut Context<Self>| {
                    item(id.into())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.menu = to;
                            cx.notify();
                        }))
                        .child(icon(i, 20.))
                        .child(div().flex_1().child(label))
                        .child(div().text_sm().text_color(white().opacity(0.6)).max_w(px(110.)).truncate().child(value))
                        .child(icon(Icon::ChevronRight, 18.).text_color(white().opacity(0.6)))
                        .into_any_element()
                };
                let stats_row = item("m-stats".into())
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.menu = Menu::Closed;
                        this.toggle_stats(&ToggleStats, w, cx);
                    }))
                    .child(icon(Icon::Tune, 20.))
                    .child(div().flex_1().child("Statistiques"))
                    .child(div().text_sm().text_color(white().opacity(0.6)).child(if self.show_stats {
                        "Affichées (I)"
                    } else {
                        "Masquées (I)"
                    }))
                    .into_any_element();
                let quality_row = self
                    .jellyfin
                    .as_ref()
                    .map(|_| row("m-quality", Icon::Tune, "Qualité", self.quality_label(), Menu::Quality, cx));
                quality_row
                    .into_iter()
                    .chain([
                        stats_row,
                        row("m-shaders", Icon::Tune, "Shaders", self.shaders_label(), Menu::Shaders, cx),
                        row("m-speed", Icon::PlayCircle, "Vitesse", fmt_speed(self.st.speed), Menu::Speed, cx),
                        row(
                            "m-audio",
                            Icon::VolumeUp,
                            "Audio",
                            current(TrackKind::Audio).unwrap_or("—".into()),
                            Menu::Audio,
                            cx,
                        ),
                        row(
                            "m-subs",
                            Icon::Subtitles,
                            "Sous-titres",
                            current(TrackKind::Sub).unwrap_or("Désactivés".into()),
                            Menu::Subs,
                            cx,
                        ),
                    ])
                    .collect()
            }
            Menu::Quality => {
                let mut v = vec![header("Qualité de lecture", cx).into_any_element()];
                if self.switch_pending() {
                    v.push(
                        div()
                            .px_4()
                            .py_1()
                            .text_xs()
                            .text_color(white().opacity(0.6))
                            .child("Changement en préparation (la lecture continue)…")
                            .into_any_element(),
                    );
                }
                if let Some(j) = &self.jellyfin {
                    let note = |t: String| div().text_xs().text_color(white().opacity(0.5)).child(t);
                    let orig = format!("Originale · {}", j.source.resolution_label().unwrap_or_default());
                    let orig_rate = j.source.bitrate.map(crate::jellyfin::fmt_bitrate).unwrap_or_default();
                    v.push(
                        item("q-orig".into())
                            .on_click(cx.listener(|this, _, w, cx| this.set_jellyfin_quality(None, w, cx)))
                            .child(check(j.transcoded.is_none()))
                            .child(div().flex_1().child(orig))
                            .child(note(format!("{orig_rate} · direct")))
                            .into_any_element(),
                    );
                    for (i, q) in crate::jellyfin::QUALITIES
                        .iter()
                        .copied()
                        .filter(|q| jellyfin::needs_transcode(*q, &j.source))
                        .enumerate()
                    {
                        v.push(
                            item(format!("q-{i}").into())
                                .on_click(cx.listener(move |this, _, w, cx| this.set_jellyfin_quality(Some(q), w, cx)))
                                .child(check(j.transcoded == Some(q)))
                                .child(div().flex_1().child(q.label()))
                                .child(note("transcodé".into()))
                                .into_any_element(),
                        );
                    }
                }
                v
            }
            Menu::Speed => {
                let mut v = vec![header("Vitesse de lecture", cx).into_any_element()];
                for (i, s) in SPEEDS.into_iter().enumerate() {
                    let on = (s - self.st.speed).abs() < 1e-3;
                    v.push(
                        item(format!("speed-{i}").into())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(m) = &this.mpv {
                                    m.set_f64("speed", s);
                                    this.st.speed = s;
                                }
                                this.menu = Menu::Closed;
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
                let section = |t: &'static str| {
                    div()
                        .px_4()
                        .pt_2()
                        .pb_1()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(white().opacity(0.45))
                        .child(t)
                        .into_any_element()
                };
                let mut v = vec![header("Shaders", cx).into_any_element()];
                if !self.mpv.as_ref().is_some_and(|m| m.supports_shaders()) {
                    v.push(
                        div()
                            .px_4()
                            .py_2()
                            .text_color(rgb(0xffb86b))
                            .child("Rendu logiciel actif : les shaders nécessitent le rendu GPU (OpenGL).")
                            .into_any_element(),
                    );
                }
                v.push(section("PRÉRÉGLAGES"));
                v.push(
                    item("sh-none".into())
                        .on_click(cx.listener(|this, _, _, cx| this.apply_shaders(Vec::new(), cx)))
                        .child(check(self.active_shaders.is_empty()))
                        .child("Aucun")
                        .into_any_element(),
                );
                for (i, p) in shaders::PRESETS.iter().enumerate() {
                    let missing = p.missing(&self.available_shaders);
                    let on = p.paths() == self.active_shaders;
                    let el = div()
                        .id(SharedString::from(format!("sh-preset-{i}")))
                        .flex()
                        .gap_3()
                        .px_4()
                        .py_2()
                        .child(check(on))
                        .child(div().flex_1().min_w_0().flex().flex_col().child(p.name).child(
                            div().text_xs().text_color(white().opacity(0.5)).child(if missing.is_empty() {
                                p.desc.to_string()
                            } else {
                                format!("Fichiers manquants : {}", missing.join(", "))
                            }),
                        ));
                    v.push(if missing.is_empty() {
                        el.cursor_pointer()
                            .hover(|s| s.bg(white().opacity(0.1)))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.apply_shaders(shaders::PRESETS[i].paths(), cx)),
                            )
                            .into_any_element()
                    } else {
                        el.opacity(0.4).into_any_element()
                    });
                }
                v.push(section("COMBINER : AJOUTER / RETIRER"));
                if self.available_shaders.is_empty() {
                    v.push(
                        div()
                            .px_4()
                            .py_2()
                            .text_color(white().opacity(0.5))
                            .child("Aucun shader intégré (dossier shaders/ du projet vide)")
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
                            // case à cocher numérotée : l'ordre d'application compte
                            .child(
                                div()
                                    .size(px(20.))
                                    .flex_none()
                                    .rounded_sm()
                                    .border_1()
                                    .border_color(white().opacity(0.4))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .when_some(pos, |d, p| {
                                        d.bg(accent()).border_color(accent()).child((p + 1).to_string())
                                    }),
                            )
                            .child(div().flex_1().min_w_0().truncate().child(shaders::short_name(file)))
                            .into_any_element(),
                    );
                }
                v
            }
            Menu::Audio | Menu::Subs if self.jellyfin.is_some() => {
                let (kind, title) = if self.menu == Menu::Audio {
                    (TrackKind::Audio, "Piste audio")
                } else {
                    (TrackKind::Sub, "Sous-titres")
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
                            .child("Désactivés")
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
                            .when(t.note.is_some(), |d| d.text_color(white().opacity(0.45)))
                            .child(check(t.selected))
                            .child(div().flex_1().min_w_0().truncate().child(t.label))
                            .children(t.note.map(|n| div().text_xs().text_color(white().opacity(0.45)).child(n)))
                            .into_any_element(),
                    );
                }
                v
            }
            Menu::Audio | Menu::Subs => {
                let (kind, prop, title) = if self.menu == Menu::Audio {
                    (TrackKind::Audio, "aid", "Piste audio")
                } else {
                    (TrackKind::Sub, "sid", "Sous-titres")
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
                                this.menu = Menu::Closed;
                                cx.notify();
                            }))
                            .child(check(none))
                            .child("Désactivés")
                            .into_any_element(),
                    );
                }
                if list.is_empty() && kind == TrackKind::Audio {
                    v.push(
                        div().px_4().py_2().text_color(white().opacity(0.5)).child("Aucune piste").into_any_element(),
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
                                this.menu = Menu::Closed;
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
            .bottom(px(76.))
            .right(px(16.))
            .w(px(if self.menu == Menu::Shaders { 380. } else { 300. }))
            .max_h(px(if self.menu == Menu::Shaders { 520. } else { 380. }))
            .overflow_y_scroll()
            .py_2()
            .rounded_xl()
            .bg(Hsla::from(rgb(0x1c1c1f)).opacity(0.96))
            .border_1()
            .border_color(white().opacity(0.08))
            .shadow_lg()
            .text_sm()
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.hovering_controls = *h;
                cx.notify();
            }))
            .children(body)
    }
}
