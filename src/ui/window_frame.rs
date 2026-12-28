//! Window frame drawn by the app (client-side decorations): shadow
//! and resize margin, border, rounded corners.

use gpui::{
    AnyElement, Bounds, BoxShadow, CursorStyle, Decorations, HitboxBehavior, MouseButton, Pixels, Point, ResizeEdge,
    Window, black, canvas, div, point, prelude::*, px, rgb, size, transparent_black,
};

pub const RESIZE_MARGIN: Pixels = px(8.);

pub const ROUNDING: Pixels = px(10.);

/// Which edge / corner is under the mouse? None when the window is maximized, and
/// never an edge stuck to the screen (tiled window).
///
/// The size is that of the area actually displayed (`viewport_size`): that of
/// `window_bounds()` is, for a maximized window, the size *to restore* — anything
/// beyond the old window was then taken for a resize edge.
fn resize_edge(window: &Window, pos: Point<Pixels>) -> Option<ResizeEdge> {
    if window.is_maximized() {
        return None;
    }
    let tiling = match window.window_decorations() {
        Decorations::Client { tiling } => tiling,
        Decorations::Server => return None,
    };
    let (m, size) = (RESIZE_MARGIN, window.viewport_size());
    let (left, right) = (pos.x < m && !tiling.left, pos.x > size.width - m && !tiling.right);
    let (top, bottom) = (pos.y < m && !tiling.top, pos.y > size.height - m && !tiling.bottom);
    Some(match (top, bottom, left, right) {
        (true, _, true, _) => ResizeEdge::TopLeft,
        (true, _, _, true) => ResizeEdge::TopRight,
        (_, true, true, _) => ResizeEdge::BottomLeft,
        (_, true, _, true) => ResizeEdge::BottomRight,
        (true, ..) => ResizeEdge::Top,
        (_, true, ..) => ResizeEdge::Bottom,
        (.., true, _) => ResizeEdge::Left,
        (.., true) => ResizeEdge::Right,
        _ => return None,
    })
}

/// Client-side decorations: transparent margin for the shadow and the resize
/// handles, rounded corners. None of that in fullscreen.
/// `see_through`: the video is displayed under the window (direct mode), the content
/// is transparent there.
pub fn window_frame(window: &mut Window, content: AnyElement, see_through: bool) -> AnyElement {
    let Decorations::Client { tiling } = window.window_decorations() else {
        return content;
    };
    if window.is_fullscreen() {
        window.set_client_inset(px(0.));
        return content;
    }
    window.set_client_inset(RESIZE_MARGIN);

    div()
        .id("backdrop")
        .size_full()
        .bg(transparent_black())
        .child(
            canvas(
                |_, window, _| {
                    window.insert_hitbox(
                        Bounds::new(point(px(0.), px(0.)), window.viewport_size()),
                        HitboxBehavior::Normal,
                    )
                },
                move |_, hitbox, window, _| {
                    if let Some(edge) = resize_edge(window, window.mouse_position()) {
                        window.set_cursor_style(
                            match edge {
                                ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
                                ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
                                ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
                                ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
                            },
                            &hitbox,
                        );
                    }
                },
            )
            .size_full()
            .absolute(),
        )
        // The shadow is a dark rectangle painted *under* all the content: it would veil
        // the video displayed under the window. In that case we only paint it in the margin.
        .when(!tiling.is_tiled() && see_through, |d| d.child(margin_shadow()))
        .when(!tiling.top, |d| d.pt(RESIZE_MARGIN))
        .when(!tiling.bottom, |d| d.pb(RESIZE_MARGIN))
        .when(!tiling.left, |d| d.pl(RESIZE_MARGIN))
        .when(!tiling.right, |d| d.pr(RESIZE_MARGIN))
        .on_mouse_down(MouseButton::Left, |e, window, _| {
            if let Some(edge) = resize_edge(window, e.position) {
                window.start_window_resize(edge);
            }
        })
        .child(
            div()
                .size_full()
                .overflow_hidden()
                .cursor(CursorStyle::Arrow)
                .border_color(rgb(super::theme::LINE))
                .when(!tiling.top, |d| d.border_t_1())
                .when(!tiling.bottom, |d| d.border_b_1())
                .when(!tiling.left, |d| d.border_l_1())
                .when(!tiling.right, |d| d.border_r_1())
                .when(!(tiling.top || tiling.left), |d| d.rounded_tl(ROUNDING))
                .when(!(tiling.top || tiling.right), |d| d.rounded_tr(ROUNDING))
                .when(!(tiling.bottom || tiling.left), |d| d.rounded_bl(ROUNDING))
                .when(!(tiling.bottom || tiling.right), |d| d.rounded_br(ROUNDING))
                .when(!tiling.is_tiled() && !see_through, |d| d.shadow(window_shadow()))
                .child(content),
        )
        .into_any_element()
}

fn window_shadow() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: black().opacity(0.45),
        blur_radius: RESIZE_MARGIN / 2.,
        spread_radius: px(0.),
        offset: point(px(0.), px(0.)),
        inset: false,
    }]
}

/// Window shadow limited to the outer margin (4 strips around the frame).
fn margin_shadow() -> impl IntoElement {
    canvas(
        |_, _, _| {},
        |outer, _, window, _| {
            let m = RESIZE_MARGIN;
            let inner = Bounds::new(
                point(outer.origin.x + m, outer.origin.y + m),
                size(outer.size.width - m * 2., outer.size.height - m * 2.),
            );
            let strips = [
                Bounds::new(outer.origin, size(outer.size.width, m)),
                Bounds::new(point(outer.origin.x, inner.bottom()), size(outer.size.width, m)),
                Bounds::new(point(outer.origin.x, inner.top()), size(m, inner.size.height)),
                Bounds::new(point(inner.right(), inner.top()), size(m, inner.size.height)),
            ];
            let shadow = window_shadow();
            for strip in strips {
                window.with_content_mask(Some(gpui::ContentMask { bounds: strip }), |window| {
                    window.paint_drop_shadows(inner, gpui::Corners::all(ROUNDING), &shadow)
                });
            }
        },
    )
    .absolute()
    .size_full()
}
