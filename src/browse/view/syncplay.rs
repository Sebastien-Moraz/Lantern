//! SyncPlay page: the group joined (participants, leaving it), otherwise the groups open
//! on the server, to join, and the creation of one.

use gpui::{AnyElement, Context, FontWeight, SharedString, div, prelude::*, px, svg};

use super::{PAD_BOTTOM, PAD_TOP, PAD_X, discreet, page_title, secondary, section_title};
use crate::browse::{BrowseEvent, Browser};
use crate::i18n::tr;
use crate::icons::Icon;
use crate::jellyfin::SyncPlayGroup;
use crate::ui::theme::{ERR, LINE, S1, S3, T2, c};
use crate::ui::widgets::{Btn, button, mini_spinner, tag};

/// What a group is doing, in words.
fn state_label(group: &SyncPlayGroup) -> &'static str {
    match group.state.as_str() {
        "Playing" => tr("Lecture en cours", "Playing"),
        "Paused" => tr("En pause", "Paused"),
        "Waiting" => tr("En attente des participants", "Waiting for participants"),
        _ => tr("Rien en lecture", "Nothing playing"),
    }
}

fn card() -> gpui::Div {
    div().p_4().rounded(px(12.)).border_1().border_color(c(LINE)).bg(c(S1))
}

/// Icon, name and second line of a group.
fn heading(group: &SyncPlayGroup, detail: String) -> gpui::Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(14.))
        .child(
            div()
                .size(px(40.))
                .flex_none()
                .rounded(px(8.))
                .bg(c(S3))
                .flex()
                .items_center()
                .justify_center()
                .text_color(c(T2))
                .child(svg().path(Icon::Users.path()).size(px(20.)).text_color(c(T2))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().truncate().font_weight(FontWeight::BOLD).child(group.group_name.clone()))
                .child(div().truncate().text_size(px(12.)).text_color(discreet()).child(detail)),
        )
}

impl Browser {
    pub(super) fn syncplay_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let content = match &self.groups.joined {
            Some(group) => self.joined_group(group, cx),
            None => self.open_groups(cx),
        };
        let page = div().id("syncplay").size_full().px(px(PAD_X)).pt(px(PAD_TOP)).pb(px(PAD_BOTTOM)).child(
            div()
                .max_w(px(850.))
                .flex()
                .flex_col()
                .child(page_title("SyncPlay"))
                .child(div().mt_1().text_color(secondary()).child(tr(
                    "Regarde une vidéo à plusieurs : lecture, pause et avancement sont les mêmes pour tout le groupe.",
                    "Watch a video together: playback, pause and position are the same for the whole group.",
                )))
                .children(
                    self.groups.error.clone().map(|e| div().mt_4().text_color(c(ERR)).text_size(px(13.)).child(e)),
                )
                .child(content),
        );
        self.scrolling(page, cx)
    }

    fn joined_group(&self, group: &SyncPlayGroup, cx: &mut Context<Self>) -> AnyElement {
        card()
            .mt_5()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div().flex().items_center().gap_4().child(heading(group, state_label(group).into())).child(
                    button(
                        "leave-group",
                        Btn::Secondary,
                        Some(Icon::Close),
                        tr("Quitter le groupe", "Leave the group"),
                    )
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(BrowseEvent::LeaveGroup))),
                ),
            )
            .child(section_title(format!("Participants · {}", group.participants.len())))
            .child(div().flex().flex_wrap().gap_2().children(group.participants.iter().map(|p| tag(p.clone()))))
            .child(div().text_size(px(13.)).text_color(discreet()).child(tr(
                "Lance un film ou un épisode du catalogue : il démarre chez tout le monde.",
                "Start a movie or an episode from the catalog: it starts for everyone.",
            )))
            .into_any_element()
    }

    fn open_groups(&self, cx: &mut Context<Self>) -> AnyElement {
        let joining = self.groups.joining.is_some();
        let list: Vec<AnyElement> = match &self.groups.open {
            None if self.groups.error.is_some() => Vec::new(),
            None => vec![mini_spinner("groups-loading").into_any_element()],
            Some(open) if open.is_empty() => {
                vec![
                    div()
                        .text_color(discreet())
                        .child(tr("Aucun groupe sur le serveur pour l'instant.", "No group on the server for now."))
                        .into_any_element(),
                ]
            }
            Some(open) => open
                .iter()
                .map(|g| {
                    let id = g.group_id.clone();
                    let detail = format!("{} · {}", state_label(g), g.participants.join(", "));
                    card()
                        .flex()
                        .items_center()
                        .gap_4()
                        .child(heading(g, detail))
                        .child(
                            button(
                                SharedString::from(format!("join-{id}")),
                                Btn::Secondary,
                                None,
                                tr("Rejoindre", "Join"),
                            )
                            .when(joining, |d| d.opacity(0.38))
                            .on_click(cx.listener(move |this, _, _, cx| this.join_group(id.clone(), cx))),
                        )
                        .into_any_element()
                })
                .collect(),
        };
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .mt_5()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        button(
                            "create-group",
                            Btn::Primary,
                            Some(Icon::Users),
                            tr("Créer un groupe", "Create a group"),
                        )
                        .when(joining, |d| d.opacity(0.38))
                        .on_click(cx.listener(|this, _, _, cx| this.create_group(cx))),
                    )
                    .when(joining, |d| d.child(mini_spinner("group-joining"))),
            )
            .child(div().mt_8().mb_3().child(section_title(tr("Groupes ouverts", "Open groups"))))
            .child(div().flex().flex_col().gap_2().children(list))
            .into_any_element()
    }
}
