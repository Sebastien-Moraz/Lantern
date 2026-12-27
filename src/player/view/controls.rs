//! Bottom controls ("Lantern" design): seek bar (buffered, position,
//! chapters, picture preview, time and chapter name on hover), play, ±10 s, next episode, volume, time,
//! subtitles, settings, fullscreen.

use super::*;
use crate::jellyfin::syncplay::Reaction;
use crate::player::syncplay::initials;

/// Size of the picture preview shown when hovering the bar.
const PREVIEW_W: f32 = 240.;
/// Height of the strip of the SyncPlay group, above the seek bar, margin included.
const GROUP_STRIP_H: f32 = 36.;
/// Participants shown by their initials; the others are only counted.
const AVATARS: usize = 4;

/// Always the same color for the same name.
fn avatar_color(name: &str) -> gpui::Hsla {
    let hash = name.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b.into()));
    gpui::hsla((hash % 360) as f32 / 360., 0.5, 0.36, 1.)
}

impl Player {
    pub(super) fn seek_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let st = &self.st;
        let dur = st.duration.max(0.001);
        let played = self.scrubbing.unwrap_or((st.pos / dur).clamp(0., 1.) as f32);
        let cached = (st.cache_end / dur).clamp(0., 1.) as f32;
        let active = self.seek_hover_x.is_some() || self.scrubbing.is_some();
        let bounds = self.seek_bounds.get();
        let record = self.seek_bounds.clone();
        let width = bounds.size.width;

        let chapters = self.chapters();
        // preview (Jellyfin) above the time
        let preview = self.jellyfin.as_ref().and_then(|j| j.trickplay.as_ref());
        let hover = self.seek_hover_x.filter(|_| st.duration > 0.).map(|x| {
            let f = Self::fraction_at(bounds, x);
            let secs = f as f64 * st.duration;
            let h = preview.map_or(0., |t| PREVIEW_W * t.info.height as f32 / t.info.width.max(1) as f32);
            let chapter = current_chapter(chapters, secs).map(|i| chapter_label(chapters, i));
            let w = if preview.is_some() || chapter.is_some() { PREVIEW_W } else { 80. };
            let left = (x - bounds.origin.x - px(w / 2.)).max(px(0.)).min(width - px(w));
            div()
                .absolute()
                .bottom(px(30.))
                .left(left)
                .w(px(w))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .when_some(preview, |d, t| {
                    d.child(
                        div()
                            .relative()
                            .w(px(w))
                            .h(px(h))
                            .rounded(px(6.))
                            .overflow_hidden()
                            .border_2()
                            .border_color(white())
                            .bg(black())
                            .children(t.thumb(secs).map(|i| img(i).size_full().object_fit(ObjectFit::Cover))),
                    )
                })
                .child(
                    div()
                        .h(px(26.))
                        .max_w_full()
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(6.))
                        .bg(theme::c(theme::BG).opacity(0.9))
                        .text_size(px(13.))
                        .font_weight(FontWeight::BOLD)
                        .child(div().flex_none().child(fmt_time(secs)))
                        .children(chapter.map(|name| {
                            div()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::c(theme::T2))
                                .child(name)
                        })),
                )
        });
        // start of each chapter (the first one, at the very beginning, needs no marker)
        let chapter_marks = chapters
            .iter()
            .map(|c| (c.start_secs() / dur) as f32)
            .filter(|f| st.duration > 0. && *f > 0. && *f < 1.)
            .map(|f| {
                div().absolute().top_0().left(relative(f)).ml(px(-1.)).w(px(2.)).h_full().bg(white().opacity(0.8))
            });
        // vertical marker at the hovered position
        let marker = self.seek_hover_x.filter(|_| self.scrubbing.is_none()).map(|x| {
            div()
                .absolute()
                .top(px(4.))
                .left(x - bounds.origin.x - px(1.))
                .w(px(2.))
                .h(px(12.))
                .bg(white().opacity(0.9))
        });
        let (track_top, track_h) = if active { (7., 6.) } else { (8., 4.) };

        div()
            .id("seek")
            .relative()
            .w_full()
            .h(px(20.))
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
            .child(canvas(move |b, _, _| record.set(b), |_, _, _, _| {}).absolute().size_full())
            .child(
                div()
                    .absolute()
                    .left_0()
                    .w_full()
                    .top(px(track_top))
                    .h(px(track_h))
                    .rounded(px(track_h / 2.))
                    .bg(white().opacity(0.26))
                    .overflow_hidden()
                    .child(div().absolute().top_0().left_0().h_full().w(relative(cached)).bg(white().opacity(0.42)))
                    .child(div().absolute().top_0().left_0().h_full().w(relative(played)).bg(accent()))
                    .children(chapter_marks),
            )
            .children(marker)
            // white knob (hover, drag)
            .when(active, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(3.))
                        .left(width * played - px(7.))
                        .size(px(14.))
                        .rounded(px(7.))
                        .bg(white()),
                )
            })
            .children(hover)
    }

    pub(super) fn volume_control(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let v = if self.st.muted { 0. } else { (self.st.volume / VOLUME_MAX).clamp(0., 1.) as f32 };
        let record = self.vol_bounds.clone();
        let w = self.vol_bounds.get().size.width;
        div()
            .flex()
            .items_center()
            .child(
                icon_button("mute", if v == 0. { Icon::Mute } else { Icon::Volume }, true)
                    .on_click(cx.listener(|this, _, w, cx| this.toggle_mute(&ToggleMute, w, cx))),
            )
            .child(
                div()
                    .id("volume")
                    .relative()
                    .w(px(92.))
                    .h(px(44.))
                    .mr_1()
                    .flex_none()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseDownEvent, _, cx| {
                            this.dragging_volume = true;
                            let f = Self::fraction_at(this.vol_bounds.get(), e.position.x);
                            this.set_volume(f as f64 * VOLUME_MAX, cx);
                        }),
                    )
                    .child(canvas(move |b, _, _| record.set(b), |_, _, _, _| {}).absolute().size_full())
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .w_full()
                            .top(px(20.))
                            .h(px(4.))
                            .rounded(px(2.))
                            .bg(white().opacity(0.26)),
                    )
                    // 100 %: amplified beyond
                    .child(
                        div()
                            .absolute()
                            .top(px(17.))
                            .left(relative((100. / VOLUME_MAX) as f32))
                            .w(px(1.))
                            .h(px(10.))
                            .bg(white().opacity(0.4)),
                    )
                    .child(div().absolute().left_0().top(px(20.)).h(px(4.)).w(relative(v)).rounded(px(2.)).bg(white()))
                    .child(
                        div().absolute().top(px(16.)).left(w * v - px(6.)).size(px(12.)).rounded(px(6.)).bg(white()),
                    ),
            )
    }

    /// SyncPlay group: who is watching (opens the menu of the group), and the reactions.
    fn group_strip(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let people = &self.group()?.participants;
        let circle = |i: usize| {
            div()
                .size(px(24.))
                .flex_none()
                .when(i > 0, |d| d.ml(px(-6.)))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(12.))
                .border_1()
                .border_color(black().opacity(0.6))
                .text_size(px(10.))
                .font_weight(FontWeight::BOLD)
        };
        let shown = people.len().min(AVATARS);
        let avatars = people.iter().take(AVATARS).enumerate();
        let presence = div()
            .id("group-presence")
            .h_full()
            .min_w_0()
            .max_w(px(320.))
            .pl(px(4.))
            .pr(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(16.))
            .bg(white().opacity(0.1))
            .cursor_pointer()
            .hover(|s| s.bg(white().opacity(0.18)))
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .on_click(cx.listener(|this, _, _, cx| this.open_menu(Menu::Group, cx)))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .children(avatars.map(|(i, p)| circle(i).bg(avatar_color(p)).child(initials(p))))
                    .when(people.len() > shown, |d| {
                        d.child(circle(shown).bg(theme::c(theme::S3)).child(format!("+{}", people.len() - shown)))
                    }),
            )
            .child(div().min_w_0().truncate().child(people.join(", ")))
            .child(div().flex_none().text_color(theme::c(theme::T2)).child(people.len().to_string()));
        let reactions = Reaction::ALL.into_iter().enumerate().map(|(i, reaction)| {
            div()
                .id(("reaction", i))
                .size(px(32.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(16.))
                .cursor_pointer()
                .text_size(px(18.))
                .hover(|s| s.bg(white().opacity(0.16)))
                .on_click(cx.listener(move |this, _, _, cx| this.react(reaction, cx)))
                .child(reaction.emoji())
        });
        Some(
            div()
                .h(px(GROUP_STRIP_H - 4.))
                .mb_1()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(presence)
                .child(div().flex().flex_none().gap(px(2.)).children(reactions)),
        )
    }

    pub(super) fn bottom_controls(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let st = &self.st;
        let (has_subs, subs_on) = if self.jellyfin.is_some() {
            let (choices, current) = self.jellyfin_subs();
            (!choices.is_empty(), current.is_some())
        } else {
            let mut subs = self.tracks.iter().filter(|t| t.kind == TrackKind::Sub).peekable();
            (subs.peek().is_some(), subs.any(|t| t.selected))
        };
        let time = if self.show_remaining && st.duration > 0. {
            format!("-{} / {}", fmt_time(st.duration - st.pos), fmt_time(st.duration))
        } else {
            format!("{} / {}", fmt_time(st.pos), fmt_time(st.duration))
        };
        let next = self.jellyfin.as_ref().and_then(|j| j.next_episode.clone());

        div()
            .id("controls")
            .occlude()
            .absolute()
            .bottom_0()
            .left_0()
            .w_full()
            // (the strip of the group takes the place of the margin: same height)
            .pt(px(if self.sync.is_some() { 64. - GROUP_STRIP_H } else { 64. }))
            .px_6()
            .pb_3()
            .flex()
            .flex_col()
            .bg(linear_gradient(
                0.,
                linear_color_stop(black().opacity(0.88), 0.),
                linear_color_stop(transparent_black(), 1.),
            ))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.hovering_controls = *h;
                cx.notify();
            }))
            .children(self.group_strip(cx))
            .child(self.seek_bar(cx))
            .child(
                div()
                    .mt_1()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(
                        icon_button("play", if st.paused { Icon::Play } else { Icon::Pause }, true)
                            .on_click(cx.listener(|this, _, w, cx| this.play_pause(&PlayPause, w, cx))),
                    )
                    .child(
                        icon_button("back10", Icon::Back10, true)
                            .on_click(cx.listener(|this, _, w, cx| this.seek_back10(&SeekBack10, w, cx))),
                    )
                    .child(
                        icon_button("fwd10", Icon::Fwd10, true)
                            .on_click(cx.listener(|this, _, w, cx| this.seek_fwd10(&SeekFwd10, w, cx))),
                    )
                    .children(next.map(|n| {
                        icon_button("next-episode", Icon::Next, true).on_click(
                            cx.listener(move |this, _, w, cx| this.play_next_episode(n.clone(), false, w, cx)),
                        )
                    }))
                    .child(div().w(px(6.)))
                    .child(self.volume_control(cx))
                    .child(
                        div()
                            .id("time")
                            .h(px(44.))
                            .px(px(10.))
                            .ml(px(6.))
                            .flex()
                            .items_center()
                            .rounded(px(8.))
                            .cursor_pointer()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .hover(|s| s.bg(white().opacity(0.12)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_remaining = !this.show_remaining;
                                cx.notify();
                            }))
                            .child(time),
                    )
                    .child(div().flex_1())
                    .when(has_subs, |d| {
                        d.child(
                            icon_button_on("subs", Icon::Subtitles, true, subs_on)
                                .on_click(cx.listener(|this, _, w, cx| this.cycle_subs(&CycleSubs, w, cx))),
                        )
                    })
                    .child(icon_button_on("settings", Icon::Settings, true, self.menu != Menu::Closed).on_click(
                        cx.listener(|this, _, _, cx| {
                            if this.menu == Menu::Closed {
                                this.menu = Menu::Main;
                            } else {
                                this.close_menu();
                            }
                            this.available_shaders = shaders::available();
                            if let Some(m) = &this.mpv {
                                this.tracks = m.tracks();
                            }
                            cx.notify();
                        }),
                    ))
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
