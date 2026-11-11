//! Barre de contrôles du bas : progression, lecture, volume, temps.

use super::*;

/// Largeur de l'aperçu d'image au survol de la barre.
const PREVIEW_W: f32 = 240.;

impl Player {
    pub(super) fn seek_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let st = &self.st;
        let dur = st.duration.max(0.001);
        let played = self.scrubbing.unwrap_or((st.pos / dur).clamp(0., 1.) as f32);
        let cached = (st.cache_end / dur).clamp(0., 1.) as f32;
        let active = self.seek_hover_x.is_some() || self.scrubbing.is_some();
        let bounds = self.seek_bounds.get();
        let record = self.seek_bounds.clone();

        // aperçus d'image (Jellyfin) au-dessus du temps, si le serveur en fournit
        let preview = self.jellyfin.as_ref().and_then(|j| j.trickplay.as_ref());
        let tooltip = self.seek_hover_x.filter(|_| st.duration > 0.).map(|x| {
            let f = Self::fraction_at(bounds, x);
            let secs = f as f64 * st.duration;
            let (w, h) = match preview {
                Some(t) => (PREVIEW_W, PREVIEW_W * t.info.height as f32 / t.info.width.max(1) as f32),
                None => (64., 0.),
            };
            // garde la bulle dans la fenêtre
            let left = (x - bounds.origin.x - px(w / 2.)).max(px(0.)).min(bounds.size.width - px(w));
            div()
                .absolute()
                .bottom(px(22.))
                .left(left)
                .w(px(w))
                .flex()
                .flex_col()
                .items_center()
                .gap_1()
                .when_some(preview, |d, t| {
                    d.child(
                        div()
                            .w(px(w))
                            .h(px(h))
                            .rounded_md()
                            .overflow_hidden()
                            .border_2()
                            .border_color(white())
                            .bg(black())
                            .children(t.thumb(secs).map(|i| img(i).size_full().object_fit(ObjectFit::Cover))),
                    )
                })
                .child(
                    div()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(black().opacity(0.85))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(fmt_time(secs)),
                )
        });

        div()
            .id("seek")
            .relative()
            .w_full()
            .h(px(20.))
            .flex()
            .items_center()
            .cursor_pointer()
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                if !*h && this.scrubbing.is_none() {
                    this.seek_hover_x = None;
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                this.seek_hover_x = Some(e.position.x);
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    let f = Self::fraction_at(this.seek_bounds.get(), e.position.x);
                    this.scrubbing = Some(f);
                    this.seek_to_fraction(f, true);
                    cx.notify();
                }),
            )
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(if active { 6. } else { 4. }))
                    .rounded_full()
                    .bg(white().opacity(0.22))
                    .child(canvas(move |b, _, _| record.set(b), |_, _, _, _| {}).absolute().size_full())
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .h_full()
                            .w(relative(cached))
                            .rounded_full()
                            .bg(white().opacity(0.3)),
                    )
                    .child(div().absolute().top_0().left_0().h_full().w(relative(played)).rounded_full().bg(accent())),
            )
            // pastille
            .when(active, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(3.))
                        .left(bounds.size.width * played - px(7.))
                        .size(px(14.))
                        .rounded_full()
                        .bg(accent()),
                )
            })
            .children(tooltip)
    }

    pub(super) fn volume_control(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let v = if self.st.muted { 0. } else { (self.st.volume / 100.).clamp(0., 1.) as f32 };
        let vol_icon = match v {
            0.0 => Icon::Mute,
            v if v < 0.5 => Icon::Volume,
            _ => Icon::Volume,
        };
        let record = self.vol_bounds.clone();
        div()
            .flex()
            .items_center()
            .child(
                round_icon_button("mute", vol_icon, 24.)
                    .on_click(cx.listener(|this, _, w, cx| this.toggle_mute(&ToggleMute, w, cx))),
            )
            .child(
                div()
                    .id("volume")
                    .w(px(84.))
                    .h(px(20.))
                    .mr_2()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseDownEvent, _, cx| {
                            this.dragging_volume = true;
                            let f = Self::fraction_at(this.vol_bounds.get(), e.position.x);
                            this.set_volume(f as f64 * 100., cx);
                        }),
                    )
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(4.))
                            .rounded_full()
                            .bg(white().opacity(0.3))
                            .child(canvas(move |b, _, _| record.set(b), |_, _, _, _| {}).absolute().size_full())
                            .child(div().absolute().top_0().left_0().h_full().w(relative(v)).rounded_full().bg(white()))
                            .child(
                                div()
                                    .absolute()
                                    .top(px(-4.))
                                    .left(self.vol_bounds.get().size.width * v - px(6.))
                                    .size(px(12.))
                                    .rounded_full()
                                    .bg(white()),
                            ),
                    ),
            )
    }

    pub(super) fn bottom_controls(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let st = &self.st;
        let subs_on = self.tracks.iter().any(|t| t.kind == TrackKind::Sub && t.selected);
        let has_subs = self.tracks.iter().any(|t| t.kind == TrackKind::Sub);
        let time = if self.show_remaining && st.duration > 0. {
            format!("-{} / {}", fmt_time(st.duration - st.pos), fmt_time(st.duration))
        } else {
            format!("{} / {}", fmt_time(st.pos), fmt_time(st.duration))
        };

        div()
            .id("controls")
            .occlude()
            .absolute()
            .bottom_0()
            .left_0()
            .w_full()
            .pt(px(56.))
            .px_4()
            .pb_2()
            .flex()
            .flex_col()
            .bg(linear_gradient(
                0.,
                linear_color_stop(black().opacity(0.85), 0.),
                linear_color_stop(transparent_black(), 1.),
            ))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.hovering_controls = *h;
                cx.notify();
            }))
            .child(self.seek_bar(cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        round_icon_button("play", if st.paused { Icon::Play } else { Icon::Pause }, 30.)
                            .on_click(cx.listener(|this, _, w, cx| this.play_pause(&PlayPause, w, cx))),
                    )
                    .child(
                        skip_button("back10", Icon::Back10)
                            .on_click(cx.listener(|this, _, w, cx| this.seek_back10(&SeekBack10, w, cx))),
                    )
                    .child(
                        skip_button("fwd10", Icon::Fwd10)
                            .on_click(cx.listener(|this, _, w, cx| this.seek_fwd10(&SeekFwd10, w, cx))),
                    )
                    .child(self.volume_control(cx))
                    .child(
                        div()
                            .id("time")
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .text_sm()
                            .hover(|s| s.bg(white().opacity(0.1)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_remaining = !this.show_remaining;
                                cx.notify();
                            }))
                            .child(time),
                    )
                    .child(div().flex_1())
                    .when(has_subs, |d| {
                        d.child(
                            round_icon_button("subs", Icon::Subtitles, 24.)
                                .relative()
                                .when(subs_on, |b| {
                                    b.child(
                                        div()
                                            .absolute()
                                            .bottom(px(6.))
                                            .left(px(12.))
                                            .w(px(16.))
                                            .h(px(3.))
                                            .rounded_full()
                                            .bg(accent()),
                                    )
                                })
                                .on_click(cx.listener(|this, _, w, cx| this.cycle_subs(&CycleSubs, w, cx))),
                        )
                    })
                    .child(round_icon_button("settings", Icon::Settings, 24.).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.menu = if this.menu == Menu::Closed { Menu::Main } else { Menu::Closed };
                            this.available_shaders = shaders::available();
                            if let Some(m) = &this.mpv {
                                this.tracks = m.tracks();
                            }
                            cx.notify();
                        },
                    )))
                    .child(
                        icon_button(
                            "fullscreen",
                            if window.is_fullscreen() { Icon::FullscreenExit } else { Icon::Fullscreen },
                            true,
                        )
                        .on_click(|_, w, _| w.toggle_fullscreen()),
                    ),
            )
    }
}
