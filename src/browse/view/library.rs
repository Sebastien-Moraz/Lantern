//! Library: title and number of titles, sort (name, date added, year, direction),
//! filters (unwatched, genres), poster grid loaded as you scroll.

use gpui::{
    AnyElement, Context, FontWeight, MouseButton, MouseDownEvent, Pixels, SharedString, Window, div, prelude::*, px,
    uniform_list,
};

use super::shell::thousands;
use super::{GAP, PAD_BOTTOM, PAD_TOP, PAD_X, POSTER_W, ROW_GAP, page_title, secondary, skeleton};
use crate::browse::{Browser, Page};
use crate::icons::Icon;
use crate::jellyfin::{Item, Sort};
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

/// Width of the scrollbar's clickable area, and minimum height of the thumb.
const SCROLLBAR_W: f32 = 14.;
const THUMB_MIN_H: f32 = 48.;

/// Geometry of the grid's scrollbar: (top of the track, height of the
/// track, top of the thumb within the track, height of the thumb, maximum scroll).
fn scrollbar_geometry(handle: &gpui::ScrollHandle) -> Option<(Pixels, f32, f32, f32, f32)> {
    let bounds = handle.bounds();
    let view_h = bounds.size.height / px(1.);
    let max = handle.max_offset().height / px(1.);
    if view_h <= 0. || max <= 1. {
        return None; // everything fits on screen (or not measured yet)
    }
    let thumb_h = (view_h * view_h / (view_h + max)).max(THUMB_MIN_H).min(view_h);
    let at = (-(handle.offset().y / px(1.)) / max).clamp(0., 1.);
    Some((bounds.origin.y, view_h, at * (view_h - thumb_h), thumb_h, max))
}

impl Browser {
    /// Scrollbar to the right of the grid: a thumb to drag; a click in the
    /// track brings the thumb there.
    fn grid_scrollbar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let handle = self.grid_scroll.0.borrow().base_handle.clone();
        let (_, _, thumb_top, thumb_h, _) = scrollbar_geometry(&handle)?;
        let dragging = self.scroll_drag.is_some();
        Some(
            div()
                .id("grid-scrollbar")
                .occlude()
                .group("grid-scrollbar")
                .absolute()
                .top_0()
                .bottom_0()
                .right(px(4.))
                .w(px(SCROLLBAR_W))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, e: &MouseDownEvent, _, cx| {
                        let handle = this.grid_scroll.0.borrow().base_handle.clone();
                        let Some((track_top, _, thumb_top, thumb_h, _)) = scrollbar_geometry(&handle) else { return };
                        let y = (e.position.y - track_top) / px(1.);
                        // on the thumb: hold it where it was grabbed; elsewhere in the
                        // track: it centers itself under the mouse
                        let grab =
                            if (thumb_top..thumb_top + thumb_h).contains(&y) { y - thumb_top } else { thumb_h / 2. };
                        this.scroll_drag = Some(px(grab));
                        this.drag_grid_scrollbar(e.position.y, cx);
                        cx.stop_propagation();
                    }),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(thumb_top))
                        .right(px(3.))
                        .w(px(6.))
                        .h(px(thumb_h))
                        .rounded(px(3.))
                        .bg(gpui::white().opacity(if dragging { 0.5 } else { 0.22 }))
                        .group_hover("grid-scrollbar", |s| s.bg(gpui::white().opacity(0.5))),
                ),
        )
    }

    /// Scrollbar drag: the grid follows the mouse (`y` coordinate in the window).
    pub(in crate::browse) fn drag_grid_scrollbar(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let Some(grab) = self.scroll_drag else { return };
        let handle = self.grid_scroll.0.borrow().base_handle.clone();
        let Some((track_top, view_h, _, thumb_h, max)) = scrollbar_geometry(&handle) else { return };
        let room = (view_h - thumb_h).max(1.);
        let at = (((y - track_top - grab) / px(1.)) / room).clamp(0., 1.);
        handle.set_offset(gpui::point(handle.offset().x, px(-at * max)));
        cx.notify();
    }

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
            // sort direction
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
                                this.picture_later(i, super::Shape::Poster, true);
                            }
                        }
                    }
                    rows
                }),
            )
            .track_scroll(self.grid_scroll.clone())
            .size_full()
            .pb(px(PAD_BOTTOM));
            div().flex_1().min_h_0().relative().child(grid).children(self.grid_scrollbar(cx)).into_any_element()
        };

        div().size_full().flex().flex_col().child(header).child(body).into_any_element()
    }
}
