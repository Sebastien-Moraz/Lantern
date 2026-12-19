// Choice of the audio track and subtitle at the start of a playback, from what Jellyfin
// knows of the file rather than from the server's defaults (which follow the file's
// "default" flag: Japanese on many anime that also have a French track). Same rule as
// the desktop version (`src/jellyfin/tracks.rs`): French audio (normal track, France
// rather than Québec); for subtitles, only the translated passages (forced) when the
// audio is French, full French subtitles otherwise.
//
// The language and the "forced" mark are often only in the title: a quarter of the
// audio tracks have no language tag ("French", "Japonais"), and many forced subtitles
// are only named so ("FR Forced", "[ForcedNarrative]").
package app.lantern.tv.jellyfin

enum class Lang { French, Japanese, English, Other }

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

    private fun langOfWord(w: String): Lang? = when (w) {
        "fr", "fre", "fra", "french", "français", "francais", "vf", "vff", "vfq", "vfi", "vf2", "truefrench" -> Lang.French
        "ja", "jpn", "jap", "japanese", "japonais", "japan" -> Lang.Japanese
        "en", "eng", "english", "anglais" -> Lang.English
        else -> null
    }

    /** Language of a track: its language tag, or failing that its title. */
    fun lang(s: MediaStream): Lang? {
        val code = s.language.orEmpty().trim().lowercase()
        if (code.isNotEmpty() && code !in setOf("und", "unk", "mis")) {
            return langOfWord(code.split('-', '_').first()) ?: Lang.Other
        }
        return titleWords(s).firstNotNullOfOrNull { langOfWord(it) }
    }

    /** Audio description or commentary: never chosen by default. */
    private fun isExtraAudio(s: MediaStream): Boolean {
        val w = titleWords(s)
        return w.any { it in setOf("descriptive", "description", "audiodescription", "ad", "commentary", "commentaire", "commentaires") } ||
            w.any { it.startsWith("malvoyant") || it.startsWith("visually") }
    }

    private fun isQuebec(s: MediaStream): Boolean =
        s.language.orEmpty().lowercase().endsWith("-ca") ||
            titleWords(s).any { it in setOf("vfq", "canadian", "québec", "quebec", "québécois", "quebecois") }

    /** Subtitle covering only the passages in another language (flag or title). */
    fun isForced(s: MediaStream): Boolean {
        val w = titleWords(s)
        val full = w.any { it in setOf("full", "complet", "complets", "complete", "intégral", "integral") }
        return !full && (s.isForced || w.any { it.startsWith("forc") })
    }

    private fun isSdh(s: MediaStream): Boolean =
        s.isHearingImpaired || titleWords(s).any { it == "sdh" || it == "cc" || it.startsWith("malentendant") }

    fun subWish(s: MediaStream?): SubWish = if (s == null) SubWish.Off else SubWish.Track(lang(s), isForced(s))

    /**
     * Tracks to select: audio, then subtitle (`null`: none). `avoidImage`: an image
     * subtitle cannot be shown without a transcode, a text one of the same kind is preferred.
     */
    fun pick(source: MediaSource, carry: Carry?, avoidImage: Boolean = true): Pair<MediaStream?, MediaStream?> {
        val audio = source.mediaStreams.filter { it.kind == "Audio" }
        val subs = source.mediaStreams.filter { it.kind == "Subtitle" }
        val order = (listOfNotNull(carry?.audio) + listOf(Lang.French, Lang.Japanese, Lang.English)).distinct()
        val chosen = audio.minWithOrNull(
            compareBy<MediaStream>({ isExtraAudio(it) }, { a ->
                when (val l = lang(a)) {
                    null -> order.size // unknown: after the known ones, before the foreign ones
                    else -> order.indexOf(l).takeIf { it >= 0 } ?: (order.size + 1)
                }
            }, { isQuebec(it) }, { !it.isDefault }),
        )
        // unknown language (no tag, no title): taken as French, the usual case of a dubbed series
        val heard = chosen?.let { lang(it) } ?: order.first()

        fun find(want: Lang?, forced: Boolean): MediaStream? = subs
            .filter { isForced(it) == forced && lang(it) == want }
            .minWithOrNull(compareBy<MediaStream>({ avoidImage && it.isImageSubtitle }, { isSdh(it) }, { !it.isDefault }))

        val wish = carry?.sub ?: when {
            heard == Lang.French -> SubWish.Track(Lang.French, forced = true)
            find(Lang.French, false) != null || find(Lang.English, false) == null -> SubWish.Track(Lang.French, forced = false)
            else -> SubWish.Track(Lang.English, forced = false)
        }
        val subtitle = when (wish) {
            SubWish.Off -> null
            is SubWish.Track -> find(wish.lang, wish.forced)
        }
        return chosen to subtitle
    }
}
