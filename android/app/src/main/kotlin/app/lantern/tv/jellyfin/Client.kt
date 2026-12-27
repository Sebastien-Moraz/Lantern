// Jellyfin client: sign-in (Quick Connect or password), catalogue, images,
// playback (direct stream) and playback tracking (resume, "watched").
// Same requests as the desktop app (src/jellyfin/mod.rs).
package app.lantern.tv.jellyfin

import app.lantern.tv.genreLabel
import app.lantern.tv.tr
import android.os.Build
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNamingStrategy
import kotlinx.serialization.json.add
import kotlinx.serialization.json.addJsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.putJsonArray
import kotlinx.serialization.json.putJsonObject
import kotlinx.serialization.json.put
import okhttp3.Call
import okhttp3.Callback
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import java.io.IOException
import java.util.UUID
import java.util.concurrent.TimeUnit
import kotlin.coroutines.resume

private const val CLIENT_NAME = "Lantern"
private val CLIENT_VERSION get() = app.lantern.tv.BuildConfig.VERSION_NAME

/** Fields requested for lists (posters, progress): without the overviews. */
private const val LIST_FIELDS = "PrimaryImageAspectRatio,ChildCount"

/** For the HDR filter: the files too, far heavier. */
private const val HDR_FIELDS = "$LIST_FIELDS,MediaSources"

/** Titles asked for at once with `HDR_FIELDS`. */
private const val HDR_BATCH = 200

/** Rows of the home page: the focused card shows its overview. */
private const val HOME_FIELDS = "PrimaryImageAspectRatio,ChildCount,Genres,Overview"
private const val DETAIL_FIELDS =
    "PrimaryImageAspectRatio,ChildCount,RecursiveItemCount,Overview,Genres,MediaSources,OfficialRating,Trickplay,Path,People,RemoteTrailers,Chapters"

private const val MIB = 1L shl 20

/** Collections queried at the same time when looking for those of a film. */
private const val COLLECTION_BATCH = 6

/**
 * The titles from `start` on (`limit` of them) of a playlist, in its order. A title listed
 * twice is kept once: the grids tell titles apart by their id.
 */
private fun playlistPage(all: List<Item>, start: Int, limit: Int): ItemsResult {
    val titles = all.distinctBy { it.id }
    return ItemsResult(items = titles.drop(start).take(limit), totalRecordCount = titles.size)
}

/**
 * Byte ranges of a file of `size` bytes that mpv reads to start at `at` seconds: the header,
 * the end (MKV index) and around the resume position (as `warm_up` on the desktop).
 */
internal fun warmUpRanges(size: Long, duration: Double, at: Double): List<LongRange> {
    val pos = if (duration > 0) (size * (at / duration).coerceIn(0.0, 1.0)).toLong() else 0L
    // the position is estimated at the average bitrate, which varies along the film:
    // margin of about ±40 s of video
    val perSecond = if (duration > 0) (size / duration).toLong() else MIB
    val margin = (perSecond * 40).coerceIn(8 * MIB, 48 * MIB)
    return listOf(
        0L..minOf(4 * MIB, size - 1),
        maxOf(size - 16 * MIB, 0L)..size - 1,
        maxOf(pos - margin, 0L)..minOf(pos + margin, size - 1),
    )
}

/** Accents, once a text is decomposed (NFD): removed to sort while ignoring them. */
private val MARKS = Regex("\\p{Mn}+")

/** Jellyfin's JSON: PascalCase fields, unknown ones ignored, `null` read as the default. */
@OptIn(ExperimentalSerializationApi::class)
val JSON = Json {
    ignoreUnknownKeys = true
    coerceInputValues = true
    explicitNulls = false
    encodeDefaults = true
    namingStrategy = JsonNamingStrategy { _, _, name -> name.replaceFirstChar { it.uppercase() } }
}

class JellyfinException(message: String, val unauthorized: Boolean = false) : Exception(message)

/** Entered address → base URL: adds `http://` if missing, removes the trailing `/`. */
fun normalizeServer(input: String): String {
    val s = input.trim().trimEnd('/')
    return if (s.contains("://")) s else "http://$s"
}

/**
 * URL of the user's avatar, on the account's own server (which answers 404 when the user
 * has none). `null` without a user. As `Session::user_image_url` on the desktop.
 */
fun userAvatarUrl(session: Session, maxWidth: Int = 200): String? {
    if (session.server.isEmpty() || session.userId.isEmpty()) return null
    val base = "${session.server}/Users/${session.userId}/Images/Primary?maxWidth=$maxWidth&quality=90&format=Jpg"
    return session.primaryImageTag?.let { "$base&tag=$it" } ?: base
}

fun randomId(): String = UUID.randomUUID().toString().replace("-", "")

internal val http: OkHttpClient = OkHttpClient.Builder()
    .connectTimeout(5, TimeUnit.SECONDS)
    .readTimeout(30, TimeUnit.SECONDS)
    .build()

private val JSON_TYPE = "application/json".toMediaType()

/** All requests are suspending and run on the I/O threads. */
class Client(val session: Session) {
    private fun url(path: String) = session.server + path

    /** Jellyfin identification header (client, device, token). */
    internal fun authHeader(): String {
        val device = Build.MODEL?.replace("\"", "")?.takeIf { it.isNotBlank() } ?: "Android TV"
        val base = "MediaBrowser Client=\"$CLIENT_NAME\", Device=\"$device\", " +
            "DeviceId=\"${session.deviceId}\", Version=\"$CLIENT_VERSION\""
        return if (session.token.isEmpty()) base else "$base, Token=\"${session.token}\""
    }

    /** Sends the request; returns the body, or throws with the server's answer. */
    @PublishedApi
    internal suspend fun call(
        method: String,
        path: String,
        query: List<Pair<String, String>> = emptyList(),
        body: String? = null,
    ): String = withContext(Dispatchers.IO) {
        val target = try {
            url(path).toHttpUrl().newBuilder().apply { query.forEach { (k, v) -> addQueryParameter(k, v) } }.build()
        } catch (e: IllegalArgumentException) {
            throw JellyfinException(tr("adresse du serveur invalide", "invalid server address"))
        }
        val payload = when {
            body != null -> body.toRequestBody(JSON_TYPE)
            method == "POST" -> ByteArray(0).toRequestBody(null)
            else -> null
        }
        val request = Request.Builder().url(target).header("Authorization", authHeader()).method(method, payload).build()
        try {
            http.newCall(request).execute().use { resp ->
                val text = resp.body.string()
                when {
                    resp.isSuccessful -> text
                    resp.code == 401 -> throw JellyfinException(tr("session expirée ou révoquée", "session expired or revoked"), unauthorized = true)
                    else -> {
                        val detail = text.take(200).trim()
                        throw JellyfinException(tr("erreur HTTP ${resp.code}", "error HTTP ${resp.code}") + if (detail.isEmpty()) "" else " — $detail")
                    }
                }
            }
        } catch (e: java.io.IOException) {
            throw JellyfinException(tr("serveur injoignable (${e.message ?: e.javaClass.simpleName})", "server unreachable (${e.message ?: e.javaClass.simpleName})"))
        }
    }

    private suspend inline fun <reified T> get(path: String, vararg query: Pair<String, String>): T =
        decode(call("GET", path, query.toList()))

    /** Off the main thread: a record with all its fields takes a moment to read on a TV box. */
    private suspend inline fun <reified T> decode(text: String): T = withContext(Dispatchers.Default) {
        try {
            JSON.decodeFromString<T>(text)
        } catch (e: Exception) {
            throw JellyfinException(tr("réponse illisible du serveur", "unreadable answer from the server"))
        }
    }

    /** A sheet of previews (JPEG), see `TrickplayInfo`. */
    suspend fun trickplaySheet(itemId: String, sourceId: String, width: Int, index: Int): ByteArray = withContext(Dispatchers.IO) {
        val request = Request.Builder()
            .url(url("/Videos/$itemId/Trickplay/$width/$index.jpg?mediaSourceId=$sourceId"))
            .header("Authorization", authHeader())
            .build()
        try {
            http.newCall(request).execute().use { resp ->
                if (!resp.isSuccessful) throw JellyfinException(tr("erreur HTTP ${resp.code}", "error HTTP ${resp.code}"))
                resp.body.bytes()
            }
        } catch (e: java.io.IOException) {
            throw JellyfinException(tr("serveur injoignable (${e.message ?: e.javaClass.simpleName})", "server unreachable (${e.message ?: e.javaClass.simpleName})"))
        }
    }

    /** The same client, signed in with this authentication result. */
    fun withAuth(auth: AuthResult, serverName: String) = Client(
        session.copy(userId = auth.user.id, userName = auth.user.name, token = auth.accessToken, serverName = serverName,
            primaryImageTag = auth.user.primaryImageTag),
    )

    // ------------------------------------------------------------ sign-in

    suspend fun publicInfo(): PublicInfo = get("/System/Info/Public")

    suspend fun quickConnectEnabled(): Boolean = runCatching { get<Boolean>("/QuickConnect/Enabled") }.getOrDefault(false)

    /** Starts Quick Connect: the code is to be approved from a device already signed in. */
    suspend fun quickConnectStart(): QuickConnect = decode(call("POST", "/QuickConnect/Initiate", body = "{}"))

    /** `true` once the code has been approved. */
    suspend fun quickConnectCheck(secret: String): Boolean =
        get<QuickConnect>("/QuickConnect/Connect", "secret" to secret).authenticated

    suspend fun quickConnectFinish(secret: String): AuthResult = decode(
        call("POST", "/Users/AuthenticateWithQuickConnect", body = buildJsonObject { put("Secret", secret) }.toString()),
    )

    suspend fun loginPassword(user: String, password: String): AuthResult = decode(
        call(
            "POST",
            "/Users/AuthenticateByName",
            body = buildJsonObject {
                put("Username", user)
                put("Pw", password)
            }.toString(),
        ),
    )

    /** Server-side logout (the token is no longer valid). */
    suspend fun logout() {
        runCatching { call("POST", "/Sessions/Logout") }
    }

    /** The signed-in user, as the server knows it now. */
    suspend fun currentUser(): User = get("/Users/${session.userId}")

    // ------------------------------------------------------------ catalogue

    private val user get() = session.userId

    /** The user's libraries (Films, Series…). */
    suspend fun views(): List<Item> = get<ItemsResult>("/UserViews", "userId" to user).items

    /** Currently being watched ("Reprendre"). */
    suspend fun resume(limit: Int): List<Item> = get<ItemsResult>(
        "/UserItems/Resume",
        "userId" to user, "limit" to "$limit", "fields" to HOME_FIELDS, "mediaTypes" to "Video",
    ).items

    /** Next episodes of the series in progress ("À suivre"). */
    suspend fun nextUp(limit: Int): List<Item> = get<ItemsResult>(
        "/Shows/NextUp",
        "userId" to user, "limit" to "$limit", "fields" to HOME_FIELDS, "enableResumable" to "false",
    ).items

    /** Latest additions to a library. */
    suspend fun latest(libraryId: String, limit: Int): List<Item> = get(
        "/Items/Latest",
        "userId" to user, "parentId" to libraryId, "limit" to "$limit", "fields" to HOME_FIELDS,
    )

    /** The user's favorite films and series, by name. */
    suspend fun favorites(limit: Int): List<Item> = get<ItemsResult>(
        "/Items",
        "userId" to user, "isFavorite" to "true", "includeItemTypes" to "Movie,Series", "recursive" to "true",
        "sortBy" to "SortName", "sortOrder" to "Ascending", "limit" to "$limit", "fields" to HOME_FIELDS,
    ).items

    /** Item types listed in a library. */
    internal fun libraryTypes(library: Item) = when (library.collectionType) {
        "movies" -> "Movie"
        "tvshows" -> "Series"
        "boxsets" -> "BoxSet"
        "playlists" -> "Playlist"
        else -> "Movie,Series,Video,Folder,BoxSet"
    }

    /**
     * Can the titles of a library be filtered by resolution? The server only looks at the files
     * of the titles themselves: a series or a collection has none, nothing would be left.
     */
    fun hasResolutionFilter(library: Item): Boolean = "Movie" in libraryTypes(library)

    /**
     * Contents of a library, with the sort and the filters of `query`. A playlist keeps its
     * own order, without sort nor filters.
     */
    suspend fun library(library: Item, start: Int, limit: Int, query: LibraryQuery = LibraryQuery()): ItemsResult {
        if (library.kind == "Playlist") {
            val all = get<ItemsResult>("/Playlists/${library.id}/Items", "userId" to user, "fields" to LIST_FIELDS).items
            return playlistPage(all, start, limit)
        }
        val (sortBy, naturalAscending) = when (query.sort) {
            Sort.Name -> "SortName" to true
            Sort.DateAdded -> "DateCreated,SortName" to false
            Sort.Year -> "ProductionYear,PremiereDate,SortName" to false
            Sort.Rating -> "CommunityRating,SortName" to false
            Sort.Runtime -> "Runtime,SortName" to false
            // (HDR titles come in batches: shuffled once they are all there)
            Sort.Random -> (if (query.onlyHdr) "SortName" else "Random") to true
        }
        val ascending = naturalAscending != query.reversed
        val types = libraryTypes(library)
        val params = mutableListOf(
            "userId" to user, "parentId" to library.id, "includeItemTypes" to types,
            // a collection links to its titles: they are its children, not its descendants
            "recursive" to "${library.kind != "BoxSet"}", "sortBy" to sortBy, "sortOrder" to if (ascending) "Ascending" else "Descending",
            "enableTotalRecordCount" to "true",
        )
        if (query.unplayed) params += "isPlayed" to "false"
        if (query.favorites) params += "isFavorite" to "true"
        if (query.only4k) params += "is4K" to "true"
        query.minRating?.let { params += "minCommunityRating" to "$it" }
        if (query.years.isNotEmpty()) params += "years" to query.years.joinToString(",")
        // Any of the genres (Jellyfin reads "|" as "or"), any of their tags for those rebuilt from
        // tags. (With both kinds, the server wants one of the genres and one of the tags.)
        val (fromTags, genres) = query.genres.partition { types == "Series" && it in TAG_GENRES }
        if (genres.isNotEmpty()) params += "genres" to genres.joinToString("|")
        if (fromTags.isNotEmpty()) params += "tags" to fromTags.flatMap { TAG_GENRES.getValue(it) }.joinToString("|")
        if (query.onlyHdr) {
            val found = hdrTitles(params).let { if (query.sort == Sort.Random) it.shuffled() else it }
            return ItemsResult(items = found.drop(start).take(limit), totalRecordCount = found.size)
        }
        params += listOf("fields" to LIST_FIELDS, "startIndex" to "$start", "limit" to "$limit")
        return get("/Items", *params.toTypedArray())
    }

    /**
     * The HDR titles among all those of the `/Items` request `query`. That request has no HDR
     * filter (checked in Jellyfin 10.10: `isHd` and `is4K` only, an unknown parameter is
     * ignored): the files of every title are looked at here, batch by batch.
     */
    private suspend fun hdrTitles(query: List<Pair<String, String>>): List<Item> {
        val found = mutableListOf<Item>()
        var seen = 0
        while (true) {
            val batch = query + listOf("fields" to HDR_FIELDS, "startIndex" to "$seen", "limit" to "$HDR_BATCH")
            val page = get<ItemsResult>("/Items", *batch.toTypedArray())
            seen += page.items.size
            // (as light as in any list once sorted out)
            page.items.filter { it.isHdr }.mapTo(found) { it.copy(mediaSources = emptyList()) }
            if (page.items.isEmpty() || seen >= page.totalRecordCount) return found
        }
    }

    /** The titles `ids`, as a library lists them. */
    suspend fun items(ids: List<String>): List<Item> = get<ItemsResult>(
        "/Items",
        "userId" to user, "ids" to ids.joinToString(","), "fields" to LIST_FIELDS,
    ).items

    /** Genres and years of a library, with the genres the series only have as tags (Romance, Isekai…). */
    suspend fun libraryFilters(library: Item): QueryFilters {
        if (library.kind == "Playlist") return QueryFilters() // (no filters on a playlist)
        val types = libraryTypes(library)
        val filters = get<QueryFilters>("/Items/Filters", "userId" to user, "parentId" to library.id, "includeItemTypes" to types)
        val genres = filters.genres.toMutableList()
        if (types == "Series") {
            for ((name, wanted) in TAG_GENRES) {
                val present = filters.tags.any { t -> wanted.any { it.equals(t, ignoreCase = true) } }
                if (present && name !in genres && genreLabel(name) !in genres) genres += name
            }
        }
        // alphabetical, accents ignored ("École" between "Drame" and "Fantasy")
        val sorted = genres.sortedBy { java.text.Normalizer.normalize(genreLabel(it).lowercase(), java.text.Normalizer.Form.NFD).replace(MARKS, "") }
        return filters.copy(genres = sorted)
    }

    /**
     * Collections (sagas) the film `itemId` belongs to. Jellyfin has no request for that,
     * and a collection is not an ancestor of its films (it only links to them): the
     * contents of each collection are looked through.
     */
    suspend fun collectionsOf(itemId: String): List<Item> = coroutineScope {
        val all = get<ItemsResult>(
            "/Items",
            "userId" to user, "includeItemTypes" to "BoxSet", "recursive" to "true",
            "sortBy" to "SortName", "fields" to LIST_FIELDS,
        ).items
        all.chunked(COLLECTION_BATCH).flatMap { batch ->
            batch.map { collection ->
                async {
                    // (one that cannot be read does not hide the others)
                    val titles = try {
                        get<ItemsResult>("/Items", "userId" to user, "parentId" to collection.id).items
                    } catch (e: JellyfinException) {
                        emptyList()
                    }
                    collection.takeIf { titles.any { it.id == itemId } }
                }
            }.awaitAll().filterNotNull()
        }
    }

    /** Episode that follows `episode` in the series (next season included). */
    suspend fun nextEpisode(episode: Item): Item? {
        val series = episode.seriesId ?: return null
        val items = get<ItemsResult>(
            "/Shows/$series/Episodes",
            "userId" to user, "adjacentTo" to episode.id, "fields" to LIST_FIELDS,
        ).items
        val pos = items.indexOfFirst { it.id == episode.id }
        return if (pos >= 0) items.getOrNull(pos + 1) else null
    }

    /** Next episode to watch in a series ("Reprendre S01E06"). */
    suspend fun seriesNextUp(seriesId: String): Item? = get<ItemsResult>(
        "/Shows/NextUp",
        "userId" to user, "seriesId" to seriesId, "limit" to "1", "fields" to LIST_FIELDS,
    ).items.firstOrNull()

    /** Intro, credits, recap… detected by the server, sorted by start. */
    suspend fun mediaSegments(itemId: String): List<MediaSegment> = get<MediaSegments>(
        "/MediaSegments/$itemId",
        "includeSegmentTypes" to "Intro", "includeSegmentTypes" to "Outro", "includeSegmentTypes" to "Recap",
    ).items.sortedBy { it.startTicks }

    /** Full record of an item (with its files and tracks). */
    suspend fun item(id: String): Item = get("/Items/$id", "userId" to user, "fields" to DETAIL_FIELDS)

    suspend fun seasons(seriesId: String): List<Item> =
        get<ItemsResult>("/Shows/$seriesId/Seasons", "userId" to user, "fields" to LIST_FIELDS).items

    suspend fun episodes(seriesId: String, seasonId: String): List<Item> = get<ItemsResult>(
        "/Shows/$seriesId/Episodes",
        "userId" to user, "seasonId" to seasonId, "fields" to "PrimaryImageAspectRatio,ChildCount,Overview",
    ).items

    /** Search for films, series and episodes. */
    suspend fun search(term: String, limit: Int): List<Item> = get<ItemsResult>(
        "/Items",
        "userId" to user, "searchTerm" to term, "includeItemTypes" to "Movie,Series,Episode",
        "recursive" to "true", "limit" to "$limit", "fields" to LIST_FIELDS,
    ).items

    /** Search for actors, directors… by name. */
    suspend fun searchPeople(term: String, limit: Int): List<Person> = get<ItemsResult>(
        "/Persons",
        "searchTerm" to term, "limit" to "$limit", "userId" to user,
    ).items.distinctBy { it.id }.map { Person(id = it.id, name = it.name, kind = it.kind, primaryImageTag = it.imageTags["Primary"]) }

    /** Titles close to `itemId`, films and series alike. */
    suspend fun similar(itemId: String, limit: Int): List<Item> = get<ItemsResult>(
        "/Items/$itemId/Similar",
        "userId" to user, "limit" to "$limit", "fields" to LIST_FIELDS,
    ).items.distinctBy { it.id }

    /** Films and series of the catalogue a person took part in, newest first. */
    suspend fun personItems(personId: String): List<Item> = get<ItemsResult>(
        "/Items",
        "userId" to user, "personIds" to personId, "includeItemTypes" to "Movie,Series",
        "recursive" to "true", "sortBy" to "ProductionYear,SortName", "sortOrder" to "Descending",
        "fields" to LIST_FIELDS,
    ).items

    suspend fun setPlayed(itemId: String, played: Boolean) {
        call(if (played) "POST" else "DELETE", "/UserPlayedItems/$itemId", listOf("userId" to user))
    }

    /** Adds an item to the user's favorites, or removes it. */
    suspend fun setFavorite(itemId: String, favorite: Boolean) {
        call(if (favorite) "POST" else "DELETE", "/UserFavoriteItems/$itemId", listOf("userId" to user))
    }

    // ------------------------------------------------------------ images

    private fun imageUrl(itemId: String, kind: String, tag: String?, maxWidth: Int): String {
        val format = if (kind == "Logo") "Png" else "Jpg"
        val base = url("/Items/$itemId/Images/$kind?maxWidth=$maxWidth&quality=90&format=$format")
        return if (tag != null) "$base&tag=$tag" else base
    }

    /** Portrait of an actor or a director. */
    fun personUrl(person: Person, maxWidth: Int = 200): String? =
        person.primaryImageTag?.let { imageUrl(person.id, "Primary", it, maxWidth) }

    /** Portrait poster; an episode shows the poster of its series. */
    fun posterUrl(item: Item, maxWidth: Int = 320): String? {
        val seriesId = item.seriesId
        if (item.kind == "Episode" && seriesId != null && item.seriesPrimaryImageTag != null) {
            return imageUrl(seriesId, "Primary", item.seriesPrimaryImageTag, maxWidth)
        }
        return item.imageTags["Primary"]?.let { imageUrl(item.id, "Primary", it, maxWidth) }
    }

    /** Landscape image of a card: the still of an episode, otherwise the backdrop. */
    fun landscapeUrl(item: Item, maxWidth: Int = 480): String? {
        if (item.kind == "Episode") {
            item.imageTags["Primary"]?.let { return imageUrl(item.id, "Primary", it, maxWidth) }
        }
        item.imageTags["Thumb"]?.let { return imageUrl(item.id, "Thumb", it, maxWidth) }
        return backdropUrl(item, maxWidth) ?: posterUrl(item, maxWidth)
    }

    /** Wide background image, inherited from the series for an episode. */
    fun backdropUrl(item: Item, maxWidth: Int = 1280): String? {
        item.backdropImageTags.firstOrNull()?.let { return imageUrl(item.id, "Backdrop", it, maxWidth) }
        val parent = item.parentBackdropItemId ?: return null
        return item.parentBackdropImageTags.firstOrNull()?.let { imageUrl(parent, "Backdrop", it, maxWidth) }
    }

    /** Logo (stylised title, transparent), inherited from the series for an episode. */
    fun logoUrl(item: Item, maxWidth: Int = 500): String? {
        item.imageTags["Logo"]?.let { return imageUrl(item.id, "Logo", it, maxWidth) }
        val parent = item.parentLogoItemId ?: return null
        return item.parentLogoImageTag?.let { imageUrl(parent, "Logo", it, maxWidth) }
    }

    // ------------------------------------------------------------ playback

    /** URL of the direct stream (original file, no transcoding): played by mpv. */
    fun streamUrl(itemId: String, mediaSourceId: String, playSessionId: String): String = url(
        "/Videos/$itemId/stream?static=true&mediaSourceId=$mediaSourceId&playSessionId=$playSessionId" +
            "&deviceId=${session.deviceId}&api_key=${session.token}",
    )

    /**
     * Makes the server read, ahead of time, the parts of the file mpv needs to start: the
     * first read of a file on the server's disk takes seconds. The three ranges are read at
     * the same time and thrown away. Cancelling the coroutine stops the reads at once;
     * errors are ignored. `sourceId`: version to read (see `Item.source`).
     */
    suspend fun warmUp(item: Item, at: Double, sourceId: String? = null) {
        val source = item.source(sourceId) ?: return
        val size = source.size?.takeIf { it > 0 } ?: return
        val target = url("/Videos/${item.id}/stream?static=true&mediaSourceId=${source.id}").toHttpUrlOrNull() ?: return
        coroutineScope {
            for (range in warmUpRanges(size, item.runtimeSecs ?: 0.0, at)) {
                val request = Request.Builder().url(target)
                    .header("Authorization", authHeader())
                    .header("Range", "bytes=${range.first}-${range.last}")
                    .build()
                launch { drain(request) }
            }
        }
    }

    /** Reads an answer to a range request to its end, keeping nothing. */
    private suspend fun drain(request: Request) = suspendCancellableCoroutine { done ->
        val call = http.newCall(request)
        done.invokeOnCancellation { call.cancel() }
        call.enqueue(object : Callback {
            override fun onFailure(call: Call, e: IOException) = done.resume(Unit)

            override fun onResponse(call: Call, response: Response) {
                try {
                    response.use {
                        // (a server ignoring the range would send the whole film)
                        if (it.code != 206) return@use
                        val stream = it.body.byteStream()
                        val buffer = ByteArray(256 shl 10)
                        while (!call.isCanceled() && stream.read(buffer) >= 0) {}
                    }
                } catch (e: IOException) {
                    // only a warm-up: playback does without it
                } finally {
                    done.resume(Unit)
                }
            }
        })
    }

    /** URL of a subtitle delivered as a separate file. */
    fun subtitleUrl(itemId: String, mediaSourceId: String, stream: MediaStream): String {
        val format = when (stream.codec) {
            "ass", "ssa" -> "ass"
            "webvtt", "vtt" -> "vtt"
            else -> "srt"
        }
        return url("/Videos/$itemId/$mediaSourceId/Subtitles/${stream.index}/0/Stream.$format?api_key=${session.token}")
    }

    /** Full URL (for mpv) of a server path, with the token if it is not already there. */
    fun absoluteUrl(path: String): String {
        val lower = path.lowercase()
        if ("apikey=" in lower || "api_key=" in lower) return url(path)
        return url(path) + (if ('?' in path) "&" else "?") + "api_key=${session.token}"
    }

    /**
     * Asks the server for a transcoded stream (HLS, H.264, SDR) limited to `quality`,
     * starting at `start` seconds. Text subtitles are delivered as separate files; the
     * subtitle `burn` (an image subtitle) is drawn into the picture by the server.
     * Returns the source (with its `transcodingUrl`) and the play session.
     */
    suspend fun transcodeInfo(
        itemId: String,
        mediaSourceId: String,
        quality: Quality,
        start: Double,
        audio: Int?,
        burn: Int?,
    ): Pair<MediaSource, String> {
        val body = buildJsonObject {
            put("UserId", user)
            put("MediaSourceId", mediaSourceId)
            put("MaxStreamingBitrate", quality.bitrate)
            put("StartTimeTicks", (start * TICKS_PER_SEC).toLong())
            put("EnableDirectPlay", false)
            put("EnableDirectStream", false)
            put("EnableTranscoding", true)
            put("AllowVideoStreamCopy", false)
            put("AllowAudioStreamCopy", true)
            audio?.let { put("AudioStreamIndex", it) }
            burn?.let { put("SubtitleStreamIndex", it) }
            putJsonObject("DeviceProfile") {
                put("MaxStreamingBitrate", quality.bitrate)
                putJsonArray("DirectPlayProfiles") {}
                putJsonArray("TranscodingProfiles") {
                    addJsonObject {
                        put("Container", "ts")
                        put("Type", "Video")
                        put("VideoCodec", "h264")
                        put("AudioCodec", "aac,mp3,ac3,eac3")
                        put("Protocol", "hls")
                        put("Context", "Streaming")
                        put("MaxAudioChannels", "6")
                        put("BreakOnNonKeyFrames", true)
                        put("MinSegments", 1)
                    }
                }
                putJsonArray("CodecProfiles") {
                    addJsonObject {
                        put("Type", "Video")
                        put("Codec", "h264")
                        putJsonArray("Conditions") {
                            fun condition(kind: String, property: String, value: String) = addJsonObject {
                                put("Condition", kind)
                                put("Property", property)
                                put("Value", value)
                                put("IsRequired", false)
                            }
                            condition("LessThanEqual", "Height", "${quality.height}")
                            condition("LessThanEqual", "Width", "${quality.width}")
                            // transcoded stream always in SDR: the server converts HDR
                            condition("EqualsAny", "VideoRangeType", "SDR")
                        }
                    }
                }
                putJsonArray("SubtitleProfiles") {
                    for (format in listOf("srt", "subrip", "ass", "ssa", "vtt")) {
                        addJsonObject {
                            put("Format", format)
                            put("Method", "External")
                        }
                    }
                }
            }
        }
        val info: PlaybackInfo = decode(call("POST", "/Items/$itemId/PlaybackInfo", listOf("userId" to user), body.toString()))
        val source = info.mediaSources.firstOrNull() ?: throw JellyfinException(tr("aucune source", "no source"))
        if (source.transcodingUrl == null) throw JellyfinException(tr("le serveur refuse de transcoder ce fichier", "the server refuses to transcode this file"))
        return source to info.playSessionId.orEmpty()
    }

    /** Stops the transcoding in progress on the server (frees the server's CPU). */
    suspend fun stopTranscoding(playSessionId: String) {
        runCatching {
            call("DELETE", "/Videos/ActiveEncodings", listOf("deviceId" to session.deviceId, "playSessionId" to playSessionId))
        }
    }

    suspend fun reportStart(r: PlaybackReport) = report("/Sessions/Playing", r)
    suspend fun reportProgress(r: PlaybackReport) = report("/Sessions/Playing/Progress", r)
    suspend fun reportStopped(r: PlaybackReport) = report("/Sessions/Playing/Stopped", r)

    /** Tells the server this session can be driven from another client ("Lire sur…"). */
    suspend fun reportCapabilities() {
        val body = buildJsonObject {
            putJsonArray("PlayableMediaTypes") { add("Video") }
            putJsonArray("SupportedCommands") { listOf("PlayState", "Play", "PlayNext").forEach { add(it) } }
            put("SupportsMediaControl", true)
            put("SupportsPersistentIdentifier", true)
        }
        call("POST", "/Sessions/Capabilities/Full", body = body.toString())
    }

    /** SyncPlay groups open on the server. */
    suspend fun syncPlayGroups(): List<SyncPlayGroup> = get("/SyncPlay/List")

    /** Sends a request about the group this session is in (or is to join, create). */
    suspend fun syncPlay(request: SyncPlayRequest) {
        call("POST", request.path, body = request.body?.toString())
    }

    /** The server's clock (see `clockSample`). */
    suspend fun utcTime(): UtcTime = get("/GetUtcTime")

    private suspend fun report(path: String, r: PlaybackReport) {
        call("POST", path, body = JSON.encodeToString(PlaybackReport.serializer(), r))
    }
}
