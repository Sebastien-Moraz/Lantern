//! Rendu du catalogue (design « Lantern ») : coquille avec navigation latérale, et
//! une page par fichier.

mod cards;
mod home;
mod item;
mod library;
mod local;
mod login;
mod prefs;
mod search;
mod shell;
mod states;

use std::sync::Arc;

use gpui::{
    AnimationExt, AnyElement, Context, Div, FontWeight, Hsla, IntoElement, ObjectFit, ParentElement, Render,
    RenderImage, ScrollHandle, SharedString, Styled, Window, div, img, prelude::*, px,
};

use super::{Browser, Page};
use crate::jellyfin::Item;
use crate::ui::theme::{self, BG, S2, T2, T3, c};

/// Marges de page (haut, côtés, bas).
pub(super) const PAD_TOP: f32 = 28.;
pub(super) const PAD_X: f32 = 32.;
pub(super) const PAD_BOTTOM: f32 = 40.;
/// Gouttière entre les cartes, et entre les lignes de grille.
pub(super) const GAP: f32 = 16.;
pub(super) const ROW_GAP: f32 = 24.;
/// Carte 16:9 des rangées, affiche 2:3 (largeur minimale en grille).
pub(super) const THUMB_W: f32 = 248.;
pub(super) const POSTER_W: f32 = 148.;
/// Navigation latérale : complète, ou icônes seules sous 900 px de large.
pub(super) const SIDE_W: f32 = 208.;
pub(super) const SIDE_W_COMPACT: f32 = 64.;
pub(super) const COMPACT_BELOW: f32 = 900.;

/// Formes d'image demandées au serveur.
#[derive(Clone, Copy)]
pub(super) enum Shape {
    /// Affiche verticale 2:3.
    Poster,
    /// Vignette 16:9 (épisode, fond de film).
    Thumb,
    /// Grand fond d'écran.
    Backdrop,
}

impl Browser {
    /// URL de l'image la plus adaptée à `item` pour la forme demandée.
    pub(super) fn image_url(&self, item: &Item, shape: Shape) -> Option<String> {
        let cl = self.client.as_ref()?;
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
        Some(cl.image_url(id, kind, t, w))
    }

    pub(super) fn picture(&self, item: &Item, shape: Shape) -> Option<Arc<RenderImage>> {
        self.image(self.image_url(item, shape))
    }

    /// Poignée de défilement d'une rangée (créée à la demande, gardée ensuite).
    pub(super) fn scroll_handle(&self, key: &str) -> ScrollHandle {
        self.row_scroll.borrow_mut().entry(key.to_string()).or_default().clone()
    }

    /// Largeur disponible pour le contenu d'une page : zone des pages mesurée (sinon
    /// estimée d'après la fenêtre) moins les marges.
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

/// Image couvrant son conteneur (recadrée), ou rien en attendant.
pub(super) fn cover(image: Option<Arc<RenderImage>>) -> Option<AnyElement> {
    image.map(|i| img(i).absolute().top_0().left_0().size_full().object_fit(ObjectFit::Cover).into_any_element())
}

/// Durée « 3 h 12 » / « 24 min ».
pub(super) fn fmt_runtime(secs: f64) -> String {
    let m = (secs / 60.).round() as i64;
    if m >= 60 { format!("{} h {:02}", m / 60, m % 60) } else { format!("{m} min") }
}

/// « 38 % · reste 1 h 59 » pour un élément commencé.
pub(super) fn left_text(item: &Item) -> Option<String> {
    let p = item.progress()?;
    let left = item.runtime_secs().map(|d| (d - item.resume_secs()).max(0.))?;
    Some(format!("{:.0} % · reste {}", p * 100., fmt_runtime(left)))
}

/// Titre de page (28 px, gras 800).
pub(super) fn page_title(text: impl Into<SharedString>) -> Div {
    div().text_size(px(28.)).font_weight(FontWeight::EXTRA_BOLD).line_height(px(34.)).child(text.into())
}

/// Titre de section (18 px, gras 700).
pub(super) fn section_title(text: impl Into<SharedString>) -> Div {
    div().text_size(px(18.)).font_weight(FontWeight::BOLD).child(text.into())
}

pub(super) fn secondary() -> Hsla {
    c(T2)
}
pub(super) fn discreet() -> Hsla {
    c(T3)
}

/// Bloc de squelette (chargement), qui pulse doucement.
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
        let root = div().size_full().flex().bg(c(BG)).text_color(c(theme::T1));
        if self.client.is_none() && !self.local_only {
            return root.child(self.login_page(cx));
        }
        let page = match self.stack.last() {
            None if self.local_only => self.local_page(cx),
            None if self.home.error.is_some() => self.unreachable_page(cx),
            None => self.home_page(window, cx),
            Some(Page::Library { .. }) => self.library_page(window, cx),
            Some(Page::Series { .. }) => self.series_page(window, cx),
            Some(Page::Detail { .. }) => self.detail_page(window, cx),
            Some(Page::Search { .. }) => self.search_page(window, cx),
            Some(Page::Local) => self.local_page(cx),
            Some(Page::Prefs) => self.prefs_page(cx),
        };
        // mesure la zone des pages ; si elle change, on redessine (grilles)
        let width = self.main_width.clone();
        let probe = gpui::canvas(
            move |b, window, _| {
                let w = b.size.width / px(1.);
                if (width.get() - w).abs() > 0.5 {
                    width.set(w);
                    window.refresh();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        root.child(self.sidebar(window, cx))
            .child(div().flex_1().min_w_0().h_full().relative().child(probe).child(page))
    }
}
