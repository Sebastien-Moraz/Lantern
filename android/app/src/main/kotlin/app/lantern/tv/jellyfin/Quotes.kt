// "Mémoire des répliques": the lines of the films and episodes, found from a few of their words.
// Served by the Lantern plugin (`Lantern.Server`); a server without it simply offers none.
package app.lantern.tv.jellyfin

import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import java.util.Locale

/** What the playback gives to hear before the line itself, in ticks (2 s). */
private const val QUOTE_LEAD_TICKS = 20_000_000L

/** The plugin's JSON: camelCase fields, unlike Jellyfin's own (see `JSON`). */
@OptIn(ExperimentalSerializationApi::class)
internal val PLUGIN_JSON = Json {
    ignoreUnknownKeys = true
    coerceInputValues = true
    explicitNulls = false
}

/** What the Lantern plugin of the server offers. */
@Serializable
data class LanternCapabilities(
    val version: String = "",
    val quotes: Boolean = false,
    val syncPlay: Boolean = false,
    val indexedItems: Long = 0,
    val indexedLines: Long = 0,
)

/** A line of a film or an episode, and when it is said. */
@Serializable
data class Quote(
    val itemId: String = "",
    val name: String = "",
    /** "Movie", "Episode". */
    @SerialName("type") val kind: String = "",
    val seriesName: String? = null,
    val seriesId: String? = null,
    val seasonNumber: Int? = null,
    val episodeNumber: Int? = null,
    val year: Int? = null,
    val startTicks: Long = 0,
    val endTicks: Long = 0,
    val text: String = "",
    val language: String? = null,
) {
    /** Tells the lines apart (the same one in two languages opens the same moment: only one is kept). */
    val key: String get() = "$itemId|$startTicks"

    /** "S01E04 · Title", "Title (1980)". */
    val title: String
        get() = when {
            kind == "Episode" && seasonNumber != null && episodeNumber != null ->
                String.format(Locale.ROOT, "S%02dE%02d · %s", seasonNumber, episodeNumber, name)
            kind != "Episode" && year != null -> "$name ($year)"
            else -> name
        }

    /** The text on a single line: subtitles break theirs to fit the picture. */
    val line: String get() = text.trim().replace(BLANKS, " ")

    /** When it is said: "01:54:12". */
    val timecode: String
        get() {
            val s = startTicks.coerceAtLeast(0) / TICKS_PER_SEC.toLong()
            return String.format(Locale.ROOT, "%02d:%02d:%02d", s / 3600, s / 60 % 60, s % 60)
        }

    /** Where to start the playback, in seconds (see `PlayerScreen.start`). */
    val playFrom: Double get() = quoteStartTicks(startTicks) / TICKS_PER_SEC
}

private val BLANKS = Regex("\\s+")

@Serializable
internal class QuotesResult(val items: List<Quote> = emptyList())

/** Where to start the playback of a line said at `startTicks`: a little before it. */
fun quoteStartTicks(startTicks: Long): Long = maxOf(0L, startTicks - QUOTE_LEAD_TICKS)
