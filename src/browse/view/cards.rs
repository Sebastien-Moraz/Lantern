//! Catalogue cards: 16:9 thumbnail (Resume, Next Up), 2:3 poster (rows,
//! grids), and horizontal scrolling row with its arrows.

use std::sync::Arc;

use gpui::{
    AnyElement, Context, Div, FontWeight, SharedString, Stateful, Window, div, linear_color_stop, linear_gradient,
    point, prelude::*, px, white,
};

use super::{GAP, POSTER_W, Shape, THUMB_W, cover, discreet, left_text};
use crate::browse::Browser;
use crate::i18n::tr;
use crate::icons::Icon;
use crate::jellyfin::Item;
use crate::ui::theme::{S2, c};
use crate::ui::widgets::{count_badge, icon, icon_button, progress, seen_badge};

/// Card subtitle: "S01E06 · Title", year, or progress.
pub(super) fn subtitle(item: &Item, with_type: bool) -> String {
    let kind = match item.kind.as_str() {
        "Movie" => tr("Film", "Movie"),
        "Series" => tr("Série", "Series"),
        "Episode" => tr("Épisode", "Episode"),
        _ => "",
    };
    let mut parts: Vec<String> = Vec::new();
    if with_type && !kind.is_empty() {
        parts.push(kind.into());
    }
    match item.kind.as_str() {
        "Episode" => {
            if let Some(code) = item.episode_code() {
                parts.push(code);
            }
            if !with_type {
                parts.push(item.name.clone());
            }
        }
        _ => {
            if let Some(y) = item.production_year {
                parts.push(y.to_string());
            }
        }
    }
    parts.join(" · ")
}

/// Card title: the series for an episode.
pub(super) fn card_title(item: &Item) -> String {
    match (item.kind.as_str(), &item.series_name) {
        ("Episode", Some(s)) => s.clone(),
        _ => item.name.clone(),
    }
}

/// Round play button, visible when the card is hovered.
fn hover_play(group: &SharedString) -> Div {
    let g = group.clone();
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .opacity(0.)
        .group_hover(g, |s| s.opacity(1.))
        .child(
            div()
                .size(px(44.))
                .rounded(px(22.))
                .bg(gpui::black().opacity(0.62))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(Icon::Play, 24.)),
        )
}

/// Progress bar at the bottom of an image (8 px from the edges).
fn image_progress(fraction: Option<f32>) -> Option<Div> {
    let f = fraction?;
    Some(div().absolute().left(px(8.)).right(px(8.)).bottom(px(8.)).child(progress(f, white().opacity(0.32))))
}

impl Browser {
    /// 16:9 thumbnail: a click starts (or resumes) playback.
    /// `visible`: the card is on screen (or nearly); otherwise its image is not loaded.
    fn thumb_card(&self, item: &Item, key: &str, width: f32, visible: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        // (one copy, shared by what the mouse does)
        let target = Arc::new(item.clone());
        let hovered = target.clone();
        let titled = target.clone();
        let marked = target.clone();
        let resume = if crate::prefs::resume() { item.resume_secs() } else { 0. };
        let group: SharedString = format!("{key}-{}", item.id).into();
        // "38 % · reste 1 h 59" if started, otherwise "S01E06 · Title" / year
        let sub = left_text(item).unwrap_or_else(|| subtitle(item, false));
        div()
            .id(group.clone())
            .group(group.clone())
            .flex_none()
            .w(px(width))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.play(Item::clone(&target), resume, cx)))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| this.hover_card(&hovered, *h, cx)))
            .child(
                div()
                    .relative()
                    .w(px(width))
                    .h(px(width * 9. / 16.))
                    .rounded(px(8.))
                    .overflow_hidden()
                    .bg(c(S2))
                    .children(cover(visible.then(|| self.picture(item, Shape::Thumb)).flatten(), 8.))
                    .child(hover_play(&group))
                    .children(image_progress(item.progress()))
                    .when(self.stack.is_empty(), |d| d.child(self.card_menu_button(marked, key, &group, cx)))
                    // hover outline (drawn on top of the image)
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .rounded(px(8.))
                            .border_2()
                            .border_color(gpui::transparent_black())
                            .group_hover(group.clone(), |s| s.border_color(white().opacity(0.9))),
                    ),
            )
            .child(self.thumb_title(titled, &group, cx))
            .child(div().text_size(px(12.)).text_color(discreet()).truncate().child(sub))
    }

    /// Title under a thumbnail: a click on it opens the page of the series (for an
    /// episode) or of the film, instead of playing.
    fn thumb_title(&self, item: Arc<Item>, group: &SharedString, cx: &mut Context<Self>) -> Div {
        let title = div().mt_2().font_weight(FontWeight::SEMIBOLD).truncate();
        let text = card_title(&item);
        let page = move || match (item.kind.as_str(), &item.series_id) {
            ("Episode", Some(id)) => Item {
                id: id.clone(),
                name: item.series_name.clone().unwrap_or_default(),
                kind: "Series".into(),
                ..Default::default()
            },
            _ => Item::clone(&item),
        };
        // the link is only as wide as its text: the rest of the line still plays
        title.flex().child(
            div()
                .id(SharedString::from(format!("{group}-title")))
                .min_w_0()
                .truncate()
                .hover(|s| s.underline())
                .on_click(cx.listener(move |this, _, _, cx| {
                    // not the card's click (which plays)
                    cx.stop_propagation();
                    this.open(page(), cx);
                }))
                .child(text),
        )
    }

    /// 2:3 poster: a click opens the detail page (or the series).
    pub(super) fn poster_card(
        &self,
        item: &Item,
        key: &str,
        width: f32,
        with_type: bool,
        visible: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let target = Arc::new(item.clone());
        let hovered = target.clone();
        let marked = target.clone();
        let group: SharedString = format!("{key}-{}", item.id).into();
        let image = visible.then(|| self.picture(item, Shape::Poster)).flatten();
        let unplayed = item.user_data.as_ref().and_then(|u| u.unplayed_item_count).filter(|n| *n > 0);
        let progress_f = item.progress();
        div()
            .id(group.clone())
            .group(group.clone())
            .flex_none()
            .w(px(width))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.open(Item::clone(&target), cx)))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| this.hover_card(&hovered, *h, cx)))
            .child(
                div()
                    .relative()
                    .w(px(width))
                    .h(px(width * 1.5))
                    .rounded(px(8.))
                    .overflow_hidden()
                    .bg(c(S2))
                    // no poster: the title in capitals over a gradient (real
                    // posters already carry their title)
                    .when(image.is_none(), |d| {
                        d.child(div().absolute().left_0().bottom_0().w_full().h(relative_h(0.62)).bg(linear_gradient(
                            0.,
                            linear_color_stop(gpui::black().opacity(0.88), 0.),
                            linear_color_stop(gpui::transparent_black(), 1.),
                        )))
                        .child(
                            div()
                                .absolute()
                                .left(px(10.))
                                .right(px(10.))
                                .bottom(px(if progress_f.is_some() { 20. } else { 10. }))
                                .text_size(px(13.))
                                .line_height(px(15.))
                                .font_weight(FontWeight::EXTRA_BOLD)
                                .child(card_title(item).to_uppercase()),
                        )
                    })
                    .children(cover(image, 8.))
                    .children(image_progress(progress_f))
                    .children(unplayed.map(|n| div().absolute().top(px(8.)).right(px(8.)).child(count_badge(n))))
                    .when(unplayed.is_none() && item.played(), |d| {
                        d.child(div().absolute().top(px(8.)).right(px(8.)).child(seen_badge()))
                    })
                    .when(self.stack.is_empty(), |d| d.child(self.card_menu_button(marked, key, &group, cx)))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .rounded(px(8.))
                            .border_2()
                            .border_color(gpui::transparent_black())
                            .group_hover(group.clone(), |s| s.border_color(white().opacity(0.9))),
                    ),
            )
            .child(div().mt_2().font_weight(FontWeight::SEMIBOLD).truncate().child(card_title(item)))
            .child(div().text_size(px(12.)).text_color(discreet()).truncate().child(subtitle(item, with_type)))
    }

    /// Scrolling row: title, "See all" (optional), arrows, cards.
    /// `on_screen`: the row is on screen (or nearly). Only the visible cards (plus
    /// a margin of one screen on each side) are built and load their image: a row of 20 cards
    /// shows only 4 to 8 of them, and each decoded image takes up RAM and video memory.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn row(
        &self,
        key: &str,
        title: String,
        items: &[Item],
        thumbs: bool,
        see_all: Option<Item>,
        on_screen: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if items.is_empty() {
            return None;
        }
        let handle = self.scroll_handle(key);
        let pitch = if thumbs { THUMB_W + GAP } else { POSTER_W + GAP };
        let step = pitch * 3.;
        // row width: measured, otherwise wide (everything is loaded on the first render)
        let view_w = match self.main_width.get() {
            w if w > 0. => w,
            _ => 4000.,
        };
        let left = -(handle.offset().x / px(1.));
        let shown = |i: usize| {
            let x = i as f32 * pitch;
            on_screen && x + pitch > left - view_w && x < left + 2. * view_w
        };
        let cards: Vec<AnyElement> = items
            .iter()
            .enumerate()
            .map(|(n, i)| {
                // (the first one always is: it gives the row its height)
                if n > 0 && !shown(n) {
                    div().flex_none().w(px(pitch - GAP)).into_any_element()
                } else {
                    let card = if thumbs {
                        self.thumb_card(i, key, THUMB_W, shown(n), cx)
                    } else {
                        self.poster_card(i, key, POSTER_W, false, shown(n), cx)
                    };
                    // (on the home only)
                    let card = if self.stack.is_empty() { self.with_card_menu(card, i, key, cx) } else { card };
                    card.into_any_element()
                }
            })
            .collect();
        self.scroll_row(key, title, see_all, step, cards, cx)
    }

    /// Frame of a scrolling row: title, "See all" (optional), arrows that move by `step`.
    pub(super) fn scroll_row(
        &self,
        key: &str,
        title: String,
        see_all: Option<Item>,
        step: f32,
        cards: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if cards.is_empty() {
            return None;
        }
        let handle = self.scroll_handle(key);
        let scroll = |dir: f32| {
            let h = handle.clone();
            move |_: &gpui::ClickEvent, window: &mut Window, _: &mut gpui::App| {
                let o = h.offset();
                let max = h.max_offset().x;
                h.set_offset(point((o.x - px(step * dir)).clamp(-max, px(0.)), o.y));
                window.refresh();
            }
        };
        Some(
            div()
                .mt(px(28.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .mb_3()
                        .child(super::section_title(title))
                        .children(see_all.map(|lib| {
                            crate::ui::widgets::button(
                                SharedString::from(format!("all-{key}")),
                                crate::ui::widgets::Btn::Ghost,
                                None,
                                tr("Tout voir", "See all"),
                            )
                            .h(px(32.))
                            .px(px(10.))
                            .text_size(px(13.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.stack.clear();
                                this.open_library(lib.clone(), cx);
                            }))
                        }))
                        .child(
                            div()
                                .ml_auto()
                                .flex()
                                .gap_1()
                                .child(
                                    icon_button(SharedString::from(format!("{key}-prev")), Icon::ChevronLeft, false)
                                        .on_click(scroll(-1.)),
                                )
                                .child(
                                    icon_button(SharedString::from(format!("{key}-next")), Icon::ChevronRight, false)
                                        .on_click(scroll(1.)),
                                ),
                        ),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("row-{key}")))
                        .track_scroll(&handle)
                        .overflow_x_scroll()
                        .map(|mut d| {
                            // the vertical wheel scrolls the page, not the row
                            d.style().restrict_scroll_to_axis = Some(true);
                            d
                        })
                        .flex()
                        .gap(px(GAP))
                        .children(cards),
                )
                .into_any_element(),
        )
    }
}

/// Relative height (fraction of the parent).
fn relative_h(f: f32) -> gpui::DefiniteLength {
    gpui::relative(f)
}
