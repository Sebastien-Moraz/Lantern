//! Cadre de fenêtre dessiné par l'appli (décorations côté client) : marge
//! d'ombre et de redimensionnement, bordure, coins arrondis.

use gpui::{
    AnyElement, Bounds, BoxShadow, CursorStyle, Decorations, HitboxBehavior, MouseButton, Pixels, Point, ResizeEdge,
    Size, Window, black, canvas, div, point, prelude::*, px, rgb, size, transparent_black,
};

pub const RESIZE_MARGIN: Pixels = px(8.);

pub const ROUNDING: Pixels = px(10.);

/// Quel bord / coin se trouve sous la souris ?
fn resize_edge(pos: Point<Pixels>, m: Pixels, size: Size<Pixels>) -> Option<ResizeEdge> {
    let (left, right) = (pos.x < m, pos.x > size.width - m);
    let (top, bottom) = (pos.y < m, pos.y > size.height - m);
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

/// Décorations côté client : marge transparente pour l'ombre et les poignées de
/// redimensionnement, coins arrondis. Rien de tout ça en plein écran.
/// `see_through` : la vidéo est affichée sous la fenêtre (mode direct), le contenu
/// est transparent à cet endroit.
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
                        Bounds::new(point(px(0.), px(0.)), window.window_bounds().get_bounds().size),
                        HitboxBehavior::Normal,
                    )
                },
                move |_, hitbox, window, _| {
                    let size = window.window_bounds().get_bounds().size;
                    if let Some(edge) = resize_edge(window.mouse_position(), RESIZE_MARGIN, size) {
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
        // L'ombre est un rectangle sombre peint *sous* tout le contenu : elle voilerait
        // la vidéo affichée sous la fenêtre. On ne la peint alors que dans la marge.
        .when(!tiling.is_tiled() && see_through, |d| d.child(margin_shadow()))
        .when(!tiling.top, |d| d.pt(RESIZE_MARGIN))
        .when(!tiling.bottom, |d| d.pb(RESIZE_MARGIN))
        .when(!tiling.left, |d| d.pl(RESIZE_MARGIN))
        .when(!tiling.right, |d| d.pr(RESIZE_MARGIN))
        .on_mouse_down(MouseButton::Left, |e, window, _| {
            let size = window.window_bounds().get_bounds().size;
            if let Some(edge) = resize_edge(e.position, RESIZE_MARGIN, size) {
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
    }]
}

/// Ombre de la fenêtre limitée à la marge extérieure (4 bandes autour du cadre).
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
                    window.paint_shadows(inner, gpui::Corners::all(ROUNDING), &shadow)
                });
            }
        },
    )
    .absolute()
    .size_full()
}
