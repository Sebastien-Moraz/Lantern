//! Préférences : apparence (couleur d'accent), valeurs par défaut de la lecture,
//! interface, serveur. Les choix sont enregistrés tout de suite.

use gpui::{AnyElement, Context, Div, FontWeight, SharedString, Stateful, div, prelude::*, px};

use super::{PAD_BOTTOM, PAD_TOP, PAD_X, discreet, page_title, secondary, section_title};
use crate::browse::Browser;
use crate::icons::Icon;
use crate::jellyfin::Quality;
use crate::prefs::{self, ACCENTS, AudioLang, HIDE_DELAYS, StartPage, SubPref};
use crate::shaders;
use crate::ui::theme::{ERR, LINE, OK, S1, T2, accent, c};
use crate::ui::widgets::{Btn, button, chip, count_badge, icon, overline, progress, segment, segmented, toggle};

/// Qualités par défaut proposées (`None` : originale).
const QUALITY_CHOICES: [(Option<Quality>, &str); 4] = [
    (None, "Originale"),
    (Some(Quality { width: 1920, height: 1080, bitrate: 10_000_000 }), "1080p"),
    (Some(Quality { width: 1280, height: 720, bitrate: 4_000_000 }), "720p"),
    (Some(Quality { width: 854, height: 480, bitrate: 2_000_000 }), "480p"),
];

/// Préréglages de shaders proposés : (libellé, nom du préréglage dans `shaders::PRESETS`).
const SHADER_CHOICES: [(&str, Option<&str>); 6] = [
    ("Aucun", None),
    ("Anime4K A", Some("Anime4K A (HQ)")),
    ("A+A", Some("Anime4K A+A (HQ) — ton réglage")),
    ("B", Some("Anime4K B (HQ)")),
    ("C", Some("Anime4K C (HQ)")),
    ("FSRCNNX", Some("FSRCNNX x2")),
];

fn shader_paths(name: Option<&str>) -> Vec<String> {
    name.and_then(|n| shaders::PRESETS.iter().find(|p| p.name == n)).map(|p| p.paths()).unwrap_or_default()
}

/// Carte de section (surface 1, bordure, rayon 12).
fn card() -> Div {
    div().rounded(px(12.)).bg(c(S1)).border_1().border_color(c(LINE)).flex().flex_col()
}

/// Ligne de réglage : titre, explication facultative, contrôle à droite.
fn row(title: &str, sub: Option<&str>, control: impl IntoElement, first: bool) -> Div {
    div()
        .px(px(22.))
        .py(px(14.))
        .flex()
        .items_center()
        .gap_6()
        .when(!first, |d| d.border_t_1().border_color(c(LINE)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title.to_string()))
                .children(sub.map(|s| div().text_size(px(12.)).text_color(c(T2)).child(s.to_string()))),
        )
        .child(control)
}

impl Browser {
    /// Contrôle segmenté pour une préférence.
    fn pref_segments<T: PartialEq + Copy + 'static>(
        &self,
        key: &str,
        choices: &[(T, &str)],
        current: T,
        cx: &mut Context<Self>,
        apply: fn(&mut Browser, T, &mut Context<Browser>),
    ) -> Div {
        segmented().children(choices.iter().map(|(v, label)| {
            let v = *v;
            segment(SharedString::from(format!("{key}-{label}")), label.to_string(), v == current)
                .on_click(cx.listener(move |this, _, _, cx| apply(this, v, cx)))
        }))
    }

    fn pref_toggle(
        &self,
        key: &str,
        on: bool,
        cx: &mut Context<Self>,
        apply: fn(&mut prefs::Prefs, bool),
    ) -> Stateful<Div> {
        toggle(SharedString::from(key.to_string()), on).on_click(cx.listener(move |this, _, _, cx| {
            prefs::update(|p| apply(p, !on));
            this.prefs_changed(cx);
        }))
    }

    pub(super) fn prefs_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = prefs::get();
        let a = accent();

        // ------------------------------------------------------------ apparence
        let swatches = div().flex().items_center().gap(px(10.)).children(ACCENTS.iter().map(|&hex| {
            let on = p.accent == hex;
            div()
                .id(SharedString::from(format!("accent-{hex:06x}")))
                .size(px(40.))
                .rounded(px(20.))
                .bg(c(hex))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .when(on, |d| {
                    d.child(icon(Icon::Check, 20.).text_color(if c(hex).l > 0.55 { c(0x04181E) } else { c(0xFFFFFF) }))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.set_accent(hex, cx)))
        }));
        let appearance = card()
            .child(row(
                "Couleur du lecteur",
                Some("Barre d'avancement, bouton principal, sélection et focus clavier."),
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(swatches)
                    .child(div().w(px(116.)).child(self.accent_field.clone())),
                true,
            ))
            .child(
                div()
                    .px(px(22.))
                    .py(px(14.))
                    .border_t_1()
                    .border_color(c(LINE))
                    .flex()
                    .items_center()
                    .gap_5()
                    .child(
                        div()
                            .w(px(70.))
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(T2))
                            .child("Aperçu"),
                    )
                    .child(button("preview-btn", Btn::Primary, Some(Icon::Play), "Reprendre à 1:12:05"))
                    .child(chip("preview-chip", None, "Non vus", true))
                    .child(count_badge(23))
                    .child(div().flex_1().min_w(px(80.)).child(progress(0.38, gpui::white().opacity(0.25))))
                    .child(overline("En cours", a)),
            );

        // ------------------------------------------------------------ lecture
        let shader_current =
            SHADER_CHOICES.iter().position(|(_, n)| shader_paths(*n) == self.pref_shaders).map(|i| SHADER_CHOICES[i].1);
        let playback = card()
            .child(row(
                "Qualité",
                Some("En dessous d'Originale, le serveur transcode la vidéo."),
                self.pref_segments("q", &QUALITY_CHOICES, self.pref_quality, cx, |this, q, cx| {
                    this.set_default_quality(q, cx)
                }),
                true,
            ))
            .child(row(
                "Langue audio",
                Some("Piste choisie quand elle existe, sinon celle par défaut du fichier."),
                self.pref_segments("al", &AudioLang::ALL, p.audio_lang, cx, |this, v, cx| {
                    prefs::update(|p| p.audio_lang = v);
                    this.prefs_changed(cx);
                }),
                false,
            ))
            .child(row(
                "Sous-titres",
                Some("Appliqués à chaque nouvelle lecture."),
                self.pref_segments("st", &SubPref::ALL, p.subtitles, cx, |this, v, cx| {
                    prefs::update(|p| p.subtitles = v);
                    this.prefs_changed(cx);
                }),
                false,
            ))
            .child(row(
                "Vitesse",
                None,
                segmented().children([0.5, 0.75, 1., 1.25, 1.5, 2.].into_iter().map(|s| {
                    segment(SharedString::from(format!("sp-{s}")), prefs::fmt_speed(s), (p.speed - s).abs() < 1e-3)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            prefs::update(|p| p.speed = s);
                            this.prefs_changed(cx);
                        }))
                })),
                false,
            ))
            .child(row(
                "Shaders",
                Some("Préréglage chargé à l'ouverture d'une vidéo."),
                segmented().children(SHADER_CHOICES.iter().map(|(label, name)| {
                    let name = *name;
                    segment(SharedString::from(format!("sh-{label}")), label.to_string(), shader_current == Some(name))
                        .on_click(cx.listener(move |this, _, _, cx| this.set_default_shaders(shader_paths(name), cx)))
                })),
                false,
            ))
            .child(row(
                "Shaders pour la bibliothèque Animés seulement",
                Some("Les films et séries en prises de vues réelles restent sans shader."),
                self.pref_toggle("t-anime", p.anime_only_shaders, cx, |p, v| p.anime_only_shaders = v),
                false,
            ))
            .child(row(
                "Reprendre là où je me suis arrêté",
                Some("Sinon la lecture repart toujours du début."),
                self.pref_toggle("t-resume", p.resume, cx, |p, v| p.resume = v),
                false,
            ))
            .child(row(
                "Passer l'intro automatiquement",
                Some("Sinon le bouton « Passer l'intro » reste affiché."),
                self.pref_toggle("t-skip", p.auto_skip_intro, cx, |p, v| p.auto_skip_intro = v),
                false,
            ))
            .child(row(
                "Enchaîner sur l'épisode suivant",
                Some("À la fin du générique."),
                self.pref_toggle("t-next", p.autoplay_next, cx, |p, v| p.autoplay_next = v),
                false,
            ))
            .child(row(
                "Masquer les contrôles après",
                Some("Délai d'inactivité de la souris pendant la lecture."),
                self.pref_segments("hide", &HIDE_DELAYS, p.hide_after_ms, cx, |this, v, cx| {
                    prefs::update(|p| p.hide_after_ms = v);
                    this.prefs_changed(cx);
                }),
                false,
            ));

        // ------------------------------------------------------------ interface
        let interface = card()
            .child(row(
                "Ouvrir Lantern sur",
                None,
                self.pref_segments("start", &StartPage::ALL, p.start_page, cx, |this, v, cx| {
                    prefs::update(|p| p.start_page = v);
                    this.prefs_changed(cx);
                }),
                true,
            ))
            .child(row(
                "Lancer la lecture en plein écran",
                None,
                self.pref_toggle("t-fs", p.start_fullscreen, cx, |p, v| p.start_fullscreen = v),
                false,
            ))
            .child(row(
                "Afficher les statistiques au lancement",
                Some("Le panneau reste fermable pendant la lecture."),
                self.pref_toggle("t-stats", p.stats_at_launch, cx, |p, v| p.stats_at_launch = v),
                false,
            ));

        // ------------------------------------------------------------ serveur
        let connected = self.client.is_some();
        let online = connected && self.home.error.is_none();
        let kv = |k: &str, v: AnyElement| {
            div()
                .flex()
                .gap_4()
                .text_size(px(13.))
                .child(div().w(px(110.)).flex_none().text_color(discreet()).child(k.to_string()))
                .child(div().flex_1().min_w_0().truncate().child(v))
        };
        let status = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(div().size(px(8.)).rounded(px(4.)).bg(c(if online { OK } else { ERR })))
            .child(if connected {
                format!("{} · {}", self.session.server_name, if online { "connecté" } else { "hors ligne" })
            } else {
                "aucun".into()
            })
            .into_any_element();
        let server = card().child(
            div()
                .px(px(22.))
                .py(px(18.))
                .flex()
                .items_center()
                .gap_6()
                .child(div().flex_1().min_w_0().flex().flex_col().gap_2().child(kv("Serveur", status)).when(
                    connected,
                    |d| {
                        d.child(kv("Adresse", self.session.server.clone().into_any_element()))
                            .child(kv("Utilisateur", self.session.user_name.clone().into_any_element()))
                    },
                ))
                .child(
                    button(
                        "prefs-change-server",
                        Btn::Secondary,
                        None,
                        if connected { "Changer de serveur" } else { "Se connecter" },
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.change_server(window, cx))),
                )
                .when(connected, |d| {
                    d.child(
                        button("prefs-logout", Btn::Ghost, None, "Se déconnecter")
                            .on_click(cx.listener(|this, _, window, cx| this.change_server(window, cx))),
                    )
                }),
        );

        div()
            .id("prefs")
            .size_full()
            .overflow_y_scroll()
            .px(px(PAD_X))
            .pt(px(PAD_TOP))
            .pb(px(PAD_BOTTOM))
            .child(
                div()
                    .max_w(px(912.))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap_4()
                            .child(
                                div().flex_1().child(page_title("Préférences")).child(div().mt_1().text_color(secondary()).child(
                                    "Ces choix s'appliquent à chaque nouvelle lecture. Le menu Réglages du lecteur ne modifie que la vidéo en cours.",
                                )),
                            )
                            .child(
                                button("prefs-reset", Btn::Ghost, Some(Icon::Retry), "Rétablir les valeurs par défaut")
                                    .on_click(cx.listener(|this, _, _, cx| this.reset_prefs(cx))),
                            ),
                    )
                    .child(div().mt_8().mb_3().child(section_title("Apparence")))
                    .child(appearance)
                    .child(div().mt_8().mb_3().child(section_title("Lecture — valeurs par défaut")))
                    .child(playback)
                    .child(div().mt_8().mb_3().child(section_title("Interface")))
                    .child(interface)
                    .child(div().mt_8().mb_3().child(section_title("Serveur")))
                    .child(server),
            )
            .into_any_element()
    }
}
