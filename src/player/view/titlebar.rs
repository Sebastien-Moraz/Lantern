//! Title bar (windowed) and top bar during playback (back, title).

use super::*;
use crate::i18n::tr;

impl Player {
    /// Window title bar (as before): drag to move,
    /// double-click to maximize, right-click for the compositor's menu.
    pub(super) fn titlebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let controls = window.window_controls();
        // centered title: the media being played, otherwise the displayed page
        let title = if self.st.idle || self.st.title.is_empty() {
            self.browser.read(cx).page_title()
        } else {
            self.st.title.clone()
        };

        div()
            .id("titlebar")
            .relative()
            .h(px(38.))
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .pl_3()
            .bg(theme::c(theme::S0))
            .border_b_1()
            .border_color(theme::c(theme::LINE))
            // Windows: the system moves the window itself from this area (and handles the
            // double-click and the window menu); Wayland: the handlers below do it
            .window_control_area(gpui::WindowControlArea::Drag)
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
            .child(icon(Icon::Logo, 20.).text_color(theme::c(theme::LANTERN)))
            .child(div().text_size(px(13.)).font_weight(FontWeight::EXTRA_BOLD).child("Lantern"))
            // title centered across the full width (under the buttons)
            .child(
                div()
                    .absolute()
                    .left(px(140.))
                    .right(px(140.))
                    .top_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::c(theme::T2))
                            .child(title),
                    ),
            )
            .child(
                div()
                    .ml_auto()
                    .h_full()
                    .flex()
                    .flex_none()
                    .when(controls.fullscreen, |d| {
                        d.child(
                            window_button("w-fullscreen", Icon::Fullscreen, false)
                                .on_click(|_, w, _| w.toggle_fullscreen()),
                        )
                    })
                    .when(controls.minimize, |d| {
                        d.child(window_button("w-min", Icon::Minimize, false).on_click(|_, w, _| w.minimize_window()))
                    })
                    .when(controls.maximize, |d| {
                        d.child(window_button("w-max", Icon::Maximize, false).on_click(|_, w, _| w.zoom_window()))
                    })
                    .child(window_button("w-close", Icon::Close, true).on_click(cx.listener(|this, _, w, cx| {
                        this.shutdown(cx); // (once the window is gone, so is the player)
                        w.remove_window();
                    }))),
            )
    }

    /// In fullscreen (no title bar): the title is shown as an overlay.
    /// Top bar during playback: back to the catalog (leaves the movie) and title.
    pub(super) fn top_overlay(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("top-overlay")
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h(px(120.))
            .px_5()
            .pt(px(14.))
            .flex()
            .items_start()
            .gap(px(10.))
            .bg(linear_gradient(
                180.,
                linear_color_stop(black().opacity(0.8), 0.),
                linear_color_stop(transparent_black(), 1.),
            ))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.hovering_controls = *h;
                cx.notify();
            }))
            .child(
                icon_button("back-to-catalog", Icon::ArrowLeft, true)
                    .on_click(cx.listener(|this, _, window, cx| this.close_media(&CloseMedia, window, cx))),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .line_height(px(44.))
                    .text_size(px(17.))
                    .font_weight(FontWeight::BOLD)
                    .child(self.st.title.clone()),
            )
            // SyncPlay group: its name and number of participants
            .children(self.group().map(|g| {
                let waiting = if g.state == "Waiting" { tr(" · en attente", " · waiting") } else { "" };
                div()
                    .id("group-badge")
                    .ml_auto()
                    .mt(px(8.))
                    .h(px(28.))
                    .max_w(px(300.))
                    .px(px(10.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(14.))
                    .bg(black().opacity(0.45))
                    .cursor_pointer()
                    .hover(|s| s.bg(white().opacity(0.16)))
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .on_click(cx.listener(|this, _, _, cx| this.open_menu(Menu::Group, cx)))
                    .child(icon(Icon::Users, 16.).text_color(accent()))
                    .child(div().min_w_0().truncate().child(g.group_name.clone()))
                    .child(div().flex_none().child(format!("{}{waiting}", g.participants.len())))
            }))
    }
}
