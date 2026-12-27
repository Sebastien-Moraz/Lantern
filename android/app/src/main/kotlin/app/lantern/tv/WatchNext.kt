// The "Continue watching" row of the TV's own home screen (Android's "Watch Next"): what
// is in progress and the next episodes, each opening its playback in Lantern.
package app.lantern.tv

import android.content.ContentUris
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.media.tv.TvContract
import android.media.tv.TvContract.WatchNextPrograms
import android.net.Uri
import android.util.Log
import app.lantern.tv.jellyfin.Client
import app.lantern.tv.jellyfin.Item
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/** Titles offered to the TV's home screen. */
private const val MAX_ENTRIES = 10

/** A title of the row. `started`: in progress; otherwise the next episode of a series. */
data class WatchNextEntry(val item: Item, val started: Boolean)

/**
 * What the row shows: the titles in progress first, then the next episodes, a series
 * only once (the episode in progress wins over the next one).
 */
fun watchNextEntries(resume: List<Item>, nextUp: List<Item>): List<WatchNextEntry> =
    (resume.map { WatchNextEntry(it, true) } + nextUp.map { WatchNextEntry(it, false) })
        .filter { it.item.kind == "Movie" || it.item.kind == "Episode" }
        .distinctBy { it.item.seriesId ?: it.item.id }
        .take(MAX_ENTRIES)

/** The item id of a link of the row (`lantern://play/<id>`), `null` for anything else. */
fun playLinkId(link: String?): String? =
    link?.removePrefix("lantern://play/")?.takeIf { it != link && it.matches(Regex("[0-9a-fA-F-]{32,36}")) }

object WatchNext {
    /** A program already in the row. */
    private class Row(val id: Long, val browsable: Boolean, val position: Long)

    private val lock = Mutex()

    /** What was last written for each item: the same again is not written. */
    private val written = HashMap<String, ContentValues>()

    /** Asks the server for what is in progress, then updates the row. */
    suspend fun refresh(context: Context, client: Client) {
        if (!client.session.loggedIn) return
        val (resume, nextUp) = try {
            coroutineScope {
                val resume = async { client.resume(12) }
                val nextUp = async { client.nextUp(12) }
                resume.await() to nextUp.await()
            }
        } catch (e: app.lantern.tv.jellyfin.JellyfinException) {
            return // (the row stays as it is)
        }
        update(context, client, resume, nextUp)
    }

    /** Puts the row in the state of the catalogue. Never fails: the row is only a convenience. */
    suspend fun update(context: Context, client: Client, resume: List<Item>, nextUp: List<Item>) = withContext(Dispatchers.IO) {
        lock.withLock {
            // (the account was changed meanwhile: its titles no longer belong there)
            if (App.client !== client) return@withLock
            guarded {
                val rows = rows(context).toMutableMap()
                for (entry in watchNextEntries(resume, nextUp)) {
                    val row = rows.remove(entry.item.id)
                    val values = values(client, entry)
                    if (row != null && row.browsable && written[entry.item.id] == values) continue
                    val plain = ContentValues(values)
                    when {
                        row == null -> {
                            values.put(WatchNextPrograms.COLUMN_LAST_ENGAGEMENT_TIME_UTC_MILLIS, System.currentTimeMillis())
                            context.contentResolver.insert(WatchNextPrograms.CONTENT_URI, values)
                        }
                        // taken out of the row by the user: comes back only once watched further
                        !row.browsable && row.position == entry.position -> {}
                        else -> {
                            if (row.position != entry.position) {
                                values.put(WatchNextPrograms.COLUMN_LAST_ENGAGEMENT_TIME_UTC_MILLIS, System.currentTimeMillis())
                            }
                            if (row.browsable) {
                                context.contentResolver.update(uri(row), values, null, null)
                            } else {
                                // (an app may not make a program visible again: a new one takes its place)
                                context.contentResolver.delete(uri(row), null, null)
                                context.contentResolver.insert(WatchNextPrograms.CONTENT_URI, values)
                            }
                        }
                    }
                    written[entry.item.id] = plain
                }
                // finished, or no longer among the titles in progress
                for (row in rows.values) context.contentResolver.delete(uri(row), null, null)
            }
        }
    }

    /** Empties the row (signed out, other account). */
    suspend fun clear(context: Context) = withContext(Dispatchers.IO) {
        lock.withLock {
            written.clear()
            guarded { for (row in rows(context).values) context.contentResolver.delete(uri(row), null, null) }
        }
    }

    /** (A device without the row, or that refuses it, must not disturb the app.) */
    private fun guarded(block: () -> Unit) {
        runCatching(block).onFailure { Log.w("LanternWatchNext", "row not updated", it) }
    }

    private fun uri(row: Row): Uri = ContentUris.withAppendedId(WatchNextPrograms.CONTENT_URI, row.id)

    private val WatchNextEntry.position: Long get() = (item.resumeSecs * 1000).toLong()

    /** This app's programs (the system gives no others), by item id. */
    private fun rows(context: Context): Map<String, Row> {
        val columns = arrayOf(
            WatchNextPrograms._ID,
            WatchNextPrograms.COLUMN_INTERNAL_PROVIDER_ID,
            WatchNextPrograms.COLUMN_BROWSABLE,
            WatchNextPrograms.COLUMN_LAST_PLAYBACK_POSITION_MILLIS,
        )
        return buildMap {
            context.contentResolver.query(WatchNextPrograms.CONTENT_URI, columns, null, null, null)?.use { c ->
                while (c.moveToNext()) put(c.getString(1).orEmpty(), Row(c.getLong(0), c.getInt(2) != 0, c.getLong(3)))
            }
        }
    }

    private fun values(client: Client, entry: WatchNextEntry) = ContentValues().apply {
        val item = entry.item
        val episode = item.kind == "Episode"
        put(WatchNextPrograms.COLUMN_INTERNAL_PROVIDER_ID, item.id)
        put(
            WatchNextPrograms.COLUMN_TYPE,
            if (episode) TvContract.PreviewPrograms.TYPE_TV_EPISODE else TvContract.PreviewPrograms.TYPE_MOVIE,
        )
        put(
            WatchNextPrograms.COLUMN_WATCH_NEXT_TYPE,
            if (entry.started) WatchNextPrograms.WATCH_NEXT_TYPE_CONTINUE else WatchNextPrograms.WATCH_NEXT_TYPE_NEXT,
        )
        put(WatchNextPrograms.COLUMN_TITLE, item.seriesName?.takeIf { episode } ?: item.name)
        if (episode) {
            put(WatchNextPrograms.COLUMN_EPISODE_TITLE, item.name)
            item.parentIndexNumber?.let { put(WatchNextPrograms.COLUMN_SEASON_DISPLAY_NUMBER, "$it") }
            item.indexNumber?.let { put(WatchNextPrograms.COLUMN_EPISODE_DISPLAY_NUMBER, "$it") }
        }
        put(WatchNextPrograms.COLUMN_SHORT_DESCRIPTION, item.overview.orEmpty())
        client.landscapeUrl(item, 640)?.let {
            put(WatchNextPrograms.COLUMN_POSTER_ART_URI, it)
            put(WatchNextPrograms.COLUMN_POSTER_ART_ASPECT_RATIO, TvContract.PreviewPrograms.ASPECT_RATIO_16_9)
        }
        put(WatchNextPrograms.COLUMN_LAST_PLAYBACK_POSITION_MILLIS, entry.position)
        item.runtimeSecs?.let { put(WatchNextPrograms.COLUMN_DURATION_MILLIS, (it * 1000).toLong()) }
        val open = Intent(Intent.ACTION_VIEW, Uri.parse("lantern://play/${item.id}"))
            .setClassName(BuildConfig.APPLICATION_ID, MainActivity::class.java.name)
        put(WatchNextPrograms.COLUMN_INTENT_URI, open.toUri(Intent.URI_INTENT_SCHEME))
    }
}
