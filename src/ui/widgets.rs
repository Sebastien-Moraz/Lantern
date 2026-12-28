//! Base components of the "Lantern" design: buttons, chips, segmented control,
//! toggle, tags, progress bars. States: hover (accent ×1.14,
//! lightened background elsewhere), pressed (accent ×0.86), disabled (38% opacity).

use gpui::{
    AnimationExt, Div, FontWeight, Hsla, MouseButton, SharedString, Stateful, Svg, Transformation, div, percentage,
    prelude::*, px, relative, svg, white,
};

use super::theme::{LINE, S2, S3, T1, T2, brighten, c, on_accent};
use crate::icons::Icon;

pub use super::theme::accent;

pub fn icon(i: Icon, sz: f32) -> Svg {
    svg().path(i.path()).size(px(sz)).flex_none().text_color(white())
}

#[derive(Clone, Copy, PartialEq)]
pub enum Btn {
    /// Main action: accent background.
    Primary,
    /// Surface 3 background.
    Secondary,
    /// Text only, background on hover.
    Ghost,
}

/// Group of a button's icon: an SVG has no colour of its own and does not take its
/// parent's, so it follows the button's hover state through this group.
const BUTTON: &str = "button";

/// Icon of a button: `color`, and `hover` while the mouse is over the button.
fn button_icon(i: Icon, sz: f32, color: Hsla, hover: Hsla) -> Svg {
    icon(i, sz).text_color(color).group_hover(BUTTON, move |s| s.text_color(hover))
}

/// Text button (40 px high, radius 8), with an optional icon.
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
        .group(BUTTON)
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
        .when_some(i, |d, i| d.child(button_icon(i, 16., fg, hover_fg)))
        .child(label.into())
}

/// Square icon button (36 px, or 44 px during playback).
pub fn icon_button(id: impl Into<gpui::ElementId>, i: Icon, large: bool) -> Stateful<Div> {
    icon_button_colored(id, i, large, if large { white() } else { c(T2) })
}

/// Same, with the icon in `color` (white on hover).
pub fn icon_button_colored(id: impl Into<gpui::ElementId>, i: Icon, large: bool, color: Hsla) -> Stateful<Div> {
    let size = if large { 44. } else { 36. };
    div()
        .id(id)
        .group(BUTTON)
        .size(px(size))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .cursor_pointer()
        .hover(|s| s.bg(white().opacity(0.12)))
        .active(|s| s.bg(white().opacity(0.2)))
        .child(button_icon(i, if large { 24. } else { 20. }, color, white()))
}

/// Active variant (icon in the accent color), e.g. subtitles enabled.
pub fn icon_button_on(id: impl Into<gpui::ElementId>, i: Icon, large: bool, on: bool) -> Stateful<Div> {
    if on { icon_button_colored(id, i, large, accent()) } else { icon_button(id, i, large) }
}

/// Filter chip ("Non vus", genres).
pub fn chip(
    id: impl Into<gpui::ElementId>,
    i: Option<Icon>,
    label: impl Into<SharedString>,
    on: bool,
) -> Stateful<Div> {
    let a = accent();
    let (fg, hover_fg) = if on { (on_accent(), on_accent()) } else { (c(T2), c(T1)) };
    div()
        .id(id)
        .group(BUTTON)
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
        .when(!on, |d| d.border_color(c(LINE)).hover(move |s| s.border_color(c(0x566070)).text_color(hover_fg)))
        .when_some(i, |d, i| d.child(button_icon(i, 16., fg, hover_fg)))
        .child(label.into())
}

/// Segmented control: container (surface 2 background) …
pub fn segmented() -> Div {
    div().flex().flex_none().bg(c(S2)).rounded(px(8.)).p(px(3.))
}

/// … and one of its choices.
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

/// Tag (genres): 24 px, 10% white background.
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

/// Key of a keyboard shortcut.
pub fn key_badge(label: impl Into<SharedString>) -> Div {
    div()
        .h(px(26.))
        .min_w(px(28.))
        .px_2()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .bg(c(S3))
        .border_1()
        .border_color(c(LINE))
        .text_color(c(T1))
        .text_size(px(12.))
        .font_weight(FontWeight::BOLD)
        .whitespace_nowrap()
        .child(label.into())
}

/// Toggle (preferences).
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

/// Numbered badge (unwatched episodes) or "watched".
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

/// Progress bar (4 px); `track` = color of the rail.
pub fn progress(fraction: f32, track: Hsla) -> Div {
    div()
        .h(px(4.))
        .rounded(px(2.))
        .bg(track)
        .overflow_hidden()
        .child(div().h_full().w(relative(fraction.clamp(0., 1.))).rounded(px(2.)).bg(accent()))
}

/// Overline ("REPRENDRE", navigation sections): bold small capitals.
pub fn overline(text: &str, color: Hsla) -> Div {
    div().text_size(px(11.)).font_weight(FontWeight::EXTRA_BOLD).text_color(color).child(text.to_uppercase())
}

/// Small waiting indicator (16 px).
pub fn mini_spinner(id: impl Into<gpui::ElementId>) -> impl IntoElement {
    svg().path(Icon::Spinner.path()).size(px(16.)).flex_none().text_color(accent()).with_animation(
        id,
        gpui::Animation::new(std::time::Duration::from_millis(900)).repeat(),
        |s, t| s.with_transformation(Transformation::rotate(percentage(t))),
    )
}

// ------------------------------------------------------------ window

/// Title bar button (44 × 38). We stop the propagation of the mouse click
/// so that the title bar does not start a window move.
pub fn window_button(id: &'static str, i: Icon, close: bool) -> Stateful<Div> {
    let (hover_bg, hover_fg) = if close { (c(0xC42B3A), white()) } else { (c(S3), c(T1)) };
    div()
        .id(id)
        .group(BUTTON)
        .w(px(44.))
        .h(px(38.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        // (Windows: the bar behind is the window's drag area; the button must cover it)
        .occlude()
        .hover(move |s| s.bg(hover_bg))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(button_icon(i, 16., c(T2), hover_fg))
}
