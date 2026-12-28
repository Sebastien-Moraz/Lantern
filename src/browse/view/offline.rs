//! Downloads: buttons of the page of a title, and the page listing what is on this computer.

use gpui::{AnyElement, Context, Div, FontWeight, SharedString, div, prelude::*, px, white};

use super::{PAD_BOTTOM, PAD_TOP, PAD_X, cover, discreet, left_text, page_title, secondary, section_title};
use crate::browse::Browser;
use crate::i18n::{decimal, tr};
use crate::icons::Icon;
use crate::jellyfin::{Item, MediaSource};
use crate::offline::{Active, Download, Key, Snapshot};
use crate::ui::format::fmt_time;
use crate::ui::theme::{ERR, OK, S1, S2, WARN, c};
use crate::ui::widgets::{Btn, button, icon, icon_button, progress, seen_badge};

/// "55,3 Go", "820 Mo", "12 Ko".
fn fmt_size(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        decimal(trf!("{:.1} Go", "{:.1} GB", b / 1e9))
    } else if b >= 1e6 {
        trf!("{:.0} Mo", "{:.0} MB", b / 1e6)
    } else {
        // (something is there, however little)
        trf!("{:.0} Ko", "{:.0} KB", if bytes == 0 { 0. } else { (b / 1e3).max(1.) })
    }
}

/// Title of a film or series, then what tells an episode ("S01E03 · Name") or the year.
fn title_lines(item: &Item) -> (String, Option<String>) {
    match (item.kind.as_str(), &item.series_name) {
        ("Episode", Some(series)) => {
            let parts = [item.episode_code(), Some(item.name.clone())];
            (series.clone(), Some(parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")))
        }
        _ => (item.name.clone(), item.production_year.map(|y| y.to_string())),
    }
}

/// "Téléchargement 42 %".
fn state_label(a: &Active) -> String {
    if a.waiting() {
        return tr("En attente…", "Waiting…").into();
    }
    // (100 % only once it can be played)
    trf!("Téléchargement {} %", "Downloading {}%", ((a.fraction() * 100.) as u32).min(99))
}

impl Browser {
    /// Download of the version `source` shown on the page of a title: to start, under way or
    /// done.
    pub(super) fn download_buttons(
        &self,
        item: &Item,
        source: &MediaSource,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if !item.is_playable() {
            return Vec::new();
        }
        let key = Key::new(&self.session, &item.id, &source.id);
        let state = |i: Icon, text: String| {
            div()
                .h(px(40.))
                .px_2()
                .flex()
                .items_center()
                .gap_2()
                .text_size(px(14.))
                .font_weight(FontWeight::BOLD)
                .child(icon(i, 16.).text_color(c(OK)))
                .child(text)
                .into_any_element()
        };
        // (not if its file was deleted by something else: it can be downloaded again)
        if self.offline.has(&key) {
            return vec![
                state(Icon::Check, tr("Hors-ligne", "Offline").into()),
                button(
                    "download-delete",
                    Btn::Ghost,
                    Some(Icon::Trash),
                    tr("Supprimer le téléchargement", "Delete download"),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.delete_download(&key, cx)))
                .into_any_element(),
            ];
        }
        let active = self.offline.active_one(&key);
        if let Some(a) = active.as_ref().filter(|a| a.error().is_none()) {
            return vec![
                state(Icon::Download, state_label(a)),
                button("download-cancel", Btn::Ghost, Some(Icon::Close), tr("Annuler", "Cancel"))
                    .on_click(cx.listener(move |this, _, _, cx| this.cancel_download(&key, cx)))
                    .into_any_element(),
            ];
        }
        if self.client.is_none() {
            return Vec::new();
        }
        if !item.can_download {
            // (a failed one can still be forgotten)
            let forget = active.map(|_| {
                button("download-cancel", Btn::Ghost, Some(Icon::Close), tr("Annuler", "Cancel"))
                    .on_click(cx.listener(move |this, _, _, cx| this.cancel_download(&key, cx)))
                    .into_any_element()
            });
            return forget.into_iter().collect();
        }
        let label = if active.is_some() {
            tr("Téléchargement échoué · Réessayer", "Download failed · Retry")
        } else {
            tr("Télécharger", "Download")
        };
        let (item, id) = (item.clone(), source.id.clone());
        vec![
            button("download", Btn::Ghost, Some(Icon::Download), label)
                .on_click(cx.listener(move |this, _, _, cx| this.start_download(&item, &id, cx)))
                .into_any_element(),
        ]
    }

    pub(super) fn downloads_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let Snapshot { active, done, mine, others } = self.offline.snapshot(&self.session);
        let mut usage = trf!("{} utilisés sur cet ordinateur", "{} used on this computer", fmt_size(mine));
        if others > 0 {
            usage.push_str(&trf!(" · {} par d'autres comptes", " · {} by other accounts", fmt_size(others)));
        }
        let empty = active.is_empty() && done.is_empty();
        let page = div().id("downloads").size_full().px(px(PAD_X)).pt(px(PAD_TOP)).pb(px(PAD_BOTTOM)).child(
            div()
                .max_w(px(850.))
                .flex()
                .flex_col()
                .child(page_title(tr("Téléchargements", "Downloads")))
                .child(div().mt_1().text_color(secondary()).child(usage))
                .children(
                    self.offline_error.clone().map(|e| div().mt_3().text_size(px(13.)).text_color(c(ERR)).child(e)),
                )
                .when(empty, |d| {
                    let text = tr(
                        "Aucun téléchargement. Ouvre la page d'un film ou d'un épisode et choisis « Télécharger » \
                         pour le regarder sans connexion.",
                        "No downloads. Open the page of a movie or an episode and choose “Download” \
                         to watch it without a connection.",
                    );
                    d.child(
                        div().mt_8().p_8().rounded(px(12.)).bg(c(S1)).text_color(secondary()).text_center().child(text),
                    )
                })
                .when(!active.is_empty(), |d| {
                    d.child(div().mt_6().mb_2().child(section_title(tr("En cours", "In progress"))))
                        .children(active.iter().map(|a| self.active_row(a, cx)))
                })
                .when(!done.is_empty(), |d| {
                    d.child(div().mt_6().mb_2().child(section_title(tr("Disponibles hors-ligne", "Available offline"))))
                        .children(done.iter().map(|(d, there)| self.download_row(d, *there, cx)))
                }),
        );
        self.scrolling(page, cx)
    }

    /// Poster (56 × 84), then the title and `details`; what follows is on the right.
    fn title_row(&self, picture: Option<super::Picture>, item: &Item, watched: bool, details: Vec<AnyElement>) -> Div {
        let (title, subtitle) = title_lines(item);
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap_4()
            .p_2()
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(56.))
                    .h(px(84.))
                    .rounded(px(6.))
                    .overflow_hidden()
                    .bg(c(S2))
                    .children(cover(picture, 6.))
                    .when(watched, |d| d.child(div().absolute().top(px(4.)).right(px(4.)).child(seen_badge()))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().truncate().font_weight(FontWeight::BOLD).child(title))
                    .children(subtitle.map(|t| div().truncate().text_size(px(13.)).text_color(secondary()).child(t)))
                    .children(details),
            )
    }

    fn active_row(&self, a: &Active, cx: &mut Context<Self>) -> Div {
        let id = |action: &str| SharedString::from(format!("dl-{action}-{}-{}", a.key.item_id, a.key.source_id));
        let small = |t: String| div().text_size(px(12.)).text_color(discreet()).child(t);
        let error = a.error();
        let failed = error.is_some();
        let details = match error {
            Some(e) => {
                vec![small(trf!("Échec : {e}", "Failed: {e}")).text_color(c(ERR)).line_clamp(2).into_any_element()]
            }
            None => {
                let (received, total) = a.bytes();
                let mut text = state_label(a);
                if !a.waiting() && total > 0 {
                    text.push_str(&trf!(" · {} sur {}", " · {} of {}", fmt_size(received), fmt_size(total)));
                }
                vec![
                    small(text).into_any_element(),
                    div().mt_1().child(progress(a.fraction(), white().opacity(0.25))).into_any_element(),
                ]
            }
        };
        let (cancelled, item, source) = (a.key.clone(), a.item.clone(), a.key.source_id.clone());
        div()
            .flex()
            .items_center()
            .gap_2()
            .pr_2()
            .child(self.title_row(self.picture(&a.item, super::Shape::Poster), &a.item, false, details))
            .when(failed && a.item.can_download && self.client.is_some(), |d| {
                d.child(
                    icon_button(id("retry"), Icon::Retry, false)
                        .on_click(cx.listener(move |this, _, _, cx| this.start_download(&item, &source, cx))),
                )
            })
            .child(
                icon_button(id("cancel"), Icon::Close, false)
                    .on_click(cx.listener(move |this, _, _, cx| this.cancel_download(&cancelled, cx))),
            )
    }

    fn download_row(&self, d: &Download, there: bool, cx: &mut Context<Self>) -> Div {
        let id = |action: &str| SharedString::from(format!("dl-{action}-{}-{}", d.item.id, d.source_id));
        let item = d.watched_item();
        let mut facts = vec![fmt_size(d.size_bytes)];
        facts.extend(d.source().and_then(|s| s.resolution_label()));
        facts.extend(left_text(&item));
        let mut details = vec![
            div().truncate().text_size(px(12.)).text_color(discreet()).child(facts.join(" · ")).into_any_element(),
        ];
        if !there {
            let text = tr("Fichier introuvable sur cet ordinateur", "File not found on this computer");
            details.push(div().truncate().text_size(px(12.)).text_color(c(WARN)).child(text).into_any_element());
        }
        let resume = if crate::prefs::resume() { item.resume_secs() } else { 0. };
        let label = if resume > 5. {
            trf!("Reprendre à {}", "Resume at {}", fmt_time(resume))
        } else {
            tr("Lire", "Play").into()
        };
        let start = if resume > 5. { resume } else { 0. };
        let picture = d.poster_path.as_ref().and_then(|p| self.local_picture(p));
        let row = self.title_row(picture, &item, d.local_played, details);
        let (key, source, opened) = (d.key(), d.source_id.clone(), item.clone());
        div()
            .flex()
            .items_center()
            .gap_2()
            .pr_2()
            .rounded(px(10.))
            .hover(|s| s.bg(c(S2)))
            .child(
                row.id(id("open"))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.open_detail(opened.clone(), cx))),
            )
            .child(button(id("play"), Btn::Secondary, Some(Icon::Play), label).on_click(
                cx.listener(move |this, _, _, cx| this.play_version(item.clone(), Some(source.clone()), start, cx)),
            ))
            .child(
                icon_button(id("delete"), Icon::Trash, false)
                    .on_click(cx.listener(move |this, _, _, cx| this.delete_download(&key, cx))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::fmt_size;
    use crate::i18n::{UiLang, tests::with_lang};

    #[test]
    fn a_size_is_told_in_the_unit_that_suits_it() {
        let sizes = [0, 300, 12_400, 999_000, 1_000_000, 820_000_000, 55_300_000_000];
        assert_eq!(sizes.map(fmt_size), ["0 Ko", "1 Ko", "12 Ko", "999 Ko", "1 Mo", "820 Mo", "55,3 Go"]);
        with_lang(UiLang::English, || {
            assert_eq!(sizes.map(fmt_size), ["0 KB", "1 KB", "12 KB", "999 KB", "1 MB", "820 MB", "55.3 GB"]);
        });
    }
}
