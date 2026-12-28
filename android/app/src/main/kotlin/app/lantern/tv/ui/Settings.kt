// "Réglages" page, as the desktop's "Préférences": what applies to each new playback
// (quality, languages, resume, intros, next episode, controls), the sound, the account.
// A row has its title and explanation on the left, its choices on the right.
package app.lantern.tv.ui

import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.animation.core.tween
import androidx.compose.animation.core.animateFloatAsState
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.widget.Toast
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.lantern.tv.AccountsScreen
import app.lantern.tv.App
import app.lantern.tv.BuildConfig
import app.lantern.tv.InstallState
import app.lantern.tv.SettingsScreen
import app.lantern.tv.StartPage
import app.lantern.tv.SubPref
import app.lantern.tv.UiLang
import app.lantern.tv.UpdateCheck
import app.lantern.tv.UpdateInstaller
import app.lantern.tv.jellyfin.Lang
import app.lantern.tv.jellyfin.QUALITIES
import app.lantern.tv.langLabel
import app.lantern.tv.player.PASSTHROUGH_IN_MPV
import app.lantern.tv.player.Sound
import app.lantern.tv.player.passthroughFormats
import app.lantern.tv.tr
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

@Composable
fun Settings(screen: SettingsScreen) {
    val prefs = App.prefs
    val sound = App.sound
    val context = LocalContext.current
    val formats = remember { passthroughFormats(context) }

    Box(Modifier.fillMaxSize()) {
        MinimalScroll(top = 110.dp) {
            LazyColumn(
                state = screen.page,
                modifier = Modifier.fillMaxSize().padding(start = RAIL_W),
                contentPadding = PaddingValues(start = PAGE_X, end = EDGE + 40.dp, bottom = 60.dp),
            ) {
                item("title") {
                    Column {
                        PageTitle(null, tr("Réglages", "Settings"), null)
                        Txt(
                            tr("Ces choix s'appliquent à chaque nouvelle lecture. Les menus du lecteur ne changent que la vidéo en cours.", "These choices apply to each new playback. The player's menus only change the current video."),
                            Modifier.padding(bottom = 8.dp),
                            size = 14.sp,
                            color = T2,
                        )
                    }
                }

                item("look") { Section(tr("Apparence", "Appearance")) }
                item("accent") {
                    ChoiceRow(tr("Couleur de l'interface", "Interface colour"), tr("Barre d'avancement, bouton principal, sélection et badges.", "Progress bar, main button, selection and badges.")) {
                        Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                            ACCENTS.forEachIndexed { i, rgb ->
                                Swatch(rgb, rgb == prefs.accent, Modifier.screenFocus(screen, "accent-$i", default = rgb == prefs.accent)) {
                                    App.choosePrefs(prefs.copy(accent = rgb))
                                }
                            }
                        }
                    }
                }
                item("preview") {
                    Row(
                        Modifier.fillMaxWidth().padding(bottom = 10.dp),
                        horizontalArrangement = Arrangement.spacedBy(16.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Txt(tr("Aperçu", "Preview"), Modifier.width(70.dp), size = 13.sp, color = T2, weight = FontWeight.SemiBold)
                        Box(Modifier.height(36.dp).background(ACCENT, RoundedCornerShape(8.dp)).padding(horizontal = 14.dp), Alignment.Center) {
                            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                IconView(Icon.Play, 15.dp, ON_ACCENT)
                                Txt(tr("Reprendre à 1:12:05", "Resume at 1:12:05"), size = 13.sp, color = ON_ACCENT, weight = FontWeight.Bold)
                            }
                        }
                        Box(Modifier.size(24.dp).background(ACCENT, RoundedCornerShape(50)), Alignment.Center) {
                            Txt("23", size = 11.sp, color = ON_ACCENT, weight = FontWeight.ExtraBold)
                        }
                        ProgressBar(0.38f, Modifier.width(200.dp))
                        Overline(tr("En cours", "In progress"))
                    }
                }

                item("playback") { Section(tr("Lecture — valeurs par défaut", "Playback — defaults")) }
                item("quality") {
                    ChoiceRow(
                        tr("Qualité", "Quality"),
                        tr("En dessous d'Originale, le serveur convertit la vidéo : utile si le réseau ne suit pas.", "Below Original, the server converts the video: useful if the network cannot keep up."),
                    ) {
                        Choices(screen, "quality", qualityChoices(), App.quality, { it?.label ?: tr("Originale", "Original") }) { App.chooseQuality(it) }
                    }
                }
                item("audio") {
                    ChoiceRow(
                        tr("Langue audio", "Audio language"),
                        tr(
                            "Reconnue aussi au titre de la piste (« VFF », « Japonais »). Jamais l'audiodescription. Originale : la piste par défaut du fichier.",
                            "Also recognized from the track title (“VFF”, “Japanese”). Never audio description. Original: the default track of the file.",
                        ),
                    ) {
                        Choices(screen, "audio", Lang.CHOICES, prefs.audio, { langLabel(it) }) { App.choosePrefs(prefs.copy(audio = it)) }
                    }
                }
                item("subs") {
                    ChoiceRow(
                        // (the longest explanation's height: the rows below stay put)
                        minLines = 3,
                        title = tr("Sous-titres", "Subtitles"),
                        description = when (prefs.subtitles) {
                            SubPref.Auto -> tr(
                                "Audio dans la langue des sous-titres : seulement les passages traduits. Autre langue : sous-titres complets.",
                                "Audio in the subtitle language: only the translated passages. Another language: full subtitles.",
                            )
                            SubPref.Full -> tr("Sous-titres complets, quelle que soit la langue de l'audio.", "Full subtitles, whatever the audio language.")
                            SubPref.ForcedOnly -> tr("Seulement les passages traduits, quelle que soit la langue de l'audio.", "Only the translated passages, whatever the audio language.")
                            SubPref.Off -> tr("Aucun sous-titre au départ ; le menu du lecteur en propose toujours.", "No subtitles at first; the player's menu still offers them.")
                        },
                    ) {
                        Choices(
                            screen, "subs",
                            SubPref.entries, prefs.subtitles,
                            {
                                when (it) {
                                    SubPref.Auto -> tr("Automatiques", "Automatic")
                                    SubPref.Full -> tr("Toujours complets", "Always full")
                                    SubPref.ForcedOnly -> tr("Forcés seulement", "Forced only")
                                    SubPref.Off -> tr("Désactivés", "Off")
                                }
                            },
                        ) { App.choosePrefs(prefs.copy(subtitles = it)) }
                    }
                }
                item("sublang") {
                    ChoiceRow(
                        tr("Langue des sous-titres", "Subtitle language"),
                        tr("Originale : celle de la piste audio par défaut du fichier.", "Original: that of the file's default audio track."),
                    ) {
                        Choices(screen, "sublang", Lang.CHOICES, prefs.subLang, { langLabel(it) }) { App.choosePrefs(prefs.copy(subLang = it)) }
                    }
                }
                item("speed") {
                    ChoiceRow(tr("Vitesse", "Speed"), null) {
                        Choices(screen, "speed", SPEEDS, prefs.speed, { fmtSpeed(it) }) { App.choosePrefs(prefs.copy(speed = it)) }
                    }
                }
                item("resume") {
                    SwitchRow(screen, "resume", tr("Reprendre là où je me suis arrêté", "Resume where I left off"), tr("Sinon la lecture repart toujours du début.", "Otherwise playback always starts from the beginning."), prefs.resume) {
                        App.choosePrefs(prefs.copy(resume = it))
                    }
                }
                item("skip") {
                    SwitchRow(screen, "skip", tr("Passer l'intro automatiquement", "Skip intros automatically"), tr("Intros et résumés. Sinon le bouton « Passer l'intro » s'affiche quelques secondes.", "Intros and recaps. Otherwise the “Skip intro” button shows for a few seconds."), prefs.autoSkip) {
                        App.choosePrefs(prefs.copy(autoSkip = it))
                    }
                }
                item("next") {
                    SwitchRow(screen, "next", tr("Enchaîner sur l'épisode suivant", "Go on to the next episode"), tr("Sinon la lecture s'arrête à la fin de l'épisode.", "Otherwise playback stops at the end of the episode."), prefs.autoNext) {
                        App.choosePrefs(prefs.copy(autoNext = it))
                    }
                }
                item("hide") {
                    ChoiceRow(tr("Masquer les contrôles après", "Hide the controls after"), tr("Pendant la lecture, sans appui sur la télécommande.", "During playback, without pressing the remote.")) {
                        Choices(screen, "hide", listOf(3, 5, 8, 12), prefs.hideAfter, { "$it s" }) { App.choosePrefs(prefs.copy(hideAfter = it)) }
                    }
                }

                item("sound") { Section(tr("Son", "Sound")) }
                item("output") {
                    val accepted = if (formats.isEmpty()) tr("La sortie HDMI n'annonce aucun format Dolby ou DTS.", "The HDMI output announces no Dolby or DTS format.")
                    else tr("La sortie HDMI accepte : ", "The HDMI output accepts: ") + formats.joinToString(", ") { it.uppercase() } + "."
                    if (PASSTHROUGH_IN_MPV) {
                        ChoiceRow(
                            tr("Sortie", "Output"),
                            accepted + tr(
                                " Le flux d'origine contourne le volume et le muet d'Android TV (à régler sur la TV ou l'ampli) et désactive les traitements ci-dessous.",
                                " The original stream bypasses Android TV volume and mute (use the TV or amplifier) and turns off the treatments below.",
                            ),
                        ) {
                            Choices(
                                screen, "output",
                                listOf(false, true), sound.passthrough && !sound.decoded,
                                { if (it) tr("Flux d'origine (HDMI)", "Original stream (HDMI)") else tr("Décodé par l'appareil", "Decoded by the device") },
                            ) { App.chooseSound(if (it) Sound(passthrough = true) else sound.copy(passthrough = false)) }
                        }
                    } else {
                        InfoRow(tr("Sortie", "Output"), tr("Décodé par l'appareil", "Decoded by the device"), accepted)
                    }
                }
                item("dialogue") {
                    SwitchRow(screen, "dialogue", tr("Renfort des dialogues", "Dialogue boost"), tr("Les voix des pistes 5.1 et 7.1 ressortent davantage.", "Voices of 5.1 and 7.1 tracks stand out more."), sound.dialogue) {
                        App.chooseSound(sound.copy(dialogue = it))
                    }
                }
                item("night") {
                    SwitchRow(screen, "night", tr("Mode nuit", "Night mode"), tr("Moins d'écart entre les passages faibles et les passages forts.", "Less difference between quiet and loud passages."), sound.night) {
                        App.chooseSound(sound.copy(night = it))
                    }
                }
                item("normalize") {
                    SwitchRow(
                        screen, "normalize", tr("Normalisation du volume", "Volume normalization"),
                        tr("Même niveau d'une vidéo à l'autre.", "Same level from one video to the next.") + if (PASSTHROUGH_IN_MPV) "" else tr(" Sans effet dans cette version de l'application.", " No effect in this version of the app."),
                        sound.normalize,
                    ) {
                        App.chooseSound(sound.copy(normalize = it))
                    }
                }

                item("interface") { Section("Interface") }
                item("uilang") {
                    ChoiceRow(tr("Langue de l'interface", "Interface language"), null) {
                        Choices(screen, "uilang", UiLang.entries, prefs.uiLang, { it.label }) { App.choosePrefs(prefs.copy(uiLang = it)) }
                    }
                }
                item("start") {
                    ChoiceRow(tr("Ouvrir Lantern sur", "Open Lantern on"), null) {
                        Choices(
                            screen, "start",
                            StartPage.entries, prefs.startPage,
                            { when (it) { StartPage.Home -> tr("Accueil", "Home"); StartPage.LastLibrary -> tr("Dernière bibliothèque", "Last library") } },
                        ) { App.choosePrefs(prefs.copy(startPage = it)) }
                    }
                }
                item("stats") {
                    SwitchRow(screen, "stats", tr("Afficher les statistiques au lancement", "Show statistics at start"), tr("Le panneau reste masquable pendant la lecture.", "The panel can still be hidden during playback."), prefs.statsAtLaunch) {
                        App.choosePrefs(prefs.copy(statsAtLaunch = it))
                    }
                }
                item("chapters") {
                    SwitchRow(
                        screen, "chapters",
                        tr("Afficher les chapitres", "Show chapters"),
                        tr("Repères sur la barre de progression et menu des chapitres pendant la lecture.", "Markers on the progress bar and chapters menu during playback."),
                        prefs.showChapters,
                    ) {
                        App.choosePrefs(prefs.copy(showChapters = it))
                    }
                }

                item("account") { Section(tr("Compte", "Account")) }
                item("server") {
                    val session = App.client.session
                    InfoRow(tr("Serveur", "Server"), session.server, null)
                }
                item("user") {
                    Row(Modifier.fillMaxWidth().padding(vertical = 14.dp), verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Txt(tr("Utilisateur", "User"), size = 16.sp, weight = FontWeight.SemiBold)
                            Txt(App.client.session.userName, size = 13.sp, color = T3)
                        }
                        PillButton(tr("Changer de compte", "Switch account"), { App.open(AccountsScreen()) }, Modifier.screenFocus(screen, "accounts"))
                        Spacer(Modifier.width(10.dp))
                        SignOutButton(screen)
                    }
                }

                item("about") { Section(tr("À propos", "About")) }
                item("update") { UpdateRow(screen) }
                item("version") {
                    Row(Modifier.fillMaxWidth().padding(vertical = 14.dp), verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Txt("Lantern ${BuildConfig.VERSION_NAME}", size = 16.sp, weight = FontWeight.SemiBold)
                            Txt(tr("Lecteur Jellyfin · lecture par libmpv", "Jellyfin player · playback by libmpv"), size = 13.sp, color = T3)
                        }
                        ResetButton(screen)
                    }
                }
            }
        }
        SideNav(NavPlace.Settings)
    }
}

/** Whether GitHub has a newer release, and its installation; failing that, its page opens in a browser. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun UpdateRow(screen: SettingsScreen) {
    val context = LocalContext.current
    val result = screen.update
    val install = UpdateInstaller.state
    val available = (result as? UpdateCheck.Available)?.takeUnless { screen.checkingUpdate }
    val status = when {
        screen.checkingUpdate -> tr("Recherche d'une nouvelle version…", "Looking for a new version…")
        result == null -> tr("Version installée : ${BuildConfig.VERSION_NAME}", "Installed version: ${BuildConfig.VERSION_NAME}")
        else -> install.message() ?: result.message(BuildConfig.VERSION_NAME)
    }
    val fraction = (install as? InstallState.Downloading)?.fraction
    Column {
        ChoiceRow(tr("Mises à jour", "Updates"), status) {
            FlowRow(
                Modifier.widthIn(max = 460.dp),
                horizontalArrangement = Arrangement.spacedBy(10.dp, Alignment.End),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                PillButton(
                    if (screen.checkingUpdate) tr("Vérification…", "Checking…") else tr("Vérifier les mises à jour", "Check for updates"),
                    { screen.searchUpdate() },
                    Modifier.screenFocus(screen, "update"),
                    icon = Icon.Retry,
                )
                if (available != null && available.installable) {
                    // (stays there while it works, doing nothing: the focus is not lost)
                    PillButton(
                        when {
                            fraction != null -> tr("Téléchargement ${(fraction * 100).toInt()} %", "Downloading ${(fraction * 100).toInt()}%")
                            install is InstallState.Downloading -> tr("Téléchargement…", "Downloading…")
                            install is InstallState.Verifying -> tr("Vérification…", "Verifying…")
                            else -> tr("Installer la mise à jour", "Install update")
                        },
                        { UpdateInstaller.start(context, available) },
                        Modifier.screenFocus(screen, "install"),
                        primary = !install.busy,
                    )
                }
                if (available != null && (!available.installable || install is InstallState.Failed)) {
                    PillButton(
                        tr("Voir sur GitHub", "See on GitHub"),
                        { openRelease(context, available.url) },
                        Modifier.screenFocus(screen, "release"),
                        primary = !available.installable,
                    )
                }
            }
        }
        if (fraction != null) ProgressBar(fraction, Modifier.fillMaxWidth())
    }
}

/** Android TV often ships without a browser: then the address stays on screen. */
private fun openRelease(context: Context, url: String) {
    try {
        context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
    } catch (e: ActivityNotFoundException) {
        Toast.makeText(context, tr("Aucun navigateur : $url", "No browser: $url"), Toast.LENGTH_LONG).show()
    }
}

/** Title of a group of rows, with a line under it. */
@Composable
private fun Section(title: String) {
    Column(Modifier.padding(top = 34.dp, bottom = 4.dp)) {
        Txt(title, size = 18.sp, weight = FontWeight.Bold)
        Spacer(Modifier.height(12.dp))
        Box(Modifier.fillMaxWidth().height(1.dp).background(LINE))
    }
}

/** Title and explanation on the left (`description`), the controls on the right. */
@Composable
private fun ChoiceRow(title: String, description: String?, minLines: Int = 1, controls: @Composable RowScope.() -> Unit) {
    Row(
        Modifier.fillMaxWidth().padding(vertical = 14.dp),
        horizontalArrangement = Arrangement.spacedBy(32.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Txt(title, size = 16.sp, weight = FontWeight.SemiBold)
            if (description != null) {
                Spacer(Modifier.height(3.dp))
                Txt(description, size = 13.sp, color = T3, maxLines = 3, minLines = minLines)
            }
        }
        controls()
    }
}

/** A row with a value to read only. */
@Composable
private fun InfoRow(title: String, value: String, description: String?) {
    ChoiceRow(title, description) {
        Txt(value, size = 14.sp, color = T2, weight = FontWeight.SemiBold, maxLines = 1)
    }
}

/** Chips of a row; the current one in the accent. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun <T> Choices(screen: SettingsScreen, key: String, values: List<T>, current: T, label: (T) -> String, onPick: (T) -> Unit) {
    FlowRow(
        Modifier.widthIn(max = 460.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        values.forEachIndexed { i, v ->
            Chip(
                label(v),
                v == current,
                { onPick(v) },
                Modifier.screenFocus(screen, "$key-$i"),
            )
        }
    }
}

/** A whole row to switch on or off with OK; white when focused, as the other controls. */
@Composable
private fun SwitchRow(screen: SettingsScreen, key: String, title: String, description: String, on: Boolean, onChange: (Boolean) -> Unit) {
    Focusable(
        { onChange(!on) },
        Modifier.fillMaxWidth().bleed(14.dp).padding(vertical = 4.dp).screenFocus(screen, key),
        RoundedCornerShape(10.dp),
        scale = 1.01f,
    ) { focused ->
        Row(
            Modifier
                .fillMaxWidth()
                .background(if (focused) T1 else Color.Transparent)
                .padding(horizontal = 14.dp, vertical = 11.dp),
            horizontalArrangement = Arrangement.spacedBy(32.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f)) {
                Txt(title, size = 16.sp, weight = FontWeight.SemiBold, color = if (focused) BG else T1)
                Spacer(Modifier.height(3.dp))
                Txt(description, size = 13.sp, color = if (focused) Color(0xFF4A515C) else T3, maxLines = 3)
            }
            Switch(on, focused)
        }
    }
}

/** On / off switch: the accent when on. */
@Composable
private fun Switch(on: Boolean, focused: Boolean) {
    val track = when {
        on -> ACCENT
        focused -> Color(0xFFC9CED6)
        else -> S3
    }
    val x = animateFloatAsState(if (on) 23f else 3f, tween(140), label = "thumb")
    Box(Modifier.size(46.dp, 26.dp).background(track, RoundedCornerShape(50)), Alignment.CenterStart) {
        Box(
            Modifier
                .graphicsLayer { translationX = x.value.dp.toPx() }
                .size(20.dp)
                .background(if (on) ON_ACCENT else if (focused) BG else T2, RoundedCornerShape(50)),
        )
    }
}

/** Signing out asks for a second press: signing in again with a remote is tedious. */
@Composable
private fun SignOutButton(screen: SettingsScreen) {
    var confirming by remember { mutableStateOf(false) }
    LaunchedEffect(confirming) {
        if (confirming) {
            delay(5000)
            confirming = false
        }
    }
    PillButton(
        if (confirming) tr("Appuie encore pour confirmer", "Press again to confirm") else tr("Se déconnecter", "Sign out"),
        {
            if (!confirming) {
                confirming = true
            } else {
                val client = App.client
                App.scope.launch { client.logout() }
                App.signOut()
            }
        },
        Modifier.screenFocus(screen, "signout").onFocusChanged { if (!it.isFocused) confirming = false },
        icon = Icon.SignOut,
    )
}

/** Restoring the defaults loses every setting: it asks for a second press too. */
@Composable
private fun ResetButton(screen: SettingsScreen) {
    var confirming by remember { mutableStateOf(false) }
    LaunchedEffect(confirming) {
        if (confirming) {
            delay(5000)
            confirming = false
        }
    }
    PillButton(
        if (confirming) tr("Appuie encore pour confirmer", "Press again to confirm") else tr("Rétablir les valeurs par défaut", "Restore defaults"),
        {
            if (confirming) App.resetPrefs()
            confirming = !confirming
        },
        Modifier.screenFocus(screen, "reset").onFocusChanged { if (!it.isFocused) confirming = false },
        icon = Icon.Retry,
    )
}

/** Qualities offered here (the player's menu has them all), with the one chosen. */
private fun qualityChoices(): List<app.lantern.tv.jellyfin.Quality?> {
    val offered = QUALITIES.filter { (it.height == 2160 && it.bitrate == 40_000_000L) || it.bitrate in setOf(20_000_000L, 8_000_000L, 4_000_000L, 2_000_000L) }
    val chosen = App.quality
    return listOf(null) + (if (chosen != null && chosen !in offered) (offered + chosen).sortedByDescending { it.bitrate } else offered)
}

/** Wider than its place by `by` on each side: a highlighted row whose text stays aligned with the others. */
private fun Modifier.bleed(by: androidx.compose.ui.unit.Dp) = layout { measurable, constraints ->
    val extra = (by * 2).roundToPx()
    val placeable = measurable.measure(constraints.copy(minWidth = constraints.maxWidth + extra, maxWidth = constraints.maxWidth + extra))
    layout(constraints.maxWidth, placeable.height) { placeable.place(-extra / 2, 0) }
}

/** A colour to choose: a disc, with a check when chosen; a white ring when focused. */
@Composable
private fun Swatch(rgb: Int, on: Boolean, modifier: Modifier, onClick: () -> Unit) {
    val color = Color(0xFF000000 or rgb.toLong())
    Focusable(onClick, modifier, RoundedCornerShape(50), scale = 1.12f) {
        Box(Modifier.size(42.dp).padding(5.dp).background(color, RoundedCornerShape(50)), Alignment.Center) {
            if (on) IconView(Icon.Check, 18.dp, if (color.luminance() > 0.3f) Color(0xFF04181E) else Color.White)
        }
    }
}
