//! Library: title and number of titles, sort (name, date added, year, rating, duration,
//! random; direction),
//! filters (unwatched, favorites, 4K, genres), poster grid loaded as you scroll.

use gpui::{AnyElement, Context, FontWeight, SharedString, Window, div, prelude::*, px, uniform_list};

use super::shell::thousands;
use super::{GAP, PAD_BOTTOM, PAD_TOP, PAD_X, POSTER_W, ROW_GAP, page_title, secondary, skeleton};
use crate::browse::{Browser, Page};
use crate::icons::Icon;
use crate::jellyfin::{Item, Sort, has_resolution_filter};
use crate::ui::theme::{LINE, S2, T2, c};
use crate::ui::widgets::{chip, icon_button, segment, segmented};

/// Columns and poster width for an available width (fluid columns,
/// 148 px minimum).
pub(super) fn grid_columns(width: f32) -> (usize, f32) {
    let cols = (((width + GAP) / (POSTER_W + GAP)).floor() as usize).max(1);
    let card = (width - GAP * (cols - 1) as f32) / cols as f32;
    (cols, card)
}

/// Rows loaded ahead of time above and below the screen.
const PREFETCH_ROWS: usize = 3;

/// Height of a grid row: poster, title, subtitle, gutter.
pub(super) fn grid_row_height(card: f32) -> f32 {
    card * 1.5 + 8. + 20. + 17. + ROW_GAP
}

impl Browser {
    pub(super) fn library_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(Page::Library { lib, items, total, loading, query, genres, .. }) = self.stack.last() else {
            return div().into_any_element();
        };
        let width = self.content_width(window);
        let (cols, card) = grid_columns(width);
        let rows = items.len().div_ceil(cols);
        let count = if *total > 0 || !*loading { format!("{} titres", thousands(*total)) } else { String::new() };

        let sorts = [
            (Sort::Name, "Nom"),
            (Sort::DateAdded, "Date d'ajout"),
            (Sort::Year, "Année"),
            (Sort::Rating, "Note"),
            (Sort::Runtime, "Durée"),
            (Sort::Random, "Aléatoire"),
        ];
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
            // sort direction (none in random order: another click on it shuffles again)
            .when(query.sort != Sort::Random, |d| {
                d.child(
                    div().bg(c(S2)).rounded(px(8.)).child(
                        icon_button("sort-dir", Icon::Sort, false)
                            .when(query.reversed, |d| d.text_color(crate::ui::theme::accent()))
                            .on_click(
                                cx.listener(|this, _, _, cx| this.set_library_query(|q| q.reversed = !q.reversed, cx)),
                            ),
                    ),
                )
            })
            .child(div().w(px(1.)).h(px(24.)).mx_2().bg(c(LINE)))
            .child(chip("f-unplayed", Some(Icon::Eye), "Non vus", query.unplayed_only).on_click(
                cx.listener(|this, _, _, cx| this.set_library_query(|q| q.unplayed_only = !q.unplayed_only, cx)),
            ))
            .child(chip("f-favorites", Some(Icon::Heart), "Favoris", query.favorites_only).on_click(
                cx.listener(|this, _, _, cx| this.set_library_query(|q| q.favorites_only = !q.favorites_only, cx)),
            ))
            .when(has_resolution_filter(lib), |d| {
                d.child(
                    chip("f-4k", None, "4K", query.only_4k)
                        .on_click(cx.listener(|this, _, _, cx| this.set_library_query(|q| q.only_4k = !q.only_4k, cx))),
                )
            })
            .children(genres.iter().map(|g| {
                let on = query.genres.contains(g);
                let genre = g.clone();
                chip(SharedString::from(format!("g-{g}")), None, g.clone(), on)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_library_query(|q| q.toggle_genre(&genre), cx)))
            }));

        // a playlist keeps its own order: nothing to sort nor to filter
        let toolbar = (lib.kind != "Playlist").then_some(toolbar);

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
                .children(toolbar);

        let body: AnyElement = if items.is_empty() && *loading {
            // grid skeletons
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
            let grid = uniform_list(
                "library-grid",
                rows,
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    let Some(Page::Library { items, total, loading, .. }) = this.stack.last() else {
                        return Vec::new();
                    };
                    // loads more when nearing the end
                    if !*loading && (items.len() as u32) < *total && range.end * cols + cols * 3 >= items.len() {
                        this.load_library_page(cx);
                    }
                    // (a lone first row is also asked for by the list, to measure it)
                    if range.len() > 1 || rows == 1 {
                        this.refresh_shown(range.start * cols..range.end * cols, cx);
                    }
                    let Some(Page::Library { items, .. }) = this.stack.last() else { return Vec::new() };
                    // only the items of the displayed rows (not the whole library)
                    let start = range.start;
                    let first = (start * cols).min(items.len());
                    let last = (range.end * cols).min(items.len());
                    let items: Vec<Item> = items[first..last].to_vec();
                    let (before, after) =
                        (start.saturating_sub(PREFETCH_ROWS)..start, range.end..range.end + PREFETCH_ROWS);
                    let rows: Vec<_> = range
                        .map(|r| {
                            let cards: Vec<_> = items
                                .iter()
                                .skip((r - start) * cols)
                                .take(cols)
                                .map(|i| this.poster_card(i, "lib", card, false, true, cx).into_any_element())
                                .collect();
                            div().h(px(row_h)).px(px(PAD_X)).flex().gap(px(GAP)).children(cards)
                        })
                        .collect();
                    // Rows next to the screen are loaded ahead of time, requested after
                    // the visible ones: a free thread takes a request as soon as it arrives.
                    if let Some(Page::Library { items, .. }) = this.stack.last() {
                        for rows in [after, before] {
                            let (a, b) = ((rows.start * cols).min(items.len()), (rows.end * cols).min(items.len()));
                            for i in &items[a..b] {
                                this.prefetch_picture(i, super::Shape::Poster);
                            }
                        }
                    }
                    rows
                }),
            )
            .track_scroll(self.grid_scroll.clone())
            .size_full()
            .pb(px(PAD_BOTTOM));
            let handle = self.grid_scroll.0.borrow().base_handle.clone();
            div().flex_1().min_h_0().relative().child(grid).children(self.scrollbar(&handle, cx)).into_any_element()
        };

        div().size_full().flex().flex_col().child(header).child(body).into_any_element()
    }
}
