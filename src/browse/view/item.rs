//! Fiches : film ou épisode (reprendre, depuis le début, marquer vu, informations
//! techniques) et série (prochain épisode, saisons en onglets, liste d'épisodes).

use gpui::{
    AnyElement, Context, Div, FontWeight, SharedString, Stateful, Window, div, linear_color_stop, linear_gradient,
    prelude::*, px, white,
};

use super::{PAD_BOTTOM, PAD_X, Shape, cover, discreet, fmt_runtime, left_text, secondary, section_title};
use crate::browse::{Browser, Page};
use crate::icons::Icon;
use crate::jellyfin::{Item, MediaStream};
use crate::ui::format::fmt_time;
use crate::ui::theme::{BG, LINE, S1, S2, WARN, accent, c};
use crate::ui::widgets::{Btn, button, icon, progress, seen_badge, tag};

/// Hauteur du fond ; le bloc d'informations remonte de 170 px dessus.
const BACKDROP_H: f32 = 380.;
const OVERLAP: f32 = 170.;
const POSTER_W: f32 = 208.;

/// « 23,976 i/s » (virgule décimale).
fn fps(f: f32) -> String {
    let s = format!("{f:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    format!("{} i/s", s.replace('.', ","))
}

/// Ligne « Vidéo » des informations techniques.
fn video_line(v: &MediaStream) -> String {
    let mut parts = Vec::new();
    let res = match (v.width.unwrap_or(0), v.height.unwrap_or(0)) {
        (w, _) if w >= 3800 => "4K".to_string(),
        (w, _) if w >= 2500 => "1440p".to_string(),
        (w, _) if w >= 1900 => "1080p".to_string(),
        (w, _) if w >= 1200 => "720p".to_string(),
        (_, h) if h > 0 => format!("{h}p"),
        _ => String::new(),
    };
    let codec = v.codec.clone().unwrap_or_default().to_uppercase();
    let mut first = format!("{res} {codec}").trim().to_string();
    if let Some(p) = &v.profile {
        first.push_str(&format!(" ({p})"));
    }
    parts.push(first);
    if let Some(r) = v.video_range_type.as_deref().filter(|r| *r != "SDR" && !r.is_empty()) {
        parts.push(r.to_string());
    }
    if let Some(f) = v.real_frame_rate {
        parts.push(fps(f));
    }
    if let Some(b) = v.bit_rate {
        parts.push(format!("{:.0} Mbit/s", b as f64 / 1e6));
    }
    parts.join(" · ")
}

/// Nom d'une piste audio ou de sous-titres (« Français — E-AC3 5.1 »).
fn track_line(s: &MediaStream) -> String {
    let mut t = s.display_title.clone().or(s.language.clone()).unwrap_or_else(|| "Inconnue".into());
    if s.is_forced && !t.to_lowercase().contains("forc") {
        t.push_str(" (forcés)");
    }
    t
}

impl Browser {
    /// Fond, bouton retour, puis affiche + informations remontées sur le fond.
    fn item_header(&self, item: &Item, info: Div, cx: &mut Context<Self>) -> Div {
        div()
            .relative()
            .flex()
            .flex_col()
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(BACKDROP_H))
                    .overflow_hidden()
                    .children(cover(self.picture(item, Shape::Backdrop)))
                    .child(div().absolute().top_0().left_0().h_full().w(gpui::relative(0.72)).bg(linear_gradient(
                        90.,
                        linear_color_stop(c(BG), 0.),
                        linear_color_stop(c(BG).opacity(0.), 1.),
                    )))
                    .child(div().absolute().left_0().bottom_0().w_full().h(gpui::relative(0.6)).bg(linear_gradient(
                        0.,
                        linear_color_stop(c(BG), 0.),
                        linear_color_stop(c(BG).opacity(0.), 1.),
                    ))),
            )
            .child(
                div()
                    .id("back")
                    .absolute()
                    .top(px(16.))
                    .left(px(22.))
                    .size(px(44.))
                    .rounded(px(8.))
                    .bg(c(BG).opacity(0.75))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(c(S2)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.back(cx);
                    }))
                    .child(icon(Icon::ArrowLeft, 20.)),
            )
            .child(
                div()
                    .relative()
                    .mt(px(-OVERLAP))
                    .px(px(PAD_X))
                    .flex()
                    .gap(px(28.))
                    .child(
                        div()
                            .relative()
                            .flex_none()
                            .w(px(POSTER_W))
                            .h(px(POSTER_W * 1.5))
                            .rounded(px(8.))
                            .overflow_hidden()
                            .bg(c(S2))
                            .shadow_lg()
                            .children(cover(self.picture(item, Shape::Poster))),
                    )
                    .child(info.flex_1().min_w_0().pt(px(OVERLAP - 100.))),
            )
    }

    /// Titre, faits (année, durée, note), genres, résumé.
    fn item_text(title: String, facts: Vec<String>, rating: Option<f32>, item: &Item) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().text_size(px(40.)).line_height(px(44.)).font_weight(FontWeight::EXTRA_BOLD).child(title))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(secondary())
                    .child(facts.join("  ·  "))
                    .children(rating.map(|r| {
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child("·")
                            .child(icon(Icon::Star, 14.).text_color(c(WARN)))
                            .child(format!("{r:.1}").replace('.', ","))
                    })),
            )
            .when(!item.genres.is_empty(), |d| {
                d.child(div().flex().flex_wrap().gap_2().children(item.genres.iter().take(5).map(|g| tag(g.clone()))))
            })
            .children(item.overview.clone().map(|o| {
                div()
                    .max_w(px(640.))
                    .text_size(px(14.))
                    .line_height(px(22.))
                    .text_color(secondary())
                    .line_clamp(4)
                    .child(o)
            }))
    }

    // ------------------------------------------------------------ film / épisode

    pub(super) fn detail_page(&self, _window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(Page::Detail { item }) = self.stack.last() else { return div().into_any_element() };
        let resume = item.resume_secs();
        let (a, b, b2, cl) = (item.clone(), item.clone(), item.clone(), item.clone());
        let played = item.played();

        let mut facts: Vec<String> = Vec::new();
        if let Some(code) = item.episode_code() {
            facts.push(code);
        }
        if let Some(y) = item.production_year {
            facts.push(y.to_string());
        }
        if let Some(r) = &item.official_rating {
            facts.push(r.clone());
        }
        if let Some(d) = item.runtime_secs() {
            facts.push(fmt_runtime(d));
        }
        let title = match (item.kind.as_str(), &item.series_name) {
            ("Episode", Some(s)) => format!("{s} — {}", item.name),
            _ => item.name.clone(),
        };

        let actions = div()
            .mt_1()
            .flex()
            .flex_wrap()
            .gap(px(10.))
            .when(resume > 5., |d| {
                d.child(
                    button("resume", Btn::Primary, Some(Icon::Play), format!("Reprendre à {}", fmt_time(resume)))
                        .on_click(cx.listener(move |this, _, _, cx| this.play(a.clone(), resume, cx))),
                )
                .child(
                    button("restart", Btn::Secondary, None, "Depuis le début")
                        .on_click(cx.listener(move |this, _, _, cx| this.play(b.clone(), 0., cx))),
                )
            })
            .when(resume <= 5., |d| {
                d.child(
                    button("play", Btn::Primary, Some(Icon::Play), "Lire")
                        .on_click(cx.listener(move |this, _, _, cx| this.play(b2.clone(), 0., cx))),
                )
            })
            .child(
                button("played", Btn::Ghost, Some(Icon::Check), if played { "Marquer non vu" } else { "Marquer vu" })
                    .on_click(cx.listener(move |this, _, _, cx| this.set_played(&cl, !played, cx))),
            );

        let info = Self::item_text(title, facts, item.community_rating, item)
            .child(actions)
            .children(left_text(item).map(|t| {
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().w(px(290.)).child(progress(item.progress().unwrap_or(0.), white().opacity(0.25))))
                    .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(secondary()).child(t))
            }))
            .child(div().mt_4().h(px(1.)).bg(c(LINE)))
            .child(div().mt_4().child(self.tech_info(item)));

        div()
            .id("detail")
            .size_full()
            .overflow_y_scroll()
            .pb(px(PAD_BOTTOM))
            .child(self.item_header(item, info, cx))
            .into_any_element()
    }

    /// « Informations techniques » : vidéo, pistes audio et sous-titres, fichier.
    fn tech_info(&self, item: &Item) -> Div {
        let Some(src) = item.media_sources.first() else { return div() };
        let mut rows: Vec<(String, Vec<String>)> = Vec::new();
        if let Some(v) = src.media_streams.iter().find(|s| s.kind == "Video") {
            rows.push(("Vidéo".into(), vec![video_line(v)]));
        }
        let audio: Vec<String> = src.media_streams.iter().filter(|s| s.kind == "Audio").map(track_line).collect();
        if !audio.is_empty() {
            rows.push(("Audio".into(), audio));
        }
        let subs: Vec<String> = src.media_streams.iter().filter(|s| s.kind == "Subtitle").map(track_line).collect();
        if !subs.is_empty() {
            rows.push(("Sous-titres".into(), vec![subs.join(" · ")]));
        }
        let mut file = src.path.clone().unwrap_or_else(|| src.container.clone().unwrap_or_default());
        if let Some(size) = src.size {
            file.push_str(&format!(" · {:.1} Go", size as f64 / 1e9).replace('.', ","));
        }
        if !file.is_empty() {
            rows.push(("Fichier".into(), vec![file]));
        }
        div().flex().flex_col().gap(px(10.)).child(section_title("Informations techniques")).children(
            rows.into_iter().map(|(k, lines)| {
                div()
                    .flex()
                    .gap_4()
                    .text_size(px(13.))
                    .child(
                        div().w(px(110.)).flex_none().font_weight(FontWeight::SEMIBOLD).text_color(discreet()).child(k),
                    )
                    .child(div().flex_1().min_w_0().flex().flex_col().gap_1().children(lines))
            }),
        )
    }

    // ------------------------------------------------------------ série

    pub(super) fn series_page(&self, _window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(Page::Series { series, seasons, season, episodes, next_up }) = self.stack.last() else {
            return div().into_any_element();
        };
        let mut facts: Vec<String> = Vec::new();
        if let Some(y) = series.production_year {
            facts.push(y.to_string());
        }
        if !seasons.is_empty() {
            let n = seasons.len();
            facts.push(format!("{n} saison{}", if n > 1 { "s" } else { "" }));
        }
        if let Some(n) = series.recursive_item_count.filter(|n| *n > 0) {
            facts.push(format!("{n} épisode{}", if n > 1 { "s" } else { "" }));
        }
        if let Some(n) = series.user_data.as_ref().and_then(|u| u.unplayed_item_count).filter(|n| *n > 0) {
            facts.push(format!("{n} non vu{}", if n > 1 { "s" } else { "" }));
        }

        // reprendre le prochain épisode, sinon lire le premier de la saison
        let next = next_up
            .clone()
            .or_else(|| episodes.iter().find(|e| !e.played()).cloned())
            .or_else(|| episodes.first().cloned());
        let resume_label = next.as_ref().map(|n| {
            let code = n.episode_code().unwrap_or_default();
            if n.resume_secs() > 5. {
                format!("Reprendre {code} à {}", fmt_time(n.resume_secs()))
            } else if code.is_empty() {
                "Lire".to_string()
            } else {
                format!("Lire {code}")
            }
        });
        let season_item = seasons.get(*season).cloned();
        let season_played = season_item.as_ref().is_some_and(|s| s.played());

        let actions = div()
            .mt_1()
            .flex()
            .gap(px(10.))
            .children(next.zip(resume_label).map(|(n, label)| {
                let at = n.resume_secs();
                button("series-play", Btn::Primary, Some(Icon::Play), label)
                    .on_click(cx.listener(move |this, _, _, cx| this.play(n.clone(), at, cx)))
            }))
            .children(season_item.map(|s| {
                button(
                    "season-played",
                    Btn::Ghost,
                    Some(Icon::Check),
                    if season_played { "Marquer la saison non vue" } else { "Marquer la saison vue" },
                )
                .on_click(cx.listener(move |this, _, _, cx| this.set_season_played(s.id.clone(), !season_played, cx)))
            }));

        let info = Self::item_text(series.name.clone(), facts, series.community_rating, series).child(actions);

        let tabs = div().flex().border_b_1().border_color(c(LINE)).mb_2().children(seasons.iter().enumerate().map(
            |(i, s)| {
                let on = i == *season;
                div()
                    .id(SharedString::from(format!("season-{i}")))
                    .h(px(42.))
                    .mr_6()
                    .flex()
                    .items_center()
                    .text_size(px(15.))
                    .font_weight(FontWeight::BOLD)
                    .cursor_pointer()
                    .border_b_2()
                    .when(on, |d| d.border_color(accent()))
                    .when(!on, |d| {
                        d.border_color(gpui::transparent_black())
                            .text_color(discreet())
                            .hover(|s| s.text_color(white()))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.select_season(i, cx)))
                    .child(s.name.clone())
            },
        ));
        let current = next_up.as_ref().map(|n| n.id.clone());
        let list: Vec<AnyElement> = episodes
            .iter()
            .map(|e| self.episode_row(e, current.as_deref() == Some(e.id.as_str()), cx).into_any_element())
            .collect();

        div()
            .id("series")
            .size_full()
            .overflow_y_scroll()
            .pb(px(PAD_BOTTOM))
            .child(self.item_header(series, info, cx))
            .child(div().mt_8().px(px(PAD_X)).child(tabs).child(div().flex().flex_col().gap_1().children(list)))
            .into_any_element()
    }

    /// Épisode : vignette (avancement, vu), « 1. Titre », durée, résumé sur 3 lignes.
    fn episode_row(&self, e: &Item, current: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let target = e.clone();
        let resume = if crate::prefs::get().resume { e.resume_secs() } else { 0. };
        let group: SharedString = format!("ep-{}", e.id).into();
        div()
            .id(group.clone())
            .group(group.clone())
            .flex()
            .items_start()
            .gap_4()
            .p_3()
            .rounded(px(10.))
            .cursor_pointer()
            .when(current, |d| d.bg(c(S1)))
            .hover(|s| s.bg(c(S2)))
            .on_click(cx.listener(move |this, _, _, cx| this.play(target.clone(), resume, cx)))
            .on_hover(cx.listener({
                let item = e.clone();
                move |this, h: &bool, _, cx| this.hover_card(&item, *h, cx)
            }))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(200.))
                    .h(px(112.5))
                    .rounded(px(8.))
                    .overflow_hidden()
                    .bg(c(S2))
                    .children(cover(self.picture(e, Shape::Thumb)))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .opacity(0.)
                            .group_hover(group.clone(), |s| s.opacity(1.))
                            .child(
                                div()
                                    .size(px(44.))
                                    .rounded(px(22.))
                                    .bg(gpui::black().opacity(0.62))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(Icon::Play, 24.)),
                            ),
                    )
                    .children(e.progress().map(|p| {
                        div()
                            .absolute()
                            .left(px(8.))
                            .right(px(8.))
                            .bottom(px(8.))
                            .child(progress(p, white().opacity(0.32)))
                    }))
                    .when(e.played(), |d| d.child(div().absolute().top(px(8.)).right(px(8.)).child(seen_badge()))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap_3()
                            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::BOLD).child(format!(
                                "{}. {}",
                                e.index_number.unwrap_or(0),
                                e.name
                            )))
                            .children(e.runtime_secs().map(|d| {
                                div().flex_none().text_size(px(12.)).text_color(discreet()).child(fmt_runtime(d))
                            })),
                    )
                    .children(e.overview.clone().map(|o| {
                        div()
                            .mt_1()
                            .text_size(px(13.))
                            .line_height(px(19.5))
                            .text_color(secondary())
                            .line_clamp(3)
                            .child(o)
                    })),
            )
    }
}
