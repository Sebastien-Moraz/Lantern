//! Local files: open a file, paste a URL, drop zone, recents.

use gpui::{
    AnyElement, Context, ExternalPaths, FileDropEvent, FontWeight, SharedString, canvas, div, prelude::*, px, svg,
};

use super::{PAD_BOTTOM, PAD_TOP, PAD_X, discreet, page_title, secondary, section_title};
use crate::browse::Browser;
use crate::i18n::tr;
use crate::icons::Icon;
use crate::recent;
use crate::ui::theme::{LINE, S1, S2, S3, T2, accent, c};
use crate::ui::widgets::{Btn, button, icon, icon_button};

impl Browser {
    pub(super) fn local_page(&self, cx: &mut Context<Self>) -> AnyElement {
        // (the drag may have ended elsewhere, or left the window)
        let drop_on = self.drag_over && cx.has_active_drag();
        // the window is not drawn again by itself when a drag leaves it
        let entity = cx.entity();
        let left = canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                window.on_mouse_event(move |e: &FileDropEvent, _, _, cx| {
                    if matches!(e, FileDropEvent::Exited) {
                        entity.update(cx, |this, cx| {
                            if std::mem::take(&mut this.drag_over) {
                                cx.notify();
                            }
                        });
                    }
                });
            },
        )
        .absolute()
        .size_0();
        let drop_zone = div()
            .id("drop-zone")
            .mt_4()
            .p_8()
            .rounded(px(12.))
            .border(px(1.5))
            .border_color(if drop_on { accent() } else { c(LINE) })
            .bg(c(S1))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.))
            .text_color(c(T2))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.drag_over = false;
                if let Some(p) = paths.paths().first() {
                    this.play_local(p.to_string_lossy().into_owned(), cx);
                }
            }))
            .on_drag_move(cx.listener(|this, e: &gpui::DragMoveEvent<ExternalPaths>, _, cx| {
                // (told of every move in the window, not only over the zone)
                let over = e.bounds.contains(&e.event.position);
                if this.drag_over != over {
                    this.drag_over = over;
                    cx.notify();
                }
            }))
            .child(left)
            .child(svg().path(Icon::Drop.path()).size(px(24.)).flex_none().text_color(c(T2)))
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_color(gpui::white())
                    .child(tr("Glisse une vidéo ici", "Drop a video here")),
            )
            .child(div().text_size(px(13.)).child(tr(
                "MKV, MP4, WebM, AVI… ou un fichier de sous-titres pendant la lecture",
                "MKV, MP4, WebM, AVI… or a subtitle file during playback",
            )));

        let recents: Vec<AnyElement> = self
            .recents
            .iter()
            .map(|r| {
                let (play, remove) = (r.source.clone(), r.source.clone());
                let url = recent::is_url(&r.source);
                div()
                    .id(SharedString::from(format!("recent-{}", r.source)))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .pr(px(6.))
                    .rounded(px(8.))
                    .hover(|s| s.bg(c(S2)))
                    .child(
                        div()
                            .id(SharedString::from(format!("recent-open-{}", r.source)))
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(14.))
                            .px_3()
                            .py(px(10.))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| this.play_local(play.clone(), cx)))
                            .child(
                                div()
                                    .size(px(40.))
                                    .flex_none()
                                    .rounded(px(8.))
                                    .bg(c(S3))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(c(T2))
                                    .child(icon(if url { Icon::Link } else { Icon::File }, 20.).text_color(c(T2))),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .truncate()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(recent::display_name(&r.source)),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(12.))
                                            .text_color(discreet())
                                            .child(recent::location(&r.source)),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(12.))
                                    .text_color(discreet())
                                    .child(recent::when(r.opened)),
                            ),
                    )
                    .child(
                        icon_button(SharedString::from(format!("recent-rm-{}", r.source)), Icon::Close, false)
                            .on_click(cx.listener(move |this, _, _, cx| this.remove_recent(&remove, cx))),
                    )
                    .into_any_element()
            })
            .collect();

        let page = div().id("local").size_full().px(px(PAD_X)).pt(px(PAD_TOP)).pb(px(PAD_BOTTOM)).child(
            div()
                .max_w(px(850.))
                .flex()
                .flex_col()
                .child(page_title(tr("Fichiers locaux", "Local files")))
                .child(div().mt_1().text_color(secondary()).child(tr(
                    "Lis une vidéo de cet ordinateur ou un flux réseau, sans passer par le serveur.",
                    "Play a video from this computer or a network stream, without going through the server.",
                )))
                .child(
                    div()
                        .mt_5()
                        .flex()
                        .gap(px(10.))
                        .child(
                            button(
                                "open-file",
                                Btn::Primary,
                                Some(Icon::Folder),
                                tr("Ouvrir un fichier…", "Open a file…"),
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.open_file_dialog(cx))),
                        )
                        .child(
                            button("paste-url", Btn::Secondary, Some(Icon::Link), tr("Coller une URL", "Paste a URL"))
                                .on_click(cx.listener(|this, _, _, cx| this.paste_url(cx))),
                        ),
                )
                .child(drop_zone)
                .when(!recents.is_empty(), |d| {
                    d.child(div().mt_8().mb_2().child(section_title(tr("Récents", "Recent")))).children(recents)
                }),
        );
        self.scrolling(page, cx)
    }
}
