// Choice of the audio track and subtitle at the start of a playback, from what Jellyfin
// knows of the file rather than from the server's defaults (which follow the file's
// "default" flag: Japanese on many anime that also have a French track). Same rule as
// the desktop version (`src/jellyfin/tracks.rs`): the preferred audio language (normal track,
// France rather than Québec); for subtitles, only the translated passages (forced) when the
// audio is already in the subtitle language, the full subtitles otherwise.
//
// The language and the "forced" mark are often only in the title: a quarter of the
// audio tracks have no language tag ("French", "Japonais"), and many forced subtitles
// are only named so ("FR Forced", "[ForcedNarrative]").
package app.lantern.tv.jellyfin

import app.lantern.tv.SubPref
import java.util.Locale

/** (kept by name in the preferences: entries must not be renamed) */
enum class Lang {
    French,
    English,
    Japanese,
    Spanish,
    German,
    Italian,
    Portuguese,
    Korean,

    /** A wish only, never the language of a track: that of the file's original audio (see `Tracks.original`). */
    Original,

    /** Another language, known. Never a wish of the settings. */
    Other,
    ;

    companion object {
        /** Languages offered in the settings, for the audio and the subtitles. */
        val CHOICES: List<Lang> = entries - Other
    }
}

/** Wanted subtitle, independent of a file. `lang == null`: a track with no language. */
sealed class SubWish {
    data object Off : SubWish()
    data class Track(val lang: Lang?, val forced: Boolean) : SubWish()
}

/** Choices made by hand in a series, applied to its next episodes. */
data class Carry(val audio: Lang? = null, val sub: SubWish? = null)

object Tracks {
    private fun words(text: String?): List<String> =
        text.orEmpty().split(Regex("[^\\p{L}\\p{N}]+")).filter { it.isNotEmpty() }.map { it.lowercase() }

    private fun titleWords(s: MediaStream) = words(s.title) + words(s.displayTitle)

    /** ISO 639-1 and 639-2 codes, names in the languages of the usual releases, and usual marks. */
    private fun langOfWord(w: String): Lang? = when (w) {
        "fr", "fre", "fra", "french", "français", "francais", "französisch", "francés", "francese", "vf", "vff", "vfq", "vfi", "vf2", "truefrench" -> Lang.French
        "ja", "jpn", "jap", "japanese", "japonais", "japan", "japanisch", "japonés", "日本語" -> Lang.Japanese
        "en", "eng", "english", "anglais", "englisch", "inglés", "inglese" -> Lang.English
        "es", "spa", "spanish", "espagnol", "español", "espanol", "castellano", "castilian", "latino", "spanisch" -> Lang.Spanish
        "de", "ger", "deu", "german", "allemand", "deutsch" -> Lang.German
        "it", "ita", "italian", "italien", "italiano", "italienisch" -> Lang.Italian
        "pt", "por", "portuguese", "portugais", "português", "portugues", "brazilian", "brasileiro" -> Lang.Portuguese
        "ko", "kor", "korean", "coréen", "coreen", "koreanisch", "한국어" -> Lang.Korean
        else -> null
    }

    /**
     * Codes that are also everyday words ("Version de France", "Español por defecto", "Pt. 2"):
     * in a title, they only tell the language as its first word ("DE Forced").
     */
    private val AMBIGUOUS = setOf("es", "de", "it", "pt", "por", "ko")

    private fun langOfTitle(text: String?): Lang? =
        words(text).withIndex().firstNotNullOfOrNull { (i, w) -> if (i > 0 && w in AMBIGUOUS) null else langOfWord(w) }

    /** Base code of the language tag ("fr-CA" → "fr"), `null` when it tells nothing. */
    private fun code(s: MediaStream): String? =
        s.language.orEmpty().trim().lowercase().split('-', '_').first().takeIf { it !in setOf("", "und", "unk", "mis") }

    /** Language of a track: its language tag, or failing that its title. */
    fun lang(s: MediaStream): Lang? {
        code(s)?.let { return langOfWord(it) ?: Lang.Other }
        return langOfTitle(s.title) ?: langOfTitle(s.displayTitle)
    }

    /** Are both tracks in the same language, including one `Lang` does not name ("sv" and "swe")? */
    private fun sameLanguage(a: MediaStream, b: MediaStream): Boolean {
        fun iso3(s: MediaStream) = code(s)?.let { c -> runCatching { Locale.forLanguageTag(c).isO3Language }.getOrDefault(c) }
        val lang = lang(a)
        return lang == lang(b) && (lang != Lang.Other || iso3(a) == iso3(b))
    }

    /** Audio description or commentary: never chosen by default. */
    private fun isExtraAudio(s: MediaStream): Boolean {
        val w = titleWords(s)
        return w.any {
            it in setOf(
                "descriptive", "description", "ad", "hörfilm",
                "commentary", "commentaire", "commentaires", "comentario", "comentarios", "comentário", "comentários",
                "kommentar", "commento",
            )
        } || w.any { it.startsWith("malvoyant") || it.startsWith("visually") || it.startsWith("audiodes") }
    }

    private fun isQuebec(s: MediaStream): Boolean =
        s.language.orEmpty().lowercase().endsWith("-ca") ||
            titleWords(s).any { it in setOf("vfq", "canadian", "québec", "quebec", "québécois", "quebecois") }

    /** Subtitle covering only the passages in another language (flag or title). */
    fun isForced(s: MediaStream): Boolean {
        val w = titleWords(s)
        val full = w.any {
            it in setOf(
                "full", "complet", "complets", "complete", "intégral", "integral",
                "completo", "completos", "completi", "vollständig",
            )
        }
        // ("forced", "forcés", "forzados", "forzati", "forçadas", "erzwungen")
        return !full && (s.isForced || w.any { it.startsWith("forc") || it.startsWith("forz") || it.startsWith("forç") || it.startsWith("erzwungen") })
    }

    private fun isSdh(s: MediaStream): Boolean = s.isHearingImpaired || titleWords(s).any {
        it == "sdh" || it == "cc" || it.startsWith("malentendant") || it.startsWith("hörgesch") || it == "sordos" || it == "sordi"
    }

    fun subWish(s: MediaStream?): SubWish = if (s == null) SubWish.Off else SubWish.Track(lang(s), isForced(s))

    /** The audio track taken as the original one: the file's default, otherwise its first (no audio description). */
    fun original(source: MediaSource): MediaStream? {
        val audio = source.mediaStreams.filter { it.kind == "Audio" }
        val normal = audio.filterNot { isExtraAudio(it) }.ifEmpty { audio }
        return normal.firstOrNull { it.isDefault } ?: normal.firstOrNull()
    }

    /**
     * Tracks to select: audio, then subtitle (`null`: none). `carry`: choices made by hand, before
     * the settings `audio`, `subs` and `subLang`. `avoidImage`: an image subtitle cannot be shown
     * without a transcode, a text one of the same kind is preferred.
     */
    fun pick(
        source: MediaSource,
        carry: Carry?,
        audio: Lang = Lang.French,
        subs: SubPref = SubPref.Auto,
        subLang: Lang = Lang.French,
        avoidImage: Boolean = true,
    ): Pair<MediaStream?, MediaStream?> {
        val original = original(source)
        val order = (listOfNotNull(carry?.audio) + listOf(audio, Lang.French, Lang.Japanese, Lang.English)).distinct()
        fun rank(a: MediaStream): Int {
            val lang = lang(a)
            return order.indexOfFirst { if (it == Lang.Original) a === original else it == lang }.takeIf { it >= 0 }
                // unknown: after the known ones, before the foreign ones
                ?: if (lang == null) order.size else order.size + 1
        }
        val chosen = source.mediaStreams.filter { it.kind == "Audio" }
            .minWithOrNull(compareBy<MediaStream>({ isExtraAudio(it) }, { rank(it) }, { isQuebec(it) }, { !it.isDefault }))
        return chosen to subtitle(source, chosen, carry?.sub, carry?.audio ?: audio, subs, subLang, avoidImage)
    }

    /**
     * Subtitle going with the audio track `heard`. `wish`: chosen by hand, before the settings.
     * `expected`: language wanted for the audio, taken as that of a track that does not tell its
     * own (the usual case of a dubbed series).
     */
    fun subtitle(
        source: MediaSource,
        heard: MediaStream?,
        wish: SubWish?,
        expected: Lang,
        subs: SubPref,
        subLang: Lang,
        avoidImage: Boolean = true,
    ): MediaStream? {
        val original = original(source)

        fun find(want: Lang?, forced: Boolean): MediaStream? = source.mediaStreams
            .filter { it.kind == "Subtitle" && isForced(it) == forced }
            .filter { if (want == Lang.Original) original != null && sameLanguage(it, original) else lang(it) == want }
            .minWithOrNull(compareBy<MediaStream>({ avoidImage && it.isImageSubtitle }, { isSdh(it) }, { !it.isDefault }))

        val understood = when {
            heard == null -> expected == subLang
            subLang == Lang.Original -> original != null && sameLanguage(heard, original)
            else -> (lang(heard) ?: expected) == subLang
        }
        val spare = if (subLang == Lang.English) Lang.French else Lang.English
        val wanted = wish ?: when (subs) {
            SubPref.Off -> SubWish.Off
            SubPref.Full -> SubWish.Track(subLang, forced = false)
            SubPref.ForcedOnly -> SubWish.Track(subLang, forced = true)
            SubPref.Auto -> when {
                understood -> SubWish.Track(subLang, forced = true)
                // full subtitles in the preferred language, otherwise in the spare one
                find(subLang, false) != null || find(spare, false) == null -> SubWish.Track(subLang, forced = false)
                else -> SubWish.Track(spare, forced = false)
            }
        }
        return when (wanted) {
            SubWish.Off -> null
            is SubWish.Track -> find(wanted.lang, wanted.forced)
        }
    }
}
