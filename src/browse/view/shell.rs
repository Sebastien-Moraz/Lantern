//! Side navigation: Home, Search, SyncPlay, libraries (with their number of
//! titles), local files, preferences, account. Icons only below 900 px wide.

use gpui::{Context, Div, FontWeight, SharedString, Stateful, Window, div, prelude::*, px};

use super::{COMPACT_BELOW, SIDE_W, SIDE_W_COMPACT};
use crate::browse::{Browser, Nav};
use crate::i18n::tr;
use crate::icons::Icon;
use crate::jellyfin::Item;
use crate::ui::theme::{ERR, LANTERN, LINE, OK, S0, S2, S3, T1, T2, T3, accent, c};
use crate::ui::widgets::{icon, icon_button};

/// Icon of a library: films, series, anime (star), playlists, otherwise a folder.
fn library_icon(lib: &Item) -> Icon {
    let name = lib.name.to_lowercase();
    if lib.collection_type.as_deref() == Some("playlists") {
        Icon::Playlist
    } else if name.contains("anim") {
        Icon::Star
    } else {
        match lib.collection_type.as_deref() {
            Some("movies") => Icon::Film,
            Some("tvshows") => Icon::Tv,
            _ => Icon::Folder,
        }
    }
}

pub(super) use crate::ui::format::thousands;

/// Navigation entry (40 px): icon, label, optional counter.
fn nav_item(
    id: impl Into<gpui::ElementId>,
    i: Icon,
    label: &str,
    count: Option<u32>,
    on: bool,
    enabled: bool,
    compact: bool,
) -> Stateful<Div> {
    // (an SVG does not take the text color of its parent)
    let color = if on { accent() } else { c(T2) };
    div()
        .id(id)
        .group("nav-item")
        .h(px(40.))
        .flex_none()
        .flex()
        .items_center()
        .gap_3()
        .px_3()
        .rounded(px(8.))
        .font_weight(FontWeight::SEMIBOLD)
        .when(compact, |d| d.justify_center().px_0())
        .when(on, |d| d.bg(c(S3)).text_color(c(T1)))
        .when(!on, |d| d.text_color(c(T2)))
        .when(!on && enabled, |d| d.cursor_pointer().hover(|s| s.bg(c(S2)).text_color(c(T1))))
        .when(!enabled, |d| d.opacity(0.38))
        .child(
            icon(i, 20.).text_color(color).when(!on && enabled, |s| s.group_hover("nav-item", |s| s.text_color(c(T1)))),
        )
        .when(!compact, |d| {
            d.child(div().flex_1().min_w_0().truncate().child(label.to_string())).children(count.map(|n| {
                div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(c(T3)).child(thousands(n))
            }))
        })
}

fn section(label: &str, compact: bool) -> Div {
    if compact {
        return div().h(px(1.)).mx_2().my_3().bg(c(LINE));
    }
    div()
        .pt_4()
        .pb(px(6.))
        .px_3()
        .text_size(px(11.))
        .font_weight(FontWeight::BOLD)
        .text_color(c(T3))
        .child(label.to_uppercase())
}

impl Browser {
    pub(super) fn sidebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = window.viewport_size().width / px(1.) < COMPACT_BELOW;
        let current = self.nav();
        let online = self.client.is_some() && self.home.error.is_none();
        let connected = self.client.is_some();
        let go = |nav: Nav| {
            cx.listener(
                move |this: &mut Browser, _: &gpui::ClickEvent, window: &mut Window, cx: &mut Context<Browser>| {
                    this.navigate(nav.clone(), window, cx)
                },
            )
        };

        let mut libs: Vec<Stateful<Div>> = Vec::new();
        for v in &self.home.views {
            let nav = Nav::Library(v.id.clone());
            let item = nav_item(
                SharedString::from(format!("nav-{}", v.id)),
                library_icon(v),
                &v.name,
                self.home.counts.get(&v.id).copied(),
                current == nav,
                online,
                compact,
            );
            libs.push(if online { item.on_click(go(nav)) } else { item });
        }

        let user = self.session.user_name.clone();
        let initial = user.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or("?".into());
        let status = if !connected {
            tr("pas de serveur", "no server").to_string()
        } else if online {
            trf!("{} · connecté", "{} · connected", self.session.server_name)
        } else {
            trf!("{} · hors ligne", "{} · offline", self.session.server_name)
        };

        div()
            .id("sidebar")
            .w(px(if compact { SIDE_W_COMPACT } else { SIDE_W }))
            .flex_none()
            .h_full()
            .bg(c(S0))
            .border_r_1()
            .border_color(c(LINE))
            .p_3()
            .flex()
            .flex_col()
            .gap(px(2.))
            .overflow_y_scroll()
            // fullscreen: logo and exit-fullscreen at the top
            .when(window.is_fullscreen() && !compact, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .pl_3()
                        .pr_1()
                        .pt(px(6.))
                        .pb_3()
                        .child(icon(Icon::Logo, 24.).text_color(c(LANTERN)))
                        .child(div().text_size(px(15.)).font_weight(FontWeight::EXTRA_BOLD).child("Lantern"))
                        .child(
                            div().ml_auto().child(
                                icon_button("exit-fs", Icon::FullscreenExit, false)
                                    .on_click(|_, w, _| w.toggle_fullscreen()),
                            ),
                        ),
                )
            })
            .child({
                let i = nav_item(
                    "nav-home",
                    Icon::Home,
                    tr("Accueil", "Home"),
                    None,
                    current == Nav::Home,
                    connected,
                    compact,
                );
                if connected { i.on_click(go(Nav::Home)) } else { i }
            })
            .child({
                let i = nav_item(
                    "nav-search",
                    Icon::Search,
                    tr("Rechercher", "Search"),
                    None,
                    current == Nav::Search,
                    online,
                    compact,
                );
                if online { i.on_click(go(Nav::Search)) } else { i }
            })
            .child({
                // (in a group: its number of participants)
                let members = self.groups.joined.as_ref().map(|g| g.participants.len() as u32);
                let on = current == Nav::SyncPlay;
                let i = nav_item("nav-syncplay", Icon::Users, "SyncPlay", members, on, online, compact);
                if online { i.on_click(go(Nav::SyncPlay)) } else { i }
            })
            .when(!libs.is_empty(), |d| d.child(section(tr("Bibliothèques", "Libraries"), compact)).children(libs))
            .child(section(tr("Cet ordinateur", "This computer"), compact))
            .child(
                nav_item(
                    "nav-downloads",
                    Icon::Download,
                    tr("Téléchargements", "Downloads"),
                    None,
                    current == Nav::Downloads,
                    true,
                    compact,
                )
                .on_click(go(Nav::Downloads)),
            )
            .child(
                nav_item(
                    "nav-local",
                    Icon::Folder,
                    tr("Fichiers locaux", "Local files"),
                    None,
                    current == Nav::Local,
                    true,
                    compact,
                )
                .on_click(go(Nav::Local)),
            )
            .child(
                div()
                    .mt_auto()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .flex_none()
                    .child(
                        nav_item(
                            "nav-prefs",
                            Icon::Settings,
                            tr("Préférences", "Preferences"),
                            None,
                            current == Nav::Prefs,
                            true,
                            compact,
                        )
                        .on_click(go(Nav::Prefs)),
                    )
                    // account: opens the preferences (switch account or server)
                    .child(
                        div()
                            .id("account")
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .p_2()
                            .rounded(px(8.))
                            .cursor_pointer()
                            .hover(|s| s.bg(c(S2)))
                            .when(compact, |d| d.justify_center())
                            .on_click(go(Nav::Prefs))
                            .child(self.avatar(
                                connected.then_some(&self.session),
                                if connected { initial } else { "–".into() },
                            ))
                            .when(!compact, |d| {
                                d.child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(div().text_size(px(13.)).font_weight(FontWeight::BOLD).truncate().child(
                                            if connected { user } else { tr("Hors connexion", "Offline").into() },
                                        ))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .text_size(px(12.))
                                                .text_color(c(T3))
                                                .child(
                                                    div().size(px(8.)).flex_none().rounded(px(4.)).bg(c(if online {
                                                        OK
                                                    } else {
                                                        ERR
                                                    })),
                                                )
                                                .child(div().truncate().child(status)),
                                        ),
                                )
                            }),
                    ),
            )
    }
}
