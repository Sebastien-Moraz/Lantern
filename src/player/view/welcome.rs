//! Écran d'accueil : ouvrir un fichier ou une URL, médias récents.

use super::*;

impl Player {
    pub(super) fn welcome(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let recents = self.recents.iter().enumerate().map(|(i, src)| {
            let (load_src, del_src) = (src.clone(), src.clone());
            div()
                .id(("recent", i))
                .group("recent")
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .py_2()
                .rounded_md()
                .cursor_pointer()
                .hover(|s| s.bg(white().opacity(0.08)))
                .on_click(cx.listener(move |this, _, window, cx| this.load(&load_src, window, cx)))
                .child(icon(Icon::History, 20.).text_color(white().opacity(0.6)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().truncate().child(recent::display_name(src)))
                        .child(
                            div().truncate().text_xs().text_color(white().opacity(0.5)).child(recent::location(src)),
                        ),
                )
                .child(
                    div()
                        .id(("recent-del", i))
                        .invisible()
                        .group_hover("recent", |s| s.visible())
                        .p_1()
                        .rounded_full()
                        .hover(|s| s.bg(white().opacity(0.15)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.recents = recent::remove(&del_src);
                            cx.notify();
                        }))
                        .child(icon(Icon::Close, 16.).text_color(white().opacity(0.6))),
                )
        });

        div()
            .id("welcome")
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(linear_gradient(160., linear_color_stop(rgb(0x1a1220), 0.), linear_color_stop(rgb(0x0b0b0e), 1.)))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_6()
            .p_8()
            .child(icon(Icon::PlayCircle, 72.).text_color(accent()))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .child(div().text_3xl().font_weight(FontWeight::BOLD).child("Lecteur"))
                    .child(div().text_color(white().opacity(0.6)).child("Glisse une vidéo dans la fenêtre, ou :")),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap_3()
                    .child(
                        pill_button("open", Icon::Folder, "Ouvrir un fichier", true)
                            .on_click(cx.listener(|this, _, w, cx| this.open_file(&OpenFile, w, cx))),
                    )
                    .child(
                        pill_button("url", Icon::Link, "Coller une URL", false)
                            .on_click(cx.listener(|this, _, w, cx| this.paste_url(&PasteUrl, w, cx))),
                    )
                    .child(
                        pill_button("pattern", Icon::PlayCircle, "Mire de test", false)
                            .on_click(cx.listener(|this, _, w, cx| this.load(TEST_PATTERN, w, cx))),
                    )
                    .child(pill_button("jellyfin", Icon::History, "Jellyfin", false).on_click(cx.listener(
                        |this, _, w, cx| {
                            this.show_local = false;
                            if !this.browser.read(cx).logged_in() {
                                this.browser.update(cx, |b, cx| b.show_login(w, cx));
                            }
                            cx.notify();
                        },
                    ))),
            )
            .children(self.error.clone().map(|e| div().text_color(rgb(0xff8a8a)).child(e)))
            .when(!self.recents.is_empty(), |d| {
                d.child(
                    div()
                        .w_full()
                        .max_w(px(560.))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .px_3()
                                .pb_1()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(white().opacity(0.5))
                                .child("REPRENDRE LA LECTURE"),
                        )
                        .child(
                            div()
                                .id("recent-list")
                                .max_h(px(260.))
                                .overflow_y_scroll()
                                .flex()
                                .flex_col()
                                .children(recents),
                        ),
                )
            })
            .child(
                div()
                    .text_xs()
                    .text_color(white().opacity(0.35))
                    .child("Ctrl+O ouvrir · Ctrl+V coller une URL · Ctrl+Q quitter"),
            )
    }
}
