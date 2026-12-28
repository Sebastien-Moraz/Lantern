//! Signing in to Jellyfin: server address, Quick Connect (code to approve from an
//! already signed-in device) or username and password.

use gpui::{AnyElement, Context, Div, FontWeight, div, linear_color_stop, linear_gradient, prelude::*, px};

use crate::browse::{Browser, LoginStep};
use crate::i18n::tr;
use crate::icons::Icon;
use crate::jellyfin::Session;
use crate::ui::theme::{BG, ERR, LANTERN, LINE, S1, S2, T2, T3, c};
use crate::ui::widgets::{Btn, button, icon, mini_spinner};

/// Field label (12 px, bold, secondary).
fn label(text: &str) -> Div {
    div().mb(px(6.)).text_size(px(12.)).font_weight(FontWeight::BOLD).text_color(c(T2)).child(text.to_string())
}

/// Error message (dark red background, icon).
pub(super) fn error_box(text: String) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py(px(10.))
        .rounded(px(8.))
        .bg(c(0x2A1318))
        .border_1()
        .border_color(c(0x5A222C))
        .text_color(c(0xFFB9C0))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .child(icon(Icon::Warning, 16.).text_color(c(ERR)))
        .child(div().flex_1().min_w_0().child(text))
}

/// "482913" → "482 913".
fn spaced_code(code: &str) -> String {
    // (cut by bytes: only between ASCII characters)
    if code.len() == 6 && code.is_ascii() { format!("{} {}", &code[..3], &code[3..]) } else { code.to_string() }
}

impl Browser {
    /// Servers found on the local network: a click fills the address field.
    fn found_servers(&self, cx: &mut Context<Self>) -> Div {
        let scan = &self.login.scan;
        let current = self.login.server.read(cx).text.trim().trim_end_matches('/').to_string();
        let status = if scan.running {
            tr("Recherche sur le réseau local…", "Searching the local network…").to_string()
        } else if let Some(e) = &scan.error {
            e.clone()
        } else if !scan.done {
            String::new()
        } else {
            match scan.found.len() {
                0 => {
                    tr("Aucun serveur trouvé sur le réseau local.", "No server found on the local network.").to_string()
                }
                1 => tr("1 serveur trouvé sur le réseau local", "1 server found on the local network").to_string(),
                n => trf!("{n} serveurs trouvés sur le réseau local", "{n} servers found on the local network"),
            }
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(T3))
                    .when(scan.running, |d| d.child(mini_spinner("scan")))
                    .child(div().flex_1().min_w_0().child(status))
                    .when(!scan.running, |d| {
                        d.child(
                            div()
                                .id("rescan")
                                .px_2()
                                .py_1()
                                .rounded(px(6.))
                                .cursor_pointer()
                                .text_color(c(T2))
                                .hover(|s| s.bg(c(S2)))
                                .on_click(cx.listener(|this, _, _, cx| this.scan_network(cx)))
                                .child(tr("Rechercher à nouveau", "Search again")),
                        )
                    }),
            )
            .children(scan.found.iter().enumerate().map(|(i, f)| {
                let address = f.address.clone();
                let selected = current == f.address;
                div()
                    .id(("found-server", i))
                    .h(px(52.))
                    .px_3()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(if selected { crate::ui::theme::accent() } else { c(LINE) })
                    .bg(c(S2))
                    .flex()
                    .items_center()
                    .gap_3()
                    .cursor_pointer()
                    .hover(|s| s.bg(c(LINE)))
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_server(&address, cx)))
                    .child(icon(Icon::Tv, 18.).text_color(c(T2)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div().text_size(px(14.)).font_weight(FontWeight::BOLD).truncate().child(f.name.clone()),
                            )
                            .child(div().text_size(px(12.)).text_color(c(T3)).truncate().child(f.address.clone())),
                    )
                    .when(selected, |d| d.child(icon(Icon::Check, 16.).text_color(crate::ui::theme::accent())))
            }))
    }

    /// Accounts signed in on this computer, but the one in use.
    pub(super) fn other_accounts(&self) -> impl Iterator<Item = &Session> {
        let current = self.client.as_ref().map(|c| c.session());
        self.accounts.iter().filter(move |a| !current.is_some_and(|c| c.same_account(a)))
    }

    /// Initial, name and server of an account.
    pub(super) fn account_label(&self, account: &Session) -> Div {
        let initial: String = account.user_name.chars().next().into_iter().flat_map(char::to_uppercase).collect();
        div().flex_1().min_w_0().flex().items_center().gap_3().child(self.avatar(Some(account), initial)).child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div().text_size(px(14.)).font_weight(FontWeight::BOLD).truncate().child(account.user_name.clone()),
                )
                .child(div().text_size(px(12.)).text_color(c(T3)).truncate().child(account.server_name.clone())),
        )
    }

    /// Accounts to go on with without signing in again.
    fn saved_accounts(&self, cx: &mut Context<Self>) -> Option<Div> {
        let rows: Vec<_> = self
            .other_accounts()
            .enumerate()
            .map(|(i, account)| {
                let target = account.clone();
                div()
                    .id(("saved-account", i))
                    .h(px(52.))
                    .px_3()
                    .rounded(px(8.))
                    .bg(c(S2))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(c(LINE)))
                    .on_click(cx.listener(move |this, _, _, cx| this.switch_account(target.clone(), cx)))
                    .child(self.account_label(account))
            })
            .collect();
        (!rows.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(label(tr("Comptes déjà connectés", "Accounts already signed in")))
                .children(rows)
        })
    }

    pub(super) fn login_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let l = &self.login;
        let server_name = self.session.server_name.clone();
        let (title, sub) = match &l.step {
            LoginStep::QuickConnect { .. } => (
                "Quick Connect",
                tr(
                    "Valide ce code depuis un appareil déjà connecté.",
                    "Approve this code from a device that is already signed in.",
                ),
            ),
            LoginStep::Password => (
                tr("Connexion à Jellyfin", "Sign in to Jellyfin"),
                tr("Saisis tes identifiants.", "Enter your credentials."),
            ),
            LoginStep::Server if self.adding => (
                tr("Ajouter un compte", "Add an account"),
                tr("Ton compte actuel reste connecté.", "Your current account stays signed in."),
            ),
            LoginStep::Server => (
                tr("Connexion à Jellyfin", "Sign in to Jellyfin"),
                tr(
                    "Indique ton serveur, puis choisis comment te connecter.",
                    "Enter your server, then choose how to sign in.",
                ),
            ),
        };
        let error = l.error.clone().map(error_box);

        let body: AnyElement = match &l.step {
            LoginStep::Server => div()
                .flex()
                .flex_col()
                .gap_4()
                .children(self.saved_accounts(cx))
                .child(div().child(label(tr("Adresse du serveur", "Server address"))).child(l.server.clone()))
                .child(self.found_servers(cx))
                .children(error)
                .child(
                    button(
                        "qc",
                        Btn::Primary,
                        Some(Icon::Bolt),
                        if l.busy { tr("Connexion…", "Signing in…") } else { "Quick Connect" },
                    )
                    .w_full()
                    .h(px(44.))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.login.busy {
                            this.start_quick_connect(cx);
                        }
                    })),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c(T3))
                        .child(div().flex_1().h(px(1.)).bg(c(LINE)))
                        .child(tr("ou", "or"))
                        .child(div().flex_1().h(px(1.)).bg(c(LINE))),
                )
                .child(
                    button(
                        "to-password",
                        Btn::Secondary,
                        None,
                        tr("Nom d'utilisateur et mot de passe", "Username and password"),
                    )
                    .w_full()
                    .h(px(44.))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.login.step = LoginStep::Password;
                        this.login.error = None;
                        this.login.user.update(cx, |field, cx| field.focus(window, cx));
                        cx.notify();
                    })),
                )
                .child(div().text_size(px(12.)).text_color(c(T3)).text_center().child(tr(
                    "Quick Connect : aucun mot de passe à saisir, tu valides depuis un appareil déjà connecté.",
                    "Quick Connect: no password to type, you approve from a device that is already signed in.",
                )))
                .into_any_element(),
            LoginStep::QuickConnect { code } => div()
                .flex()
                .flex_col()
                .gap_4()
                .child(
                    div()
                        .pt_3()
                        .pb_1()
                        .text_center()
                        .text_size(px(60.))
                        .line_height(px(60.))
                        .font_weight(FontWeight::EXTRA_BOLD)
                        .child(spaced_code(code)),
                )
                .child(div().text_center().text_color(c(T2)).child(trf!(
                    "Sur un appareil déjà connecté à {}, ouvre Paramètres › Quick Connect et saisis ce code.",
                    "On a device already signed in to {}, open Settings › Quick Connect and enter this code.",
                    if server_name.is_empty() { "Jellyfin".to_string() } else { server_name }
                )))
                .child(
                    div()
                        .h(px(40.))
                        .rounded(px(8.))
                        .bg(c(S2))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(10.))
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(mini_spinner("qc-wait"))
                        .child(tr("En attente de validation…", "Waiting for approval…")),
                )
                .child(button("qc-cancel", Btn::Secondary, None, tr("Annuler", "Cancel")).w_full().h(px(44.)).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.login.attempt += 1;
                        this.login.busy = false;
                        this.login.step = LoginStep::Server;
                        cx.notify();
                    }),
                ))
                .into_any_element(),
            LoginStep::Password => div()
                .flex()
                .flex_col()
                .gap_4()
                .child(div().child(label(tr("Nom d'utilisateur", "Username"))).child(l.user.clone()))
                .child(div().child(label(tr("Mot de passe", "Password"))).child(l.password.clone()))
                .children(error)
                .child(
                    button(
                        "pw-login",
                        Btn::Primary,
                        None,
                        if l.busy { tr("Connexion…", "Signing in…") } else { tr("Se connecter", "Sign in") },
                    )
                    .w_full()
                    .h(px(44.))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.login.busy {
                            this.login_password(cx);
                        }
                    })),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            button(
                                "pw-server",
                                Btn::Ghost,
                                Some(Icon::ChevronLeft),
                                tr("Changer de serveur", "Change server"),
                            )
                            .flex_1()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.login.step = LoginStep::Server;
                                this.login.error = None;
                                this.login.server.update(cx, |field, cx| field.focus(window, cx));
                                cx.notify();
                            })),
                        )
                        .child(
                            button("pw-qc", Btn::Ghost, Some(Icon::Bolt), "Quick Connect")
                                .flex_1()
                                .on_click(cx.listener(|this, _, _, cx| this.start_quick_connect(cx))),
                        ),
                )
                .into_any_element(),
        };

        div()
            .id("login")
            .size_full()
            .overflow_y_scroll()
            .p_6()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .bg(linear_gradient(160., linear_color_stop(c(0x0F1D26), 0.), linear_color_stop(c(BG), 1.)))
            .child(
                div()
                    .w(px(420.))
                    .p_8()
                    .rounded(px(14.))
                    .bg(c(S1))
                    .border_1()
                    .border_color(c(LINE))
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div().flex().items_center().gap_3().child(icon(Icon::Logo, 64.).text_color(c(LANTERN))).child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(div().text_size(px(22.)).font_weight(FontWeight::EXTRA_BOLD).child(title))
                                .child(div().text_size(px(13.)).text_color(c(T2)).child(sub)),
                        ),
                    )
                    .child(body),
            )
            // no server: local file playback only
            .child(if self.adding {
                button("adding-cancel", Btn::Ghost, Some(Icon::ChevronLeft), tr("Annuler", "Cancel"))
                    .mt_4()
                    .text_color(c(T2))
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_adding(cx)))
            } else {
                button(
                    "local-only",
                    Btn::Ghost,
                    Some(Icon::Folder),
                    tr("Lire un fichier local sans serveur", "Play a local file without a server"),
                )
                .mt_4()
                .text_color(c(T2))
                .on_click(cx.listener(|this, _, window, cx| this.use_local_only(window, cx)))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::spaced_code;

    #[test]
    fn a_code_is_cut_in_two_only_if_it_can_be() {
        assert_eq!(spaced_code("482913"), "482 913");
        assert_eq!(spaced_code("48291"), "48291");
        assert_eq!(spaced_code("a\u{e9}\u{e9}b"), "a\u{e9}\u{e9}b"); // 6 bytes
        assert_eq!(spaced_code("\u{20ac}\u{20ac}"), "\u{20ac}\u{20ac}");
    }
}
