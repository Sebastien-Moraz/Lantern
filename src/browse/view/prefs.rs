//! Preferences: appearance (accent colour), playback defaults,
//! interface, keyboard shortcuts, server. Choices are saved immediately.

use gpui::{AnyElement, Context, Div, FontWeight, MouseButton, SharedString, Stateful, div, prelude::*, px};

use super::{PAD_BOTTOM, PAD_TOP, PAD_X, discreet, page_title, secondary, section_title};
use crate::browse::{Browser, UpdateStatus};
use crate::i18n::{Text, UiLang, tr};
use crate::icons::Icon;
use crate::jellyfin::Quality;
use crate::keys::{self, Category, Shortcut};
use crate::prefs::{self, ACCENTS, AudioLang, HIDE_DELAYS, StartPage, SubMode};
use crate::shaders;
use crate::ui::theme::{ERR, LINE, OK, S1, T2, WARN, accent, c};
use crate::ui::widgets::{
    Btn, button, chip, count_badge, icon, icon_button, key_badge, overline, progress, segment, segmented, toggle,
};
use crate::update::{self, Check};

/// Default qualities offered (`None`: original).
const QUALITY_CHOICES: [(Option<Quality>, Text); 4] = [
    (None, Text::new("Originale", "Original")),
    (Some(Quality { width: 1920, height: 1080, bitrate: 10_000_000 }), Text::same("1080p")),
    (Some(Quality { width: 1280, height: 720, bitrate: 4_000_000 }), Text::same("720p")),
    (Some(Quality { width: 854, height: 480, bitrate: 2_000_000 }), Text::same("480p")),
];

/// Shader presets offered for anime: (label, preset name in `shaders::PRESETS`).
const ANIME_SHADERS: [(Text, Option<&str>); 6] = [
    (Text::new("Aucun", "None"), None),
    (Text::same("Anime4K A"), Some("Anime4K A (HQ)")),
    (Text::same("A+A"), Some(shaders::ANIME_DEFAULT)),
    (Text::same("B"), Some("Anime4K B (HQ)")),
    (Text::same("C"), Some("Anime4K C (HQ)")),
    (Text::same("FSRCNNX"), Some("FSRCNNX x2")),
];

/// For live-action films and series (Anime4K would smear their textures).
const FILM_SHADERS: [(Text, Option<&str>); 3] = [
    (Text::new("Aucun", "None"), None),
    (Text::same("FSRCNNX + Krig"), Some(shaders::FILMS)),
    (Text::new("FSRCNNX seul", "FSRCNNX only"), Some("FSRCNNX x2")),
];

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

/// Setting whose control takes the whole width, under the title.
fn wide_row(title: &str, sub: &str, control: impl IntoElement) -> Div {
    div()
        .px(px(22.))
        .py(px(14.))
        .border_t_1()
        .border_color(c(LINE))
        .child(div().font_weight(FontWeight::SEMIBOLD).child(title.to_string()))
        .child(div().text_size(px(12.)).text_color(c(T2)).child(sub.to_string()))
        .child(div().mt(px(10.)).child(control))
}

impl Browser {
    /// Shader presets of a kind of video, the current one highlighted.
    fn shader_choices(
        &self,
        category: shaders::Category,
        choices: &'static [(Text, Option<&'static str>)],
        cx: &mut Context<Self>,
    ) -> Div {
        let current = &self.pref_shaders[(category == shaders::Category::Other) as usize];
        segmented().children(choices.iter().enumerate().map(move |(i, (label, name))| {
            let name = *name;
            let on = shader_paths(name) == *current;
            segment(SharedString::from(format!("sh-{category:?}-{i}")), label.get(), on)
                .on_click(cx.listener(move |this, _, _, cx| this.set_default_shaders(category, shader_paths(name), cx)))
        }))
    }

    /// Segmented control for a preference.
    fn pref_segments<T: PartialEq + Copy + 'static>(
        &self,
        key: &str,
        choices: impl IntoIterator<Item = T>,
        label: impl Fn(T) -> SharedString,
        current: T,
        cx: &mut Context<Self>,
        apply: fn(&mut Browser, T, &mut Context<Browser>),
    ) -> Div {
        segmented().children(choices.into_iter().enumerate().map(|(i, v)| {
            segment(SharedString::from(format!("{key}-{i}")), label(v), v == current)
                .on_click(cx.listener(move |this, _, _, cx| apply(this, v, cx)))
        }))
    }

    /// Languages, too many for one line: chips, on as many lines as needed.
    fn lang_chips(
        &self,
        key: &str,
        choices: impl IntoIterator<Item = AudioLang>,
        current: AudioLang,
        cx: &mut Context<Self>,
        apply: fn(&mut prefs::Prefs, AudioLang),
    ) -> Div {
        div().flex().flex_wrap().gap_2().children(choices.into_iter().map(|l| {
            chip(SharedString::from(format!("{key}-{l:?}")), None, l.label(), l == current).on_click(cx.listener(
                move |this, _, _, cx| {
                    prefs::update(|p| apply(p, l));
                    this.prefs_changed(cx);
                },
            ))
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

    /// "À propos": the version, whether GitHub has a newer one, and its installation.
    fn about_card(&self, cx: &mut Context<Self>) -> Div {
        let status: Option<String> = match &self.update {
            UpdateStatus::Idle => None,
            UpdateStatus::Checking => {
                Some(tr("Recherche d'une nouvelle version…", "Looking for a new version…").into())
            }
            UpdateStatus::Done(result) => Some(result.message(update::VERSION)),
            UpdateStatus::Installing(progress) => Some(progress.message()),
            UpdateStatus::Failed(error, _) => Some(error.clone()),
            UpdateStatus::Installed(_, Some(error)) => Some(error.clone()),
            UpdateStatus::Installed(_, None) => Some(
                tr(
                    "Mise à jour installée : redémarre Lantern pour l'utiliser.",
                    "Update installed: restart Lantern to use it.",
                )
                .into(),
            ),
        };
        let controls = div().flex().flex_none().items_center().gap(px(10.));
        let controls = match &self.update {
            UpdateStatus::Installing(_) => controls,
            UpdateStatus::Installed(..) => controls.child(
                button("prefs-restart", Btn::Primary, None, tr("Redémarrer", "Restart"))
                    .on_click(cx.listener(|this, _, _, cx| this.restart_updated(cx))),
            ),
            UpdateStatus::Idle | UpdateStatus::Checking | UpdateStatus::Done(_) | UpdateStatus::Failed(..) => {
                let label = if matches!(self.update, UpdateStatus::Checking) {
                    tr("Vérification…", "Checking…")
                } else {
                    tr("Vérifier les mises à jour", "Check for updates")
                };
                let (url, installable) = match &self.update {
                    UpdateStatus::Done(Check::Available { url, package, .. })
                    | UpdateStatus::Failed(_, Check::Available { url, package, .. }) => {
                        (Some(url.clone()), package.is_some())
                    }
                    _ => (None, false),
                };
                controls
                    .child(
                        button("prefs-update", Btn::Secondary, Some(Icon::Retry), label)
                            .on_click(cx.listener(|this, _, _, cx| this.check_update(true, cx))),
                    )
                    .children(url.map(|url| {
                        // (the page of the release: only a fallback when Lantern can install it)
                        let (kind, label) = if installable {
                            (Btn::Secondary, tr("Voir sur GitHub", "View on GitHub"))
                        } else {
                            (Btn::Primary, tr("Télécharger", "Download"))
                        };
                        button("prefs-download", kind, None, label).on_click(move |_, _, cx| cx.open_url(&url))
                    }))
                    .when(installable, |d| {
                        d.child(
                            button(
                                "prefs-install",
                                Btn::Primary,
                                None,
                                tr("Installer la mise à jour", "Install update"),
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.install_update(cx))),
                        )
                    })
            }
        };
        let bar = match &self.update {
            UpdateStatus::Installing(p) => Some(p.fraction()),
            _ => None,
        };
        card()
            .child(row(
                concat!("Lantern ", env!("CARGO_PKG_VERSION")),
                Some(
                    status
                        .as_deref()
                        .unwrap_or(tr("Lecteur Jellyfin · lecture par libmpv", "Jellyfin player · playback by libmpv")),
                ),
                controls,
                true,
            ))
            .children(bar.map(|f| div().px(px(22.)).pb(px(16.)).child(progress(f, c(LINE)))))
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
                            .child(tr("Appuie sur une touche… (Échap pour annuler)", "Press a key… (Esc to cancel)")),
                    )
                } else if assigned.is_empty() {
                    d.child(div().text_size(px(13.)).text_color(discreet()).child(tr("Aucune touche", "No key")))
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
                tr("Couleur du lecteur", "Player color"),
                Some(tr(
                    "Barre d'avancement, bouton principal, sélection et focus clavier.",
                    "Progress bar, main button, selection and keyboard focus.",
                )),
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
                            .child(tr("Aperçu", "Preview")),
                    )
                    .child(button(
                        "preview-btn",
                        Btn::Primary,
                        Some(Icon::Play),
                        tr("Reprendre à 1:12:05", "Resume at 1:12:05"),
                    ))
                    .child(chip("preview-chip", None, tr("Non vus", "Unwatched"), true))
                    .child(count_badge(23))
                    .child(div().flex_1().min_w(px(80.)).child(progress(0.38, gpui::white().opacity(0.25))))
                    .child(overline(tr("En cours", "In progress"), a)),
            );

        // ------------------------------------------------------------ playback
        let playback = card()
            .child(row(
                tr("Qualité", "Quality"),
                Some(tr("En dessous d'Originale, le serveur transcode la vidéo.", "Below Original, the server transcodes the video.")),
                self.pref_segments(
                    "q",
                    QUALITY_CHOICES.map(|(q, _)| q),
                    |q| QUALITY_CHOICES.iter().find(|(v, _)| *v == q).map_or("", |(_, label)| label.get()).into(),
                    self.pref_quality,
                    cx,
                    |this, q, cx| this.set_default_quality(q, cx),
                ),
                true,
            ))
            .child(wide_row(
                tr("Langue audio", "Audio language"),
                tr(
                    "Reconnue aussi au titre de la piste (« VFF », « Japonais »). Originale : la piste par défaut du fichier. Jamais l'audiodescription.",
                    "Also recognized from the track title (“VFF”, “Japanese”). Original: the default track of the file. Never the audio description.",
                ),
                self.lang_chips("al", AudioLang::ALL, p.audio_lang, cx, |p, l| p.audio_lang = l),
            ))
            .child(row(
                tr("Sous-titres", "Subtitles"),
                Some(tr(
                    "Automatiques : seulement les passages traduits si l'audio est dans la langue des sous-titres, complets sinon. Un choix fait pendant un épisode vaut pour les suivants.",
                    "Automatic: only the translated passages if the audio is in the subtitle language, full otherwise. A choice made during an episode applies to the following ones.",
                )),
                self.pref_segments("sm", SubMode::ALL, |m| m.label().into(), p.subtitles.mode, cx, |this, v, cx| {
                    prefs::update(|p| p.subtitles.mode = v);
                    this.prefs_changed(cx);
                }),
                false,
            ))
            .when(p.subtitles.mode.uses_lang(), |d| {
                d.child(wide_row(
                    tr("Langue des sous-titres", "Subtitle language"),
                    tr(
                        "À défaut, les sous-titres anglais ou français du fichier.",
                        "Failing that, the file's English or French subtitles.",
                    ),
                    self.lang_chips("sl", AudioLang::spoken(), p.subtitles.lang, cx, |p, l| p.subtitles.lang = l),
                ))
            })
            .child(row(
                tr("Vitesse", "Speed"),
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
                tr("Agrandissement des animés", "Anime upscaling"),
                Some(tr("Bibliothèques dont le nom contient « anim ». Anime4K est fait pour le dessin animé.", "Libraries whose name contains “anim”. Anime4K is made for animation.")),
                self.shader_choices(shaders::Category::Anime, &ANIME_SHADERS, cx),
                false,
            ))
            .child(row(
                tr("Agrandissement des films et séries", "Movie and series upscaling"),
                Some(tr("FSRCNNX affine les contours, KrigBilateral les couleurs. Actif quand l'image est agrandie de plus de 1,3×.", "FSRCNNX sharpens edges, KrigBilateral colors. Active when the picture is enlarged by more than 1.3×.")),
                self.shader_choices(shaders::Category::Other, &FILM_SHADERS, cx),
                false,
            ))
            .child(row(
                tr("Reprendre là où je me suis arrêté", "Resume where I left off"),
                Some(tr("Sinon la lecture repart toujours du début.", "Otherwise playback always starts from the beginning.")),
                self.pref_toggle("t-resume", p.resume, cx, |p, v| p.resume = v),
                false,
            ))
            .child(row(
                tr("Passer l'intro automatiquement", "Skip intros automatically"),
                Some(tr("Sinon le bouton « Passer l'intro » reste affiché.", "Otherwise the “Skip intro” button is shown.")),
                self.pref_toggle("t-skip", p.auto_skip_intro, cx, |p, v| p.auto_skip_intro = v),
                false,
            ))
            .child(row(
                tr("Enchaîner sur l'épisode suivant", "Continue with the next episode"),
                Some(tr("À la fin du générique.", "At the end of the credits.")),
                self.pref_toggle("t-next", p.autoplay_next, cx, |p, v| p.autoplay_next = v),
                false,
            ))
            .child(row(
                tr("Masquer les contrôles après", "Hide controls after"),
                Some(tr("Délai d'inactivité de la souris pendant la lecture.", "Mouse inactivity delay during playback.")),
                self.pref_segments("hide", HIDE_DELAYS, |ms| prefs::fmt_delay(ms).into(), p.hide_after_ms, cx, |this, v, cx| {
                    prefs::update(|p| p.hide_after_ms = v);
                    this.prefs_changed(cx);
                }),
                false,
            ));

        // ------------------------------------------------------------ sound
        let sound = card()
            .child(row(
                tr("Sortie", "Output"),
                Some(tr(
                    "Au casque, les pistes 5.1 et 7.1 sont placées autour de toi au lieu d'être réduites en stéréo.",
                    "With headphones, 5.1 and 7.1 tracks are placed around you instead of being mixed down to stereo.",
                )),
                self.pref_segments(
                    "snd-out",
                    crate::audio::Output::ALL,
                    |o| o.label().into(),
                    p.sound.output,
                    cx,
                    |this, v, cx| {
                        prefs::update(|p| p.sound.output = v);
                        this.prefs_changed(cx);
                    },
                ),
                true,
            ))
            .child(row(
                tr("Renfort des dialogues", "Dialogue boost"),
                Some(tr(
                    "Les voix des pistes 5.1 et 7.1 ressortent davantage.",
                    "Voices in 5.1 and 7.1 tracks stand out more.",
                )),
                self.pref_toggle("t-dialogue", p.sound.dialogue, cx, |p, v| p.sound.dialogue = v),
                false,
            ))
            .child(row(
                tr("Mode nuit", "Night mode"),
                Some(tr(
                    "Moins d'écart entre les passages faibles et les passages forts.",
                    "Less difference between quiet and loud passages.",
                )),
                self.pref_toggle("t-night", p.sound.night, cx, |p, v| p.sound.night = v),
                false,
            ))
            .child(row(
                tr("Normalisation du volume", "Volume normalization"),
                Some(tr("Même niveau d'une vidéo à l'autre.", "Same level from one video to the next.")),
                self.pref_toggle("t-norm", p.sound.normalize, cx, |p, v| p.sound.normalize = v),
                false,
            ));

        // ------------------------------------------------------------ interface
        let interface = card()
            .child(row(
                tr("Langue de l'interface", "Interface language"),
                None,
                self.pref_segments(
                    "ui-lang",
                    UiLang::ALL,
                    |l| l.label().into(),
                    p.ui_lang,
                    cx,
                    |this, l, cx| this.set_ui_lang(l, cx),
                ),
                true,
            ))
            .child(row(
                tr("Ouvrir Lantern sur", "Open Lantern on"),
                None,
                self.pref_segments(
                    "start",
                    StartPage::ALL,
                    |s| s.label().into(),
                    p.start_page,
                    cx,
                    |this, v, cx| {
                        prefs::update(|p| p.start_page = v);
                        this.prefs_changed(cx);
                    },
                ),
                false,
            ))
            .child(row(
                tr("Lancer la lecture en plein écran", "Start playback in fullscreen"),
                None,
                self.pref_toggle("t-fs", p.start_fullscreen, cx, |p, v| p.start_fullscreen = v),
                false,
            ))
            .child(row(
                tr("Afficher les statistiques au lancement", "Show statistics at launch"),
                Some(tr(
                    "Le panneau reste fermable pendant la lecture.",
                    "The panel can still be closed during playback.",
                )),
                self.pref_toggle("t-stats", p.stats_at_launch, cx, |p, v| p.stats_at_launch = v),
                false,
            ))
            .child(row(
                tr("Afficher les chapitres", "Show chapters"),
                Some(tr(
                    "Repères sur la barre de progression et menu des chapitres pendant la lecture.",
                    "Markers on the progress bar and chapters menu during playback.",
                )),
                self.pref_toggle("t-chapters", p.show_chapters, cx, |p, v| p.show_chapters = v),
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
            .child(div().flex_1().min_w_0().child(section_title(tr("Raccourcis clavier", "Keyboard shortcuts"))).child(
                div().text_size(px(12.)).text_color(c(T2)).child(tr(
                    "Clique sur un raccourci, puis appuie sur sa nouvelle touche.",
                    "Click a shortcut, then press its new key.",
                )),
            ))
            .when(customized, |d| {
                d.child(
                    button(
                        "keys-reset",
                        Btn::Ghost,
                        Some(Icon::Retry),
                        tr("Rétablir les raccourcis", "Restore shortcuts"),
                    )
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
                format!(
                    "{} · {}",
                    self.session.server_name,
                    if online { tr("connecté", "connected") } else { tr("hors ligne", "offline") }
                )
            } else {
                tr("aucun", "none").into()
            })
            .into_any_element();
        let server = card().child(
            div()
                .px(px(22.))
                .py(px(18.))
                .flex()
                .items_center()
                .gap_6()
                .child(
                    div().flex_1().min_w_0().flex().flex_col().gap_2().child(kv(tr("Serveur", "Server"), status)).when(
                        connected,
                        |d| {
                            d.child(kv(tr("Adresse", "Address"), self.session.server.clone().into_any_element()))
                                .child(kv(tr("Utilisateur", "User"), self.session.user_name.clone().into_any_element()))
                        },
                    ),
                )
                .child(if connected {
                    button("prefs-add-account", Btn::Secondary, None, tr("Ajouter un compte", "Add an account"))
                        .on_click(cx.listener(|this, _, window, cx| this.add_account(window, cx)))
                } else {
                    button("prefs-login", Btn::Secondary, None, tr("Se connecter", "Sign in"))
                        .on_click(cx.listener(|this, _, window, cx| this.change_server(window, cx)))
                })
                .when(connected, |d| {
                    d.child(
                        button("prefs-logout", Btn::Ghost, None, tr("Se déconnecter", "Sign out"))
                            .on_click(cx.listener(|this, _, window, cx| this.change_server(window, cx))),
                    )
                }),
        );
        // the other accounts of this computer
        let server = server.children(self.other_accounts().enumerate().map(|(i, account)| {
            let (target, forgotten) = (account.clone(), account.clone());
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
                    button(("prefs-account", i), Btn::Secondary, None, tr("Utiliser ce compte", "Use this account"))
                        .on_click(cx.listener(move |this, _, _, cx| this.switch_account(target.clone(), cx))),
                )
                .child(
                    button(("prefs-forget", i), Btn::Ghost, None, tr("Oublier", "Remove"))
                        .on_click(cx.listener(move |this, _, _, cx| this.forget_account(&forgotten, cx))),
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
                                div().flex_1().min_w_0().child(page_title(tr("Préférences", "Preferences"))).child(div().mt_1().text_color(secondary()).child(
                                    tr("Ces choix s'appliquent à chaque nouvelle lecture. Le menu Réglages du lecteur ne modifie que la vidéo en cours.", "These choices apply to each new playback. The player's settings menu only changes the current video."),
                                )),
                            )
                            .child(
                                button("prefs-reset", Btn::Ghost, Some(Icon::Retry), tr("Rétablir les valeurs par défaut", "Restore defaults"))
                                    .on_click(cx.listener(|this, _, _, cx| this.reset_prefs(cx))),
                            ),
                    )
                    .child(div().mt_8().mb_3().child(section_title(tr("Apparence", "Appearance"))))
                    .child(appearance)
                    .child(div().mt_8().mb_3().child(section_title(tr("Lecture — valeurs par défaut", "Playback — defaults"))))
                    .child(playback)
                    .child(div().mt_8().mb_3().child(section_title(tr("Son", "Sound"))))
                    .child(sound)
                    .child(div().mt_8().mb_3().child(section_title("Interface")))
                    .child(interface)
                    .child(shortcuts_title)
                    .child(shortcuts)
                    .child(div().mt_8().mb_3().child(section_title(tr("Serveur et comptes", "Server and accounts"))))
                    .child(server)
                    .child(div().mt_8().mb_3().child(section_title(tr("À propos", "About"))))
                    .child(about),
            );
        self.scrolling(page, cx)
    }
}
