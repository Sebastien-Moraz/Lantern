//! Rows of the same height inside a page that scrolls as a whole (episodes of a season,
//! grids under a header): only those on screen are built, whatever their number.
//!
//! GPUI's `uniform_list` scrolls by itself, so it can only be a whole page (see
//! `library.rs`). This one takes the height of all its rows, and builds those that show
//! through the visible part of the page around it, known when it is laid out.

use std::ops::Range;

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Context, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, Style, Window, point, px, relative, size,
};

use crate::browse::Browser;

/// Builds the rows asked for.
type Build = Box<dyn Fn(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement>>;

pub(super) struct Rows {
    id: ElementId,
    count: usize,
    height: f32,
    gap: f32,
    build: Build,
}

/// `count` rows of `height` pixels, `gap` apart.
pub(super) fn rows(
    id: impl Into<ElementId>,
    count: usize,
    height: f32,
    gap: f32,
    cx: &Context<Browser>,
    build: impl Fn(&Browser, Range<usize>, &mut Context<Browser>) -> Vec<AnyElement> + 'static,
) -> Rows {
    let build = cx.processor(move |this: &mut Browser, range, _, cx| build(this, range, cx));
    Rows { id: id.into(), count, height, gap, build: Box::new(build) }
}

/// Rows that show between `top` and `bottom` (from the top of the first one).
fn visible(count: usize, height: f32, gap: f32, top: f32, bottom: f32) -> Range<usize> {
    if bottom <= top || bottom <= 0. {
        return 0..0;
    }
    let pitch = height + gap;
    let first = ((top + gap).max(0.) / pitch).floor() as usize;
    let last = (bottom / pitch).ceil() as usize;
    first.min(count)..last.min(count)
}

impl IntoElement for Rows {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Rows {
    type RequestLayoutState = ();
    type PrepaintState = Vec<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let total = self.count as f32 * (self.height + self.gap) - if self.count > 0 { self.gap } else { 0. };
        let mut style = Style { flex_shrink: 0., ..Default::default() };
        style.size.width = relative(1.).into();
        style.size.height = px(total).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let seen = window.content_mask().bounds;
        let from_top = |y: Pixels| (y - bounds.origin.y) / px(1.);
        let range = visible(
            self.count,
            self.height,
            self.gap,
            from_top(seen.origin.y),
            from_top(seen.origin.y + seen.size.height),
        );
        if range.is_empty() {
            return Vec::new();
        }
        let first = range.start;
        let mut rows = (self.build)(range, window, cx);
        let space = size(AvailableSpace::Definite(bounds.size.width), AvailableSpace::Definite(px(self.height)));
        for (i, row) in rows.iter_mut().enumerate() {
            let y = (first + i) as f32 * (self.height + self.gap);
            row.layout_as_root(space, window, cx);
            row.prepaint_at(bounds.origin + point(px(0.), px(y)), window, cx);
        }
        rows
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        rows: &mut Vec<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        for row in rows {
            row.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::visible;

    #[test]
    fn only_the_rows_on_screen_are_built() {
        // rows at 0..100, 110..210, 220..320…
        let seen = |top, bottom| visible(1000, 100., 10., top, bottom);
        assert_eq!(seen(0., 300.), 0..3);
        assert_eq!(seen(100., 220.), 1..2); // (only touched: neither the first nor the third)
        assert_eq!(seen(105., 221.), 1..3); // (the gap of the first one)
        assert_eq!(seen(99., 221.), 0..3);
        // the list starts lower than the screen, or below it
        assert_eq!(seen(-250., 50.), 0..1);
        assert_eq!(seen(-900., -100.), 0..0);
        // its end, and past it
        assert_eq!(seen(109_870., 110_500.), 998..1000);
        assert!(seen(200_000., 201_000.).is_empty());
        assert!(visible(0, 100., 10., 0., 500.).is_empty());
        assert!(seen(50., 50.).is_empty());
    }
}
