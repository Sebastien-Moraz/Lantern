//! Player interface.

mod controls;
mod menu;
mod overlays;
mod titlebar;

use super::*;

/// Scrolling needed for a step: one notch of a wheel (3 lines of 20 px).
const NOTCH: f32 = 60.;

/// Turns scrolling into steps: a wheel gives a whole notch at a time, a touchpad many small
/// moves that add up.
#[derive(Default)]
pub(super) struct Notches {
    rest: f32,
}

impl Notches {
    /// Steps to make after scrolling by `dy` pixels (positive: up).
    fn add(&mut self, dy: f32) -> i32 {
        if dy * self.rest < 0. {
            self.rest = 0.; // the other way: what was left does not hold it back
        }
        let total = self.rest + dy;
        let steps = (total / NOTCH).trunc();
        self.rest = total - steps * NOTCH;
        steps as i32
    }
}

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
                    this.close_menu();
                    this.click_undo = None;
                    cx.notify();
                    return;
                }
                if this.st.idle || e.is_right_click() {
                    return;
                }
                // single click: play/pause at once; double click: fullscreen, and playback
                // goes back to what it was before the first click
                if e.click_count() >= 2 {
                    this.pending_click = None;
                    if let Some(paused) = this.click_undo.take() {
                        this.set_paused(paused, cx);
                        this.flash = None;
                    }
                    window.toggle_fullscreen();
                    return;
                }
                if !this.follows_group() && !this.opens_for_group() {
                    this.click_undo = Some(this.st.paused);
                    this.play_pause(&PlayPause, window, cx);
                    return;
                }
                // in a group, everyone would be paused by a double click: waits for its delay
                this.click_undo = None;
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
        if !show_ui {
            // (until the mouse moves, which also shows the controls again)
            crate::HostPlatform::hide_cursor(cx);
        }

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
            .on_scroll(cx.listener(|this, e: &gpui::ScrollEvent, _, cx| {
                // scroll wheel = volume
                if this.st.idle {
                    return;
                }
                let steps = this.volume_scroll.add(e.delta.pixel_delta(px(20.)).y / px(1.));
                if steps != 0 {
                    this.set_volume(this.st.volume + steps as f64 * 5., cx);
                    this.osd(trf!("Volume {:.0} %", "Volume {:.0}%", this.st.volume), cx);
                }
            }))
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(video_bg)
            .text_color(white())
            .child(self.global_mouse_listener(cx))
            .child(self.video_layer(video_corners, cx))
            .child(self.center_overlays())
            // nothing playing: the Jellyfin catalog (or the login)
            .when(self.st.idle, |d| d.child(div().absolute().size_full().child(self.browser.clone())))
            .children(self.osd_view())
            .when(show_ui && !self.st.idle, |d| d.child(self.top_overlay(cx)))
            .when(show_ui && !self.st.idle, |d| d.child(self.bottom_controls(window, cx)))
            .children(self.group_notices())
            .when(!self.st.idle, |d| d.children(self.group_reactions(show_ui)))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wheel_makes_a_step_per_notch_and_a_touchpad_adds_up() {
        let mut n = Notches::default();
        assert_eq!([60., 60., -60., 120.].map(|dy| n.add(dy)), [1, 1, -1, 2]);
        // small moves: a step every 60 px
        let steps: Vec<i32> = (0..24).map(|_| n.add(5.)).collect();
        assert_eq!(steps.iter().sum::<i32>(), 2);
        assert_eq!(steps[..11], [0; 11]);
        // turning back starts from zero
        assert_eq!(n.add(55.), 0);
        assert_eq!(n.add(-55.), 0);
        assert_eq!(n.add(-5.), -1);
    }
}
