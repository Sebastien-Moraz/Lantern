//! Special states: server unreachable (automatic retry).

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::secondary;
use crate::browse::Browser;
use crate::i18n::tr;
use crate::icons::Icon;
use crate::ui::theme::{ERR, c};
use crate::ui::widgets::{Btn, button, icon, mini_spinner};

impl Browser {
    pub(super) fn unreachable_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let name = if self.session.server_name.is_empty() {
            tr("Le serveur", "The server").to_string()
        } else {
            trf!("« {} »", "“{}”", self.session.server_name)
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
            .child(
                div()
                    .text_size(px(20.))
                    .font_weight(FontWeight::BOLD)
                    .child(tr("Serveur injoignable", "Server unreachable")),
            )
            .child(
                div()
                    .max_w(px(520.))
                    .text_color(secondary())
                    .child(trf!(
                        "{name} ne répond pas à l'adresse {}.",
                        "{name} does not answer at {}.",
                        self.session.server
                    ))
                    .child(tr(
                        "Vérifie que le serveur est allumé et que tu es sur le bon réseau.",
                        "Check that the server is on and that you are on the right network.",
                    )),
            )
            .children(left.map(|s| {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(mini_spinner("retry-wait"))
                    .child(trf!("Nouvelle tentative dans {s} s", "Next attempt in {s} s"))
            }))
            .child(
                div()
                    .mt_3()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(px(10.))
                    .when(self.offline.count(&self.session) > 0, |d| {
                        d.child(
                            button(
                                "go-downloads",
                                Btn::Primary,
                                Some(Icon::Download),
                                tr("Téléchargements", "Downloads"),
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.navigate(crate::browse::Nav::Downloads, window, cx)
                            })),
                        )
                    })
                    .child(
                        button("retry", Btn::Primary, Some(Icon::Retry), tr("Réessayer maintenant", "Retry now"))
                            .on_click(cx.listener(|this, _, _, cx| this.retry_now(cx))),
                    )
                    .child(
                        button(
                            "change-server",
                            Btn::Secondary,
                            None,
                            tr("Autre compte ou serveur", "Other account or server"),
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.add_account(window, cx))),
                    )
                    .child(
                        button("go-local", Btn::Ghost, None, tr("Lire un fichier local", "Play a local file"))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.navigate(crate::browse::Nav::Local, window, cx)),
                            ),
                    ),
            )
            .into_any_element()
    }
}
