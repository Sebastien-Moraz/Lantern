//! Barre de titre (fenêtré) et barre du haut pendant la lecture (retour, titre).

use super::*;

impl Player {
    /// Barre de titre de la fenêtre (comme avant) : glisser pour déplacer,
    /// double-clic pour maximiser, clic droit pour le menu du compositeur.
    pub(super) fn titlebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let controls = window.window_controls();
        let title =
            if self.st.idle || self.st.title.is_empty() { "Lecteur".to_string() } else { self.st.title.clone() };

        div()
            .id("titlebar")
            .h(px(38.))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .pl_4()
            .pr_2()
            .bg(rgb(0x18181b))
            .border_b_1()
            .border_color(rgb(0x2c2c31))
            .text_color(white())
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.should_move = true))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.should_move = false))
            .on_mouse_down_out(cx.listener(|this, _, _, _| this.should_move = false))
            .on_mouse_move(cx.listener(|this, _, window, _| {
                if this.should_move {
                    this.should_move = false;
                    window.start_window_move();
                }
            }))
            .on_click(|e, window, _| {
                if e.is_right_click() {
                    window.show_window_menu(e.position());
                } else if e.click_count() == 2 {
                    window.zoom_window();
                }
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(icon(Icon::PlayCircle, 16.).text_color(accent()))
                    .child(div().truncate().text_sm().text_color(white().opacity(0.7)).child(title)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap_1()
                    .when(controls.fullscreen, |d| {
                        d.child(
                            window_button("w-fullscreen", Icon::Fullscreen, None)
                                .on_click(|_, w, _| w.toggle_fullscreen()),
                        )
                    })
                    .when(controls.minimize, |d| {
                        d.child(window_button("w-min", Icon::Minimize, None).on_click(|_, w, _| w.minimize_window()))
                    })
                    .when(controls.maximize, |d| {
                        let i = if window.is_maximized() { Icon::Restore } else { Icon::Maximize };
                        d.child(window_button("w-max", i, None).on_click(|_, w, _| w.zoom_window()))
                    })
                    .child(
                        window_button("w-close", Icon::Close, Some(rgb(0xe5484d).into()))
                            .on_click(|_, w, _| w.remove_window()),
                    ),
            )
    }

    /// En plein écran (pas de barre de titre) : le titre s'affiche en surimpression.
    /// Barre du haut pendant la lecture : retour au catalogue (quitte le film) et titre.
    pub(super) fn top_overlay(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("top-overlay")
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h(px(84.))
            .px_4()
            .pt_3()
            .flex()
            .items_start()
            .gap_3()
            .bg(linear_gradient(
                180.,
                linear_color_stop(black().opacity(0.75), 0.),
                linear_color_stop(transparent_black(), 1.),
            ))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.hovering_controls = *h;
                cx.notify();
            }))
            .child(
                icon_button("back-to-catalog", Icon::ChevronLeft, 30.)
                    .on_click(cx.listener(|this, _, window, cx| this.close_media(&CloseMedia, window, cx))),
            )
            .child(
                div()
                    .pt_1p5()
                    .min_w_0()
                    .truncate()
                    .text_xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.st.title.clone()),
            )
    }
}
