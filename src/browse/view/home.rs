//! Accueil : en-tête « Reprendre » (le dernier élément commencé), puis les rangées
//! Reprendre, À suivre et Ajouts récents. Squelettes pendant le chargement.

use gpui::{
    AnyElement, Context, FontWeight, SharedString, Window, div, linear_color_stop, linear_gradient, prelude::*, px,
    white,
};

use super::{GAP, PAD_BOTTOM, PAD_X, POSTER_W, Shape, THUMB_W, cover, fmt_runtime, left_text, secondary, skeleton};
use crate::browse::Browser;
use crate::icons::Icon;
use crate::jellyfin::Item;
use crate::ui::format::fmt_time;
use crate::ui::theme::{BG, c};
use crate::ui::widgets::{Btn, button, overline, progress};

const HERO_H: f32 = 340.;

impl Browser {
    pub(super) fn home_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if !self.home.loaded {
            return self.home_skeleton().into_any_element();
        }
        let mut rows: Vec<AnyElement> = Vec::new();
        rows.extend(self.row("resume", "Reprendre".into(), &self.home.resume, true, None, cx));
        rows.extend(self.row("nextup", "À suivre".into(), &self.home.next_up, true, None, cx));
        for (lib, items) in &self.home.latest {
            let key = format!("latest-{}", lib.id);
            rows.extend(self.row(&key, format!("Ajouts récents — {}", lib.name), items, false, Some(lib.clone()), cx));
        }
        let hero = self.home.resume.first().or(self.home.next_up.first()).cloned();
        let _ = window;
        div()
            .id("home")
            .size_full()
            .overflow_y_scroll()
            .children(hero.map(|h| self.hero_banner(&h, cx)))
            .child(div().px(px(PAD_X)).pb(px(PAD_BOTTOM)).children(rows))
            .into_any_element()
    }

    /// En-tête de l'accueil : fond, dégradés, titre, avancement, Reprendre / Détails.
    fn hero_banner(&self, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let resume = item.resume_secs();
        let (play, open) = (item.clone(), item.clone());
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
        let resume_label = if resume > 5. { format!("Reprendre à {}", fmt_time(resume)) } else { "Lire".into() };
        div()
            .relative()
            .w_full()
            .h(px(HERO_H))
            .overflow_hidden()
            .children(cover(self.picture(item, Shape::Backdrop)))
            // assombrit la gauche (texte) et le bas (raccord avec la page)
            .child(div().absolute().top_0().left_0().h_full().w(gpui::relative(0.72)).bg(linear_gradient(
                90.,
                linear_color_stop(c(BG), 0.),
                linear_color_stop(c(BG).opacity(0.), 1.),
            )))
            .child(div().absolute().left_0().bottom_0().w_full().h(gpui::relative(0.6)).bg(linear_gradient(
                0.,
                linear_color_stop(c(BG), 0.),
                linear_color_stop(c(BG).opacity(0.), 1.),
            )))
            .child(
                div()
                    .absolute()
                    .left(px(PAD_X))
                    .bottom(px(24.))
                    .max_w(px(540.))
                    .flex()
                    .flex_col()
                    .child(overline("Reprendre", crate::ui::theme::accent()))
                    .child(
                        div()
                            .mt(px(6.))
                            .mb_2()
                            .text_size(px(34.))
                            .line_height(px(38.))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .child(title),
                    )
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
                                button("hero-resume", Btn::Primary, Some(Icon::Play), resume_label)
                                    .on_click(cx.listener(move |this, _, _, cx| this.play(play.clone(), resume, cx))),
                            )
                            .child(
                                button("hero-open", Btn::Secondary, None, "Détails")
                                    .on_click(cx.listener(move |this, _, _, cx| this.open(open.clone(), cx))),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// Accueil en cours de chargement : bandeau et deux rangées en squelettes.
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
