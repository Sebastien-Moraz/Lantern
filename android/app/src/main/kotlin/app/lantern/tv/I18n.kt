// Languages of the interface. Every text shown to the user goes through `tr`, which takes it in
// each language: the texts stay where they are used.
//
// To add a language: an entry in `UiLang`, then a parameter in `tr`. The compiler points at
// every `when` and every text that lacks it.
package app.lantern.tv

import app.lantern.tv.jellyfin.Lang
import java.util.Locale
import kotlinx.serialization.Serializable

/** Language of the interface (kept by name in the preferences: entries must not be renamed). */
@Serializable
enum class UiLang {
    French,
    English,
    ;

    /** Its name in the language itself, so that it can be found from any other. */
    val label: String
        get() = when (this) {
            French -> "Français"
            English -> "English"
        }
}

/**
 * The text in the language of the interface. It reads `App.uiLang`, a Compose state: what shows
 * it is drawn again when the language changes. (A text must therefore not be kept in a screen
 * or a top-level value: keep what it is made from, and call `tr` when showing it.)
 */
fun tr(fr: String, en: String): String = when (App.uiLang) {
    UiLang.French -> fr
    UiLang.English -> en
}

/** A number already written with a point ("1.25"), with the decimal mark of the language. */
fun decimal(number: String): String = when (App.uiLang) {
    UiLang.French -> number.replace('.', ',')
    UiLang.English -> number
}

/** `value` written with `format` ("%.1f"), whatever the language of the device. */
fun decimal(format: String, value: Number): String = decimal(String.format(Locale.ROOT, format, value))

/** "1 234" (narrow space between thousands, as on the desktop) or "1,234". */
fun thousands(n: Int): String {
    val text = String.format(Locale.ROOT, "%,d", n)
    return when (App.uiLang) {
        UiLang.French -> text.replace(',', '\u202F')
        UiLang.English -> text
    }
}

/** `n` followed by the noun in the right number: zero is singular in French, plural in English. */
private fun counted(n: Int, frOne: String, frMany: String, enOne: String, enMany: String): String =
    thousands(n) + " " + tr(if (n > 1) frMany else frOne, if (n == 1) enOne else enMany)

fun titleCount(n: Int): String = counted(n, "titre", "titres", "title", "titles")
fun seasonCount(n: Int): String = counted(n, "saison", "saisons", "season", "seasons")
fun episodeCount(n: Int): String = counted(n, "épisode", "épisodes", "episode", "episodes")
fun unwatchedCount(n: Int): String = counted(n, "non vu", "non vus", "unwatched", "unwatched")
fun channelCount(n: String): String = tr("$n canaux", "$n channels")

/** Title of the lines found by a search. */
fun quotesLabel(): String = tr("Répliques", "Quotes")

/** A line of a film between the quotation marks of the language. */
fun quoted(line: String): String = tr("« $line »", "“$line”")

/** Name of an audio or subtitle language. */
fun langLabel(lang: Lang): String = when (lang) {
    Lang.French -> tr("Français", "French")
    Lang.English -> tr("Anglais", "English")
    Lang.Japanese -> tr("Japonais", "Japanese")
    Lang.Spanish -> tr("Espagnol", "Spanish")
    Lang.German -> tr("Allemand", "German")
    Lang.Italian -> tr("Italien", "Italian")
    Lang.Portuguese -> tr("Portugais", "Portuguese")
    Lang.Korean -> tr("Coréen", "Korean")
    Lang.Original -> tr("Originale", "Original")
    Lang.Other -> tr("Autre", "Other")
}

/** Genre as shown: those rebuilt from tags (`TAG_GENRES`) are translated, the server's are as it gives them. */
fun genreLabel(genre: String): String = when (genre) {
    "Tranche de vie" -> tr(genre, "Slice of life")
    "École" -> tr(genre, "School")
    "Surnaturel" -> tr(genre, "Supernatural")
    "Super-héros" -> tr(genre, "Superhero")
    "Policier" -> tr(genre, "Police")
    "Médical" -> tr(genre, "Medical")
    "Historique" -> tr(genre, "Historical")
    "Post-apocalyptique" -> tr(genre, "Post-apocalyptic")
    "Musique" -> tr(genre, "Music")
    else -> genre
}
