//! Home: "Resume" header (the last started item), then the Resume,
//! Next Up, Favorites and Recently Added rows. Skeletons while loading.

use std::sync::Arc;

use gpui::{AnyElement, Context, FontWeight, SharedString, Window, div, prelude::*, px, white};

use super::{GAP, PAD_BOTTOM, PAD_X, POSTER_W, THUMB_W, fmt_runtime, left_text, secondary, skeleton};
use crate::browse::Browser;
use crate::i18n::tr;
use crate::icons::Icon;
use crate::jellyfin::Item;
use crate::ui::format::fmt_time;
use crate::ui::widgets::{Btn, button, overline, progress};

const HERO_H: f32 = 340.;

/// Is a row at `top`, `height` high, less than a screen away from what the window shows?
fn near_window(top: f32, height: f32, scrolled: f32, view_h: f32) -> bool {
    top + height > scrolled - view_h && top < scrolled + 2. * view_h
}

impl Browser {
    pub(super) fn home_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if !self.home.loaded {
            return self.home_skeleton().into_any_element();
        }
        let hero = self.home.resume.first().or(self.home.next_up.first());
        // Rows far above or below the window do not load their images.
        // Estimated heights (title + cards + texts): the one-screen margin absorbs the difference.
        let scroll = self.page_scroll();
        let (scrolled, view_h) = (-(scroll.offset().y / px(1.)), window.viewport_size().height / px(1.));
        let mut top = if hero.is_some() { HERO_H } else { 0. };
        let mut on_screen = |thumbs: bool, items: &[Item]| {
            if items.is_empty() {
                return false;
            }
            let height = 28. + 44. + if thumbs { THUMB_W * 9. / 16. } else { POSTER_W * 1.5 } + 45.;
            let visible = near_window(top, height, scrolled, view_h);
            top += height;
            visible
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        let visible = on_screen(true, &self.home.resume);
        rows.extend(self.row("resume", tr("Reprendre", "Resume").into(), &self.home.resume, true, None, visible, cx));
        let visible = on_screen(true, &self.home.next_up);
        rows.extend(self.row("nextup", tr("À suivre", "Next up").into(), &self.home.next_up, true, None, visible, cx));
        let visible = on_screen(false, &self.home.favorites);
        rows.extend(self.row(
            "favorites",
            tr("Favoris", "Favorites").into(),
            &self.home.favorites,
            false,
            None,
            visible,
            cx,
        ));
        for (lib, items) in &self.home.latest {
            let key = format!("latest-{}", lib.id);
            let visible = on_screen(false, items);
            let title = trf!("Ajouts récents — {}", "Recently added — {}", lib.name);
            rows.extend(self.row(&key, title, items, false, Some(lib.clone()), visible, cx));
        }
        let page = div()
            .id("home")
            .size_full()
            .children(hero.map(|h| self.hero_banner(h, cx)))
            .child(div().px(px(PAD_X)).pb(px(PAD_BOTTOM)).children(rows));
        self.scrolling(page, cx)
    }

    /// Home header: backdrop, gradients, title, progress, Resume / Details.
    fn hero_banner(&self, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let resume = item.resume_secs();
        let play = Arc::new(item.clone());
        let open = play.clone();
        let mut meta: Vec<String> = Vec::new();
        if let Some(code) = item.episode_code() {
            meta.push(code);
        }
        if let Some(y) = item.production_year {
            meta.push(y.to_string());
        }
        if let Some(d) = item.runtime_secs() {
            meta.push(fmt_runtime(d));
        }
        if !item.genres.is_empty() {
            meta.push(item.genres.iter().take(3).cloned().collect::<Vec<_>>().join(", "));
        }
        let title = match (item.kind.as_str(), &item.series_name) {
            ("Episode", Some(s)) => s.clone(),
            _ => item.name.clone(),
        };
        let resume_label = if resume > 5. {
            trf!("Reprendre à {}", "Resume at {}", fmt_time(resume))
        } else {
            tr("Lire", "Play").into()
        };
        self.banner(item, HERO_H)
            .child(
                div()
                    .absolute()
                    .left(px(PAD_X))
                    .bottom(px(24.))
                    .max_w(px(540.))
                    .flex()
                    .flex_col()
                    .child(overline(tr("Reprendre", "Resume"), crate::ui::theme::accent()))
                    .child(div().mt(px(6.)).mb_2().child(self.title_logo(
                        item,
                        360.,
                        84.,
                        div().text_size(px(34.)).line_height(px(38.)).font_weight(FontWeight::EXTRA_BOLD).child(title),
                    )))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(secondary())
                            .child(meta.join("  ·  ")),
                    )
                    .children(left_text(item).map(|t| {
                        div()
                            .mt_3()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div().w(px(220.)).child(progress(item.progress().unwrap_or(0.), white().opacity(0.25))),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(secondary())
                                    .child(t),
                            )
                    }))
                    .child(
                        div()
                            .mt_4()
                            .flex()
                            .gap(px(10.))
                            .child(
                                button("hero-resume", Btn::Primary, Some(Icon::Play), resume_label).on_click(
                                    cx.listener(move |this, _, _, cx| this.play(Item::clone(&play), resume, cx)),
                                ),
                            )
                            .child(
                                button("hero-open", Btn::Secondary, None, tr("Détails", "Details"))
                                    .on_click(cx.listener(move |this, _, _, cx| this.open(Item::clone(&open), cx))),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// Home while loading: banner and two rows as skeletons.
    fn home_skeleton(&self) -> impl IntoElement {
        let row = |key: &str, title_w: f32, card_w: f32, card_h: f32| {
            div().mt(px(28.)).child(skeleton(SharedString::from(format!("sk-{key}-t")), Some(title_w), 20.)).child(
                div().mt(px(14.)).flex().gap(px(GAP)).overflow_hidden().children((0..8).map(|i| {
                    div()
                        .flex_none()
                        .w(px(card_w))
                        .child(skeleton(SharedString::from(format!("sk-{key}-{i}")), Some(card_w), card_h))
                        .child(div().mt(px(10.)).child(skeleton(
                            SharedString::from(format!("sk-{key}-{i}-a")),
                            Some(card_w * 0.7),
                            14.,
                        )))
                        .child(div().mt(px(6.)).child(skeleton(
                            SharedString::from(format!("sk-{key}-{i}-b")),
                            Some(card_w * 0.4),
                            12.,
                        )))
                })),
            )
        };
        div()
            .size_full()
            .overflow_hidden()
            .child(div().h(px(HERO_H - 40.)).w_full().child(skeleton("sk-hero", None, HERO_H - 40.)))
            .child(div().px(px(PAD_X)).child(row("r1", 140., THUMB_W, THUMB_W * 9. / 16.)).child(row(
                "r2",
                220.,
                POSTER_W,
                POSTER_W * 1.5,
            )))
    }
}

#[cfg(test)]
mod tests {
    use super::near_window;

    #[test]
    fn rows_far_from_the_window_are_left_out_on_both_sides() {
        let near = |top| near_window(top, 300., 2000., 800.);
        assert!(!near(800.)); // (ends more than a screen above)
        assert!(near(1000.) && near(2000.) && near(3500.));
        assert!(!near(3600.));
        // at the top of the page
        assert!(near_window(0., 300., 0., 800.));
    }
}
