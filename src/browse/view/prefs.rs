//! Préférences (page complète en phase 5) : pour l'instant, la section Serveur.

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::{PAD_BOTTOM, PAD_TOP, PAD_X, discreet, page_title, secondary, section_title};
use crate::browse::Browser;
use crate::ui::theme::{ERR, LINE, OK, S1, c};
use crate::ui::widgets::{Btn, button};

impl Browser {
    pub(super) fn prefs_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let connected = self.client.is_some();
        let online = connected && self.home.error.is_none();
        let row = |k: &str, v: String| {
            div()
                .flex()
                .gap_4()
                .text_size(px(13.))
                .child(div().w(px(130.)).flex_none().text_color(discreet()).child(k.to_string()))
                .child(div().flex_1().min_w_0().truncate().child(v))
        };
        div()
            .id("prefs")
            .size_full()
            .overflow_y_scroll()
            .px(px(PAD_X))
            .pt(px(PAD_TOP))
            .pb(px(PAD_BOTTOM))
            .child(
                div()
                    .max_w(px(912.))
                    .flex()
                    .flex_col()
                    .child(page_title("Préférences"))
                    .child(div().mt_1().text_color(secondary()).child(
                        "Ces choix s'appliquent à chaque nouvelle lecture. Le menu Réglages du lecteur ne modifie que la vidéo en cours.",
                    ))
                    .child(div().mt_8().mb_3().child(section_title("Serveur")))
                    .child(
                        div()
                            .p_5()
                            .rounded(px(12.))
                            .bg(c(S1))
                            .border_1()
                            .border_color(c(LINE))
                            .flex()
                            .items_center()
                            .gap_6()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex()
                                            .gap_4()
                                            .text_size(px(13.))
                                            .child(div().w(px(130.)).flex_none().text_color(discreet()).child("Serveur"))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .child(div().size(px(8.)).rounded(px(4.)).bg(c(if online { OK } else { ERR })))
                                                    .child(if connected {
                                                        format!(
                                                            "{} · {}",
                                                            self.session.server_name,
                                                            if online { "connecté" } else { "hors ligne" }
                                                        )
                                                    } else {
                                                        "aucun".into()
                                                    }),
                                            ),
                                    )
                                    .when(connected, |d| {
                                        d.child(row("Adresse", self.session.server.clone()))
                                            .child(row("Utilisateur", self.session.user_name.clone()))
                                    }),
                            )
                            .child(
                                button("prefs-change-server", Btn::Secondary, None, if connected { "Changer de serveur" } else { "Se connecter" })
                                    .on_click(cx.listener(|this, _, window, cx| this.change_server(window, cx))),
                            )
                            .when(connected, |d| {
                                d.child(button("prefs-logout", Btn::Ghost, None, "Se déconnecter").on_click(cx.listener(
                                    |this, _, window, cx| this.change_server(window, cx),
                                )))
                            }),
                    )
                    .child(div().mt_2().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(discreet()).child(
                        "Les autres préférences (couleur, lecture par défaut, interface) arrivent avec la phase 5 de la refonte.",
                    )),
            )
            .into_any_element()
    }
}
