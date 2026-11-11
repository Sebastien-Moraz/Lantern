//! Cartes du catalogue : vignette 16:9 (Reprendre, À suivre), affiche 2:3 (rangées,
//! grilles), et rangée horizontale défilante avec ses flèches.

use gpui::{
    AnyElement, Context, Div, FontWeight, SharedString, Stateful, Window, div, linear_color_stop, linear_gradient,
    point, prelude::*, px, white,
};

use super::{GAP, POSTER_W, Shape, THUMB_W, cover, discreet, left_text};
use crate::browse::Browser;
use crate::icons::Icon;
use crate::jellyfin::Item;
use crate::ui::theme::{S2, c};
use crate::ui::widgets::{count_badge, icon, icon_button, progress, seen_badge};

/// Sous-titre d'une carte : « S01E06 · Titre », année, ou avancement.
pub(super) fn subtitle(item: &Item, with_type: bool) -> String {
    let kind = match item.kind.as_str() {
        "Movie" => "Film",
        "Series" => "Série",
        "Episode" => "Épisode",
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

/// Titre d'une carte : la série pour un épisode.
pub(super) fn card_title(item: &Item) -> String {
    match (item.kind.as_str(), &item.series_name) {
        ("Episode", Some(s)) => s.clone(),
        _ => item.name.clone(),
    }
}

/// Bouton lecture rond, visible au survol de la carte.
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

/// Barre d'avancement en bas d'une image (à 8 px des bords).
fn image_progress(fraction: Option<f32>) -> Option<Div> {
    let f = fraction?;
    Some(div().absolute().left(px(8.)).right(px(8.)).bottom(px(8.)).child(progress(f, white().opacity(0.32))))
}

impl Browser {
    /// Vignette 16:9 : un clic lance (ou reprend) la lecture.
    pub(super) fn thumb_card(&self, item: &Item, key: &str, width: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let target = item.clone();
        let resume = if crate::prefs::get().resume { item.resume_secs() } else { 0. };
        let group: SharedString = format!("{key}-{}", item.id).into();
        // « 38 % · reste 1 h 59 » si commencé, sinon « S01E06 · Titre » / année
        let sub = left_text(item).unwrap_or_else(|| subtitle(item, false));
        div()
            .id(group.clone())
            .group(group.clone())
            .flex_none()
            .w(px(width))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.play(target.clone(), resume, cx)))
            .on_hover(cx.listener({
                let item = item.clone();
                move |this, h: &bool, _, cx| this.hover_card(&item, *h, cx)
            }))
            .child(
                div()
                    .relative()
                    .w(px(width))
                    .h(px(width * 9. / 16.))
                    .rounded(px(8.))
                    .overflow_hidden()
                    .bg(c(S2))
                    .children(cover(self.picture(item, Shape::Thumb)))
                    .child(hover_play(&group))
                    .children(image_progress(item.progress()))
                    // contour au survol (dessiné par-dessus l'image)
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
            .child(div().text_size(px(12.)).text_color(discreet()).truncate().child(sub))
    }

    /// Affiche 2:3 : un clic ouvre la fiche (ou la série).
    pub(super) fn poster_card(
        &self,
        item: &Item,
        key: &str,
        width: f32,
        with_type: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let target = item.clone();
        let group: SharedString = format!("{key}-{}", item.id).into();
        let image = self.picture(item, Shape::Poster);
        let unplayed = item.user_data.as_ref().and_then(|u| u.unplayed_item_count).filter(|n| *n > 0);
        let progress_f = item.progress();
        div()
            .id(group.clone())
            .group(group.clone())
            .flex_none()
            .w(px(width))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.open(target.clone(), cx)))
            .on_hover(cx.listener({
                let item = item.clone();
                move |this, h: &bool, _, cx| this.hover_card(&item, *h, cx)
            }))
            .child(
                div()
                    .relative()
                    .w(px(width))
                    .h(px(width * 1.5))
                    .rounded(px(8.))
                    .overflow_hidden()
                    .bg(c(S2))
                    // sans affiche : le titre en capitales sur un dégradé (les vraies
                    // affiches portent déjà leur titre)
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
                    .children(cover(image))
                    .children(image_progress(progress_f))
                    .children(unplayed.map(|n| div().absolute().top(px(8.)).right(px(8.)).child(count_badge(n))))
                    .when(unplayed.is_none() && item.played(), |d| {
                        d.child(div().absolute().top(px(8.)).right(px(8.)).child(seen_badge()))
                    })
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

    /// Rangée défilante : titre, « Tout voir » (facultatif), flèches, cartes.
    pub(super) fn row(
        &self,
        key: &str,
        title: String,
        items: &[Item],
        thumbs: bool,
        see_all: Option<Item>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if items.is_empty() {
            return None;
        }
        let handle = self.scroll_handle(key);
        let step = if thumbs { THUMB_W + GAP } else { POSTER_W + GAP } * 3.;
        let scroll = |dir: f32| {
            let h = handle.clone();
            move |_: &gpui::ClickEvent, window: &mut Window, _: &mut gpui::App| {
                let o = h.offset();
                let max = h.max_offset().width;
                h.set_offset(point((o.x - px(step * dir)).clamp(-max, px(0.)), o.y));
                window.refresh();
            }
        };
        let cards: Vec<AnyElement> = items
            .iter()
            .map(|i| {
                if thumbs {
                    self.thumb_card(i, key, THUMB_W, cx).into_any_element()
                } else {
                    self.poster_card(i, key, POSTER_W, false, cx).into_any_element()
                }
            })
            .collect();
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
                                "Tout voir",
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
                            // la molette verticale fait défiler la page, pas la rangée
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

/// Hauteur relative (fraction du parent).
fn relative_h(f: f32) -> gpui::DefiniteLength {
    gpui::relative(f)
}
