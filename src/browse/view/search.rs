//! Search: field (icon, clear), result count, people found, lines of dialogue, poster grid.

use gpui::{AnyElement, Context, FontWeight, SharedString, Window, div, prelude::*, px, svg, white};

use super::{GAP, PAD_BOTTOM, PAD_TOP, PAD_X, ROW_GAP, Shape, THUMB_W, cover, discreet, image_key, secondary};
use crate::browse::{Browser, Page, SearchPage};
use crate::i18n::{count, tr};
use crate::icons::Icon;
use crate::jellyfin::quotes::FoundQuote;
use crate::ui::theme::{LINE, S2, T3, accent, c};
use crate::ui::widgets::icon_button;

impl Browser {
    pub(super) fn search_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(Page::Search(SearchPage { results, loading, people, loading_people, quotes, loading_quotes })) =
            self.stack.last()
        else {
            return div().into_any_element();
        };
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

        let n = results.len() + people.len() + quotes.len();
        // (nothing found among the titles: the people and the lines may still come)
        let status = if *loading || (n == 0 && (*loading_people || *loading_quotes)) {
            Some(tr("Recherche…", "Searching…").to_string())
        } else if term.is_empty() {
            None
        } else if n == 0 {
            Some(trf!("Aucun résultat pour « {term} ».", "No results for “{term}”."))
        } else {
            Some(count(n as u64, ("résultat", "résultats"), ("result", "results")))
        };
        let grid = self.poster_grid("search", results.len(), self.content_width(window), cx, |page| match page {
            Page::Search(SearchPage { results, .. }) => results,
            _ => &[],
        });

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
            .children(self.quotes_row(quotes, cx).map(|row| div().flex_none().mb(px(ROW_GAP)).child(row)))
            .child(grid);
        self.scrolling(page, cx)
    }

    fn quotes_row(&self, quotes: &[FoundQuote], cx: &mut Context<Self>) -> Option<AnyElement> {
        let cards = quotes.iter().enumerate().map(|(n, q)| self.quote_card(n, q, cx)).collect();
        self.scroll_row("quotes", tr("Répliques", "Quotes").into(), None, (THUMB_W + GAP) * 3., cards, cx)
    }

    /// Picture of the title with the time of the line, the line, the title: a click plays it
    /// from there. `n`: its rank (several lines may be of the same title).
    fn quote_card(&self, n: usize, found: &FoundQuote, cx: &mut Context<Self>) -> AnyElement {
        let FoundQuote { quote, item } = found;
        // (the poster only for want of a wide image, not while it loads)
        let shape = if image_key(item, Shape::Thumb).is_some() { Shape::Thumb } else { Shape::Poster };
        let picture = self.picture(item, shape);
        let (target, start) = (item.clone(), quote.start_secs());
        let group = SharedString::from(format!("quote-{n}"));
        let text = &quote.text;
        div()
            .id(group.clone())
            .group(group.clone())
            .flex_none()
            .w(px(THUMB_W))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.play(target.clone(), start, cx)))
            .child(
                div()
                    .relative()
                    .w(px(THUMB_W))
                    .h(px(THUMB_W * 9. / 16.))
                    .rounded(px(8.))
                    .overflow_hidden()
                    .bg(c(S2))
                    .children(cover(picture, 8.))
                    .child(
                        div()
                            .absolute()
                            .right(px(8.))
                            .bottom(px(8.))
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(4.))
                            .bg(gpui::black().opacity(0.72))
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(quote.timecode()),
                    )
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
                            .group_hover(group, |s| s.border_color(white().opacity(0.9))),
                    ),
            )
            .child(div().mt_2().font_weight(FontWeight::SEMIBOLD).line_clamp(3).child(trf!("« {text} »", "“{text}”")))
            .child(div().mt_1().text_size(px(12.)).text_color(discreet()).truncate().child(quote.title()))
            .into_any_element()
    }
}
