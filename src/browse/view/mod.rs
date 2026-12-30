//! Catalogue rendering ("Lantern" design): shell with sidebar navigation, and
//! one page per file.

mod card_menu;
mod cards;
mod home;
mod item;
mod library;
mod local;
mod login;
mod offline;
mod person;
mod prefs;
mod rows;
mod scrollbar;
mod search;
mod shell;
mod states;
mod syncplay;

use std::sync::Arc;

use gpui::{
    AnimationExt, AnyElement, Context, Div, FontWeight, Hsla, IntoElement, ObjectFit, ParentElement, Render,
    RenderImage, ScrollHandle, SharedString, Styled, Window, div, img, prelude::*, px,
};

use super::{Browser, Page};
use crate::jellyfin::images::SQUARE;
use crate::jellyfin::{Item, Session};
use crate::ui::theme::{self, BG, S2, S3, T2, T3, c};

/// Page margins (top, sides, bottom).
pub(super) const PAD_TOP: f32 = 28.;
pub(super) const PAD_X: f32 = 32.;
pub(super) const PAD_BOTTOM: f32 = 40.;
/// Gutter between cards, and between grid rows.
pub(super) const GAP: f32 = 16.;
pub(super) const ROW_GAP: f32 = 24.;
/// 16:9 row card, 2:3 poster (minimum width in a grid).
pub(super) const THUMB_W: f32 = 248.;
pub(super) const POSTER_W: f32 = 148.;
/// Sidebar navigation: full, or icons only below 900 px wide.
pub(super) const SIDE_W: f32 = 208.;
pub(super) const SIDE_W_COMPACT: f32 = 64.;
pub(super) const COMPACT_BELOW: f32 = 900.;

/// Width requested from the server for an image displayed over `logical` logical pixels at
/// scale `scale`: rounded up to the next step (×1, ×1.5, ×2, ×3), so that the disk
/// cache serves every window size. A decoded image stays in RAM and in
/// video memory: a 300 px poster weighs 2.25 times as much as a 200 px one.
fn request_width(logical: f32, scale: f32) -> u32 {
    let steps = [1., 1.5, 2., 3.];
    let step = steps.into_iter().find(|s| *s >= scale - 0.01).unwrap_or(3.);
    (logical * step).round() as u32
}

/// Duration of the fade from the blurred preview to the image.
const FADE: std::time::Duration = std::time::Duration::from_millis(280);

/// Image to display in a card or a banner.
pub(super) struct Picture {
    image: Arc<RenderImage>,
    /// The image has just arrived: it fades in over its blurred preview
    /// (with a stable key for the animation).
    fade_from: Option<(Arc<RenderImage>, usize)>,
}

/// Image shapes requested from the server.
#[derive(Clone, Copy)]
pub(super) enum Shape {
    /// Vertical 2:3 poster.
    Poster,
    /// Square portrait of a person, shown in a circle.
    Portrait,
    /// 16:9 thumbnail (episode, movie backdrop).
    Thumb,
    /// Large backdrop.
    Backdrop,
}

/// Best image of `item` for the requested shape: item it belongs to, type, tag.
fn image_key(item: &Item, shape: Shape) -> Option<(&str, &'static str, Option<&str>)> {
    let tag = |k: &str| item.image_tags.get(k).map(String::as_str);
    let backdrop = || {
        if let Some(t) = item.backdrop_image_tags.first() {
            Some((item.id.as_str(), "Backdrop", Some(t.as_str())))
        } else {
            let parent = item.parent_backdrop_item_id.as_deref()?;
            Some((parent, "Backdrop", item.parent_backdrop_image_tags.first().map(String::as_str)))
        }
    };
    match shape {
        Shape::Poster => match (tag("Primary"), item.kind.as_str()) {
            (_, "Episode") if item.series_id.is_some() => {
                Some((item.series_id.as_deref()?, "Primary", item.series_primary_image_tag.as_deref()))
            }
            (Some(t), _) => Some((item.id.as_str(), "Primary", Some(t))),
            (None, _) => None,
        },
        Shape::Portrait => Some((item.id.as_str(), "Primary", Some(tag("Primary")?))),
        Shape::Thumb => {
            if item.kind == "Episode" && tag("Primary").is_some() {
                Some((item.id.as_str(), "Primary", tag("Primary")))
            } else if let Some(t) = tag("Thumb") {
                Some((item.id.as_str(), "Thumb", Some(t)))
            } else {
                backdrop()
            }
        }
        Shape::Backdrop => backdrop(),
    }
}

/// BlurHash of an image of `item`, if the server gave one.
fn blur_hash<'a>(item: &'a Item, kind: &str, tag: Option<&str>) -> Option<&'a str> {
    item.image_blur_hashes.get(kind)?.get(tag?).map(String::as_str)
}

/// Background of the page of `item`, tinted after its poster: a gradient from the top-left
/// corner (dark) to the bottom-right corner (lighter), in the colors of the same corners of the
/// poster. Computed when the item arrives, kept with its page.
pub(super) fn tint_of(item: &Item) -> gpui::Background {
    let hash = [Shape::Poster, Shape::Backdrop, Shape::Thumb].into_iter().find_map(|shape| {
        let (_, kind, tag) = image_key(item, shape)?;
        blur_hash(item, kind, tag)
    });
    let Some((a, b)) = hash.and_then(crate::jellyfin::blurhash::corners) else { return c(BG).into() };
    // keep the hue, force a low lightness: the text must stay readable
    let tone = |rgb: [u8; 3], light: f32| {
        let mut col =
            Hsla::from(gpui::Rgba { r: rgb[0] as f32 / 255., g: rgb[1] as f32 / 255., b: rgb[2] as f32 / 255., a: 1. });
        col.s = col.s.min(0.6);
        col.l = light;
        col
    };
    gpui::linear_gradient(135., gpui::linear_color_stop(tone(a, 0.07), 0.), gpui::linear_color_stop(tone(b, 0.2), 1.))
}

impl Browser {
    /// Best image of `item` for the requested shape: its URL and its blurred
    /// preview (BlurHash), if there is one.
    fn image_ref<'a>(&self, item: &'a Item, shape: Shape) -> Option<(String, Option<&'a str>)> {
        let cl = self.client.as_ref()?;
        let scale = self.scale.get().max(1.);
        // posters: up to ≈ 190 px in a grid; thumbnails: 248 px; backdrops: the whole area
        let (poster_w, thumb_w) = (request_width(200., scale), request_width(256., scale));
        // (area not measured yet on the first render: take the large format right away)
        let main_px = self.main_width.get() * scale;
        let backdrop_w = if main_px > 0. && main_px <= 1280. { 1280 } else { 1920 };
        let (id, kind, tag) = image_key(item, shape)?;
        let w = match shape {
            Shape::Poster | Shape::Portrait => poster_w,
            Shape::Thumb => thumb_w,
            Shape::Backdrop => backdrop_w,
        };
        let mut url = cl.image_url(id, kind, tag, w);
        if matches!(shape, Shape::Portrait) {
            url.push_str(crate::jellyfin::images::SQUARE);
        }
        Some((url, blur_hash(item, kind, tag)))
    }

    /// Home banner: the backdrop of `item` across the full width, anchored at the top (it is
    /// the bottom of the image that gets cropped, not the faces), fading into the page at the left and bottom.
    pub(super) fn banner(&self, item: &Item, h: f32) -> Div {
        let fade = |angle: f32| {
            gpui::linear_gradient(
                angle,
                gpui::linear_color_stop(c(BG), 0.),
                gpui::linear_color_stop(c(BG).opacity(0.), 1.),
            )
        };
        // a 16:9 box as wide as the page: the whole image fits in it, and only what
        // extends below the banner is hidden
        let image_h = (self.main_width.get() * 9. / 16.).max(h);
        div()
            .relative()
            .w_full()
            .h(px(h))
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w_full()
                    .h(px(image_h))
                    .children(cover(self.picture(item, Shape::Backdrop), 0.)),
            )
            .child(div().absolute().top_0().left_0().h_full().w(gpui::relative(0.72)).bg(fade(90.)))
            .child(div().absolute().left_0().bottom_0().w_full().h(gpui::relative(0.6)).bg(fade(0.)))
    }

    /// Title of an item: its logo (stylized title provided by the server) if it has one,
    /// otherwise — or if the logo fails to load — `fallback`, the title as text.
    /// The logo is anchored at the bottom left of a box of fixed height `h`: the page does not
    /// move when it arrives.
    pub(super) fn title_logo(&self, item: &Item, max_w: f32, h: f32, fallback: impl IntoElement) -> AnyElement {
        let logo = match (item.image_tags.get("Logo"), &item.parent_logo_item_id, &item.parent_logo_image_tag) {
            (Some(tag), _, _) => Some((item.id.as_str(), tag.as_str())),
            (None, Some(id), Some(tag)) => Some((id.as_str(), tag.as_str())),
            _ => None,
        };
        let url = self
            .client
            .as_ref()
            .zip(logo)
            .map(|(cl, (id, tag))| cl.logo_url(id, tag, request_width(max_w, self.scale.get().max(1.))));
        let Some(url) = url.filter(|u| !self.images.failed(u)) else { return fallback.into_any_element() };
        let frame = div().h(px(h)).flex().items_end();
        match self.images.get(&url) {
            None => frame.into_any_element(),
            Some((image, _)) => {
                let size = image.size(0);
                let aspect = size.width.0 as f32 / (size.height.0 as f32).max(1.);
                let w = (h * aspect).min(max_w);
                frame.child(img(image).flex_none().w(px(w)).h(px(w / aspect))).into_any_element()
            }
        }
    }

    /// Blurred preview, with the aspect ratio of the requested shape.
    fn blur(&self, hash: Option<&str>, shape: Shape) -> Option<Arc<RenderImage>> {
        let aspect = match shape {
            Shape::Poster => 2. / 3.,
            Shape::Portrait => 1.,
            Shape::Thumb | Shape::Backdrop => 16. / 9.,
        };
        self.images.placeholder(hash?, aspect)
    }

    /// The image if it is ready; otherwise its loading is started and the blurred preview
    /// stands in for it meanwhile.
    pub(super) fn picture(&self, item: &Item, shape: Shape) -> Option<Picture> {
        // without the server, the poster kept with the download
        if matches!(shape, Shape::Poster)
            && self.is_offline()
            && let Some(poster) = self.offline.poster(&self.session, &item.id)
        {
            return self.local_picture(&poster);
        }
        let (url, blur) = self.image_ref(item, shape)?;
        match self.images.get(&url) {
            // the image replaces a displayed blurred preview: fade (kept a little past its end,
            // long enough for the animation, started on the first render, to finish)
            Some((image, Some(age))) if age < FADE * 2 => {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                url.hash(&mut h);
                let fade_from = self.blur(blur, shape).map(|b| (b, h.finish() as usize));
                Some(Picture { image, fade_from })
            }
            Some((image, _)) => Some(Picture { image, fade_from: None }),
            None => self.blur(blur, shape).map(|image| Picture { image, fade_from: None }),
        }
    }

    /// 16:9 picture of `item` for the player (its blurred preview while it loads).
    pub fn thumbnail(&self, item: &Item) -> Option<Arc<RenderImage>> {
        self.picture(item, Shape::Thumb).map(|p| p.image)
    }

    /// Image file of this computer.
    pub(super) fn local_picture(&self, path: &std::path::Path) -> Option<Picture> {
        let (image, _) = self.images.get(&format!("{}{}", crate::jellyfin::images::LOCAL, path.display()))?;
        Some(Picture { image, fade_from: None })
    }

    /// Disc of an account (32 px): its initial, covered by its avatar when it has one.
    pub(super) fn avatar(&self, account: Option<&Session>, initial: String) -> Div {
        let picture = account
            .and_then(|a| a.user_image_url(96))
            .and_then(|url| self.images.get(&format!("{url}{SQUARE}")))
            .map(|(image, _)| Picture { image, fade_from: None });
        div()
            .relative()
            .size(px(32.))
            .flex_none()
            .rounded(px(16.))
            .bg(c(S3))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(13.))
            .font_weight(FontWeight::EXTRA_BOLD)
            .when(picture.is_none(), |d| d.child(initial))
            .children(cover(picture, 16.))
    }

    /// Loads ahead of time, after the images on screen, the one of a card about to be.
    pub(super) fn prefetch_picture(&self, item: &Item, shape: Shape) {
        if let Some((url, _)) = self.image_ref(item, shape) {
            self.images.prefetch(&url);
        }
    }

    /// Scroll handle of a row (created on demand, kept afterwards).
    pub(super) fn scroll_handle(&self, key: &str) -> ScrollHandle {
        self.row_scroll.borrow_mut().entry(key.to_string()).or_default().clone()
    }

    /// Width available for a page's content: measured page area (otherwise
    /// estimated from the window) minus the margins.
    pub(super) fn content_width(&self, window: &Window) -> f32 {
        let measured = self.main_width.get();
        let main = if measured > 0. {
            measured
        } else {
            let w = window.viewport_size().width / px(1.);
            w - if w < COMPACT_BELOW { SIDE_W_COMPACT } else { SIDE_W }
        };
        (main - 2. * PAD_X - 4.).max(POSTER_W)
    }
}

/// Image covering its container (cropped), or nothing while waiting.
/// `radius`: corner rounding, that of the frame: the frame's `overflow_hidden` cuts
/// out a rectangle, not its rounded corners, so the image has to be rounded itself.
pub(super) fn cover(picture: Option<Picture>, radius: f32) -> Option<AnyElement> {
    let fill = move |i: Arc<RenderImage>| {
        img(i).absolute().top_0().left_0().size_full().rounded(px(radius)).object_fit(ObjectFit::Cover)
    };
    let Picture { image, fade_from } = picture?;
    Some(match fade_from {
        None => fill(image).into_any_element(),
        // the blurred preview underneath, the image settling in on top
        Some((blur, key)) => div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(fill(blur))
            .child(div().absolute().top_0().left_0().size_full().child(fill(image)).with_animation(
                ("picture-fade", key),
                gpui::Animation::new(FADE).with_easing(gpui::ease_in_out),
                |d, t| d.opacity(t),
            ))
            .into_any_element(),
    })
}

/// Duration: "3 h 12" / "24 min".
pub(super) fn fmt_runtime(secs: f64) -> String {
    let m = (secs / 60.).round() as i64;
    if m >= 60 { format!("{} h {:02}", m / 60, m % 60) } else { format!("{m} min") }
}

/// "38 % · reste 1 h 59" for a started item.
pub(super) fn left_text(item: &Item) -> Option<String> {
    let p = item.progress()?;
    let left = item.runtime_secs().map(|d| (d - item.resume_secs()).max(0.))?;
    Some(trf!("{:.0} % · reste {}", "{:.0}% · {} left", p * 100., fmt_runtime(left)))
}

/// Page title (28 px, weight 800).
pub(super) fn page_title(text: impl Into<SharedString>) -> Div {
    div().text_size(px(28.)).font_weight(FontWeight::EXTRA_BOLD).line_height(px(34.)).child(text.into())
}

/// Section title (18 px, weight 700).
pub(super) fn section_title(text: impl Into<SharedString>) -> Div {
    div().text_size(px(18.)).font_weight(FontWeight::BOLD).child(text.into())
}

pub(super) fn secondary() -> Hsla {
    c(T2)
}
pub(super) fn discreet() -> Hsla {
    c(T3)
}

/// "Chargement…", where what is awaited will show.
pub(super) fn loading_line(id: &'static str) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .text_size(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(secondary())
        .child(crate::ui::widgets::mini_spinner(id))
        .child(crate::i18n::tr("Chargement…", "Loading…"))
}

/// Skeleton block (loading), pulsing gently.
pub(super) fn skeleton(id: impl Into<gpui::ElementId>, w: Option<f32>, h: f32) -> impl IntoElement {
    div()
        .flex_none()
        .h(px(h))
        .when_some(w, |d, w| d.w(px(w)))
        .when(w.is_none(), |d| d.w_full())
        .rounded(px(8.))
        .bg(c(S2))
        .with_animation(
            id,
            gpui::Animation::new(std::time::Duration::from_millis(1400)).repeat().with_easing(gpui::ease_in_out),
            |d, t| d.opacity(0.5 + 0.5 * (1. - (2. * t - 1.).abs())),
        )
}

impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.scale.set(window.scale_factor());
        self.images.begin_pass();
        *self.scrollbar_shown.borrow_mut() = None;
        let root = div().size_full().flex().bg(c(BG)).text_color(c(theme::T1));
        if self.adding || (self.client.is_none() && !self.local_only) {
            return root.child(self.login_page(cx));
        }
        let page = match self.stack.last() {
            None if self.local_only => self.local_page(cx),
            None if self.home.error.is_some() => self.unreachable_page(cx),
            None => self.home_page(window, cx),
            Some(Page::Library { .. }) => self.library_page(window, cx),
            Some(Page::Series { .. }) => self.series_page(window, cx),
            Some(Page::Detail { .. }) => self.detail_page(window, cx),
            Some(Page::Person { .. }) => self.person_page(window, cx),
            Some(Page::Search(_)) => self.search_page(window, cx),
            Some(Page::Downloads) => self.downloads_page(cx),
            Some(Page::SyncPlay) => self.syncplay_page(cx),
            Some(Page::Local) => self.local_page(cx),
            Some(Page::Prefs) => self.prefs_page(cx),
        };
        // measures the page area; if it changes, redraw (grids, home banner). Not with
        // `window.refresh()`: gpui ignores it while a frame is being drawn, the new
        // size would only show at the next mouse movement.
        let width = self.main_width.clone();
        let entity = cx.entity();
        let redraw = |entity: gpui::Entity<Browser>, cx: &mut gpui::App| {
            cx.defer(move |cx| entity.update(cx, |_, cx| cx.notify()))
        };
        let measured = entity.clone();
        let probe = gpui::canvas(
            move |b, _, cx| {
                let w = b.size.width / px(1.);
                if (width.get() - w).abs() > 0.5 {
                    width.set(w);
                    redraw(measured, cx);
                }
            },
            // scrollbar drag: tracked across the whole window
            move |_, _, window, cx| {
                if entity.read(cx).scrollbar_is_stale() {
                    redraw(entity.clone(), cx);
                }
                let e = entity.clone();
                window.on_mouse_event(move |ev: &gpui::MouseMoveEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Bubble && ev.pressed_button == Some(gpui::MouseButton::Left) {
                        e.update(cx, |this, cx| this.drag_scrollbar(ev.position.y, cx));
                    }
                });
                let e = entity.clone();
                window.on_mouse_event(move |_: &gpui::MouseUpEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Bubble {
                        e.update(cx, |this, cx| {
                            if this.scroll_drag.take().is_some() {
                                cx.notify();
                            }
                        });
                    }
                });
            },
        )
        .absolute()
        .size_full();
        // (only the cards of the home have one)
        let menu = if self.stack.is_empty() { self.card_menu_layer(cx) } else { None };
        root.relative()
            .child(self.sidebar(window, cx))
            .child(div().flex_1().min_w_0().h_full().relative().child(probe).child(page))
            .children(menu)
    }
}
