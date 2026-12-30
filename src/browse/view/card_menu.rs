//! Menu of a card of the home (right click, or its "···" button): watched mark, favorite,
//! removal from the "Resume" row.

use std::sync::Arc;

use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, MouseButton, MouseDownEvent, SharedString, Stateful, anchored,
    deferred, div, prelude::*, px, white,
};

use crate::browse::Browser;
use crate::browse::marks::CardMenu;
use crate::i18n::tr;
use crate::icons::Icon;
use crate::jellyfin::Item;
use crate::ui::theme::{LINE, S1, S3, T1, T2, c};
use crate::ui::widgets::icon;

const MENU_W: f32 = 280.;

/// A line of the menu.
fn entry(id: &'static str, i: Icon, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(36.))
        .px_3()
        .flex()
        .items_center()
        .gap_3()
        .rounded(px(6.))
        .text_size(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c(T1))
        .cursor_pointer()
        .hover(|s| s.bg(c(S3)))
        .child(icon(i, 16.).text_color(c(T2)))
        .child(label)
}

impl Browser {
    /// A card of the home with its menu: opened by a right click.
    pub(super) fn with_card_menu(
        &self,
        card: Stateful<Div>,
        item: &Item,
        key: &str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (item, resuming) = (Arc::new(item.clone()), key == "resume");
        card.on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.open_card_menu(CardMenu { item: item.clone(), resuming, at: e.position }, cx);
            }),
        )
    }

    /// "···" in the corner of the image of a hovered card: opens the same menu.
    pub(super) fn card_menu_button(
        &self,
        item: Arc<Item>,
        key: &str,
        group: &SharedString,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let resuming = key == "resume";
        div()
            .id(SharedString::from(format!("{group}-menu")))
            .absolute()
            .top(px(8.))
            .left(px(8.))
            .size(px(28.))
            .rounded(px(14.))
            .bg(gpui::black().opacity(0.62))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(3.))
            .opacity(0.)
            .group_hover(group.clone(), |s| s.opacity(1.))
            .hover(|s| s.bg(gpui::black().opacity(0.85)))
            .children((0..3).map(|_| div().size(px(3.5)).rounded(px(2.)).bg(white())))
            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                // not the card's click (which plays or opens)
                cx.stop_propagation();
                this.open_card_menu(CardMenu { item: item.clone(), resuming, at: e.position() }, cx);
            }))
    }

    /// The menu open on a card, over the whole page: a click anywhere else only closes it.
    pub(super) fn card_menu_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let CardMenu { item, resuming, at } = self.card_menu.clone()?;
        let (played, favorite) = (item.played(), item.favorite());
        let action = |entry: Stateful<Div>, run: fn(&mut Self, &Item, &mut Context<Self>)| {
            let item = item.clone();
            entry.on_click(cx.listener(move |this, _, _, cx| {
                this.close_card_menu(cx);
                run(this, &item, cx);
            }))
        };
        let watched = item.is_playable().then(|| {
            let label = if played {
                tr("Marquer comme non vu", "Mark as unwatched")
            } else {
                tr("Marquer comme vu", "Mark as watched")
            };
            action(entry("card-played", Icon::Check, label), |this, item, cx| this.set_played(item, !item.played(), cx))
        });
        let label = if favorite {
            tr("Retirer des favoris", "Remove from favorites")
        } else {
            tr("Ajouter aux favoris", "Add to favorites")
        };
        let favorite = action(entry("card-favorite", Icon::Heart, label), |this, item, cx| {
            this.set_favorite(item, !item.favorite(), cx)
        });
        let in_progress = item.is_playable() && (resuming || item.resume_secs() > 0.);
        let remove = in_progress.then(|| {
            let label = tr("Retirer de « Reprendre la lecture »", "Remove from Continue Watching");
            action(entry("card-clear-resume", Icon::Close, label), |this, item, cx| this.clear_resume(item, cx))
        });
        let panel = div()
            .id("card-menu")
            .occlude()
            .w(px(MENU_W))
            .p(px(6.))
            .flex()
            .flex_col()
            .rounded(px(10.))
            .bg(c(S1))
            .border_1()
            .border_color(c(LINE))
            .shadow_lg()
            .children(watched)
            .child(favorite)
            .children(remove);
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .on_any_mouse_down(cx.listener(|this, _, _, cx| {
                    this.close_card_menu(cx);
                }))
                // (kept inside the window when the card is close to its edge)
                .child(deferred(anchored().position(at).snap_to_window_with_margin(px(8.)).child(panel)))
                .into_any_element(),
        )
    }
}
