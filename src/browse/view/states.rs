//! Special states: server unreachable (automatic retry).

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::secondary;
use crate::browse::Browser;
use crate::icons::Icon;
use crate::ui::theme::{ERR, c};
use crate::ui::widgets::{Btn, button, icon, mini_spinner};

impl Browser {
    pub(super) fn unreachable_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let name = if self.session.server_name.is_empty() {
            "Le serveur".to_string()
        } else {
            format!("« {} »", self.session.server_name)
        };
        let left = self.retry_at.map(|at| at.saturating_duration_since(std::time::Instant::now()).as_secs() + 1);
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .p_6()
            .text_center()
            .child(
                div()
                    .size(px(64.))
                    .rounded(px(32.))
                    .bg(c(0x2A1318))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(Icon::ServerOff, 28.).text_color(c(ERR))),
            )
            .child(div().text_size(px(20.)).font_weight(FontWeight::BOLD).child("Serveur injoignable"))
            .child(
                div()
                    .max_w(px(520.))
                    .text_color(secondary())
                    .child(format!("{name} ne répond pas à l'adresse {}.", self.session.server))
                    .child("Vérifie que le serveur est allumé et que tu es sur le bon réseau."),
            )
            .children(left.map(|s| {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(mini_spinner("retry-wait"))
                    .child(format!("Nouvelle tentative dans {s} s"))
            }))
            .child(
                div()
                    .mt_3()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(px(10.))
                    .when(self.offline.count(&self.session) > 0, |d| {
                        d.child(button("go-downloads", Btn::Primary, Some(Icon::Download), "Téléchargements").on_click(
                            cx.listener(|this, _, window, cx| this.navigate(crate::browse::Nav::Downloads, window, cx)),
                        ))
                    })
                    .child(
                        button("retry", Btn::Primary, Some(Icon::Retry), "Réessayer maintenant")
                            .on_click(cx.listener(|this, _, _, cx| this.retry_now(cx))),
                    )
                    .child(
                        button("change-server", Btn::Secondary, None, "Autre compte ou serveur")
                            .on_click(cx.listener(|this, _, window, cx| this.add_account(window, cx))),
                    )
                    .child(button("go-local", Btn::Ghost, None, "Lire un fichier local").on_click(
                        cx.listener(|this, _, window, cx| this.navigate(crate::browse::Nav::Local, window, cx)),
                    )),
            )
            .into_any_element()
    }
}
