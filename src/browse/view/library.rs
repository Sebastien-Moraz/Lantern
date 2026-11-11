//! Bibliothèque : titre et nombre de titres, tri (nom, date d'ajout, année, sens),
//! filtres (non vus, genres), grille d'affiches chargée au fil du défilement.

use gpui::{AnyElement, Context, FontWeight, SharedString, Window, div, prelude::*, px, uniform_list};

use super::shell::thousands;
use super::{GAP, PAD_BOTTOM, PAD_TOP, PAD_X, POSTER_W, ROW_GAP, page_title, secondary, skeleton};
use crate::browse::{Browser, Page};
use crate::icons::Icon;
use crate::jellyfin::{Item, Sort};
use crate::ui::theme::{LINE, S2, T2, c};
use crate::ui::widgets::{chip, icon_button, segment, segmented};

/// Colonnes et largeur des affiches pour une largeur disponible (colonnes fluides,
/// 148 px minimum).
pub(super) fn grid_columns(width: f32) -> (usize, f32) {
    let cols = (((width + GAP) / (POSTER_W + GAP)).floor() as usize).max(1);
    let card = (width - GAP * (cols - 1) as f32) / cols as f32;
    (cols, card)
}

/// Hauteur d'une ligne de grille : affiche, titre, sous-titre, gouttière.
pub(super) fn grid_row_height(card: f32) -> f32 {
    card * 1.5 + 8. + 20. + 17. + ROW_GAP
}

impl Browser {
    pub(super) fn library_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(Page::Library { lib, items, total, loading, query, genres }) = self.stack.last() else {
            return div().into_any_element();
        };
        let width = self.content_width(window);
        let (cols, card) = grid_columns(width);
        let rows = items.len().div_ceil(cols);
        let count = if *total > 0 || !*loading { format!("{} titres", thousands(*total)) } else { String::new() };

        let sorts = [(Sort::Name, "Nom"), (Sort::DateAdded, "Date d'ajout"), (Sort::Year, "Année")];
        let toolbar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(c(T2)).mr_1().child("Trier par"),
            )
            .child(segmented().children(sorts.into_iter().map(|(s, label)| {
                segment(SharedString::from(format!("sort-{label}")), label, query.sort == s).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.set_library_query(
                            |q| {
                                q.sort = s;
                                q.reversed = false;
                            },
                            cx,
                        )
                    },
                ))
            })))
            // sens du tri
            .child(
                div().bg(c(S2)).rounded(px(8.)).child(
                    icon_button("sort-dir", Icon::Sort, false)
                        .when(query.reversed, |d| d.text_color(crate::ui::theme::accent()))
                        .on_click(
                            cx.listener(|this, _, _, cx| this.set_library_query(|q| q.reversed = !q.reversed, cx)),
                        ),
                ),
            )
            .child(div().w(px(1.)).h(px(24.)).mx_2().bg(c(LINE)))
            .child(chip("f-unplayed", Some(Icon::Eye), "Non vus", query.unplayed_only).on_click(
                cx.listener(|this, _, _, cx| this.set_library_query(|q| q.unplayed_only = !q.unplayed_only, cx)),
            ))
            .children(genres.iter().map(|g| {
                let on = query.genre.as_deref() == Some(g.as_str());
                let genre = g.clone();
                chip(SharedString::from(format!("g-{g}")), None, g.clone(), on).on_click(cx.listener(
                    move |this, _, _, cx| {
                        let genre = genre.clone();
                        this.set_library_query(move |q| q.genre = if on { None } else { Some(genre) }, cx)
                    },
                ))
            }));

        let header =
            div()
                .flex_none()
                .px(px(PAD_X))
                .pt(px(PAD_TOP))
                .pb(px(20.))
                .flex()
                .flex_col()
                .gap_4()
                .child(div().flex().items_baseline().gap_3().child(page_title(lib.name.clone())).child(
                    div().text_size(px(15.)).font_weight(FontWeight::MEDIUM).text_color(secondary()).child(count),
                ))
                .child(toolbar);

        let body: AnyElement = if items.is_empty() && *loading {
            // squelettes de la grille
            div()
                .flex_1()
                .px(px(PAD_X))
                .overflow_hidden()
                .flex()
                .flex_col()
                .gap(px(ROW_GAP))
                .children((0..3).map(|r| {
                    div().flex().gap(px(GAP)).children((0..cols).map(move |i| {
                        div().w(px(card)).child(skeleton(
                            SharedString::from(format!("sk-lib-{r}-{i}")),
                            Some(card),
                            card * 1.5,
                        ))
                    }))
                }))
                .into_any_element()
        } else if items.is_empty() {
            div()
                .flex_1()
                .px(px(PAD_X))
                .text_color(secondary())
                .child("Aucun titre ne correspond à ces filtres.")
                .into_any_element()
        } else {
            let row_h = grid_row_height(card);
            uniform_list(
                "library-grid",
                rows,
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    let Some(Page::Library { items, total, loading, .. }) = this.stack.last() else {
                        return Vec::new();
                    };
                    // charge la suite quand on approche de la fin
                    if !*loading && (items.len() as u32) < *total && range.end * cols + cols * 3 >= items.len() {
                        this.load_library_page(cx);
                    }
                    let Some(Page::Library { items, .. }) = this.stack.last() else { return Vec::new() };
                    let items: Vec<Item> = items.clone();
                    range
                        .map(|r| {
                            let cards: Vec<_> = items
                                .iter()
                                .skip(r * cols)
                                .take(cols)
                                .map(|i| this.poster_card(i, "lib", card, false, cx).into_any_element())
                                .collect();
                            div().h(px(row_h)).px(px(PAD_X)).flex().gap(px(GAP)).children(cards)
                        })
                        .collect()
                }),
            )
            .flex_1()
            .pb(px(PAD_BOTTOM))
            .into_any_element()
        };

        div().size_full().flex().flex_col().child(header).child(body).into_any_element()
    }
}
