//! Actors and directors: their cards on the detail pages, and their own page (their films
//! and series of the catalogue).

use gpui::{AnyElement, Context, FontWeight, SharedString, Stateful, Window, div, prelude::*, px, white};

use super::library::grid_columns;
use super::{GAP, PAD_BOTTOM, PAD_TOP, PAD_X, ROW_GAP, Shape, cover, discreet, page_title, secondary};
use crate::browse::{Browser, Page};
use crate::i18n::tr;
use crate::icons::Icon;
use crate::jellyfin::{Item, Person};
use crate::ui::theme::{S2, c};
use crate::ui::widgets::icon_button;

/// Side of a portrait, and width of its card (the names are wider than the disc).
const PORTRAIT: f32 = 96.;
const CARD_W: f32 = 116.;
/// Scroll of a row of people at each click on its arrows.
const CARDS_STEP: f32 = (CARD_W + GAP) * 4.;

/// "John Krasinski" → "JK".
fn initials(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    let last = words.last().filter(|_| words.len() > 1);
    words.first().into_iter().chain(last).filter_map(|w| w.chars().next()).flat_map(char::to_uppercase).collect()
}

impl Browser {
    /// Row of the actors and directors of `item`.
    pub(super) fn cast_row(&self, item: &Item, cx: &mut Context<Self>) -> Option<AnyElement> {
        let cards: Vec<AnyElement> =
            item.cast().into_iter().map(|p| self.person_card(p, cx).into_any_element()).collect();
        self.scroll_row(&format!("cast-{}", item.id), tr("Distribution", "Cast").into(), None, CARDS_STEP, cards, cx)
    }

    /// Row of the people found by a search.
    pub(super) fn people_row(&self, people: &[Person], cx: &mut Context<Self>) -> Option<AnyElement> {
        let cards = people.iter().map(|p| self.person_card(p, cx).into_any_element()).collect();
        self.scroll_row("people", tr("Personnes", "People").into(), None, CARDS_STEP, cards, cx)
    }

    /// Round portrait (the initials without one), name, role: a click opens the page.
    fn person_card(&self, person: &Person, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let target = person.as_item();
        let group: SharedString = format!("person-{}", person.id).into();
        let picture = self.picture(&target, Shape::Portrait);
        let role = match person.kind.as_str() {
            "Director" => tr("Réalisation", "Director").to_string(),
            _ => person.role.clone().unwrap_or_default(),
        };
        div()
            .id(group.clone())
            .group(group.clone())
            .flex_none()
            .w(px(CARD_W))
            .flex()
            .flex_col()
            .items_center()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.open(target.clone(), cx)))
            .child(
                div()
                    .relative()
                    .size(px(PORTRAIT))
                    .rounded(px(PORTRAIT / 2.))
                    .bg(c(S2))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(picture.is_none(), |d| {
                        d.child(
                            div()
                                .text_size(px(24.))
                                .font_weight(FontWeight::EXTRA_BOLD)
                                .text_color(secondary())
                                .child(initials(&person.name)),
                        )
                    })
                    .children(cover(picture, PORTRAIT / 2.))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .rounded(px(PORTRAIT / 2.))
                            .border_2()
                            .border_color(gpui::transparent_black())
                            .group_hover(group, |s| s.border_color(white().opacity(0.9))),
                    ),
            )
            .child(
                div()
                    .mt_2()
                    .max_w_full()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(person.name.clone()),
            )
            .child(div().max_w_full().text_size(px(12.)).text_color(discreet()).truncate().child(role))
    }

    /// Page of a person: name, number of titles, grid of posters.
    pub(super) fn person_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(Page::Person { person, items }) = self.stack.last() else { return div().into_any_element() };
        let (cols, card) = grid_columns(self.content_width(window));
        let count = match items {
            None => tr("Chargement…", "Loading…").to_string(),
            Some(v) if v.len() > 1 => trf!("{} titres", "{} titles", v.len()),
            Some(v) => trf!("{} titre", "{} title", v.len()),
        };
        let rows: Vec<AnyElement> = items
            .as_deref()
            .unwrap_or_default()
            .chunks(cols)
            .map(|chunk| {
                div()
                    .flex()
                    .gap(px(GAP))
                    .children(chunk.iter().map(|i| self.poster_card(i, "person", card, true, true, cx)))
                    .into_any_element()
            })
            .collect();
        let page = div()
            .id("person")
            .size_full()
            .px(px(PAD_X))
            .pt(px(PAD_TOP))
            .pb(px(PAD_BOTTOM))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .mb_6()
                    .child(icon_button("person-back", Icon::ArrowLeft, true).on_click(cx.listener(|this, _, _, cx| {
                        this.back(cx);
                    })))
                    .child(page_title(person.name.clone()))
                    .child(div().text_color(secondary()).child(count)),
            )
            .child(div().flex().flex_col().gap(px(ROW_GAP)).children(rows));
        self.scrolling(page, cx)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn initials_of_names() {
        use super::initials;
        assert_eq!(initials("John Krasinski"), "JK");
        assert_eq!(initials("James Badge Dale"), "JD");
        assert_eq!(initials("Élodie"), "É");
        assert_eq!(initials(""), "");
    }
}
