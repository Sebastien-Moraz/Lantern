//! Rendu du catalogue : barre de navigation, connexion, accueil en rangées,
//! grilles d'affiches, page de série, fiche détaillée, recherche.

use std::sync::Arc;

use gpui::{
    AnyElement, Context, Div, FontWeight, Hsla, ObjectFit, RenderImage, ScrollHandle, SharedString, Stateful, Window,
    div, img, linear_color_stop, linear_gradient, point, prelude::*, px, relative, rgb, uniform_list, white,
};

use super::{Browser, LoginStep, Page};
use crate::icons::Icon;
use crate::jellyfin::Item;
use crate::ui::format::fmt_time;
use crate::ui::widgets::{accent, icon, pill_button};

const POSTER_W: f32 = 150.;
const POSTER_H: f32 = 225.;
const THUMB_W: f32 = 270.;
const THUMB_H: f32 = 152.;
const GAP: f32 = 16.;
const SIDE: f32 = 40.;
/// Hauteur d'une ligne de la grille : affiche + titre + année + espacement.
const GRID_ROW_H: f32 = POSTER_H + 56. + GAP;

fn panel() -> Hsla {
    rgb(0x1c1c20).into()
}
fn muted() -> Hsla {
    white().opacity(0.6)
}

// ------------------------------------------------------------ images

/// Formes d'image demandées au serveur.
#[derive(Clone, Copy)]
enum Shape {
    /// Affiche verticale 2:3.
    Poster,
    /// Vignette 16:9 (épisode, fond de film).
    Thumb,
    /// Grand fond d'écran.
    Backdrop,
}

impl Browser {
    /// URL de l'image la plus adaptée à `item` pour la forme demandée.
    fn image_url(&self, item: &Item, shape: Shape) -> Option<String> {
        let c = self.client.as_ref()?;
        let tag = |k: &str| item.image_tags.get(k).map(String::as_str);
        let backdrop = || {
            if let Some(t) = item.backdrop_image_tags.first() {
                Some((item.id.as_str(), "Backdrop", Some(t.as_str())))
            } else {
                let parent = item.parent_backdrop_item_id.as_deref()?;
                Some((parent, "Backdrop", item.parent_backdrop_image_tags.first().map(String::as_str)))
            }
        };
        let (id, kind, t, w) = match shape {
            Shape::Poster => match (tag("Primary"), item.kind.as_str()) {
                (_, "Episode") if item.series_id.is_some() => {
                    (item.series_id.as_deref()?, "Primary", item.series_primary_image_tag.as_deref(), 300)
                }
                (Some(t), _) => (item.id.as_str(), "Primary", Some(t), 300),
                (None, _) => return None,
            },
            Shape::Thumb => {
                if item.kind == "Episode" && tag("Primary").is_some() {
                    (item.id.as_str(), "Primary", tag("Primary"), 480)
                } else if let Some(t) = tag("Thumb") {
                    (item.id.as_str(), "Thumb", Some(t), 480)
                } else {
                    let (id, k, t) = backdrop()?;
                    (id, k, t, 480)
                }
            }
            Shape::Backdrop => {
                let (id, k, t) = backdrop()?;
                (id, k, t, 1920)
            }
        };
        Some(c.image_url(id, kind, t, w))
    }

    fn picture(&self, item: &Item, shape: Shape) -> Option<Arc<RenderImage>> {
        self.image(self.image_url(item, shape))
    }
}

/// Image remplissant son conteneur, ou fond neutre avec le titre en attendant.
fn picture_or_placeholder(image: Option<Arc<RenderImage>>, title: &str) -> AnyElement {
    match image {
        Some(i) => img(i).size_full().object_fit(ObjectFit::Cover).into_any_element(),
        None => div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p_2()
            .bg(rgb(0x2a2a30))
            .text_sm()
            .text_color(muted())
            .text_center()
            .child(title.to_string())
            .into_any_element(),
    }
}

/// Barre d'avancement en bas d'une image (lecture commencée).
fn progress_bar(p: Option<f32>) -> Option<Div> {
    let p = p?;
    Some(
        div()
            .absolute()
            .bottom_0()
            .left_0()
            .w_full()
            .h(px(4.))
            .bg(white().opacity(0.25))
            .child(div().h_full().w(relative(p.clamp(0., 1.))).bg(accent())),
    )
}

/// Pastille « vu » en haut à droite.
fn played_badge(played: bool) -> Option<Div> {
    played.then(|| {
        div()
            .absolute()
            .top(px(6.))
            .right(px(6.))
            .size(px(22.))
            .rounded_full()
            .bg(accent())
            .flex()
            .items_center()
            .justify_center()
            .child(icon(Icon::Check, 14.))
    })
}

fn subtitle_of(item: &Item) -> String {
    match item.kind.as_str() {
        "Episode" => {
            let code = item.episode_code().unwrap_or_default();
            format!("{code} · {}", item.name)
        }
        "Series" => item.production_year.map(|y| y.to_string()).unwrap_or_default(),
        _ => {
            let mut parts = Vec::new();
            if let Some(y) = item.production_year {
                parts.push(y.to_string());
            }
            if let Some(d) = item.runtime_secs() {
                parts.push(fmt_runtime(d));
            }
            parts.join(" · ")
        }
    }
}

fn title_of(item: &Item) -> String {
    match (item.kind.as_str(), &item.series_name) {
        ("Episode", Some(s)) => s.clone(),
        _ => item.name.clone(),
    }
}

fn fmt_runtime(secs: f64) -> String {
    let m = (secs / 60.).round() as i64;
    if m >= 60 { format!("{} h {:02}", m / 60, m % 60) } else { format!("{m} min") }
}

fn section_title(text: impl Into<SharedString>) -> Div {
    div().px(px(SIDE)).text_lg().font_weight(FontWeight::SEMIBOLD).child(text.into())
}

/// Bouton texte de la barre de navigation.
fn nav_tab(id: impl Into<gpui::ElementId>, label: impl Into<SharedString>, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .px_3()
        .py_1p5()
        .rounded_md()
        .cursor_pointer()
        .text_sm()
        .when(active, |d| d.bg(white().opacity(0.12)).font_weight(FontWeight::SEMIBOLD))
        .when(!active, |d| d.text_color(white().opacity(0.75)).hover(|s| s.bg(white().opacity(0.08))))
        .child(label.into())
}

impl Browser {
    // ------------------------------------------------------------ cartes

    /// Carte affiche (2:3) : titre et année dessous.
    fn poster_card(&self, item: &Item, key: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let target = item.clone();
        div()
            .id(SharedString::from(format!("{key}-{}", item.id)))
            .flex_none()
            .w(px(POSTER_W))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.open(target.clone(), cx)))
            .on_hover(cx.listener({
                let item = item.clone();
                move |this, h: &bool, _, cx| this.hover_card(&item, *h, cx)
            }))
            .child(
                div()
                    .relative()
                    .w(px(POSTER_W))
                    .h(px(POSTER_H))
                    .rounded_md()
                    .overflow_hidden()
                    .border_2()
                    .border_color(gpui::transparent_black())
                    .hover(|s| s.border_color(white()))
                    .child(picture_or_placeholder(self.picture(item, Shape::Poster), &item.name))
                    .children(progress_bar(item.progress()))
                    .children(played_badge(item.played()))
                    .children(item.user_data.as_ref().and_then(|u| u.unplayed_item_count).filter(|n| *n > 0).map(
                        |n| {
                            div()
                                .absolute()
                                .top(px(6.))
                                .right(px(6.))
                                .px_1p5()
                                .rounded_sm()
                                .bg(accent())
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .child(n.to_string())
                        },
                    )),
            )
            .child(div().mt_2().text_sm().truncate().child(title_of(item)))
            .child(div().text_xs().text_color(muted()).truncate().child(subtitle_of(item)))
    }

    /// Carte vignette (16:9) : pour « Reprendre » et les épisodes à suivre.
    fn thumb_card(&self, item: &Item, key: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let target = item.clone();
        let resume = item.resume_secs();
        div()
            .id(SharedString::from(format!("{key}-{}", item.id)))
            .flex_none()
            .w(px(THUMB_W))
            .cursor_pointer()
            // clic : reprise directe (c'est le but de ces rangées)
            .on_click(cx.listener(move |this, _, _, cx| this.play(target.clone(), resume, cx)))
            .on_hover(cx.listener({
                let item = item.clone();
                move |this, h: &bool, _, cx| this.hover_card(&item, *h, cx)
            }))
            .child(
                div()
                    .relative()
                    .w(px(THUMB_W))
                    .h(px(THUMB_H))
                    .rounded_md()
                    .overflow_hidden()
                    .border_2()
                    .border_color(gpui::transparent_black())
                    .hover(|s| s.border_color(white()))
                    .child(picture_or_placeholder(self.picture(item, Shape::Thumb), &item.name))
                    .child(
                        div()
                            .absolute()
                            .bottom(px(10.))
                            .left(px(10.))
                            .size(px(36.))
                            .rounded_full()
                            .bg(gpui::black().opacity(0.6))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(Icon::Play, 22.)),
                    )
                    .children(progress_bar(item.progress())),
            )
            .child(div().mt_2().text_sm().truncate().child(title_of(item)))
            .child(div().text_xs().text_color(muted()).truncate().child(subtitle_of(item)))
    }

    /// Rangée horizontale défilante avec flèches.
    fn row(
        &self,
        key: &str,
        title: String,
        items: &[Item],
        thumbs: bool,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if items.is_empty() {
            return None;
        }
        let handle = self.scroll_handle(key);
        let step = if thumbs { THUMB_W + GAP } else { POSTER_W + GAP } * 4.;
        let scroll = move |dir: f32| {
            let h = handle.clone();
            move |_: &gpui::ClickEvent, window: &mut Window, _: &mut gpui::App| {
                let o = h.offset();
                let max = h.max_offset().width;
                h.set_offset(point((o.x - px(step * dir)).clamp(-max, px(0.)), o.y));
                window.refresh();
            }
        };
        let arrow = |id: &str, i: Icon, left: bool| {
            div()
                .id(SharedString::from(format!("{key}-{id}")))
                .absolute()
                .top_0()
                .h(px(if thumbs { THUMB_H } else { POSTER_H }))
                .w(px(SIDE - 4.))
                .when(left, |d| d.left_0())
                .when(!left, |d| d.right_0())
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .bg(gpui::black().opacity(0.4))
                .hover(|s| s.bg(gpui::black().opacity(0.7)))
                .child(icon(i, 28.))
        };
        let cards: Vec<AnyElement> = items
            .iter()
            .map(|i| {
                if thumbs {
                    self.thumb_card(i, key, cx).into_any_element()
                } else {
                    self.poster_card(i, key, cx).into_any_element()
                }
            })
            .collect();
        Some(
            div().flex().flex_col().gap_3().child(section_title(title)).child(
                div()
                    .relative()
                    .child(
                        div()
                            .id(SharedString::from(format!("row-{key}")))
                            .track_scroll(&self.scroll_handle(key))
                            .overflow_x_scroll()
                            .map(|mut d| {
                                // la molette verticale fait défiler la page, pas la rangée
                                d.style().restrict_scroll_to_axis = Some(true);
                                d
                            })
                            .flex()
                            .gap(px(GAP))
                            .px(px(SIDE))
                            .children(cards),
                    )
                    .child(arrow("prev", Icon::ChevronLeft, true).on_click(scroll(-1.)))
                    .child(arrow("next", Icon::ChevronRight, false).on_click(scroll(1.))),
            ),
        )
    }

    // ------------------------------------------------------------ barre du haut

    fn top_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let on_home = self.stack.is_empty();
        let current_lib = match self.stack.last() {
            Some(Page::Library { lib, .. }) => Some(lib.id.clone()),
            _ => None,
        };
        let searching = matches!(self.stack.last(), Some(Page::Search { .. }));
        div()
            .flex_none()
            .h(px(56.))
            .px(px(SIDE - 8.))
            .flex()
            .items_center()
            .gap_1()
            .when(!self.stack.is_empty(), |d| {
                d.child(
                    div()
                        .id("back")
                        .size(px(36.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(white().opacity(0.1)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.back(cx);
                        }))
                        .child(icon(Icon::ChevronLeft, 24.)),
                )
            })
            .child(nav_tab("tab-home", "Accueil", on_home).on_click(cx.listener(|this, _, _, cx| this.go_home(cx))))
            .children(self.home.views.iter().map(|v| {
                let lib = v.clone();
                nav_tab(
                    SharedString::from(format!("tab-{}", v.id)),
                    v.name.clone(),
                    current_lib.as_ref() == Some(&v.id),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.stack.clear();
                    this.open_library(lib.clone(), cx);
                }))
            }))
            .child(
                nav_tab("tab-search", "Rechercher", searching)
                    .on_click(cx.listener(|this, _, window, cx| this.open_search(window, cx))),
            )
            .child(div().flex_1())
            .child(
                div()
                    .text_sm()
                    .text_color(muted())
                    .px_2()
                    .child(format!("{} · {}", self.session.user_name, self.session.server_name)),
            )
            .child(nav_tab("logout", "Déconnexion", false).on_click(cx.listener(|this, _, _, cx| this.logout(cx))))
    }

    // ------------------------------------------------------------ pages

    fn home_page(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(e) = &self.home.error {
            return message(format!("Impossible de joindre le serveur : {e}"));
        }
        if !self.home.loaded {
            return message("Chargement…".to_string());
        }
        let mut rows: Vec<AnyElement> = Vec::new();
        if let Some(r) = self.row("resume", "Reprendre".into(), &self.home.resume, true, cx) {
            rows.push(r.into_any_element());
        }
        if let Some(r) = self.row("nextup", "À suivre".into(), &self.home.next_up, true, cx) {
            rows.push(r.into_any_element());
        }
        for (lib, items) in &self.home.latest {
            let key = format!("latest-{}", lib.id);
            if let Some(r) = self.row(&key, format!("Ajouts récents — {}", lib.name), items, false, cx) {
                rows.push(r.into_any_element());
            }
        }
        div()
            .id("home")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_8()
            .pt_2()
            .pb_12()
            .children(rows)
            .into_any_element()
    }

    fn library_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(Page::Library { lib, items, total, loading }) = self.stack.last() else { unreachable!() };
        let width = window.viewport_size().width / px(1.) - SIDE * 2.;
        let cols = (((width + GAP) / (POSTER_W + GAP)).floor() as usize).max(1);
        let rows = items.len().div_ceil(cols);
        let header = div()
            .flex_none()
            .px(px(SIDE))
            .pb_3()
            .flex()
            .items_baseline()
            .gap_3()
            .child(div().text_2xl().font_weight(FontWeight::BOLD).child(lib.name.clone()))
            .child(div().text_sm().text_color(muted()).child(if *total > 0 {
                format!("{total} titres")
            } else if *loading {
                "chargement…".into()
            } else {
                String::new()
            }));
        let list = uniform_list(
            "library-grid",
            rows,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let Some(Page::Library { items, total, loading, .. }) = this.stack.last() else { return Vec::new() };
                // charge la suite quand on approche de la fin
                if !*loading && (items.len() as u32) < *total && range.end * cols + cols * 3 >= items.len() {
                    this.load_library_page(cx);
                }
                // seulement les éléments des lignes visibles (pas toute la bibliothèque)
                let Some(Page::Library { items, .. }) = this.stack.last() else { return Vec::new() };
                let first = (range.start * cols).min(items.len());
                let last = (range.end * cols).min(items.len());
                let visible: Vec<Item> = items[first..last].to_vec();
                range
                    .map(|r| {
                        let cards: Vec<_> = visible
                            .iter()
                            .skip(r * cols - first)
                            .take(cols)
                            .map(|i| this.poster_card(i, "lib", cx).into_any_element())
                            .collect();
                        div().h(px(GRID_ROW_H)).px(px(SIDE)).flex().gap(px(GAP)).children(cards)
                    })
                    .collect()
            }),
        )
        .flex_1();
        div().size_full().flex().flex_col().pt_2().child(header).child(list).into_any_element()
    }

    fn series_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(Page::Series { series, seasons, season, episodes }) = self.stack.last() else { unreachable!() };
        // largeur du texte des épisodes, fixée : sinon il ne revient pas à la ligne au bord
        let text_w = (window.viewport_size().width / px(1.) - SIDE * 2. - 240. - 16. - 16.).max(200.);
        let seasons_bar = div().flex_none().flex().flex_wrap().gap_2().px(px(SIDE)).children(
            seasons.iter().enumerate().map(|(i, s)| {
                nav_tab(SharedString::from(format!("season-{i}")), s.name.clone(), i == *season)
                    .on_click(cx.listener(move |this, _, _, cx| this.select_season(i, cx)))
            }),
        );
        let episode_rows: Vec<AnyElement> =
            episodes.iter().map(|e| self.episode_row(e, text_w, cx).into_any_element()).collect();
        div()
            .id("series")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_6()
            .pb_12()
            // flex_none : dans une colonne qui défile, rien ne doit rétrécir (l'en-tête
            // disparaissait quand les épisodes arrivaient)
            .child(div().flex_none().child(self.hero(series, cx)))
            .child(seasons_bar)
            .child(div().flex_none().flex().flex_col().gap_3().px(px(SIDE)).children(episode_rows))
            .into_any_element()
    }

    fn episode_row(&self, e: &Item, text_w: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let target = e.clone();
        let resume = e.resume_secs();
        div()
            .id(SharedString::from(format!("ep-{}", e.id)))
            .flex()
            .gap_4()
            .p_2()
            .rounded_lg()
            .cursor_pointer()
            .hover(|s| s.bg(white().opacity(0.06)))
            .on_click(cx.listener(move |this, _, _, cx| this.play(target.clone(), resume, cx)))
            .on_hover(cx.listener({
                let item = e.clone();
                move |this, h: &bool, _, cx| this.hover_card(&item, *h, cx)
            }))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(240.))
                    .h(px(135.))
                    .rounded_md()
                    .overflow_hidden()
                    .child(picture_or_placeholder(self.picture(e, Shape::Thumb), &e.name))
                    .children(progress_bar(e.progress()))
                    .children(played_badge(e.played())),
            )
            .child(
                div()
                    .w(px(text_w))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                        "{}. {}",
                        e.index_number.unwrap_or(0),
                        e.name
                    )))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted())
                            .child(e.runtime_secs().map(fmt_runtime).unwrap_or_default()),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(white().opacity(0.75))
                            .line_clamp(3)
                            .child(e.overview.clone().unwrap_or_default()),
                    ),
            )
    }

    /// En-tête de fiche : fond, affiche, titre, infos, résumé, boutons.
    fn hero(&self, item: &Item, cx: &mut Context<Self>) -> impl IntoElement {
        let backdrop = self.picture(item, Shape::Backdrop);
        let mut facts: Vec<String> = Vec::new();
        if let Some(y) = item.production_year {
            facts.push(y.to_string());
        }
        if let Some(r) = &item.official_rating {
            facts.push(r.clone());
        }
        if let Some(d) = item.runtime_secs() {
            facts.push(fmt_runtime(d));
        }
        if let Some(r) = item.community_rating {
            facts.push(format!("★ {r:.1}"));
        }
        if !item.genres.is_empty() {
            facts.push(item.genres.join(", "));
        }
        let title = match (item.kind.as_str(), &item.series_name) {
            ("Episode", Some(s)) => format!("{s} — {}", item.episode_code().unwrap_or_default()),
            _ => item.name.clone(),
        };
        div()
            .relative()
            .w_full()
            .h(px(440.))
            .overflow_hidden()
            .children(backdrop.map(|b| img(b).absolute().size_full().object_fit(ObjectFit::Cover)))
            .child(div().absolute().size_full().bg(linear_gradient(
                90.,
                linear_color_stop(gpui::black().opacity(0.25), 0.),
                linear_color_stop(gpui::black().opacity(0.9), 0.6),
            )))
            .child(div().absolute().size_full().bg(linear_gradient(
                0.,
                linear_color_stop(rgb(0x101013), 0.),
                linear_color_stop(gpui::transparent_black(), 0.5),
            )))
            .child(
                div()
                    .absolute()
                    .size_full()
                    .px(px(SIDE))
                    .pb_6()
                    .flex()
                    .items_end()
                    .gap_8()
                    .child(
                        div()
                            .flex_none()
                            .w(px(200.))
                            .h(px(300.))
                            .rounded_lg()
                            .overflow_hidden()
                            .shadow_lg()
                            .child(picture_or_placeholder(self.picture(item, Shape::Poster), &item.name)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(div().text_3xl().font_weight(FontWeight::BOLD).child(title))
                            .when(item.kind == "Episode", |d| d.child(div().text_lg().child(item.name.clone())))
                            .child(div().text_sm().text_color(muted()).child(facts.join("  ·  ")))
                            .child(
                                div()
                                    .max_w(px(820.))
                                    .text_sm()
                                    .text_color(white().opacity(0.85))
                                    .line_clamp(5)
                                    .child(item.overview.clone().unwrap_or_default()),
                            )
                            .children(item.is_playable().then(|| self.play_buttons(item, cx))),
                    ),
            )
    }

    fn play_buttons(&self, item: &Item, cx: &mut Context<Self>) -> impl IntoElement {
        let resume = item.resume_secs();
        let (a, b, c) = (item.clone(), item.clone(), item.clone());
        let played = item.played();
        div()
            .flex()
            .gap_3()
            .mt_2()
            .when(resume > 5., |d| {
                d.child(
                    pill_button("resume", Icon::Play, "Reprendre", true)
                        .on_click(cx.listener(move |this, _, _, cx| this.play(a.clone(), resume, cx))),
                )
                .child(
                    div().flex().items_center().text_sm().text_color(muted()).child(format!("à {}", fmt_time(resume))),
                )
            })
            .child(
                pill_button(
                    "play",
                    if resume > 5. { Icon::Replay } else { Icon::Play },
                    if resume > 5. { "Depuis le début" } else { "Lire" },
                    resume <= 5.,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.play(b.clone(), 0., cx))),
            )
            .child(
                pill_button("played", Icon::Check, if played { "Marquer non vu" } else { "Marquer vu" }, false)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_played(&c, !played, cx))),
            )
    }

    fn detail_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(Page::Detail { item }) = self.stack.last() else { unreachable!() };
        let mut info: Vec<(String, String)> = Vec::new();
        if let Some(src) = item.media_sources.first() {
            let video = src.media_streams.iter().find(|s| s.kind == "Video");
            if let Some(v) = video {
                info.push((
                    "Vidéo".into(),
                    format!(
                        "{} {}×{}",
                        v.codec.clone().unwrap_or_default().to_uppercase(),
                        v.width.unwrap_or(0),
                        v.height.unwrap_or(0)
                    ),
                ));
            }
            let langs = |kind: &str| {
                src.media_streams
                    .iter()
                    .filter(|s| s.kind == kind)
                    .map(|s| s.display_title.clone().or(s.language.clone()).unwrap_or_else(|| "?".into()))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            info.push(("Audio".into(), langs("Audio")));
            let subs = langs("Subtitle");
            if !subs.is_empty() {
                info.push(("Sous-titres".into(), subs));
            }
            if let Some(size) = src.size {
                info.push((
                    "Fichier".into(),
                    format!(
                        "{} · {:.1} Go{}",
                        src.container.clone().unwrap_or_default(),
                        size as f64 / 1e9,
                        src.bitrate.map_or(String::new(), |b| format!(" · {:.1} Mb/s", b as f64 / 1e6))
                    ),
                ));
            }
        }
        div()
            .id("detail")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_6()
            .pb_12()
            .child(div().flex_none().child(self.hero(item, cx)))
            .child(div().flex_none().px(px(SIDE)).flex().flex_col().gap_2().children(info.into_iter().map(|(k, v)| {
                div()
                    .flex()
                    .gap_4()
                    .text_sm()
                    .child(div().w(px(110.)).flex_none().text_color(muted()).child(k))
                    .child(div().flex_1().child(v))
            })))
            .into_any_element()
    }

    fn search_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(Page::Search { results, loading }) = self.stack.last() else { unreachable!() };
        let width = window.viewport_size().width / px(1.) - SIDE * 2.;
        let cols = (((width + GAP) / (POSTER_W + GAP)).floor() as usize).max(1);
        let rows: Vec<AnyElement> = results
            .chunks(cols)
            .map(|chunk| {
                div()
                    .flex()
                    .gap(px(GAP))
                    .children(chunk.iter().map(|i| self.poster_card(i, "search", cx)))
                    .into_any_element()
            })
            .collect();
        let status = if *loading {
            Some("Recherche…".to_string())
        } else if results.is_empty() && !self.search.read(cx).text.is_empty() {
            Some("Entrée pour lancer la recherche.".to_string())
        } else {
            None
        };
        div()
            .id("search")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_6()
            .px(px(SIDE))
            .pt_2()
            .pb_12()
            .child(div().max_w(px(560.)).child(self.search.clone()))
            .children(status.map(|s| div().text_sm().text_color(muted()).child(s)))
            .child(div().flex().flex_col().gap_6().children(rows))
            .into_any_element()
    }

    // ------------------------------------------------------------ connexion

    fn login_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let l = &self.login;
        let body: AnyElement = match &l.step {
            LoginStep::QuickConnect { code } => div()
                .flex()
                .flex_col()
                .gap_4()
                .items_center()
                .child(div().text_color(muted()).child("Valide ce code dans Jellyfin, depuis un appareil connecté :"))
                .child(div().text_size(px(44.)).font_weight(FontWeight::BOLD).child(code.clone()))
                .child(
                    div()
                        .text_sm()
                        .text_color(muted())
                        .text_center()
                        .child("Profil (en haut à droite) → Quick Connect → saisir le code. En attente de validation…"),
                )
                .child(nav_tab("qc-cancel", "Annuler", false).on_click(cx.listener(|this, _, _, cx| {
                    this.login.attempt += 1;
                    this.login.busy = false;
                    this.login.step = LoginStep::Server;
                    cx.notify();
                })))
                .into_any_element(),
            LoginStep::Server => div()
                .flex()
                .flex_col()
                .gap_3()
                .child(self.login.server.clone())
                .child(
                    pill_button(
                        "qc",
                        Icon::Link,
                        if l.busy { "Connexion…" } else { "Se connecter avec Quick Connect" },
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.login.busy {
                            this.start_quick_connect(cx);
                        }
                    })),
                )
                .child(nav_tab("pw-mode", "Utiliser un mot de passe", false).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.login.step = LoginStep::Password;
                        this.login.user.read(cx).focus(window);
                        cx.notify();
                    },
                )))
                .into_any_element(),
            LoginStep::Password => div()
                .flex()
                .flex_col()
                .gap_3()
                .child(self.login.server.clone())
                .child(self.login.user.clone())
                .child(self.login.password.clone())
                .child(
                    pill_button("pw-login", Icon::Check, if l.busy { "Connexion…" } else { "Se connecter" }, true)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.login.busy {
                                this.login_password(cx);
                            }
                        })),
                )
                .child(nav_tab("qc-mode", "Utiliser Quick Connect", false).on_click(cx.listener(|this, _, _, cx| {
                    this.login.step = LoginStep::Server;
                    cx.notify();
                })))
                .into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(440.))
                    .p_8()
                    .rounded_xl()
                    .bg(panel())
                    .flex()
                    .flex_col()
                    .gap_5()
                    .child(div().text_2xl().font_weight(FontWeight::BOLD).child("Connexion à Jellyfin"))
                    .child(body)
                    .children(l.error.clone().map(|e| div().text_sm().text_color(rgb(0xff6b6b)).child(e))),
            )
            .into_any_element()
    }
}

fn message(text: String) -> AnyElement {
    div().size_full().flex().items_center().justify_center().text_color(muted()).child(text).into_any_element()
}

impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div().size_full().flex().flex_col().bg(rgb(0x101013)).text_color(white());
        if self.client.is_none() {
            return root.child(self.login_page(cx));
        }
        let page = match self.stack.last() {
            None => self.home_page(cx),
            Some(Page::Library { .. }) => self.library_page(window, cx),
            Some(Page::Series { .. }) => self.series_page(window, cx),
            Some(Page::Detail { .. }) => self.detail_page(cx),
            Some(Page::Search { .. }) => self.search_page(window, cx),
        };
        root.child(self.top_bar(cx)).child(div().flex_1().min_h_0().child(page))
    }
}

impl Browser {
    /// Poignée de défilement d'une rangée (créée à la demande, gardée ensuite).
    fn scroll_handle(&self, key: &str) -> ScrollHandle {
        self.row_scroll.borrow_mut().entry(key.to_string()).or_default().clone()
    }
}
