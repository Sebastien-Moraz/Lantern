//! Playback overlays ("Lantern" design): loading, visual feedback for
//! actions, brief messages, statistics, warning banner, "Skip intro",
//! error dialog, keyboard shortcuts.

use super::*;
use crate::i18n::tr;
use crate::jellyfin::syncplay::Feed;
use crate::keys::{self, Category, Shortcut};
use crate::player::syncplay::notice_text;

/// Appears, then fades away while rising (`leaving`: see `Feed::tick`). Nothing is animated in
/// between: the interface is not redrawn for it.
fn floating(el: gpui::Div, id: u64, leaving: bool) -> AnyElement {
    let name = if leaving { "feed-out" } else { "feed-in" };
    // (shorter than `FADE`: a tick may be late)
    let duration = if leaving { Feed::FADE / 2 } else { Duration::from_millis(180) };
    el.relative()
        .with_animation((name, id), Animation::new(duration), move |el, t| {
            if leaving { el.opacity(1. - t).top(px(-10. * t)) } else { el.opacity(t).top(px(10. * (1. - t))) }
        })
        .into_any_element()
}

impl Player {
    /// News of the SyncPlay group, at the top right, under the place of `osd_view`.
    pub(super) fn group_notices(&self) -> Option<impl IntoElement + use<>> {
        let feed = self.feed().filter(|f| !f.notices.is_empty())?;
        Some(
            div()
                .absolute()
                .top(px(118.))
                .right(px(24.))
                .max_w(relative(0.6))
                .flex()
                .flex_col()
                .items_end()
                .gap(px(6.))
                .children(feed.notices.iter().map(|n| {
                    let pill = div()
                        .max_w_full()
                        .h(px(32.))
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(16.))
                        .bg(theme::c(theme::BG).opacity(0.88))
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(icon(Icon::Users, 16.).text_color(accent()))
                        .child(div().min_w_0().truncate().child(notice_text(&n.value)));
                    floating(pill, n.id, n.leaving)
                })),
        )
    }

    /// Reactions of the SyncPlay group, at the bottom left.
    pub(super) fn group_reactions(&self, controls_shown: bool) -> Option<impl IntoElement + use<>> {
        let feed = self.feed().filter(|f| !f.reactions.is_empty())?;
        Some(
            div()
                .absolute()
                .left(px(24.))
                .bottom(px(if controls_shown { 124. } else { 32. }))
                .max_w(px(260.))
                .flex()
                .flex_col()
                .items_start()
                .gap(px(6.))
                .children(feed.reactions.iter().map(|r| {
                    let (reaction, name) = &r.value;
                    let pill = div()
                        .max_w_full()
                        .h(px(36.))
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(18.))
                        .bg(black().opacity(0.58))
                        .child(div().flex_none().text_size(px(20.)).child(reaction.emoji()))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(name.clone()),
                        );
                    floating(pill, r.id, r.leaving)
                })),
        )
    }

    pub(super) fn center_overlays(&self) -> impl IntoElement {
        // no picture yet: in direct mode the picture is not in GPUI (`frame`), so we ask mpv
        let direct = self.mpv.as_ref().is_some_and(|m| m.is_direct());
        let no_picture = if direct { !self.st.video_ready } else { self.frame.is_none() };
        // (a reload keeps the last frame: the spinner says that the new stream is on its way)
        let reloading = self.jellyfin.as_ref().is_some_and(|j| j.reloading());
        let loading = !self.st.idle
            && (self.st.buffering || reloading || no_picture && !self.st.audio_only())
            && self.error.is_none();
        // visual feedback: an 88 px circle that appears, stays, then grows while fading out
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
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(14.))
                            .font_weight(FontWeight::BOLD)
                            .child(tr("Statistiques", "Statistics")),
                    )
                    .child(
                        icon_button("stats-close", Icon::Close, false)
                            .size(px(28.))
                            .on_click(cx.listener(|this, _, w, cx| this.toggle_stats(&ToggleStats, w, cx))),
                    ),
            )
            .when(self.stats.is_empty(), |d| {
                d.child(div().text_color(theme::c(theme::T3)).child(tr("Mesure en cours…", "Measuring…")))
            })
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

    /// Brief message ("Volume 80 %", "Shaders : …") at the top right.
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

    /// Banner under the title bar when the GPU is unavailable (software rendering).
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
                .child(icon_button_colored("close-banner", Icon::Close, false, theme::c(0xF8E3B0)).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.banner_closed = true;
                        cx.notify();
                    }),
                )),
        )
    }

    /// "Skip intro / credits / recap", at the bottom right, visible during
    /// the whole segment (above the controls when they are shown).
    pub(super) fn skip_button(&self, controls_shown: bool, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let seg = self.current_segment()?;
        let label = self.segment_label(seg);
        Some(
            div()
                .id("skip-segment")
                .group("skip-segment")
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
                .child(icon(Icon::Next, 16.).group_hover("skip-segment", |s| s.text_color(theme::c(theme::BG)))),
        )
    }

    /// "Épisode suivant": what follows, the countdown, and the two ways out of it, at the
    /// bottom right like the "Passer" button.
    pub(super) fn up_next_card(
        &self,
        controls_shown: bool,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let j = self.jellyfin.as_ref().filter(|j| !self.st.idle && j.up_next.visible())?;
        let next = j.next_episode.clone()?;
        let (left, fraction) = (j.up_next.seconds_left(), j.up_next.fraction());
        let thumbnail = self.browser.read(cx).thumbnail(&next);
        let title = match next.episode_code() {
            Some(code) => format!("{code} · {}", next.name),
            None => next.name.clone(),
        };
        Some(
            div()
                .id("up-next")
                .occlude()
                .absolute()
                .right(px(24.))
                .bottom(px(if controls_shown { 124. } else { 32. }))
                .w(px(380.))
                .max_w(relative(0.9))
                .p(px(14.))
                .flex()
                .flex_col()
                .gap(px(12.))
                .rounded(px(12.))
                .bg(theme::c(theme::BG).opacity(0.94))
                .border_1()
                .border_color(theme::c(theme::LINE))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex_none()
                                .w(px(128.))
                                .h(px(72.))
                                .rounded(px(8.))
                                .overflow_hidden()
                                .bg(theme::c(theme::S2))
                                .children(
                                    thumbnail.map(|i| img(i).size_full().rounded(px(8.)).object_fit(ObjectFit::Cover)),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .justify_center()
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::accent())
                                        .child(tr("Épisode suivant", "Next episode")),
                                )
                                .child(div().font_weight(FontWeight::BOLD).truncate().child(title))
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .text_color(theme::c(theme::T2))
                                        .child(trf!("Dans {left} s", "In {left} s")),
                                ),
                        ),
                )
                .child(
                    div()
                        .h(px(4.))
                        .rounded(px(2.))
                        .bg(white().opacity(0.25))
                        .child(div().h_full().w(relative(fraction)).rounded(px(2.)).bg(theme::accent())),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            button("up-next-play", Btn::Primary, Some(Icon::Play), tr("Lire maintenant", "Play now"))
                                .flex_1()
                                .on_click(
                                    cx.listener(move |this, _, w, cx| {
                                        this.play_next_episode(next.clone(), true, w, cx)
                                    }),
                                ),
                        )
                        .child(button("up-next-cancel", Btn::Secondary, None, tr("Annuler", "Cancel")).on_click(
                            cx.listener(|this, _, _, cx| {
                                if let Some(j) = &mut this.jellyfin {
                                    j.up_next.cancel();
                                    cx.notify();
                                }
                            }),
                        )),
                ),
        )
    }

    /// Playback failed: explanation, technical detail, and what to do.
    pub(super) fn error_dialog(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let detail = self.error.clone()?;
        let transcoded = self.jellyfin_quality.is_some() && matches!(self.retry, Some(Retry::Jellyfin(..)));
        let message = match &self.retry {
            Some(Retry::Jellyfin(..)) if transcoded => tr(
                "Le serveur n'a pas pu préparer cette vidéo à la qualité choisie. La lecture directe du fichier d'origine peut encore fonctionner.",
                "The server could not prepare this video at the chosen quality. Direct playback of the original file may still work.",
            ),
            Some(Retry::Jellyfin(..)) => {
                tr("Le serveur n'a pas pu fournir cette vidéo.", "The server could not provide this video.")
            }
            Some(Retry::Local(_)) => {
                tr("Ce fichier ou ce flux n'a pas pu être ouvert.", "This file or stream could not be opened.")
            }
            None => tr("La lecture s'est arrêtée sur une erreur.", "Playback stopped on an error."),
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
                        .child(
                            div()
                                .text_size(px(20.))
                                .font_weight(FontWeight::BOLD)
                                .child(tr("Lecture impossible", "Playback failed")),
                        )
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
                                    button("err-retry", Btn::Primary, Some(Icon::Retry), tr("Réessayer", "Retry"))
                                        .w_full()
                                        .h(px(44.))
                                        .on_click(cx.listener(|this, _, w, cx| this.retry_playback(w, cx))),
                                )
                                .when(transcoded, |d| {
                                    d.child(
                                        button(
                                            "err-direct",
                                            Btn::Secondary,
                                            None,
                                            tr("Essayer en lecture directe", "Try direct playback"),
                                        )
                                        .w_full()
                                        .h(px(44.))
                                        .on_click(cx.listener(
                                            |this, _, w, cx| {
                                                // for this playback only: the preference is not changed
                                                this.jellyfin_quality = None;
                                                this.retry_playback(w, cx);
                                            },
                                        )),
                                    )
                                })
                                .child(
                                    button(
                                        "err-back",
                                        Btn::Ghost,
                                        None,
                                        tr("Retour au catalogue", "Back to the catalog"),
                                    )
                                    .w_full()
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        this.error = None;
                                        this.retry = None;
                                        this.close_media(&CloseMedia, w, cx);
                                    })),
                                ),
                        ),
                ),
        )
    }

    /// Keyboard shortcuts by category, with the keys in use. A click outside closes it.
    pub(super) fn help_overlay(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let table = keys::table(&crate::prefs::get().shortcuts);
        let line = |label: &'static str, keys: Vec<String>| {
            div()
                .min_h(px(34.))
                .flex()
                .items_center()
                .gap_3()
                .child(div().flex_1().min_w_0().text_size(px(13.)).text_color(theme::c(theme::T2)).child(label))
                .when(keys.is_empty(), |d| {
                    d.child(
                        div().text_size(px(12.)).text_color(theme::c(theme::T3)).child(tr("Aucune touche", "No key")),
                    )
                })
                .children(keys.into_iter().map(key_badge))
        };
        let sections = Category::ALL.map(|category| {
            let shortcuts = Shortcut::ALL.into_iter().filter(move |s| s.category() == category);
            div()
                .flex_1()
                .min_w(px(300.))
                .flex()
                .flex_col()
                .child(div().mb_1().child(overline(category.label(), accent())))
                .children(shortcuts.map(|s| line(s.label(), table[&s].iter().map(|k| keys::format(k)).collect())))
                .children(
                    keys::FIXED
                        .into_iter()
                        .filter(|(c, ..)| *c == category)
                        .map(|(_, key, label)| line(label.get(), vec![key.get().into()])),
                )
        });
        div()
            .id("help-overlay")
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
            .on_click(cx.listener(|this, _, w, cx| this.toggle_help(&ShowHelp, w, cx)))
            .child(
                div()
                    .id("help-panel")
                    .occlude()
                    .w(px(780.))
                    .max_w_full()
                    .max_h_full()
                    .overflow_y_scroll()
                    .p_6()
                    .rounded(px(14.))
                    .bg(theme::c(theme::S1))
                    .border_1()
                    .border_color(theme::c(theme::LINE))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex_none()
                            .mb_4()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(icon(Icon::Keyboard, 22.))
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(20.))
                                    .font_weight(FontWeight::BOLD)
                                    .child(tr("Raccourcis clavier", "Keyboard shortcuts")),
                            )
                            .child(
                                icon_button("help-close", Icon::Close, false)
                                    .on_click(cx.listener(|this, _, w, cx| this.toggle_help(&ShowHelp, w, cx))),
                            ),
                    )
                    .child(div().flex_none().flex().flex_wrap().gap_x(px(40.)).gap_y(px(20.)).children(sections))
                    .child(div().flex_none().mt_4().text_size(px(12.)).text_color(theme::c(theme::T3)).child(tr(
                        "Les touches se changent dans Préférences › Raccourcis clavier.",
                        "Keys can be changed in Preferences › Keyboard shortcuts.",
                    ))),
            )
    }

    /// Restarts what failed (error dialog).
    pub(super) fn retry_playback(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        match self.retry.take() {
            Some(Retry::Jellyfin(item, source, start, asked)) => {
                self.play_with_tracks(*item, source, start, asked, window, cx)
            }
            Some(Retry::Local(source)) => self.load(&source, window, cx),
            None => {}
        }
        cx.notify();
    }
}
