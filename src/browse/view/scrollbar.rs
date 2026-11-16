//! Scrollbar on the right of a scrolling page or grid: a thumb to drag; a click in
//! the track brings the thumb there.

use gpui::{
    AnyElement, Context, Div, MouseButton, MouseDownEvent, Pixels, ScrollHandle, Stateful, Window, div, prelude::*, px,
};

use crate::browse::Browser;

/// Width of the scrollbar's clickable area, and minimum height of the thumb.
const SCROLLBAR_W: f32 = 14.;
const THUMB_MIN_H: f32 = 48.;

/// Height of the scrolled area and maximum scroll, as last laid out.
fn extent(handle: &ScrollHandle) -> (f32, f32) {
    (handle.bounds().size.height / px(1.), handle.max_offset().height / px(1.))
}

/// Geometry of a scrollbar: (top of the track, height of the track, top of the
/// thumb within the track, height of the thumb, maximum scroll).
fn geometry(handle: &ScrollHandle) -> Option<(Pixels, f32, f32, f32, f32)> {
    let (view_h, max) = extent(handle);
    if view_h <= 0. || max <= 1. {
        return None; // everything fits on screen (or not measured yet)
    }
    let thumb_h = (view_h * view_h / (view_h + max)).max(THUMB_MIN_H).min(view_h);
    let at = (-(handle.offset().y / px(1.)) / max).clamp(0., 1.);
    Some((handle.bounds().origin.y, view_h, at * (view_h - thumb_h), thumb_h, max))
}

impl Browser {
    /// Scroll position of the displayed page: one per depth of the navigation, so
    /// that going back finds the previous page where it was left.
    pub(super) fn page_scroll(&self) -> ScrollHandle {
        self.scroll_handle(&format!("page-{}", self.stack.len()))
    }

    /// Makes `page` scroll vertically, with a scrollbar on its right.
    pub(super) fn scrolling(&self, page: Stateful<Div>, cx: &mut Context<Self>) -> AnyElement {
        let handle = self.page_scroll();
        div()
            .size_full()
            .relative()
            .child(page.track_scroll(&handle).overflow_y_scroll())
            .children(self.scrollbar(&handle, cx))
            .into_any_element()
    }

    /// Scrollbar of the area scrolled by `handle`, to place in a `relative` parent
    /// of that area. Nothing when everything fits on screen.
    pub(super) fn scrollbar(&self, handle: &ScrollHandle, cx: &mut Context<Self>) -> Option<AnyElement> {
        // (what the bar is drawn from: `scrollbar_is_stale` compares it with the new layout)
        *self.scrollbar_shown.borrow_mut() = Some((handle.clone(), extent(handle)));
        let (_, _, thumb_top, thumb_h, _) = geometry(handle)?;
        let dragging = self.scroll_drag.is_some();
        let grabbed = handle.clone();
        Some(
            div()
                .id("scrollbar")
                .occlude()
                .group("scrollbar")
                .absolute()
                .top_0()
                .bottom_0()
                .right(px(4.))
                .w(px(SCROLLBAR_W))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        let Some((track_top, _, thumb_top, thumb_h, _)) = geometry(&grabbed) else { return };
                        let y = (e.position.y - track_top) / px(1.);
                        // on the thumb: hold it where it was grabbed; elsewhere in the
                        // track: it centers itself under the mouse
                        let grab =
                            if (thumb_top..thumb_top + thumb_h).contains(&y) { y - thumb_top } else { thumb_h / 2. };
                        this.scroll_drag = Some((grabbed.clone(), px(grab)));
                        this.drag_scrollbar(e.position.y, cx);
                        cx.stop_propagation();
                    }),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(thumb_top))
                        .right(px(3.))
                        .w(px(6.))
                        .h(px(thumb_h))
                        .rounded(px(3.))
                        .bg(gpui::white().opacity(if dragging { 0.5 } else { 0.22 }))
                        .group_hover("scrollbar", |s| s.bg(gpui::white().opacity(0.5))),
                )
                .into_any_element(),
        )
    }

    /// Scrollbar drag: the page follows the mouse (`y` coordinate in the window).
    pub(in crate::browse) fn drag_scrollbar(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let Some((handle, grab)) = self.scroll_drag.clone() else { return };
        let Some((track_top, view_h, _, thumb_h, max)) = geometry(&handle) else { return };
        let room = (view_h - thumb_h).max(1.);
        let at = (((y - track_top - grab) / px(1.)) / room).clamp(0., 1.);
        handle.set_offset(gpui::point(handle.offset().x, px(-at * max)));
        cx.notify();
    }

    /// The page was laid out with another height than the one its scrollbar was
    /// drawn from (first display, content just loaded): draw again.
    pub(super) fn refresh_stale_scrollbar(&self, window: &mut Window) {
        if let Some((handle, (view_h, max))) = self.scrollbar_shown.borrow().as_ref() {
            let (now_h, now_max) = extent(handle);
            if (now_h - view_h).abs() > 0.5 || (now_max - max).abs() > 0.5 {
                window.refresh();
            }
        }
    }
}
