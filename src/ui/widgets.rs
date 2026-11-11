//! Composants de base du design « Lantern » : boutons, puces, contrôle segmenté,
//! interrupteur, étiquettes, barres d'avancement. États : survol (accent ×1,14,
//! fond éclairci ailleurs), appui (accent ×0,86), désactivé (opacité 38 %).

use gpui::{
    AnimationExt, Div, FontWeight, Hsla, MouseButton, SharedString, Stateful, Svg, Transformation, div, percentage,
    prelude::*, px, relative, svg, white,
};

use super::theme::{LINE, S2, S3, T1, T2, T3, brighten, c, on_accent};
use crate::icons::Icon;

pub use super::theme::accent;

pub fn icon(i: Icon, sz: f32) -> Svg {
    svg().path(i.path()).size(px(sz)).flex_none().text_color(white())
}

#[derive(Clone, Copy, PartialEq)]
pub enum Btn {
    /// Action principale : fond accent.
    Primary,
    /// Fond surface 3.
    Secondary,
    /// Texte seul, fond au survol.
    Ghost,
}

/// Bouton texte (40 px de haut, rayon 8), avec une icône facultative.
pub fn button(
    id: impl Into<gpui::ElementId>,
    kind: Btn,
    i: Option<Icon>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    let a = accent();
    let (bg, fg, hover_bg, hover_fg, active_bg): (Option<Hsla>, Hsla, Hsla, Hsla, Hsla) = match kind {
        Btn::Primary => (Some(a), on_accent(), brighten(a, 1.14), on_accent(), brighten(a, 0.86)),
        Btn::Secondary => (Some(c(S3)), c(T1), c(0x323A46), c(T1), c(0x1D2229)),
        Btn::Ghost => (None, c(T2), white().opacity(0.08), c(T1), white().opacity(0.14)),
    };
    div()
        .id(id)
        .h(px(40.))
        .px(px(18.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap_2()
        .rounded(px(8.))
        .font_weight(FontWeight::BOLD)
        .text_size(px(14.))
        .whitespace_nowrap()
        .cursor_pointer()
        .text_color(fg)
        .when_some(bg, |d, bg| d.bg(bg))
        .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
        .active(move |s| s.bg(active_bg))
        .when_some(i, |d, i| d.child(svg().path(i.path()).size(px(16.)).flex_none()))
        .child(label.into())
}

/// Bouton icône carré (36 px, ou 44 px en lecture).
pub fn icon_button(id: impl Into<gpui::ElementId>, i: Icon, large: bool) -> Stateful<Div> {
    let size = if large { 44. } else { 36. };
    let color = if large { white() } else { c(T2) };
    div()
        .id(id)
        .size(px(size))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .cursor_pointer()
        .text_color(color)
        .hover(|s| s.bg(white().opacity(0.12)).text_color(white()))
        .active(|s| s.bg(white().opacity(0.2)))
        .child(svg().path(i.path()).size(px(if large { 24. } else { 20. })).flex_none())
}

/// Variante active (icône à l'accent), p.ex. sous-titres activés.
pub fn icon_button_on(id: impl Into<gpui::ElementId>, i: Icon, large: bool, on: bool) -> Stateful<Div> {
    icon_button(id, i, large).when(on, |d| d.text_color(accent()))
}

/// Puce de filtre (« Non vus », genres).
pub fn chip(
    id: impl Into<gpui::ElementId>,
    i: Option<Icon>,
    label: impl Into<SharedString>,
    on: bool,
) -> Stateful<Div> {
    let a = accent();
    let fg = if on { on_accent() } else { c(T2) };
    div()
        .id(id)
        .h(px(32.))
        .px_3()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .rounded(px(16.))
        .border_1()
        .text_size(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .text_color(fg)
        .when(on, |d| d.bg(a).border_color(a))
        .when(!on, |d| d.border_color(c(LINE)).hover(|s| s.border_color(c(0x566070)).text_color(c(T1))))
        .when_some(i, |d, i| d.child(svg().path(i.path()).size(px(16.)).flex_none()))
        .child(label.into())
}

/// Contrôle segmenté : conteneur (fond surface 2) …
pub fn segmented() -> Div {
    div().flex().flex_none().bg(c(S2)).rounded(px(8.)).p(px(3.))
}

/// … et l'un de ses choix.
pub fn segment(id: impl Into<gpui::ElementId>, label: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(30.))
        .px_3()
        .flex()
        .items_center()
        .rounded(px(6.))
        .text_size(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .when(on, |d| d.bg(c(S3)).text_color(c(T1)))
        .when(!on, |d| d.text_color(c(T2)).hover(|s| s.text_color(c(T1))))
        .child(label.into())
}

/// Étiquette (genres) : 24 px, fond blanc à 10 %.
pub fn tag(label: impl Into<SharedString>) -> Div {
    div()
        .h(px(24.))
        .px(px(10.))
        .flex()
        .items_center()
        .rounded(px(12.))
        .bg(white().opacity(0.1))
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(label.into())
}

/// Interrupteur (préférences).
pub fn toggle(id: impl Into<gpui::ElementId>, on: bool) -> Stateful<Div> {
    let a = accent();
    div()
        .id(id)
        .w(px(44.))
        .h(px(26.))
        .flex_none()
        .rounded(px(13.))
        .p(px(3.))
        .flex()
        .cursor_pointer()
        .when(on, |d| d.bg(a).justify_end())
        .when(!on, |d| d.bg(c(S3)).justify_start())
        .child(div().size(px(20.)).rounded(px(10.)).bg(if on { c(0x04181E) } else { c(T1) }))
}

/// Pastille numérotée (épisodes non vus) ou « vu ».
pub fn count_badge(n: u32) -> Div {
    div()
        .min_w(px(24.))
        .h(px(24.))
        .px(px(7.))
        .rounded(px(12.))
        .bg(accent())
        .text_color(on_accent())
        .text_size(px(12.))
        .font_weight(FontWeight::EXTRA_BOLD)
        .flex()
        .items_center()
        .justify_center()
        .child(n.to_string())
}

pub fn seen_badge() -> Div {
    div()
        .size(px(24.))
        .rounded(px(12.))
        .bg(gpui::black().opacity(0.66))
        .flex()
        .items_center()
        .justify_center()
        .child(icon(Icon::Check, 14.))
}

/// Barre d'avancement (4 px) ; `track` = couleur du rail.
pub fn progress(fraction: f32, track: Hsla) -> Div {
    div()
        .h(px(4.))
        .rounded(px(2.))
        .bg(track)
        .overflow_hidden()
        .child(div().h_full().w(relative(fraction.clamp(0., 1.))).rounded(px(2.)).bg(accent()))
}

/// Sur-titre (« REPRENDRE », sections de la navigation) : petites capitales grasses.
pub fn overline(text: &str, color: Hsla) -> Div {
    div().text_size(px(11.)).font_weight(FontWeight::EXTRA_BOLD).text_color(color).child(text.to_uppercase())
}

/// Petit indicateur d'attente (16 px).
pub fn mini_spinner(id: impl Into<gpui::ElementId>) -> impl IntoElement {
    svg().path(Icon::Spinner.path()).size(px(16.)).flex_none().text_color(accent()).with_animation(
        id,
        gpui::Animation::new(std::time::Duration::from_millis(900)).repeat(),
        |s, t| s.with_transformation(Transformation::rotate(percentage(t))),
    )
}

/// Texte secondaire / discret.
pub fn t2() -> Hsla {
    c(T2)
}
pub fn t3() -> Hsla {
    c(T3)
}

// ------------------------------------------------------------ anciens composants
// (gardés le temps de la refonte des écrans)

/// Bouton rond avec une icône.
pub fn round_icon_button(id: impl Into<gpui::ElementId>, i: Icon, sz: f32) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(sz + 16.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .cursor_pointer()
        .hover(|s| s.bg(white().opacity(0.12)))
        .active(|s| s.bg(white().opacity(0.2)))
        .child(icon(i, sz))
}

pub fn skip_button(id: &'static str, i: Icon) -> Stateful<Div> {
    round_icon_button(id, i, 24.)
}

/// Bouton de la barre de titre (44 × 38). On stoppe la propagation du clic souris
/// pour que la barre de titre ne lance pas un déplacement de fenêtre.
pub fn window_button(id: &'static str, i: Icon, close: bool) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(44.))
        .h(px(38.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_color(c(T2))
        .when(close, |d| d.hover(|s| s.bg(c(0xC42B3A)).text_color(white())))
        .when(!close, |d| d.hover(|s| s.bg(c(S3)).text_color(c(T1))))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(svg().path(i.path()).size(px(16.)).flex_none())
}

pub fn pill_button(id: &'static str, i: Icon, label: &'static str, primary: bool) -> Stateful<Div> {
    button(id, if primary { Btn::Primary } else { Btn::Secondary }, Some(i), label)
}
