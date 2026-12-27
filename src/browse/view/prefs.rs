//! Preferences: appearance (accent colour), playback defaults,
//! interface, keyboard shortcuts, server. Choices are saved immediately.

use gpui::{AnyElement, Context, Div, FontWeight, MouseButton, SharedString, Stateful, div, prelude::*, px};

use super::{PAD_BOTTOM, PAD_TOP, PAD_X, discreet, page_title, secondary, section_title};
use crate::browse::{Browser, UpdateStatus};
use crate::icons::Icon;
use crate::jellyfin::Quality;
use crate::keys::{self, Category, Shortcut};
use crate::prefs::{self, ACCENTS, AudioLang, HIDE_DELAYS, StartPage, SubPref};
use crate::shaders;
use crate::ui::theme::{ERR, LINE, OK, S1, T2, WARN, accent, c};
use crate::ui::widgets::{
    Btn, button, chip, count_badge, icon, icon_button, key_badge, overline, progress, segment, segmented, toggle,
};
use crate::update::{self, Check};

/// Default qualities offered (`None`: original).
const QUALITY_CHOICES: [(Option<Quality>, &str); 4] = [
    (None, "Originale"),
    (Some(Quality { width: 1920, height: 1080, bitrate: 10_000_000 }), "1080p"),
    (Some(Quality { width: 1280, height: 720, bitrate: 4_000_000 }), "720p"),
    (Some(Quality { width: 854, height: 480, bitrate: 2_000_000 }), "480p"),
];

/// Shader presets offered for anime: (label, preset name in `shaders::PRESETS`).
const ANIME_SHADERS: [(&str, Option<&str>); 6] = [
    ("Aucun", None),
    ("Anime4K A", Some("Anime4K A (HQ)")),
    ("A+A", Some(shaders::ANIME_DEFAULT)),
    ("B", Some("Anime4K B (HQ)")),
    ("C", Some("Anime4K C (HQ)")),
    ("FSRCNNX", Some("FSRCNNX x2")),
];

/// For live-action films and series (Anime4K would smear their textures).
const FILM_SHADERS: [(&str, Option<&str>); 3] =
    [("Aucun", None), ("FSRCNNX + Krig", Some(shaders::FILMS)), ("FSRCNNX seul", Some("FSRCNNX x2"))];

fn shader_paths(name: Option<&str>) -> Vec<String> {
    name.and_then(|n| shaders::PRESETS.iter().find(|p| p.name == n)).map(|p| p.paths()).unwrap_or_default()
}

/// Section card (surface 1, border, radius 12).
fn card() -> Div {
    div().rounded(px(12.)).bg(c(S1)).border_1().border_color(c(LINE)).flex().flex_col()
}

/// Setting row: title, optional explanation, control on the right.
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
    /// Shader presets of a kind of video, the current one highlighted.
    fn shader_choices(
        &self,
        category: shaders::Category,
        choices: &'static [(&'static str, Option<&'static str>)],
        cx: &mut Context<Self>,
    ) -> Div {
        let current = &self.pref_shaders[(category == shaders::Category::Other) as usize];
        segmented().children(choices.iter().map(move |(label, name)| {
            let name = *name;
            let on = shader_paths(name) == *current;
            segment(SharedString::from(format!("sh-{category:?}-{label}")), label.to_string(), on)
                .on_click(cx.listener(move |this, _, _, cx| this.set_default_shaders(category, shader_paths(name), cx)))
        }))
    }

    /// Segmented control for a preference.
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

    /// "À propos": the version, and whether GitHub has a newer one.
    fn about_card(&self, cx: &mut Context<Self>) -> Div {
        let checking = matches!(self.update, UpdateStatus::Checking);
        let (status, download) = match &self.update {
            UpdateStatus::Idle => (None, None),
            UpdateStatus::Checking => (Some("Recherche d'une nouvelle version…".into()), None),
            UpdateStatus::Done(result) => {
                let url = match result {
                    Check::Available { url, .. } => Some(url.clone()),
                    _ => None,
                };
                (Some(result.message(update::VERSION)), url)
            }
        };
        let label = if checking { "Vérification…" } else { "Vérifier les mises à jour" };
        let controls = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                button("prefs-update", Btn::Secondary, Some(Icon::Retry), label)
                    .on_click(cx.listener(|this, _, _, cx| this.check_update(true, cx))),
            )
            .children(download.map(|url| {
                button("prefs-download", Btn::Primary, None, "Télécharger").on_click(move |_, _, cx| cx.open_url(&url))
            }));
        card().child(row(
            concat!("Lantern ", env!("CARGO_PKG_VERSION")),
            Some(status.as_deref().unwrap_or("Lecteur Jellyfin · lecture par libmpv")),
            controls,
            true,
        ))
    }

    /// Keyboard shortcuts by category: a click on one waits for its new key.
    fn shortcuts_card(&self, table: &keys::Table, cx: &mut Context<Self>) -> Div {
        let mut list = card();
        for (i, category) in Category::ALL.into_iter().enumerate() {
            list = list.child(
                div()
                    .px(px(22.))
                    .pt(px(16.))
                    .pb(px(6.))
                    .when(i > 0, |d| d.border_t_1().border_color(c(LINE)))
                    .child(overline(category.label(), c(T2))),
            );
            for s in Shortcut::ALL.into_iter().filter(|s| s.category() == category) {
                list = list.child(self.shortcut_row(s, table, cx));
            }
        }
        list.pb(px(8.))
    }

    fn shortcut_row(&self, s: Shortcut, table: &keys::Table, cx: &mut Context<Self>) -> Stateful<Div> {
        let capturing = self.capturing.as_ref().is_some_and(|(c, _)| *c == s);
        let note = self.shortcut_note.as_ref().filter(|(n, _)| *n == s).map(|(_, text)| text.clone());
        let assigned = &table[&s];
        div()
            .id(SharedString::from(format!("key-{}", s.key())))
            .min_h(px(44.))
            .px(px(22.))
            .py(px(6.))
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .hover(|d| d.bg(gpui::white().opacity(0.04)))
            // `TextInput`: the shortcuts are off, the key reaches `on_capture_key`
            .when(capturing, |d| {
                d.key_context("TextInput")
                    .track_focus(&self.capture_focus)
                    .on_key_down(cx.listener(Self::on_capture_key))
            })
            .on_click(cx.listener(move |this, _, window, cx| this.capture_shortcut(s, window, cx)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(s.label()))
                    .children(note.map(|n| div().text_size(px(12.)).text_color(c(WARN)).child(n))),
            )
            .map(|d| {
                if capturing {
                    d.child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(accent())
                            .child("Appuie sur une touche… (Échap pour annuler)"),
                    )
                } else if assigned.is_empty() {
                    d.child(div().text_size(px(13.)).text_color(discreet()).child("Aucune touche"))
                } else {
                    d.children(assigned.iter().map(|k| key_badge(keys::format(k))))
                }
            })
            // (same width with or without the button: the keys stay aligned)
            .child(div().size(px(36.)).flex_none().when(keys::is_customized(table, s), |d| {
                d.child(
                    icon_button(SharedString::from(format!("key-reset-{}", s.key())), Icon::Retry, false)
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.reset_shortcuts(Some(s), window, cx)
                        })),
                )
            }))
    }

    pub(super) fn prefs_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = prefs::get();
        let a = accent();

        // ------------------------------------------------------------ appearance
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

        // ------------------------------------------------------------ playback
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
                Some("Reconnue aussi au titre de la piste (« VFF », « Japonais »). Jamais l'audiodescription."),
                self.pref_segments("al", &AudioLang::ALL, p.audio_lang, cx, |this, v, cx| {
                    prefs::update(|p| p.audio_lang = v);
                    this.prefs_changed(cx);
                }),
                false,
            ))
            .child(row(
                "Sous-titres",
                Some("Français : seulement les passages traduits si l'audio est en français, complets sinon. Un choix fait pendant un épisode vaut pour les suivants."),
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
                "Agrandissement des animés",
                Some("Bibliothèques dont le nom contient « anim ». Anime4K est fait pour le dessin animé."),
                self.shader_choices(shaders::Category::Anime, &ANIME_SHADERS, cx),
                false,
            ))
            .child(row(
                "Agrandissement des films et séries",
                Some("FSRCNNX affine les contours, KrigBilateral les couleurs. Actif quand l'image est agrandie de plus de 1,3×."),
                self.shader_choices(shaders::Category::Other, &FILM_SHADERS, cx),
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

        // ------------------------------------------------------------ sound
        let sound = card()
            .child(row(
                "Sortie",
                Some("Au casque, les pistes 5.1 et 7.1 sont placées autour de toi au lieu d'être réduites en stéréo."),
                self.pref_segments("snd-out", &crate::audio::Output::ALL, p.sound.output, cx, |this, v, cx| {
                    prefs::update(|p| p.sound.output = v);
                    this.prefs_changed(cx);
                }),
                true,
            ))
            .child(row(
                "Renfort des dialogues",
                Some("Les voix des pistes 5.1 et 7.1 ressortent davantage."),
                self.pref_toggle("t-dialogue", p.sound.dialogue, cx, |p, v| p.sound.dialogue = v),
                false,
            ))
            .child(row(
                "Mode nuit",
                Some("Moins d'écart entre les passages faibles et les passages forts."),
                self.pref_toggle("t-night", p.sound.night, cx, |p, v| p.sound.night = v),
                false,
            ))
            .child(row(
                "Normalisation du volume",
                Some("Même niveau d'une vidéo à l'autre."),
                self.pref_toggle("t-norm", p.sound.normalize, cx, |p, v| p.sound.normalize = v),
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

        // ------------------------------------------------------------ keyboard shortcuts
        let table = keys::table(&p.shortcuts);
        let customized = Shortcut::ALL.into_iter().any(|s| keys::is_customized(&table, s));
        let shortcuts = self.shortcuts_card(&table, cx);
        let shortcuts_title = div()
            .mt_8()
            .mb_3()
            .min_h(px(40.))
            .flex()
            .items_center()
            .gap_4()
            .child(
                div().flex_1().min_w_0().child(section_title("Raccourcis clavier")).child(
                    div()
                        .text_size(px(12.))
                        .text_color(c(T2))
                        .child("Clique sur un raccourci, puis appuie sur sa nouvelle touche."),
                ),
            )
            .when(customized, |d| {
                d.child(
                    button("keys-reset", Btn::Ghost, Some(Icon::Retry), "Rétablir les raccourcis")
                        .on_click(cx.listener(|this, _, window, cx| this.reset_shortcuts(None, window, cx))),
                )
            });

        // ------------------------------------------------------------ server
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
                .child(if connected {
                    button("prefs-add-account", Btn::Secondary, None, "Ajouter un compte")
                        .on_click(cx.listener(|this, _, window, cx| this.add_account(window, cx)))
                } else {
                    button("prefs-login", Btn::Secondary, None, "Se connecter")
                        .on_click(cx.listener(|this, _, window, cx| this.change_server(window, cx)))
                })
                .when(connected, |d| {
                    d.child(
                        button("prefs-logout", Btn::Ghost, None, "Se déconnecter")
                            .on_click(cx.listener(|this, _, window, cx| this.change_server(window, cx))),
                    )
                }),
        );
        // the other accounts of this computer
        let server = server.children(self.other_accounts().enumerate().map(|(i, account)| {
            let target = account.clone();
            div()
                .px(px(22.))
                .py(px(14.))
                .border_t_1()
                .border_color(c(LINE))
                .flex()
                .items_center()
                .gap_3()
                .child(self.account_label(account))
                .child(
                    button(("prefs-account", i), Btn::Secondary, None, "Utiliser ce compte")
                        .on_click(cx.listener(move |this, _, _, cx| this.switch_account(target.clone(), cx))),
                )
        }));

        let about = self.about_card(cx);

        let page = div()
            .id("prefs")
            .size_full()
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
                    .child(div().mt_8().mb_3().child(section_title("Son")))
                    .child(sound)
                    .child(div().mt_8().mb_3().child(section_title("Interface")))
                    .child(interface)
                    .child(shortcuts_title)
                    .child(shortcuts)
                    .child(div().mt_8().mb_3().child(section_title("Serveur et comptes")))
                    .child(server)
                    .child(div().mt_8().mb_3().child(section_title("À propos")))
                    .child(about),
            );
        self.scrolling(page, cx)
    }
}
