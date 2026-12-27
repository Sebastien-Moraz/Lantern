//! Library: title and number of titles, sort (name, date added, year, rating, duration,
//! random; direction),
//! filters in a panel opened by a single button (state, quality, rating, decade, genres),
//! poster grid loaded as you scroll.

use std::ops::Range;

use gpui::{
    AnyElement, Context, Div, FontWeight, SharedString, Stateful, Window, anchored, deferred, div, prelude::*, px,
    uniform_list,
};

use super::login::error_box;
use super::rows::{Rows, rows};
use super::shell::thousands;
use super::{GAP, PAD_BOTTOM, PAD_TOP, PAD_X, POSTER_W, ROW_GAP, loading_line, page_title, secondary, skeleton};
use crate::browse::{Browser, Page};
use crate::i18n::tr;
use crate::icons::Icon;
use crate::jellyfin::{Item, LibraryQuery, Sort, decade_label, genre_label, has_resolution_filter};
use crate::ui::theme::{LINE, S1, S2, S3, T1, T2, T3, c};
use crate::ui::widgets::{Btn, button, chip, count_badge, icon, icon_button, overline, segment, segmented};

/// Columns and poster width for an available width (fluid columns,
/// 148 px minimum).
pub(super) fn grid_columns(width: f32) -> (usize, f32) {
    let cols = (((width + GAP) / (POSTER_W + GAP)).floor() as usize).max(1);
    let card = (width - GAP * (cols - 1) as f32) / cols as f32;
    (cols, card)
}

/// Minimum ratings offered.
const RATINGS: [u32; 3] = [6, 7, 8];

/// Width of the filters panel.
const FILTERS_W: f32 = 460.;

/// Section of the filters panel: title, then its chips.
fn filter_section(title: &str, chips: impl IntoIterator<Item = Stateful<Div>>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(overline(title, c(T3)))
        .child(div().flex().flex_wrap().gap_2().children(chips))
}

/// Rows loaded ahead of time above and below the screen.
const PREFETCH_ROWS: usize = 3;

/// Height of a grid row: poster, title, subtitle, gutter.
pub(super) fn grid_row_height(card: f32) -> f32 {
    card * 1.5 + 8. + 20. + 17. + ROW_GAP
}

/// The titles, or the next ones, could not be loaded: why, and a button to try again.
fn load_failure(error: &str, cx: &mut Context<Browser>) -> Div {
    let text = trf!("Impossible de charger les titres : {error}", "Could not load the titles: {error}");
    div().flex().items_center().gap_3().child(error_box(text).flex_1().min_w_0()).child(
        button("library-retry", Btn::Secondary, Some(Icon::Retry), tr("Réessayer", "Retry"))
            .on_click(cx.listener(|this, _, _, cx| this.load_library_page(cx))),
    )
}

impl Browser {
    /// Grid of posters inside a page that scrolls as a whole: only the rows on screen are built.
    /// `items`: the titles, in the page displayed.
    pub(super) fn poster_grid(
        &self,
        key: &'static str,
        count: usize,
        width: f32,
        cx: &mut Context<Self>,
        items: fn(&Page) -> &[Item],
    ) -> Rows {
        let (cols, card) = grid_columns(width);
        let row_h = grid_row_height(card) - ROW_GAP;
        rows(key, count.div_ceil(cols), row_h, ROW_GAP, cx, move |this, range, cx| {
            let Some(page) = this.stack.last() else { return Vec::new() };
            let titles = |rows: Range<usize>| {
                let all = items(page);
                &all[(rows.start * cols).min(all.len())..(rows.end * cols).min(all.len())]
            };
            let around = [range.end..range.end + PREFETCH_ROWS, range.start.saturating_sub(PREFETCH_ROWS)..range.start];
            let shown = titles(range)
                .chunks(cols)
                .map(|row| {
                    let cards: Vec<_> = row.iter().map(|i| this.poster_card(i, key, card, true, true, cx)).collect();
                    div().h(px(row_h)).flex().gap(px(GAP)).children(cards).into_any_element()
                })
                .collect();
            for i in around.into_iter().flat_map(titles) {
                this.prefetch_picture(i, super::Shape::Poster);
            }
            shown
        })
    }

    pub(super) fn library_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(Page::Library { lib, items, total, loading, load_error, query, filters_open, .. }) = self.stack.last()
        else {
            return div().into_any_element();
        };
        let width = self.content_width(window);
        let (cols, card) = grid_columns(width);
        let rows = items.len().div_ceil(cols);
        let count = match *total {
            0 if *loading || load_error.is_some() => String::new(),
            1 => tr("1 titre", "1 title").to_string(),
            n => trf!("{} titres", "{} titles", thousands(n)),
        };

        let sorts = [
            (Sort::Name, tr("Nom", "Name")),
            (Sort::DateAdded, tr("Date d'ajout", "Date added")),
            (Sort::Year, tr("Année", "Year")),
            (Sort::Rating, tr("Note", "Rating")),
            (Sort::Runtime, tr("Durée", "Duration")),
            (Sort::Random, tr("Aléatoire", "Random")),
        ];
        let toolbar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(T2))
                    .mr_1()
                    .child(tr("Trier par", "Sort by")),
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
            .child(self.filter_button(window, cx));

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
        } else if let Some(e) = load_error.as_ref().filter(|_| items.is_empty()) {
            div().flex_1().px(px(PAD_X)).child(load_failure(e, cx)).into_any_element()
        } else if items.is_empty() {
            let text = if query.active_filter_count() > 0 {
                tr("Aucun titre ne correspond à ces filtres.", "No title matches these filters.")
            } else {
                tr("Aucun titre ici pour le moment.", "No title here yet.")
            };
            div().flex_1().px(px(PAD_X)).text_color(secondary()).child(text).into_any_element()
        } else {
            let row_h = grid_row_height(card);
            let grid = uniform_list(
                "library-grid",
                rows,
                cx.processor(move |this, range: Range<usize>, _, cx| {
                    let Some(Page::Library { items, total, loading, load_error, exhausted, .. }) = this.stack.last()
                    else {
                        return Vec::new();
                    };
                    // loads more when nearing the end (after a failure, only once asked to)
                    let idle = !*loading && !*exhausted && load_error.is_none();
                    if idle && (items.len() as u32) < *total && range.end * cols + cols * 3 >= items.len() {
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
                    let shown = &items[first..last];
                    let (before, after) =
                        (start.saturating_sub(PREFETCH_ROWS)..start, range.end..range.end + PREFETCH_ROWS);
                    let rows: Vec<_> = range
                        .map(|r| {
                            let cards: Vec<_> = shown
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
                    for rows in [after, before] {
                        let (a, b) = ((rows.start * cols).min(items.len()), (rows.end * cols).min(items.len()));
                        for i in &items[a..b] {
                            this.prefetch_picture(i, super::Shape::Poster);
                        }
                    }
                    rows
                }),
            )
            .track_scroll(self.grid_scroll.clone())
            .size_full()
            .pb(px(PAD_BOTTOM));
            let handle = self.grid_scroll.0.borrow().base_handle.clone();
            let grid = div().flex_1().min_h_0().relative().child(grid).children(self.scrollbar(&handle, cx));
            let failure =
                load_error.as_ref().map(|e| div().flex_none().px(px(PAD_X)).py_3().child(load_failure(e, cx)));
            div().flex_1().min_h_0().flex().flex_col().child(grid).children(failure).into_any_element()
        };

        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .child(header)
            .child(body)
            // under the open panel: a click anywhere else only closes it
            .when(*filters_open, |d| {
                d.child(div().absolute().top_0().left_0().size_full().occlude().on_any_mouse_down(cx.listener(
                    |this, _, _, cx| {
                        this.close_filters(cx);
                    },
                )))
            })
            .into_any_element()
    }

    /// The button of the filters, with the number of those in use; its panel hangs under it.
    fn filter_button(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let Some(Page::Library { query, filters_open, .. }) = self.stack.last() else { return div() };
        let (count, open) = (query.active_filter_count() as u32, *filters_open);
        let panel = open.then(|| {
            // (kept inside the window when the button is close to its edge)
            let anchor = anchored().snap_to_window_with_margin(px(12.)).child(self.filters_panel(window, cx));
            div().absolute().top(px(44.)).left_0().child(deferred(anchor))
        });
        div()
            .relative()
            .flex_none()
            .child(
                div()
                    .id("filters")
                    .h(px(36.))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded(px(8.))
                    .bg(c(if open { S3 } else { S2 }))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(if open || count > 0 { T1 } else { T2 }))
                    .cursor_pointer()
                    .hover(|s| s.bg(c(S3)).text_color(c(T1)))
                    .child(icon(Icon::Filter, 18.))
                    .child(tr("Filtres", "Filters"))
                    .when(count > 0, |d| d.child(count_badge(count)))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_filters(cx))),
            )
            .children(panel)
    }

    /// The filters, in sections. They apply at once, the panel stays open.
    fn filters_panel(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(Page::Library { lib, query, filters, filters_loading, .. }) = self.stack.last() else {
            return div().into_any_element();
        };
        let choice = |id: String, icon: Option<Icon>, label: String, on: bool, change: fn(&mut LibraryQuery)| {
            chip(SharedString::from(id), icon, label, on)
                .on_click(cx.listener(move |this, _, _, cx| this.set_filters(change, cx)))
        };

        let mut state = vec![
            choice("f-unplayed".into(), Some(Icon::Eye), tr("Non vus", "Unwatched").into(), query.unplayed_only, |q| {
                q.unplayed_only = !q.unplayed_only
            }),
            choice(
                "f-favorites".into(),
                Some(Icon::Heart),
                tr("Favoris", "Favorites").into(),
                query.favorites_only,
                |q| q.favorites_only = !q.favorites_only,
            ),
        ];
        if has_resolution_filter(lib) {
            state.push(choice("f-4k".into(), None, "4K".into(), query.only_4k, |q| q.only_4k = !q.only_4k));
            state.push(choice("f-hdr".into(), None, "HDR".into(), query.only_hdr, |q| q.only_hdr = !q.only_hdr));
        }

        let ratings = [None].into_iter().chain(RATINGS.map(Some)).map(|rating| {
            let label = rating.map_or(tr("Toutes", "All").to_string(), |r| format!("{r}+"));
            chip(SharedString::from(format!("f-rating-{label}")), None, label, query.min_rating == rating)
                .on_click(cx.listener(move |this, _, _, cx| this.set_filters(|q| q.min_rating = rating, cx)))
        });

        let decades = [None].into_iter().chain(filters.decades().into_iter().map(Some)).map(|decade| {
            let label = decade.map_or(tr("Toutes", "All").to_string(), decade_label);
            chip(SharedString::from(format!("f-decade-{label}")), None, label, query.decade == decade)
                .on_click(cx.listener(move |this, _, _, cx| this.set_filters(|q| q.set_decade(decade), cx)))
        });

        // the years of the chosen decade, to narrow it down (another click: the whole decade again)
        let years = query.decade.map(|d| filters.years_of(d)).filter(|years| years.len() > 1).map(|years| {
            years.into_iter().map(|year| {
                chip(SharedString::from(format!("f-year-{year}")), None, year.to_string(), query.year == Some(year))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_filters(|q| q.year = (q.year != Some(year)).then_some(year), cx)
                    }))
            })
        });

        let genres = filters.genres.iter().map(|g| {
            let genre = g.clone();
            chip(SharedString::from(format!("g-{g}")), None, genre_label(g).to_string(), query.genres.contains(g))
                .on_click(cx.listener(move |this, _, _, cx| this.set_filters(|q| q.toggle_genre(&genre), cx)))
        });

        let header = div()
            .flex_none()
            .flex()
            .items_center()
            .px_5()
            .py_3()
            .border_b_1()
            .border_color(c(LINE))
            .child(div().flex_1().text_size(px(16.)).font_weight(FontWeight::BOLD).child(tr("Filtres", "Filters")))
            .when(query.active_filter_count() > 0, |d| {
                d.child(
                    button("f-reset", Btn::Ghost, Some(Icon::Retry), tr("Réinitialiser les filtres", "Reset filters"))
                        .on_click(cx.listener(|this, _, _, cx| this.set_filters(LibraryQuery::clear_filters, cx))),
                )
            })
            .child(button("f-close", Btn::Ghost, None, tr("Fermer", "Close")).on_click(cx.listener(
                |this, _, _, cx| {
                    this.close_filters(cx);
                },
            )));

        let height = (window.viewport_size().height / px(1.) - 24.).clamp(200., 600.);
        div()
            .id("filters-panel")
            .occlude()
            .w(px(FILTERS_W))
            .max_h(px(height))
            .flex()
            .flex_col()
            .rounded(px(12.))
            .bg(c(S1))
            .border_1()
            .border_color(c(LINE))
            .shadow_lg()
            .child(header)
            .child(
                div()
                    .id("filters-sections")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_5()
                    .child(filter_section(tr("État & Qualité", "Status & quality"), state))
                    .child(filter_section(tr("Note minimale", "Minimum rating"), ratings))
                    .when(!filters.years.is_empty(), |d| {
                        d.child(
                            filter_section(tr("Décennie", "Decade"), decades)
                                .children(years.map(|years| div().flex().flex_wrap().gap_2().children(years))),
                        )
                    })
                    .when(!filters.genres.is_empty(), |d| d.child(filter_section("Genres", genres)))
                    .when(*filters_loading && filters.years.is_empty() && filters.genres.is_empty(), |d| {
                        d.child(loading_line("filters-loading"))
                    }),
            )
            .into_any_element()
    }
}
