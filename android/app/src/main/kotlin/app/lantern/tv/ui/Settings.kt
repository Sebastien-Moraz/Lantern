// "Réglages" page, as the desktop's "Préférences": what applies to each new playback
// (quality, languages, resume, intros, next episode, controls), the sound, the account.
// A row has its title and explanation on the left, its choices on the right.
package app.lantern.tv.ui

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
import androidx.compose.foundation.layout.offset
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
import app.lantern.tv.SettingsScreen
import app.lantern.tv.StartPage
import app.lantern.tv.SubPref
import app.lantern.tv.UpdateCheck
import app.lantern.tv.jellyfin.Lang
import app.lantern.tv.jellyfin.QUALITIES
import app.lantern.tv.player.PASSTHROUGH_IN_MPV
import app.lantern.tv.player.Sound
import app.lantern.tv.player.passthroughFormats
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
                        PageTitle(null, "Réglages", null)
                        Txt(
                            "Ces choix s'appliquent à chaque nouvelle lecture. Les menus du lecteur ne changent que la vidéo en cours.",
                            Modifier.padding(bottom = 8.dp),
                            size = 14.sp,
                            color = T2,
                        )
                    }
                }

                item("look") { Section("Apparence") }
                item("accent") {
                    ChoiceRow("Couleur de l'interface", "Barre d'avancement, bouton principal, sélection et badges.") {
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
                        Txt("Aperçu", Modifier.width(70.dp), size = 13.sp, color = T2, weight = FontWeight.SemiBold)
                        Box(Modifier.height(36.dp).background(ACCENT, RoundedCornerShape(8.dp)).padding(horizontal = 14.dp), Alignment.Center) {
                            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                IconView(Icon.Play, 15.dp, ON_ACCENT)
                                Txt("Reprendre à 1:12:05", size = 13.sp, color = ON_ACCENT, weight = FontWeight.Bold)
                            }
                        }
                        Box(Modifier.size(24.dp).background(ACCENT, RoundedCornerShape(50)), Alignment.Center) {
                            Txt("23", size = 11.sp, color = ON_ACCENT, weight = FontWeight.ExtraBold)
                        }
                        ProgressBar(0.38f, Modifier.width(200.dp))
                        Overline("En cours")
                    }
                }

                item("playback") { Section("Lecture — valeurs par défaut") }
                item("quality") {
                    ChoiceRow(
                        "Qualité",
                        "En dessous d'Originale, le serveur convertit la vidéo : utile si le réseau ne suit pas.",
                    ) {
                        Choices(screen, "quality", qualityChoices(), App.quality, { it?.label ?: "Originale" }) { App.chooseQuality(it) }
                    }
                }
                item("audio") {
                    ChoiceRow(
                        "Langue audio",
                        "Reconnue aussi au titre de la piste (« VFF », « Japonais »). Jamais l'audiodescription.",
                    ) {
                        Choices(
                            screen, "audio",
                            listOf(Lang.French, Lang.Japanese, Lang.English), prefs.audio,
                            { when (it) { Lang.French -> "Français"; Lang.Japanese -> "Japonais"; else -> "Anglais" } },
                        ) { App.choosePrefs(prefs.copy(audio = it)) }
                    }
                }
                item("subs") {
                    ChoiceRow(
                        "Sous-titres",
                        when (prefs.subtitles) {
                            SubPref.Auto -> "Audio en français : seulement les passages traduits. Autre langue : sous-titres français complets."
                            SubPref.Full -> "Sous-titres français complets, quelle que soit la langue de l'audio."
                            SubPref.Off -> "Aucun sous-titre au départ ; le menu du lecteur en propose toujours."
                        },
                    ) {
                        Choices(
                            screen, "subs",
                            SubPref.entries, prefs.subtitles,
                            { when (it) { SubPref.Auto -> "Automatiques"; SubPref.Full -> "Toujours complets"; SubPref.Off -> "Désactivés" } },
                        ) { App.choosePrefs(prefs.copy(subtitles = it)) }
                    }
                }
                item("speed") {
                    ChoiceRow("Vitesse", null) {
                        Choices(screen, "speed", SPEEDS, prefs.speed, { fmtSpeed(it) }) { App.choosePrefs(prefs.copy(speed = it)) }
                    }
                }
                item("resume") {
                    SwitchRow(screen, "resume", "Reprendre là où je me suis arrêté", "Sinon la lecture repart toujours du début.", prefs.resume) {
                        App.choosePrefs(prefs.copy(resume = it))
                    }
                }
                item("skip") {
                    SwitchRow(screen, "skip", "Passer l'intro automatiquement", "Intros et résumés. Sinon le bouton « Passer l'intro » s'affiche quelques secondes.", prefs.autoSkip) {
                        App.choosePrefs(prefs.copy(autoSkip = it))
                    }
                }
                item("next") {
                    SwitchRow(screen, "next", "Enchaîner sur l'épisode suivant", "Sinon la lecture s'arrête à la fin de l'épisode.", prefs.autoNext) {
                        App.choosePrefs(prefs.copy(autoNext = it))
                    }
                }
                item("hide") {
                    ChoiceRow("Masquer les contrôles après", "Pendant la lecture, sans appui sur la télécommande.") {
                        Choices(screen, "hide", listOf(3, 5, 8, 12), prefs.hideAfter, { "$it s" }) { App.choosePrefs(prefs.copy(hideAfter = it)) }
                    }
                }

                item("sound") { Section("Son") }
                item("output") {
                    val accepted = if (formats.isEmpty()) "La sortie HDMI n'annonce aucun format Dolby ou DTS."
                    else "La sortie HDMI accepte : " + formats.joinToString(", ") { it.uppercase() } + "."
                    if (PASSTHROUGH_IN_MPV) {
                        ChoiceRow("Sortie", "$accepted Le flux d'origine désactive les traitements ci-dessous.") {
                            Choices(
                                screen, "output",
                                listOf(true, false), sound.passthrough && !sound.decoded,
                                { if (it) "Flux d'origine (HDMI)" else "Décodé par l'appareil" },
                            ) { App.chooseSound(if (it) Sound(passthrough = true) else sound.copy(passthrough = false)) }
                        }
                    } else {
                        InfoRow("Sortie", "Décodé par l'appareil", accepted)
                    }
                }
                item("dialogue") {
                    SwitchRow(screen, "dialogue", "Renfort des dialogues", "Les voix des pistes 5.1 et 7.1 ressortent davantage.", sound.dialogue) {
                        App.chooseSound(sound.copy(dialogue = it))
                    }
                }
                item("night") {
                    SwitchRow(screen, "night", "Mode nuit", "Moins d'écart entre les passages faibles et les passages forts.", sound.night) {
                        App.chooseSound(sound.copy(night = it))
                    }
                }
                item("normalize") {
                    SwitchRow(
                        screen, "normalize", "Normalisation du volume",
                        "Même niveau d'une vidéo à l'autre." + if (PASSTHROUGH_IN_MPV) "" else " Sans effet dans cette version de l'application.",
                        sound.normalize,
                    ) {
                        App.chooseSound(sound.copy(normalize = it))
                    }
                }

                item("interface") { Section("Interface") }
                item("start") {
                    ChoiceRow("Ouvrir Lantern sur", null) {
                        Choices(
                            screen, "start",
                            StartPage.entries, prefs.startPage,
                            { when (it) { StartPage.Home -> "Accueil"; StartPage.LastLibrary -> "Dernière bibliothèque" } },
                        ) { App.choosePrefs(prefs.copy(startPage = it)) }
                    }
                }
                item("stats") {
                    SwitchRow(screen, "stats", "Afficher les statistiques au lancement", "Le panneau reste masquable pendant la lecture.", prefs.statsAtLaunch) {
                        App.choosePrefs(prefs.copy(statsAtLaunch = it))
                    }
                }

                item("account") { Section("Compte") }
                item("server") {
                    val session = App.client.session
                    InfoRow("Serveur", session.server, null)
                }
                item("user") {
                    Row(Modifier.fillMaxWidth().padding(vertical = 14.dp), verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Txt("Utilisateur", size = 16.sp, weight = FontWeight.SemiBold)
                            Txt(App.client.session.userName, size = 13.sp, color = T3)
                        }
                        PillButton("Changer de compte", { App.open(AccountsScreen()) }, Modifier.screenFocus(screen, "accounts"))
                        Spacer(Modifier.width(10.dp))
                        SignOutButton(screen)
                    }
                }

                item("about") { Section("À propos") }
                item("update") { UpdateRow(screen) }
                item("version") {
                    Row(Modifier.fillMaxWidth().padding(vertical = 14.dp), verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Txt("Lantern ${BuildConfig.VERSION_NAME}", size = 16.sp, weight = FontWeight.SemiBold)
                            Txt("Lecteur Jellyfin · lecture par libmpv", size = 13.sp, color = T3)
                        }
                        PillButton("Rétablir les valeurs par défaut", { App.resetPrefs() }, Modifier.screenFocus(screen, "reset"), icon = Icon.Retry)
                    }
                }
            }
        }
        SideNav(NavPlace.Settings)
    }
}

/** Whether GitHub has a newer release; its page opens in a browser, when the TV has one. */
@Composable
private fun UpdateRow(screen: SettingsScreen) {
    val context = LocalContext.current
    val result = screen.update
    val available = (result as? UpdateCheck.Available)?.takeUnless { screen.checkingUpdate }
    val status = when {
        screen.checkingUpdate -> "Recherche d'une nouvelle version…"
        result == null -> "Version installée : ${BuildConfig.VERSION_NAME}"
        else -> result.message(BuildConfig.VERSION_NAME)
    }
    ChoiceRow("Mises à jour", status) {
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            PillButton(
                if (screen.checkingUpdate) "Vérification…" else "Vérifier les mises à jour",
                { screen.searchUpdate() },
                Modifier.screenFocus(screen, "update"),
                icon = Icon.Retry,
            )
            if (available != null) {
                PillButton("Voir sur GitHub", { openRelease(context, available.url) }, Modifier.screenFocus(screen, "release"), primary = true)
            }
        }
    }
}

/** Android TV often ships without a browser: then the address stays on screen. */
private fun openRelease(context: Context, url: String) {
    try {
        context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
    } catch (e: ActivityNotFoundException) {
        Toast.makeText(context, "Aucun navigateur : $url", Toast.LENGTH_LONG).show()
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
private fun ChoiceRow(title: String, description: String?, controls: @Composable RowScope.() -> Unit) {
    Row(
        Modifier.fillMaxWidth().padding(vertical = 14.dp),
        horizontalArrangement = Arrangement.spacedBy(32.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Txt(title, size = 16.sp, weight = FontWeight.SemiBold)
            if (description != null) {
                Spacer(Modifier.height(3.dp))
                Txt(description, size = 13.sp, color = T3, maxLines = 3)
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
    Box(Modifier.size(46.dp, 26.dp).background(track, RoundedCornerShape(50)), Alignment.CenterStart) {
        Box(
            Modifier
                .offset(x = if (on) 23.dp else 3.dp)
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
        if (confirming) "Appuie encore pour confirmer" else "Se déconnecter",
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
