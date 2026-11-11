//! Surimpressions : chargement, retour visuel des actions, messages, statistiques.

use super::*;

impl Player {
    pub(super) fn center_overlays(&self) -> impl IntoElement {
        // pas encore d'image : en mode direct, l'image n'est pas dans GPUI (`frame`), on demande à mpv
        let direct = self.mpv.as_ref().is_some_and(|m| m.is_direct());
        let no_picture = if direct { !self.st.video_ready } else { self.frame.is_none() };
        let loading = !self.st.idle && (self.st.buffering || no_picture) && self.error.is_none();
        let flash = self.flash.map(|(seq, kind, _)| {
            let i = match kind {
                Flash::Play => Icon::Play,
                Flash::Pause => Icon::Pause,
                Flash::Back => Icon::Back10,
                Flash::Fwd => Icon::Fwd10,
            };
            div()
                .size(px(76.))
                .rounded_full()
                .bg(black().opacity(0.55))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(i, 40.))
                .with_animation(("flash", seq), Animation::new(Duration::from_millis(600)), |el, t| {
                    el.opacity(1. - t).size(px(76. + 24. * t))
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
                d.child(icon(Icon::Spinner, 56.).with_animation(
                    "spinner",
                    Animation::new(Duration::from_millis(900)).repeat().with_easing(ease_in_out),
                    |s, t| s.with_transformation(Transformation::rotate(percentage(t))),
                ))
            })
            .when(!loading, |d| d.children(flash))
    }

    pub(super) fn stats_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("stats")
            .occlude()
            .absolute()
            .top(px(16.))
            .left(px(16.))
            .w(px(470.))
            .max_w(relative(0.9))
            .p_3()
            .rounded_lg()
            .bg(black().opacity(0.78))
            .border_1()
            .border_color(white().opacity(0.1))
            .text_xs()
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mb_1()
                    .child(div().font_weight(FontWeight::BOLD).child("Statistiques"))
                    .child(
                        div()
                            .id("stats-close")
                            .p(px(2.))
                            .rounded_full()
                            .cursor_pointer()
                            .hover(|s| s.bg(white().opacity(0.15)))
                            .on_click(cx.listener(|this, _, w, cx| this.toggle_stats(&ToggleStats, w, cx)))
                            .child(icon(Icon::Close, 14.)),
                    ),
            )
            .when(self.stats.is_empty(), |d| d.child(div().text_color(white().opacity(0.6)).child("Mesure en cours…")))
            .children(self.stats.iter().map(|(k, v)| {
                div()
                    .flex()
                    .gap_2()
                    .child(div().w(px(100.)).flex_none().text_color(white().opacity(0.55)).child(*k))
                    .child(div().flex_1().min_w_0().child(v.clone()))
            }))
    }

    pub(super) fn osd_view(&self) -> Option<impl IntoElement> {
        let (text, _) = self.osd.clone()?;
        Some(
            div().absolute().top(px(80.)).left_0().w_full().flex().justify_center().child(
                div()
                    .px_4()
                    .py_2()
                    .rounded_full()
                    .bg(black().opacity(0.75))
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(text),
            ),
        )
    }
}

impl Player {
    /// Bandeau sous la barre de titre quand le GPU est indisponible (rendu logiciel).
    pub(super) fn degraded_banner(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let msg = crate::system::degraded()?;
        if self.banner_closed {
            return None;
        }
        Some(
            div()
                .flex_none()
                .px_4()
                .py_2()
                .flex()
                .items_center()
                .gap_3()
                .bg(rgb(0x5c3a00))
                .text_sm()
                .child(div().flex_1().child(msg))
                .child(round_icon_button("close-banner", Icon::Close, 16.).on_click(cx.listener(|this, _, _, cx| {
                    this.banner_closed = true;
                    cx.notify();
                }))),
        )
    }
}

impl Player {
    /// Bouton « Passer l'intro / le générique / le résumé », en bas à droite, visible
    /// pendant tout le segment (au-dessus des contrôles quand ils sont affichés).
    pub(super) fn skip_button(&self, controls_shown: bool, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let seg = self.current_segment()?;
        let label = self.segment_label(seg);
        Some(
            div()
                .id("skip-segment")
                .absolute()
                .right(px(28.))
                .bottom(px(if controls_shown { 112. } else { 40. }))
                .px_5()
                .py_2p5()
                .rounded_md()
                .bg(black().opacity(0.6))
                .border_1()
                .border_color(white().opacity(0.6))
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .hover(|s| s.bg(white()).text_color(black()))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _, window, cx| this.skip_segment(&SkipSegment, window, cx)))
                .child(label),
        )
    }
}
