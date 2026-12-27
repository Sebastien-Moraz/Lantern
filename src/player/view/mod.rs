//! Player interface.

mod controls;
mod menu;
mod overlays;
mod titlebar;

use super::*;

impl Player {
    /// `corners`: radius of the window's rounded bottom corners, and which corners.
    fn video_layer(&self, corners: (f32, bool, bool), cx: &mut Context<Self>) -> impl IntoElement {
        // Tells mpv where the video area is (position + size, on every render).
        let mpv = self.mpv.clone();
        let placement = canvas(
            move |b, window, _| {
                if let Some(m) = &mpv {
                    m.set_video_rect(crate::mpv::Placement {
                        x: b.origin.x / px(1.),
                        y: b.origin.y / px(1.),
                        w: b.size.width / px(1.),
                        h: b.size.height / px(1.),
                        scale: window.scale_factor(),
                        radius: corners.0,
                        round_left: corners.1,
                        round_right: corners.2,
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        div()
            .id("video")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, e: &ClickEvent, window, cx| {
                if this.menu != Menu::Closed {
                    this.menu = Menu::Closed;
                    cx.notify();
                    return;
                }
                if this.st.idle || e.is_right_click() {
                    return;
                }
                // single click: play/pause, but only after the double-click delay;
                // double click: fullscreen, without touching playback.
                if e.click_count() >= 2 {
                    this.pending_click = None; // cancels the pause from the 1st click
                    window.toggle_fullscreen();
                    return;
                }
                this.pending_click = Some(cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(DOUBLE_CLICK).await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.pending_click = None;
                        this.play_pause(&PlayPause, window, cx);
                    });
                }));
            }))
            .child(placement)
            .children(self.frame.clone().map(|f| img(f).size_full().object_fit(ObjectFit::Contain)))
    }

    /// Window-level mouse listener, independent of the hovered element.
    fn global_mouse_listener(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let e = entity.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        e.update(cx, |this, cx| this.on_global_mouse_move(ev, cx));
                    }
                });
                let e = entity.clone();
                window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        e.update(cx, |this, cx| this.on_mouse_exit(cx));
                    }
                });
                let e = entity.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && ev.button == MouseButton::Left {
                        e.update(cx, |this, cx| this.on_global_mouse_up(ev, cx));
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }
}

impl Render for Player {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.redraws += 1;
        // Direct mode: the video is under the window, GPUI leaves the area transparent.
        let see_through = !self.st.idle && self.mpv.as_ref().is_some_and(|m| m.is_direct());
        // Windows: until mpv has opened its video window there is nothing under the
        // interface but the desktop; the area stays black meanwhile
        let see_through = see_through && (cfg!(target_os = "linux") || self.st.video_ready);
        let video_bg = if see_through {
            transparent_black()
        } else if self.st.idle {
            theme::c(theme::BG)
        } else {
            black()
        };
        // rounded bottom corners of the window, which the video must follow (inner radius,
        // inside the 1 px border)
        let video_corners = match window.window_decorations() {
            Decorations::Client { tiling } if !window.is_fullscreen() => {
                ((ROUNDING - px(1.)) / px(1.), !(tiling.bottom || tiling.left), !(tiling.bottom || tiling.right))
            }
            _ => (0., false, false),
        };
        let show_ui = self.controls_visible || self.st.idle;

        let content = div()
            .id("player")
            .key_context("Player")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::play_pause))
            .on_action(cx.listener(Self::seek_back5))
            .on_action(cx.listener(Self::seek_fwd5))
            .on_action(cx.listener(Self::seek_back10))
            .on_action(cx.listener(Self::seek_fwd10))
            .on_action(cx.listener(Self::volume_up))
            .on_action(cx.listener(Self::volume_down))
            .on_action(cx.listener(Self::toggle_mute))
            .on_action(cx.listener(Self::toggle_fullscreen))
            .on_action(cx.listener(Self::escape))
            .on_action(cx.listener(Self::cycle_subs))
            .on_action(cx.listener(Self::skip_segment))
            .on_action(cx.listener(Self::go_to_previous_chapter))
            .on_action(cx.listener(Self::go_to_next_chapter))
            .on_action(cx.listener(Self::close_media))
            .on_action(cx.listener(Self::quit))
            .on_action(cx.listener(Self::toggle_stats))
            .on_action(cx.listener(Self::toggle_help))
            .on_key_down(cx.listener(Self::on_key))
            .on_scroll_wheel(cx.listener(|this, e: &gpui::ScrollWheelEvent, _, cx| {
                // scroll wheel = volume
                let dy = e.delta.pixel_delta(px(20.)).y / px(1.);
                if dy.abs() > 0.5 && !this.st.idle {
                    this.set_volume(this.st.volume + if dy > 0. { 5. } else { -5. }, cx);
                    this.osd(trf!("Volume {:.0} %", "Volume {:.0}%", this.st.volume), cx);
                }
            }))
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(video_bg)
            .text_color(white())
            .when(!show_ui, |d| d.cursor(CursorStyle::None))
            .child(self.global_mouse_listener(cx))
            .child(self.video_layer(video_corners, cx))
            .child(self.center_overlays())
            // nothing playing: the Jellyfin catalog (or the login)
            .when(self.st.idle, |d| d.child(div().absolute().size_full().child(self.browser.clone())))
            .children(self.osd_view())
            .when(show_ui && !self.st.idle, |d| d.child(self.top_overlay(cx)))
            .when(show_ui && !self.st.idle, |d| d.child(self.bottom_controls(window, cx)))
            // after the top bar: it covers the top of the panel and would take
            // the clicks meant for its close button
            .when(self.show_stats && !self.st.idle, |d| d.child(self.stats_panel(cx)))
            // (the card takes the place of the "Passer" button)
            .children(match self.up_next_card(show_ui, cx) {
                Some(card) => Some(card.into_any_element()),
                None => self.skip_button(show_ui, cx).map(IntoElement::into_any_element),
            })
            .when(self.menu != Menu::Closed && !self.st.idle, |d| d.child(self.settings_menu(cx)))
            .children(self.error_dialog(cx))
            .when(self.show_help, |d| d.child(self.help_overlay(cx)));

        let fullscreen = window.is_fullscreen();
        let content = div()
            .size_full()
            .flex()
            .flex_col()
            .font(theme::font())
            .text_size(px(14.))
            // PLAYER_SNAP_MARKER: magenta border used to crop screenshots (tests)
            .when(std::env::var_os("PLAYER_SNAP_MARKER").is_some(), |d| d.border_1().border_color(gpui::rgb(0xFF00FF)))
            .text_color(theme::c(theme::T1))
            .bg(video_bg)
            .when(!fullscreen, |d| d.child(self.titlebar(window, cx)))
            .children(self.degraded_banner(cx))
            .child(div().flex_1().min_h_0().child(content))
            .into_any_element();

        window_frame(window, content, see_through)
    }
}
