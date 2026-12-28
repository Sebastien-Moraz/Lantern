//! Detail pages: film or episode (resume, from the beginning, mark as watched, technical
//! information) and series (next episode, seasons as tabs, episode list).

use std::sync::Arc;

use gpui::{AnyElement, Context, Div, FontWeight, SharedString, Stateful, Window, div, prelude::*, px, white};

use super::login::error_box;
use super::rows::rows;
use super::{
    PAD_BOTTOM, PAD_X, Shape, cover, discreet, fmt_runtime, left_text, loading_line, secondary, section_title,
};
use crate::browse::{Browser, Page};
use crate::i18n::{count, decimal, tr};
use crate::icons::Icon;
use crate::jellyfin::{Item, MediaSource, MediaStream, resolution_label, version_labels};
use crate::ui::format::fmt_time;
use crate::ui::theme::{LINE, S1, S2, WARN, accent, c};
use crate::ui::widgets::{Btn, button, chip, icon, icon_button, icon_button_on, progress, seen_badge, tag};

/// Top of the poster and of the information (below the back button).
const HEADER_TOP: f32 = 76.;
/// Logo used as the title: maximum width and height of its slot.
const LOGO_W: f32 = 440.;
const LOGO_H: f32 = 104.;
const POSTER_W: f32 = 208.;
/// Row of an episode: its thumbnail and the margin around, whatever the length of its texts.
const THUMB_H: f32 = 112.5;
const EPISODE_PAD: f32 = 12.;
const EPISODE_H: f32 = THUMB_H + 2. * EPISODE_PAD;
const EPISODE_GAP: f32 = 4.;
/// Episodes whose picture is loaded ahead of time above and below the screen.
const PREFETCH_EPISODES: usize = 5;

/// "23,976 i/s" (decimal comma).
fn fps(f: f32) -> String {
    let s = format!("{f:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    trf!("{} i/s", "{} fps", decimal(s.to_string()))
}

/// "Vidéo" row of the technical information.
fn video_line(v: &MediaStream) -> String {
    let mut parts = Vec::new();
    let res = match (v.width.unwrap_or(0), v.height.unwrap_or(0)) {
        (0, 0) => String::new(),
        (w, h) => resolution_label(w, h),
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

/// Name of an audio or subtitle track ("Français — E-AC3 5.1").
fn track_line(s: &MediaStream) -> String {
    let mut t = s.display_title.clone().or(s.language.clone()).unwrap_or_else(|| tr("Inconnue", "Unknown").into());
    // (already said: "Forced", "Forcés", "Forçado", "Forzati"…)
    let said = |t: &str| ["forc", "forç", "forz"].iter().any(|w| t.contains(w));
    if s.is_forced && !said(&t.to_lowercase()) {
        t.push_str(tr(" (forcés)", " (forced)"));
    }
    t
}

/// Opens the trailer in the web browser, if there is one.
fn trailer_button(item: &Item) -> Option<Stateful<Div>> {
    let french = crate::prefs::audio_lang() == crate::prefs::AudioLang::French;
    let url = item.trailer_url(french)?.to_string();
    Some(
        button("trailer", Btn::Ghost, Some(Icon::Film), tr("Bande-annonce", "Trailer"))
            .on_click(move |_, _, cx| cx.open_url(&url)),
    )
}

impl Browser {
    /// Under the page of a film or a series: who made it, and similar titles.
    fn around(&self, item: &Item, similar: &[Item], cx: &mut Context<Self>) -> Div {
        let key = format!("similar-{}", item.id);
        div().mt_4().px(px(PAD_X)).children(self.cast_row(item, cx)).children(self.row(
            &key,
            tr("Titres similaires", "Similar titles").into(),
            similar,
            false,
            None,
            true,
            cx,
        ))
    }

    /// Back button, then poster + information side by side.
    fn item_header(&self, item: &Item, info: Div, cx: &mut Context<Self>) -> Div {
        div()
            .relative()
            .child(
                div()
                    .id("back")
                    .absolute()
                    .top(px(16.))
                    .left(px(22.))
                    .size(px(44.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(white().opacity(0.1)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.back(cx);
                    }))
                    .child(icon(Icon::ArrowLeft, 20.)),
            )
            .child(
                div()
                    .pt(px(HEADER_TOP))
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
                            .children(cover(self.picture(item, Shape::Poster), 8.)),
                    )
                    .child(info.flex_1().min_w_0()),
            )
    }

    /// Title, facts (year, duration, rating), genres, synopsis.
    /// The title is the item's logo when there is one; `subtitle` (the episode name)
    /// is added underneath, since a logo does not say it.
    fn item_text(
        &self,
        title: String,
        subtitle: Option<String>,
        facts: Vec<String>,
        rating: Option<f32>,
        item: &Item,
    ) -> Div {
        let text =
            |t: String| div().text_size(px(40.)).line_height(px(44.)).font_weight(FontWeight::EXTRA_BOLD).child(t);
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.title_logo(item, LOGO_W, LOGO_H, text(title)))
            .children(subtitle.map(|t| div().text_size(px(22.)).font_weight(FontWeight::BOLD).child(t)))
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
                            .child(decimal(format!("{r:.1}")))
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
                    // the page of an episode shows its whole synopsis
                    .when(item.kind != "Episode", |d| d.line_clamp(4))
                    .child(o)
            }))
    }

    fn favorite_button(&self, item: &Item, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (id, favorite) = (item.id.clone(), item.favorite());
        let label =
            if favorite { tr("Retirer des favoris", "Remove from favorites") } else { tr("Favori", "Favorite") };
        button("favorite", Btn::Ghost, Some(Icon::Heart), label)
            .on_click(cx.listener(move |this, _, _, cx| this.set_favorite(id.clone(), !favorite, cx)))
    }

    // ------------------------------------------------------------ film / episode

    pub(super) fn detail_page(&self, _window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(Page::Detail { item, version, similar, collections, tint }) = self.stack.last() else {
            return div().into_any_element();
        };
        // (the version on this computer, unless another one was picked)
        let version = version.clone().or_else(|| self.offline.version(&self.session, &item.id));
        let source = item.source(version.as_deref());
        let id = source.map(|s| s.id.clone());
        let (va, vb, vb2) = (id.clone(), id.clone(), id);
        let resume = item.resume_secs();
        let a = Arc::new(item.clone());
        let (b, b2, cl) = (a.clone(), a.clone(), a.clone());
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
        let (title, subtitle) = match (item.kind.as_str(), &item.series_name) {
            ("Episode", Some(s)) => (s.clone(), Some(item.name.clone())),
            _ => (item.name.clone(), None),
        };

        let actions = div()
            .mt_1()
            .flex()
            .flex_wrap()
            .gap(px(10.))
            .when(resume > 5., |d| {
                d.child(
                    button(
                        "resume",
                        Btn::Primary,
                        Some(Icon::Play),
                        trf!("Reprendre à {}", "Resume at {}", fmt_time(resume)),
                    )
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.play_version(Item::clone(&a), va.clone(), resume, cx)),
                    ),
                )
                .child(
                    button("restart", Btn::Secondary, None, tr("Depuis le début", "From the beginning")).on_click(
                        cx.listener(move |this, _, _, cx| this.play_version(Item::clone(&b), vb.clone(), 0., cx)),
                    ),
                )
            })
            .when(resume <= 5., |d| {
                d.child(button("play", Btn::Primary, Some(Icon::Play), tr("Lire", "Play")).on_click(
                    cx.listener(move |this, _, _, cx| this.play_version(Item::clone(&b2), vb2.clone(), 0., cx)),
                ))
            })
            .child(
                button(
                    "played",
                    Btn::Ghost,
                    Some(Icon::Check),
                    if played {
                        tr("Marquer non vu", "Mark as unwatched")
                    } else {
                        tr("Marquer vu", "Mark as watched")
                    },
                )
                .on_click(cx.listener(move |this, _, _, cx| this.set_played(&cl, !played, cx))),
            )
            .child(self.favorite_button(item, cx))
            .children(source.map(|s| self.download_buttons(item, s, cx)).unwrap_or_default())
            .children(trailer_button(item));

        let info = self
            .item_text(title, subtitle, facts, item.community_rating, item)
            .child(actions)
            .children(self.action_error.clone().map(error_box))
            .children(left_text(item).map(|t| {
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().w(px(290.)).child(progress(item.progress().unwrap_or(0.), white().opacity(0.25))))
                    .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(secondary()).child(t))
            }))
            .children(self.version_choice(item, source, cx))
            .child(div().mt_4().h(px(1.)).bg(c(LINE)))
            .children(source.map(|s| div().mt_4().child(self.tech_info(s))));

        let page = div()
            .id("detail")
            .size_full()
            .bg(*tint)
            .pb(px(PAD_BOTTOM))
            .child(self.item_header(item, info, cx))
            .child(div().mt_4().px(px(PAD_X)).children(self.row(
                &format!("collections-{}", item.id),
                tr("Dans la collection", "In the collection").into(),
                collections,
                false,
                None,
                true,
                cx,
            )))
            .child(self.around(item, similar, cx));
        self.scrolling(page, cx)
    }

    /// "Version": the files of an item that has several, the one shown and played highlighted.
    fn version_choice(&self, item: &Item, current: Option<&MediaSource>, cx: &mut Context<Self>) -> Option<Div> {
        if !item.is_playable() || item.media_sources.len() < 2 {
            return None;
        }
        let labels = version_labels(&item.media_sources);
        let chips = item.media_sources.iter().zip(labels).enumerate().map(|(i, (s, label))| {
            let id = s.id.clone();
            chip(SharedString::from(format!("version-{i}")), None, label, current.is_some_and(|c| c.id == s.id))
                // (the name may be a whole file name)
                .max_w(px(420.))
                .truncate()
                .on_click(cx.listener(move |this, _, _, cx| this.select_version(id.clone(), cx)))
        });
        Some(
            div()
                .mt_2()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(discreet()).child("Version"),
                )
                .child(div().flex().flex_wrap().gap_2().children(chips)),
        )
    }

    /// "Informations techniques" of a file: video, audio and subtitle tracks, file.
    fn tech_info(&self, src: &MediaSource) -> Div {
        let mut rows: Vec<(String, Vec<String>)> = Vec::new();
        if let Some(v) = src.media_streams.iter().find(|s| s.kind == "Video") {
            rows.push((tr("Vidéo", "Video").into(), vec![video_line(v)]));
        }
        let audio: Vec<String> = src.media_streams.iter().filter(|s| s.kind == "Audio").map(track_line).collect();
        if !audio.is_empty() {
            rows.push(("Audio".into(), audio));
        }
        let subs: Vec<String> = src.media_streams.iter().filter(|s| s.kind == "Subtitle").map(track_line).collect();
        if !subs.is_empty() {
            rows.push((tr("Sous-titres", "Subtitles").into(), vec![subs.join(" · ")]));
        }
        let mut file = src.path.clone().unwrap_or_else(|| src.container.clone().unwrap_or_default());
        if let Some(size) = src.size {
            file.push_str(&decimal(trf!(" · {:.1} Go", " · {:.1} GB", size as f64 / 1e9)));
        }
        if !file.is_empty() {
            rows.push((tr("Fichier", "File").into(), vec![file]));
        }
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(section_title(tr("Informations techniques", "Technical information")))
            .children(rows.into_iter().map(|(k, lines)| {
                div()
                    .flex()
                    .gap_4()
                    .text_size(px(13.))
                    .child(
                        div().w(px(110.)).flex_none().font_weight(FontWeight::SEMIBOLD).text_color(discreet()).child(k),
                    )
                    .child(div().flex_1().min_w_0().flex().flex_col().gap_1().children(lines))
            }))
    }

    // ------------------------------------------------------------ series

    pub(super) fn series_page(&self, _window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(Page::Series { series, seasons, season, episodes, next_up, similar, loading, tint }) =
            self.stack.last()
        else {
            return div().into_any_element();
        };
        let mut facts: Vec<String> = Vec::new();
        if let Some(y) = series.production_year {
            facts.push(y.to_string());
        }
        if !seasons.is_empty() {
            let n = seasons.len();
            facts.push(count(n as u64, ("saison", "saisons"), ("season", "seasons")));
        }
        if let Some(n) = series.recursive_item_count.filter(|n| *n > 0) {
            facts.push(count(n.into(), ("épisode", "épisodes"), ("episode", "episodes")));
        }
        if let Some(n) = series.user_data.as_ref().and_then(|u| u.unplayed_item_count).filter(|n| *n > 0) {
            facts.push(count(n.into(), ("non vu", "non vus"), ("unwatched", "unwatched")));
        }

        // resume the next episode, otherwise play the first one of the season
        let next = next_up.as_ref().or_else(|| episodes.iter().find(|e| !e.played())).or(episodes.first());
        // "Reprendre là où je me suis arrêté" preference, as for the episode rows
        let resume = crate::prefs::resume();
        let at = move |n: &Item| if resume { n.resume_secs() } else { 0. };
        let resume_label = next.map(|n| {
            let code = n.episode_code().unwrap_or_default();
            if at(n) > 5. {
                trf!("Reprendre {code} à {}", "Resume {code} at {}", fmt_time(at(n)))
            } else if code.is_empty() {
                tr("Lire", "Play").to_string()
            } else {
                trf!("Lire {code}", "Play {code}")
            }
        });
        let season_item = seasons.get(*season);
        let season_played = season_item.is_some_and(|s| s.played());

        let actions = div()
            .mt_1()
            .flex()
            .flex_wrap()
            .gap(px(10.))
            .children(next.zip(resume_label).map(|(n, label)| {
                let (n, at) = (n.clone(), at(n));
                button("series-play", Btn::Primary, Some(Icon::Play), label)
                    .on_click(cx.listener(move |this, _, _, cx| this.play(n.clone(), at, cx)))
            }))
            .children(season_item.map(|s| {
                let id = s.id.clone();
                button(
                    "season-played",
                    Btn::Ghost,
                    Some(Icon::Check),
                    if season_played {
                        tr("Marquer la saison non vue", "Mark season as unwatched")
                    } else {
                        tr("Marquer la saison vue", "Mark season as watched")
                    },
                )
                .on_click(cx.listener(move |this, _, _, cx| this.set_season_played(id.clone(), !season_played, cx)))
            }))
            .child(self.favorite_button(series, cx))
            .children(trailer_button(series));

        let info = self
            .item_text(series.name.clone(), None, facts, series.community_rating, series)
            .child(actions)
            .children(self.action_error.clone().map(error_box));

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
        // a season may hold hundreds of episodes: only the rows on screen are built
        let list = rows("episodes", episodes.len(), EPISODE_H, EPISODE_GAP, cx, |this, range, cx| {
            let Some(Page::Series { episodes, next_up, .. }) = this.stack.last() else { return Vec::new() };
            let current = next_up.as_ref().map(|n| n.id.as_str());
            let (start, end) = (range.start.min(episodes.len()), range.end.min(episodes.len()));
            let shown = episodes[start..end]
                .iter()
                .map(|e| this.episode_row(e, current == Some(e.id.as_str()), cx).into_any_element())
                .collect();
            for e in episodes[end..].iter().take(PREFETCH_EPISODES) {
                this.prefetch_picture(e, Shape::Thumb);
            }
            for e in &episodes[start.saturating_sub(PREFETCH_EPISODES)..start] {
                this.prefetch_picture(e, Shape::Thumb);
            }
            shown
        });
        let waiting = (*loading && episodes.is_empty()).then(|| div().py_4().child(loading_line("episodes-loading")));

        let page = div()
            .id("series")
            .size_full()
            .bg(*tint)
            .pb(px(PAD_BOTTOM))
            .child(self.item_header(series, info, cx))
            .child(div().mt_8().px(px(PAD_X)).child(tabs).children(waiting).child(list))
            .child(self.around(series, similar, cx));
        self.scrolling(page, cx)
    }

    /// Actions of an episode row: watched mark, from the beginning, its page. Discreet
    /// until the row is hovered. None of them lets the click reach the row (which plays).
    fn episode_actions(&self, e: Arc<Item>, resume: f64, group: SharedString, cx: &mut Context<Self>) -> Div {
        let (restarted, opened) = (e.clone(), e.clone());
        let played = e.played();
        let id = |action: &str| SharedString::from(format!("{group}-{action}"));
        div()
            .flex_none()
            .flex()
            .justify_end()
            .gap_1()
            .opacity(0.4)
            .group_hover(group.clone(), |s| s.opacity(1.))
            .when(resume > 5., |d| {
                d.child(icon_button(id("restart"), Icon::Retry, false).on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.play(Item::clone(&restarted), 0., cx);
                })))
            })
            .child(icon_button_on(id("played"), Icon::Check, false, played).on_click(cx.listener(
                move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.set_played(&e, !played, cx);
                },
            )))
            .child(icon_button(id("open"), Icon::ChevronRight, false).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.open(Item::clone(&opened), cx);
            })))
    }

    /// Episode: thumbnail (progress, watched), "1. Title", duration, synopsis on 3 lines.
    fn episode_row(&self, e: &Item, current: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        // (one copy, shared by everything the mouse does)
        let target = Arc::new(e.clone());
        let (hovered, acted) = (target.clone(), target.clone());
        let resume = if crate::prefs::resume() { e.resume_secs() } else { 0. };
        let group: SharedString = format!("ep-{}", e.id).into();
        div()
            .id(group.clone())
            .group(group.clone())
            // (laid out as the root of its own tree by `rows`: nothing else stretches it)
            .w_full()
            .flex()
            .items_start()
            .gap_4()
            .p(px(EPISODE_PAD))
            .h(px(EPISODE_H))
            .rounded(px(10.))
            .cursor_pointer()
            .when(current, |d| d.bg(c(S1)))
            .hover(|s| s.bg(c(S2)))
            .on_click(cx.listener(move |this, _, _, cx| this.play(Item::clone(&target), resume, cx)))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| this.hover_card(&hovered, *h, cx)))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(200.))
                    .h(px(THUMB_H))
                    .rounded(px(8.))
                    .overflow_hidden()
                    .bg(c(S2))
                    .children(cover(self.picture(e, Shape::Thumb), 8.))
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
            .child(self.episode_actions(acted, resume, group, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{UiLang, tests::with_lang};

    #[test]
    fn a_video_is_told_by_its_resolution_when_it_is_known() {
        let video = |width, height| {
            video_line(&MediaStream { width, height, codec: Some("hevc".into()), ..Default::default() })
        };
        assert_eq!(video(Some(3840), Some(1600)), "4K HEVC");
        assert_eq!(video(Some(1024), Some(576)), "576p HEVC");
        assert_eq!(video(Some(640), Some(480)), "480p HEVC");
        assert_eq!(video(None, None), "HEVC");
    }

    #[test]
    fn a_forced_track_says_it_only_once() {
        let line = |title: &str, is_forced| {
            track_line(&MediaStream { display_title: Some(title.into()), is_forced, ..Default::default() })
        };
        for said in ["French Forced", "Français (FORCÉS)", "Português Forçado", "Italiano Forzati", "Español forzado"]
        {
            assert_eq!(line(said, true), said);
        }
        assert_eq!(line("Français", true), "Français (forcés)");
        assert_eq!(line("Français", false), "Français");
        with_lang(UiLang::English, || assert_eq!(line("French", true), "French (forced)"));
    }
}
