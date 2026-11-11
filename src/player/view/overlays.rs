//! Surimpressions de la lecture (design « Lantern ») : chargement, retour visuel des
//! actions, messages brefs, statistiques, bandeau d'alerte, « Passer l'intro »,
//! dialogue d'erreur.

use super::*;

impl Player {
    pub(super) fn center_overlays(&self) -> impl IntoElement {
        // pas encore d'image : en mode direct, l'image n'est pas dans GPUI (`frame`), on demande à mpv
        let direct = self.mpv.as_ref().is_some_and(|m| m.is_direct());
        let no_picture = if direct { !self.st.video_ready } else { self.frame.is_none() };
        let loading = !self.st.idle && (self.st.buffering || no_picture) && self.error.is_none();
        // retour visuel : rond de 88 px qui apparaît, reste, puis grossit en s'effaçant
        let flash = self.flash.map(|(seq, kind, _)| {
            let i = match kind {
                Flash::Play => Icon::Play,
                Flash::Pause => Icon::Pause,
                Flash::Back => Icon::Back10,
                Flash::Fwd => Icon::Fwd10,
            };
            div()
                .size(px(88.))
                .rounded(px(44.))
                .bg(black().opacity(0.58))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(i, 40.))
                .with_animation(("flash", seq), Animation::new(Duration::from_millis(600)), |el, t| {
                    let (opacity, scale) = if t < 0.2 {
                        (t / 0.2, 0.8 + t)
                    } else if t < 0.7 {
                        (1., 1.)
                    } else {
                        (1. - (t - 0.7) / 0.3, 1. + 0.12 * (t - 0.7) / 0.3)
                    };
                    el.opacity(opacity).size(px(88. * scale)).rounded(px(44. * scale))
                })
        });

        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .when(loading, |d| {
                d.child(
                    div()
                        .size(px(56.))
                        .relative()
                        .child(
                            div()
                                .absolute()
                                .size_full()
                                .rounded(px(28.))
                                .border_4()
                                .border_color(white().opacity(0.25)),
                        )
                        .child(
                            svg().path(Icon::Spinner.path()).absolute().size_full().text_color(white()).with_animation(
                                "spinner",
                                Animation::new(Duration::from_millis(900)).repeat(),
                                |s, t| s.with_transformation(Transformation::rotate(percentage(t))),
                            ),
                        ),
                )
            })
            .when(!loading, |d| d.children(flash))
    }

    pub(super) fn stats_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("stats")
            .occlude()
            .absolute()
            .top(px(74.))
            .left(px(24.))
            .w(px(384.))
            .max_w(relative(0.9))
            .pt(px(10.))
            .px(px(14.))
            .pb(px(14.))
            .rounded(px(10.))
            .bg(theme::c(theme::BG).opacity(0.9))
            .border_1()
            .border_color(theme::c(theme::LINE))
            .text_size(px(12.5))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .mb(px(6.))
                    .child(icon(Icon::Stats, 16.))
                    .child(div().flex_1().text_size(px(14.)).font_weight(FontWeight::BOLD).child("Statistiques"))
                    .child(
                        icon_button("stats-close", Icon::Close, false)
                            .size(px(28.))
                            .on_click(cx.listener(|this, _, w, cx| this.toggle_stats(&ToggleStats, w, cx))),
                    ),
            )
            .when(self.stats.is_empty(), |d| d.child(div().text_color(theme::c(theme::T3)).child("Mesure en cours…")))
            .child(div().flex().flex_col().gap(px(5.)).children(self.stats.iter().map(|(k, v)| {
                div()
                    .flex()
                    .gap_3()
                    .child(
                        div()
                            .w(px(112.))
                            .flex_none()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::c(theme::T3))
                            .child(*k),
                    )
                    .child(div().flex_1().min_w_0().child(v.clone()))
            })))
    }

    /// Message bref (« Volume 80 % », « Shaders : … ») en haut à droite.
    pub(super) fn osd_view(&self) -> Option<impl IntoElement> {
        let (text, _) = self.osd.clone()?;
        Some(
            div()
                .absolute()
                .top(px(74.))
                .right(px(24.))
                .h(px(36.))
                .px(px(14.))
                .flex()
                .items_center()
                .rounded(px(8.))
                .bg(theme::c(theme::BG).opacity(0.88))
                .font_weight(FontWeight::SEMIBOLD)
                .child(text),
        )
    }

    /// Bandeau sous la barre de titre quand le GPU est indisponible (rendu logiciel).
    pub(super) fn degraded_banner(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let msg = crate::system::degraded()?;
        if self.banner_closed {
            return None;
        }
        Some(
            div()
                .flex_none()
                .min_h(px(40.))
                .pl_4()
                .pr(px(6.))
                .flex()
                .items_center()
                .gap(px(10.))
                .bg(theme::c(0x2B220F))
                .border_b_1()
                .border_color(theme::c(0x4A3A14))
                .text_color(theme::c(0xF8E3B0))
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .child(icon(Icon::Warning, 20.).text_color(theme::c(theme::WARN)))
                .child(div().flex_1().min_w_0().child(msg))
                .child(icon_button("close-banner", Icon::Close, false).text_color(theme::c(0xF8E3B0)).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.banner_closed = true;
                        cx.notify();
                    }),
                )),
        )
    }

    /// « Passer l'intro / le générique / le résumé », en bas à droite, visible pendant
    /// tout le segment (au-dessus des contrôles quand ils sont affichés).
    pub(super) fn skip_button(&self, controls_shown: bool, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let seg = self.current_segment()?;
        let label = self.segment_label(seg);
        Some(
            div()
                .id("skip-segment")
                .absolute()
                .right(px(24.))
                .bottom(px(if controls_shown { 124. } else { 32. }))
                .h(px(44.))
                .px(px(18.))
                .flex()
                .items_center()
                .gap_2()
                .rounded(px(8.))
                .bg(theme::c(0x0E1115).opacity(0.9))
                .border(px(1.5))
                .border_color(white().opacity(0.75))
                .font_weight(FontWeight::BOLD)
                .cursor_pointer()
                .hover(|s| s.bg(white()).text_color(theme::c(theme::BG)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _, window, cx| this.skip_segment(&SkipSegment, window, cx)))
                .child(label)
                .child(svg().path(Icon::Next.path()).size(px(16.)).flex_none()),
        )
    }

    /// Lecture impossible : explication, détail technique, et que faire.
    pub(super) fn error_dialog(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let detail = self.error.clone()?;
        let transcoded = self.jellyfin_quality.is_some() && matches!(self.retry, Some(Retry::Jellyfin(..)));
        let message = match &self.retry {
            Some(Retry::Jellyfin(..)) if transcoded => {
                "Le serveur n'a pas pu préparer cette vidéo à la qualité choisie. La lecture directe du fichier d'origine peut encore fonctionner."
            }
            Some(Retry::Jellyfin(..)) => "Le serveur n'a pas pu fournir cette vidéo.",
            Some(Retry::Local(_)) => "Ce fichier ou ce flux n'a pas pu être ouvert.",
            None => "La lecture s'est arrêtée sur une erreur.",
        };
        Some(
            div()
                .id("error-dialog")
                .occlude()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .p_6()
                .flex()
                .items_center()
                .justify_center()
                .bg(black().opacity(0.66))
                .child(
                    div()
                        .w(px(480.))
                        .max_w_full()
                        .p_8()
                        .rounded(px(14.))
                        .bg(theme::c(theme::S1))
                        .border_1()
                        .border_color(theme::c(theme::LINE))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_3()
                        .text_center()
                        .child(
                            div()
                                .size(px(56.))
                                .rounded(px(28.))
                                .bg(theme::c(0x2A1318))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(Icon::Warning, 26.).text_color(theme::c(theme::ERR))),
                        )
                        .child(div().text_size(px(20.)).font_weight(FontWeight::BOLD).child("Lecture impossible"))
                        .child(div().text_color(theme::c(theme::T2)).child(message))
                        .child(div().text_size(px(12.)).text_color(theme::c(theme::T3)).child(detail))
                        .child(
                            div()
                                .mt_3()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    button("err-retry", Btn::Primary, Some(Icon::Retry), "Réessayer")
                                        .w_full()
                                        .h(px(44.))
                                        .on_click(cx.listener(|this, _, w, cx| this.retry_playback(w, cx))),
                                )
                                .when(transcoded, |d| {
                                    d.child(
                                        button("err-direct", Btn::Secondary, None, "Essayer en lecture directe")
                                            .w_full()
                                            .h(px(44.))
                                            .on_click(cx.listener(|this, _, w, cx| {
                                                // pour cette lecture seulement : la préférence n'est pas changée
                                                this.jellyfin_quality = None;
                                                this.retry_playback(w, cx);
                                            })),
                                    )
                                })
                                .child(button("err-back", Btn::Ghost, None, "Retour au catalogue").w_full().on_click(
                                    cx.listener(|this, _, w, cx| {
                                        this.error = None;
                                        this.retry = None;
                                        this.close_media(&CloseMedia, w, cx);
                                    }),
                                )),
                        ),
                ),
        )
    }

    /// Relance ce qui a échoué (dialogue d'erreur).
    pub(super) fn retry_playback(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        match self.retry.take() {
            Some(Retry::Jellyfin(item, start)) => self.play_jellyfin(*item, start, window, cx),
            Some(Retry::Local(source)) => self.load(&source, window, cx),
            None => {}
        }
        cx.notify();
    }
}
