//! Icônes et boutons réutilisables.

use gpui::{Div, FontWeight, Hsla, MouseButton, Stateful, div, prelude::*, px, rgb, svg, white};

use crate::icons::Icon;

pub const ACCENT: u32 = 0xe50914;

pub fn accent() -> Hsla {
    rgb(ACCENT).into()
}

pub fn icon(i: Icon, sz: f32) -> gpui::Svg {
    svg().path(i.path()).size(px(sz)).flex_none().text_color(white())
}

/// Bouton rond avec une icône, façon YouTube.
pub fn icon_button(id: impl Into<gpui::ElementId>, i: Icon, sz: f32) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(sz + 16.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .hover(|s| s.bg(white().opacity(0.12)))
        .active(|s| s.bg(white().opacity(0.2)))
        .child(icon(i, sz))
}

/// Bouton « reculer / avancer de 10 s » : flèche circulaire + « 10 » au centre.
pub fn skip_button(id: &'static str, i: Icon) -> Stateful<Div> {
    icon_button(id, i, 26.).relative().child(
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .pt(px(3.))
            .text_size(px(8.5))
            .font_weight(FontWeight::BOLD)
            .child("10"),
    )
}

/// Bouton rond de la barre de titre. On stoppe la propagation du clic souris
/// pour que la barre de titre ne lance pas un déplacement de fenêtre.
pub fn window_button(id: &'static str, i: Icon, hover_bg: Option<Hsla>) -> Stateful<Div> {
    let hover_bg = hover_bg.unwrap_or(white().opacity(0.12));
    div()
        .id(id)
        .size(px(26.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(icon(i, 14.).text_color(white().opacity(0.75)))
}

pub fn pill_button(id: &'static str, i: Icon, label: &'static str, primary: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .px_5()
        .py_3()
        .rounded_lg()
        .cursor_pointer()
        .font_weight(FontWeight::SEMIBOLD)
        .map(|d| if primary { d.bg(accent()) } else { d.bg(white().opacity(0.1)) })
        .hover(|s| s.opacity(0.85))
        .active(|s| s.opacity(0.7))
        .child(icon(i, 20.))
        .child(label)
}
