//! Search: field (icon, clear), result count, people found, poster grid.

use gpui::{AnyElement, Context, FontWeight, Window, div, prelude::*, px, svg};

use super::library::grid_columns;
use super::{GAP, PAD_BOTTOM, PAD_TOP, PAD_X, ROW_GAP, secondary};
use crate::browse::{Browser, Page, SearchPage};
use crate::i18n::{count, tr};
use crate::icons::Icon;
use crate::ui::theme::{LINE, S2, T3, accent, c};
use crate::ui::widgets::icon_button;

impl Browser {
    pub(super) fn search_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(Page::Search(SearchPage { results, loading, people, loading_people })) = self.stack.last() else {
            return div().into_any_element();
        };
        let (cols, card) = grid_columns(self.content_width(window));
        let term = self.search.read(cx).text.trim().to_string();
        let focused = self.search.read(cx).is_focused(window);

        let field = div()
            .h(px(48.))
            .pl(px(14.))
            .pr(px(6.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(10.))
            .bg(c(S2))
            .border_1()
            .border_color(if focused { accent() } else { c(LINE) })
            .child(svg().path(Icon::Search.path()).size(px(20.)).flex_none().text_color(c(T3)))
            .child(div().flex_1().min_w_0().h_full().child(self.search.clone()))
            .when(!term.is_empty(), |d| {
                d.child(
                    icon_button("search-clear", Icon::Close, false)
                        .on_click(cx.listener(|this, _, window, cx| this.clear_search(window, cx))),
                )
            });

        let n = results.len() + people.len();
        // (nothing found among the titles: the people may still come)
        let status = if *loading || (n == 0 && *loading_people) {
            Some(tr("Recherche…", "Searching…").to_string())
        } else if term.is_empty() {
            None
        } else if n == 0 {
            Some(trf!("Aucun résultat pour « {term} ».", "No results for “{term}”."))
        } else {
            Some(count(n as u64, ("résultat", "résultats"), ("result", "results")))
        };
        let rows: Vec<AnyElement> = results
            .chunks(cols)
            .map(|chunk| {
                div()
                    .flex()
                    .gap(px(GAP))
                    .children(chunk.iter().map(|i| self.poster_card(i, "search", card, true, true, cx)))
                    .into_any_element()
            })
            .collect();

        let page = div()
            .id("search")
            .size_full()
            .px(px(PAD_X))
            .pt(px(PAD_TOP))
            .pb(px(PAD_BOTTOM))
            .flex()
            .flex_col()
            .child(field)
            .children(status.map(|s| {
                div()
                    .mt_4()
                    .mb_3()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(secondary())
                    .child(s)
            }))
            .children(self.people_row(people, cx).map(|row| div().flex_none().mb(px(ROW_GAP)).child(row)))
            .child(div().flex().flex_col().gap(px(ROW_GAP)).children(rows));
        self.scrolling(page, cx)
    }
}
