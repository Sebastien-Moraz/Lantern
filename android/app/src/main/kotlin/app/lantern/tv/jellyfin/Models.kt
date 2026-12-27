// Objects returned by the Jellyfin API (only the fields in use).
// Jellyfin writes its fields in PascalCase (see `JSON`); missing ones take their default.
package app.lantern.tv.jellyfin

import app.lantern.tv.decimal
import app.lantern.tv.tr
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import java.util.Locale

/** Jellyfin durations: in "ticks" of 100 ns. */
const val TICKS_PER_SEC = 10_000_000.0

@Serializable
data class User(
    val id: String = "",
    val name: String = "",
    /** Version of the avatar; absent when the user has none. */
    val primaryImageTag: String? = null,
)

@Serializable
data class AuthResult(val user: User = User(), val accessToken: String = "", val serverId: String = "")

@Serializable
data class QuickConnect(val authenticated: Boolean = false, val secret: String = "", val code: String = "")

@Serializable
data class PublicInfo(val serverName: String = "", val version: String = "", val id: String = "")

@Serializable
data class UserData(
    val playbackPositionTicks: Long = 0,
    val playedPercentage: Double? = null,
    val played: Boolean = false,
    val unplayedItemCount: Int? = null,
    val isFavorite: Boolean = false,
    /** Last time a playback of it was reported, by any device (UTC). */
    val lastPlayedDate: String? = null,
)

@Serializable
data class MediaStream(
    /** "Video", "Audio", "Subtitle". */
    @SerialName("Type") val kind: String = "",
    val index: Int = 0,
    val codec: String? = null,
    val language: String? = null,
    /** Title set in the file ("VFF", "FR Forced [ASS]"…). */
    val title: String? = null,
    val displayTitle: String? = null,
    val isExternal: Boolean = false,
    val isForced: Boolean = false,
    val isDefault: Boolean = false,
    val isHearingImpaired: Boolean = false,
    /** "External": separate file at `deliveryUrl`; "Encode": burned in by the server. */
    val deliveryMethod: String? = null,
    val deliveryUrl: String? = null,
    val width: Int? = null,
    val height: Int? = null,
    /** "SDR", "HDR10", "DOVI"… */
    val videoRangeType: String? = null,
    val profile: String? = null,
    val realFrameRate: Float? = null,
    val bitRate: Long? = null,
) {
    val label: String get() = displayTitle ?: language ?: tr("Piste $index", "Track $index")

    /** Image subtitle (PGS, DVD…): only the server can draw it, into the picture. */
    val isImageSubtitle: Boolean
        get() = codec?.lowercase() in setOf("pgssub", "pgs", "dvdsub", "dvbsub", "vobsub", "hdmv_pgs_subtitle", "dvd_subtitle", "dvb_subtitle")
}

@Serializable
data class MediaSource(
    val id: String = "",
    /** Name of the version ("4K", "Director's Cut"…, or the file name). */
    val name: String? = null,
    val container: String? = null,
    /** Path of the file on the server. */
    val path: String? = null,
    val size: Long? = null,
    val bitrate: Long? = null,
    val mediaStreams: List<MediaStream> = emptyList(),
    /** Tracks the server would pick for this user (language preferences). */
    val defaultAudioStreamIndex: Int? = null,
    val defaultSubtitleStreamIndex: Int? = null,
    /** HLS stream transcoded by the server (response of `PlaybackInfo`). */
    val transcodingUrl: String? = null,
) {
    val video: MediaStream? get() = mediaStreams.firstOrNull { it.kind == "Video" }

    /** Tracks of one kind, in file order (mpv's order for embedded tracks). */
    fun streams(kind: String): List<MediaStream> =
        mediaStreams.filter { it.kind == kind }.sortedWith(compareBy({ it.isExternal }, { it.index }))

    /** "1080p", "4K"… from the width (wide films have a reduced height). */
    val resolutionLabel: String?
        get() {
            val v = video ?: return null
            val w = v.width ?: 0
            return when {
                w >= 3800 -> "4K"
                w >= 2500 -> "1440p"
                w >= 1900 -> "1080p"
                w >= 1200 -> "720p"
                w >= 800 -> "576p"
                else -> "${v.height ?: 0}p"
            }
        }

    /** "4K HEVC · 55,3 Go": what is known among resolution, codec and size. */
    internal val summary: String
        get() {
            val known = (video?.width ?: video?.height ?: 0) > 0
            val picture = listOfNotNull(resolutionLabel?.takeIf { known }, video?.codec?.uppercase()).joinToString(" ")
            return listOfNotNull(picture, size?.takeIf { it > 0 }?.let(::gigabytes)).filter { it.isNotEmpty() }.joinToString(" · ")
        }
}

/**
 * Label of each version of an item: its name, otherwise what is known of the file. Versions
 * that would read the same are told apart by their file, then by a number.
 */
fun versionLabels(sources: List<MediaSource>): List<String> {
    fun List<String>.repeats(label: String) = count { it == label } > 1
    val short = sources.map { s -> s.name?.trim()?.ifEmpty { null } ?: s.summary.ifEmpty { "Version" } }
    val detailed = sources.zip(short) { s, label ->
        if (short.repeats(label) && s.summary.isNotEmpty() && s.summary != label) "$label · ${s.summary}" else label
    }
    return detailed.mapIndexed { i, label -> if (detailed.repeats(label)) "$label (${i + 1})" else label }
}

/** A row of the technical information: its name, then one or several lines. */
data class TechRow(val label: String, val lines: List<String>)

/** "12,4 Go". */
private fun gigabytes(size: Long) = decimal(tr("%.1f Go", "%.1f GB"), size / 1e9)

/** "23,976 i/s". */
private fun frameRate(rate: Float): String =
    decimal(String.format(Locale.ROOT, "%.3f", rate).trimEnd('0').trimEnd('.')) + tr(" i/s", " fps")

private fun videoLine(v: MediaStream): String {
    val width = v.width ?: 0
    val height = v.height ?: 0
    val resolution = when {
        width >= 3800 -> "4K"
        width >= 2500 -> "1440p"
        width >= 1900 -> "1080p"
        width >= 1200 -> "720p"
        height > 0 -> "${height}p"
        else -> ""
    }
    var first = "$resolution ${v.codec.orEmpty().uppercase()}".trim()
    v.profile?.let { first = "$first ($it)".trim() }
    val range = v.videoRangeType?.takeIf { it.isNotEmpty() && it != "SDR" }
    return listOfNotNull(
        first.takeIf { it.isNotEmpty() },
        range?.let { if (it.startsWith("DOVI")) "Dolby Vision" else it },
        v.realFrameRate?.let(::frameRate),
        v.bitRate?.let { String.format(Locale.ROOT, "%.0f Mbit/s", it / 1e6) },
    ).joinToString(" · ")
}

private fun trackLine(s: MediaStream): String {
    val name = s.displayTitle ?: s.language ?: tr("Inconnue", "Unknown")
    return if (s.isForced && !name.lowercase().contains("forc")) tr("$name (forcés)", "$name (forced)") else name
}

/** "Informations techniques" of a file: video, audio tracks, subtitles, file (as on the desktop). */
fun techRows(source: MediaSource): List<TechRow> = buildList {
    source.video?.let(::videoLine)?.takeIf { it.isNotEmpty() }?.let { add(TechRow(tr("Vidéo", "Video"), listOf(it))) }
    val audio = source.mediaStreams.filter { it.kind == "Audio" }.map(::trackLine)
    if (audio.isNotEmpty()) add(TechRow("Audio", audio))
    val subtitles = source.mediaStreams.filter { it.kind == "Subtitle" }.map(::trackLine)
    if (subtitles.isNotEmpty()) add(TechRow(tr("Sous-titres", "Subtitles"), listOf(subtitles.joinToString(" · "))))
    val file = listOfNotNull(
        (source.path ?: source.container)?.takeIf { it.isNotEmpty() },
        source.size?.let(::gigabytes),
    ).joinToString(" · ")
    if (file.isNotEmpty()) add(TechRow(tr("Fichier", "File"), listOf(file)))
}

/** Someone who took part in a film or a series. */
@Serializable
data class Person(
    val id: String = "",
    val name: String = "",
    /** Character played. */
    val role: String? = null,
    /** "Actor", "GuestStar", "Director", "Writer", "Producer"… */
    @SerialName("Type") val kind: String = "",
    val primaryImageTag: String? = null,
)

/** A trailer on the web (YouTube, nearly always). */
@Serializable
data class Trailer(val url: String = "", val name: String? = null)

/** A chapter of the video (written in the file, or generated by the server). */
@Serializable
data class Chapter(val startPositionTicks: Long = 0, val name: String? = null) {
    val startSecs: Double get() = startPositionTicks / TICKS_PER_SEC
}

/** A seek to a chapter can land on the frame just before it: that is still this chapter. */
private const val CHAPTER_TOLERANCE = 0.5

/** Past this time in a chapter, "previous" goes back to its start rather than to the one before. */
private const val CHAPTER_RESTART_AFTER = 3.0

/** Index of the chapter playing at `pos` seconds (list in file order), `null` before the first one. */
fun List<Chapter>.currentAt(pos: Double): Int? =
    indexOfLast { it.startSecs <= pos + CHAPTER_TOLERANCE }.takeIf { it >= 0 }

/** Index of the chapter following `pos`, `null` in the last one. */
fun List<Chapter>.nextAfter(pos: Double): Int? =
    indexOfFirst { it.startSecs > pos + CHAPTER_TOLERANCE }.takeIf { it >= 0 }

/**
 * Index of the chapter to go back to from `pos`: the start of the current one, or the one
 * before when it has only just begun.
 */
fun List<Chapter>.previousBefore(pos: Double): Int? {
    val current = currentAt(pos) ?: return null
    return if (pos - this[current].startSecs > CHAPTER_RESTART_AFTER) current else (current - 1).coerceAtLeast(0)
}

/** Name of the chapter `index`, "Chapitre 3" if it has none. */
fun List<Chapter>.label(index: Int): String =
    getOrNull(index)?.name?.trim()?.takeIf { it.isNotEmpty() } ?: tr("Chapitre ${index + 1}", "Chapter ${index + 1}")

/** Does this `VideoRangeType` tell an HDR picture (HDR10, HLG, Dolby Vision…)? */
internal fun isHdrRange(type: String?): Boolean = type !in setOf(null, "", "SDR", "Unknown")

/** A catalogue item: library, film, series, season, episode, folder… */
@Serializable
data class Item(
    val id: String = "",
    val name: String = "",
    /** "Movie", "Series", "Season", "Episode", "CollectionFolder", "BoxSet"… */
    @SerialName("Type") val kind: String = "",
    /** For a library: "movies", "tvshows", "music"… */
    val collectionType: String? = null,
    val overview: String? = null,
    val productionYear: Int? = null,
    val runTimeTicks: Long? = null,
    val communityRating: Float? = null,
    val officialRating: String? = null,
    val genres: List<String> = emptyList(),
    val indexNumber: Int? = null,
    val parentIndexNumber: Int? = null,
    val seriesId: String? = null,
    val seriesName: String? = null,
    val seasonId: String? = null,
    val childCount: Int? = null,
    /** Episodes of a series (all seasons). */
    val recursiveItemCount: Int? = null,
    /** Image type → tag (version of the image, for the cache). */
    val imageTags: Map<String, String> = emptyMap(),
    val backdropImageTags: List<String> = emptyList(),
    val parentBackdropItemId: String? = null,
    val parentBackdropImageTags: List<String> = emptyList(),
    val seriesPrimaryImageTag: String? = null,
    /** Logo (stylised title) inherited from the series, for an episode or a season. */
    val parentLogoItemId: String? = null,
    val parentLogoImageTag: String? = null,
    val userData: UserData? = null,
    val mediaSources: List<MediaSource> = emptyList(),
    /** Progress bar previews: file id → width → sheets. */
    val trickplay: Map<String, Map<String, TrickplayInfo>>? = null,
    val people: List<Person> = emptyList(),
    val remoteTrailers: List<Trailer> = emptyList(),
    /** Chapters, in file order. */
    val chapters: List<Chapter> = emptyList(),
) {
    /** Version (file) `id` of the item; the first one without `id`, or if it is gone. */
    fun source(id: String?): MediaSource? = mediaSources.firstOrNull { it.id == id } ?: mediaSources.firstOrNull()

    /** Who the page of the item shows: the actors, then the directors, each only once. */
    val cast: List<Person>
        get() = (people.filter { it.kind == "Actor" || it.kind == "GuestStar" }.take(20) + people.filter { it.kind == "Director" })
            .distinctBy { it.id }

    /** Trailer to open: one dubbed in French if there is and `french`, otherwise the first one. */
    fun trailerUrl(french: Boolean): String? {
        val links = remoteTrailers.filter { it.url.startsWith("https://") || it.url.startsWith("http://") }
        val dubbed = links.firstOrNull { t -> t.name.orEmpty().uppercase().split(Regex("[^A-Z]+")).any { it == "VF" || it == "VFF" } }
        return (dubbed.takeIf { french } ?: links.firstOrNull())?.url
    }

    /** Is one of the versions in HDR (HDR10, HLG, Dolby Vision…)? Needs the `MediaSources` field. */
    val isHdr: Boolean
        get() = mediaSources.any { source ->
            source.mediaStreams.any { it.kind == "Video" && isHdrRange(it.videoRangeType) }
        }

    val isPlayable: Boolean get() = kind in setOf("Movie", "Episode", "Video", "MusicVideo")
    val runtimeSecs: Double? get() = runTimeTicks?.let { it / TICKS_PER_SEC }

    /** Resume position in seconds (0 if nothing to resume). */
    val resumeSecs: Double get() = (userData?.playbackPositionTicks ?: 0) / TICKS_PER_SEC
    val played: Boolean get() = userData?.played == true
    val favorite: Boolean get() = userData?.isFavorite == true

    /** The same item, marked as a favorite or not. */
    fun withFavorite(favorite: Boolean) = copy(userData = (userData ?: UserData()).copy(isFavorite = favorite))

    /** Progress 0..1 if playback has started. */
    val progress: Float? get() = userData?.playedPercentage?.takeIf { it > 0 }?.let { (it / 100).toFloat() }

    /** "S01E03" for an episode. */
    val episodeCode: String?
        get() {
            val s = parentIndexNumber ?: return null
            val e = indexNumber ?: return null
            return "S%02dE%02d".format(s, e)
        }

    /** Displayed title: "Series — S01E03 · Episode" or the film. */
    val displayTitle: String
        get() = if (kind == "Episode" && seriesName != null) {
            "$seriesName — ${episodeCode.orEmpty()} · $name"
        } else {
            productionYear?.let { "$name ($it)" } ?: name
        }
}

/** Genres, tags and production years present in a library. */
@Serializable
data class QueryFilters(
    val genres: List<String> = emptyList(),
    val tags: List<String> = emptyList(),
    val years: List<Int> = emptyList(),
) {
    /** Decades with at least one title, the latest first. */
    val decades: List<Int> get() = years.map(::decadeOf).distinct().sortedDescending()

    /** Years of `decade` with at least one title, the latest first. */
    fun yearsOf(decade: Int): List<Int> = years.filter { decadeOf(it) == decade }.distinct().sortedDescending()
}

/** First decade offered on its own: the films before it share one choice, `BEFORE_DECADES`. */
private const val FIRST_DECADE = 1980

/** The "decade" of everything older than `FIRST_DECADE`. */
const val BEFORE_DECADES = 0

/** No film is older than that (years are sent one by one to the server). */
private const val FIRST_FILM = 1870

/** Decade of `year`, by its first year. */
private fun decadeOf(year: Int): Int = if (year < FIRST_DECADE) BEFORE_DECADES else year / 10 * 10

/** All the years of a decade. */
private fun decadeYears(decade: Int): IntRange =
    if (decade == BEFORE_DECADES) FIRST_FILM until FIRST_DECADE else decade..decade + 9

/** "Années 2010", "Avant 1980". */
fun decadeLabel(decade: Int): String = if (decade == BEFORE_DECADES) tr("Avant $FIRST_DECADE", "Before $FIRST_DECADE") else tr("Années $decade", "${decade}s")

/**
 * Genres the server does not have for series, rebuilt from their tags (same table as the
 * desktop app): shown among the genres (see `genreLabel`), filtered by any of their tags.
 */
val TAG_GENRES: Map<String, List<String>> = linkedMapOf(
    "Romance" to listOf("romance", "romcom", "high school romance", "adult romance"),
    "Tranche de vie" to listOf("slice of life"),
    "École" to listOf("school", "school life", "high school", "japanese high school", "middle school"),
    "Fantasy" to listOf("fantasy", "magic", "fantasy world", "witch", "elves"),
    "Isekai" to listOf("isekai", "parallel world", "another world", "reincarnation"),
    "Surnaturel" to listOf("supernatural"),
    "Super-héros" to listOf("superhero", "super power"),
    "Policier" to listOf("crime investigation", "police procedural", "fbi"),
    "Médical" to listOf("medical", "medical drama", "hospital"),
    "Historique" to listOf("historical", "historical drama"),
    "Post-apocalyptique" to listOf("post-apocalyptic future", "dystopia"),
    "Musique" to listOf("music"),
)

/** `Random`: a new order at each request, see `LibraryQuery.pageSize`. */
enum class Sort { Name, DateAdded, Year, Rating, Runtime, Random }

/** Titles asked for at once when they cannot come page by page: in practice, the whole library. */
private const val WHOLE_LIBRARY = 10_000

/**
 * Sort and filters of a library. `reversed`: opposite of the natural direction (name A→Z, the
 * others: newest, best rated or longest first). `genres`: titles of any of them (empty: all).
 * `onlyHdr`: sorted out here, not by the server (see `Client.hdrIds`). `minRating`: lowest
 * community rating, out of 10. `decade`: its first year, or `BEFORE_DECADES`; `year`: a single
 * year of it. `shuffle`: changes each time a new random order is wanted.
 */
data class LibraryQuery(
    val sort: Sort = Sort.Name,
    val reversed: Boolean = false,
    val unplayed: Boolean = false,
    val favorites: Boolean = false,
    val only4k: Boolean = false,
    val onlyHdr: Boolean = false,
    val minRating: Int? = null,
    val decade: Int? = null,
    val year: Int? = null,
    val genres: Set<String> = emptySet(),
    val shuffle: Int = 0,
) {
    /**
     * Do the titles come all at once, rather than page by page? In random order, the server
     * shuffles again at each request: pages would repeat some titles and miss others. The HDR
     * titles are only known once the whole library has been looked through.
     */
    val inOneGo: Boolean get() = sort == Sort.Random || onlyHdr

    /** Number of titles to ask for at once, `page` in general. */
    fun pageSize(page: Int): Int = if (inOneGo) WHOLE_LIBRARY else page

    /** Number of filters in use (each genre counts, a year goes with its decade). */
    val activeFilterCount: Int
        get() = listOf(unplayed, favorites, only4k, onlyHdr, minRating != null, decade != null || year != null).count { it } + genres.size

    /** Without any filter; the sort stays. */
    fun withoutFilters() = LibraryQuery(sort = sort, reversed = reversed, shuffle = shuffle)

    /** On a decade, any year of it (`null`: all of them). */
    fun withDecade(decade: Int?) = copy(decade = decade, year = null)

    /** Production years wanted (empty: all). */
    val years: List<Int>
        get() = when {
            year != null -> listOf(year)
            decade != null -> decadeYears(decade).toList()
            else -> emptyList()
        }

    /** With `genre` added to the filter, or removed from it. */
    fun toggleGenre(genre: String) = copy(genres = if (genre in genres) genres - genre else genres + genre)
}

@Serializable
data class PlaybackInfo(val mediaSources: List<MediaSource> = emptyList(), val playSessionId: String? = null)

/** Playback quality transcoded by the server (as in the Jellyfin web app). */
data class Quality(val width: Int, val height: Int, /** Maximum total bitrate, in bits/s. */ val bitrate: Long) {
    val label: String
        get() {
            val res = when {
                width >= 3800 -> "4K"
                width >= 1900 -> "1080p"
                width >= 1200 -> "720p"
                width >= 800 -> "480p"
                else -> "${height}p"
            }
            val rate = if (bitrate >= 1_000_000) "${bitrate / 1_000_000} Mb/s" else "${bitrate / 1000} kb/s"
            return "$res · $rate"
        }

    /** Transcoding only makes sense if the quality is below the original. */
    fun needsTranscode(source: MediaSource): Boolean =
        width < (source.video?.width ?: Int.MAX_VALUE) || bitrate < (source.bitrate ?: Long.MAX_VALUE)
}

/** Qualities offered (from the best to the lightest). */
val QUALITIES = listOf(
    Quality(3840, 2160, 60_000_000),
    Quality(3840, 2160, 40_000_000),
    Quality(1920, 1080, 20_000_000),
    Quality(1920, 1080, 10_000_000),
    Quality(1920, 1080, 8_000_000),
    Quality(1280, 720, 6_000_000),
    Quality(1280, 720, 4_000_000),
    Quality(854, 480, 2_000_000),
    Quality(640, 360, 1_000_000),
    Quality(640, 360, 420_000),
)

@Serializable
data class ItemsResult(val items: List<Item> = emptyList(), val totalRecordCount: Int = 0)

/** Section detected in the video ("Intro Skipper" plugin or server-side chapters). */
@Serializable
data class MediaSegment(
    /** "Intro", "Outro", "Recap"… */
    @SerialName("Type") val kind: String = "",
    val startTicks: Long = 0,
    val endTicks: Long = 0,
) {
    val start: Double get() = startTicks / TICKS_PER_SEC
    val end: Double get() = endTicks / TICKS_PER_SEC
}

@Serializable
data class MediaSegments(val items: List<MediaSegment> = emptyList())

/** Sent to Jellyfin during playback (start, progress, stop). */
@Serializable
data class PlaybackReport(
    val itemId: String,
    val mediaSourceId: String,
    val playSessionId: String,
    val positionTicks: Long = 0,
    val isPaused: Boolean = false,
    val isMuted: Boolean = false,
    val volumeLevel: Int = 100,
    val canSeek: Boolean = true,
    val playMethod: String = "DirectStream",
)

/** What is remembered between two launches. */
@Serializable
data class Session(
    val server: String = "",
    val serverName: String = "",
    val userId: String = "",
    val userName: String = "",
    val token: String = "",
    val deviceId: String = "",
    /** Version of the user's avatar, if the server told there is one. */
    val primaryImageTag: String? = null,
) {
    val loggedIn: Boolean get() = token.isNotEmpty() && server.isNotEmpty()
}

/**
 * Preview sheets ("trickplay"): JPEGs of `tileWidth` × `tileHeight` thumbnails of
 * `width` × `height` pixels, one every `interval` ms.
 */
@Serializable
data class TrickplayInfo(
    val width: Int = 0,
    val height: Int = 0,
    val tileWidth: Int = 0,
    val tileHeight: Int = 0,
    val thumbnailCount: Int = 0,
    val interval: Int = 0,
)

/** Previews of the file `sourceId`, in the smallest width of at least 240 px (as on the desktop). */
fun Item.trickplayFor(sourceId: String): TrickplayInfo? {
    val sizes = trickplay?.get(sourceId)?.values?.filter { it.thumbnailCount > 0 && it.tileWidth > 0 && it.interval > 0 }
        ?.sortedBy { it.width } ?: return null
    return sizes.firstOrNull { it.width >= 240 } ?: sizes.lastOrNull()
}
