// Previews shown above the progress bar while seeking (Jellyfin's "trickplay"), as on
// the desktop (`src/player/trickplay.rs`).
//
// The server gives JPEG sheets of 10 × 10 thumbnails. A whole sheet, decoded, weighs
// 23 MB: only the JPEGs are kept (≈ 300 kB each, the last few), and each thumbnail is decoded
// alone from its sheet (`BitmapRegionDecoder`); the last ones decoded are kept.
package app.lantern.tv.player

import android.graphics.BitmapRegionDecoder
import android.graphics.Rect
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import app.lantern.tv.jellyfin.Client
import app.lantern.tv.jellyfin.TrickplayInfo
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/** Sheets kept: the one shown, the next one, and those just passed. */
internal const val MAX_SHEETS = 4

/** The last `max` sheets used; `release` is called with each one that leaves. */
internal class SheetCache<T : Any>(private val max: Int = MAX_SHEETS, private val release: (T) -> Unit) {
    private val sheets = LinkedHashMap<Int, T>(8, 0.75f, true)

    operator fun get(index: Int): T? = sheets[index]

    operator fun contains(index: Int) = sheets.containsKey(index)

    operator fun set(index: Int, sheet: T) {
        sheets.put(index, sheet)?.let(release)
        while (sheets.size > max) {
            val eldest = sheets.entries.first()
            sheets.remove(eldest.key)
            release(eldest.value)
        }
    }

    fun clear() {
        sheets.values.forEach(release)
        sheets.clear()
    }
}

/** Thumbnails on a sheet. */
private val TrickplayInfo.perSheet get() = tileWidth * tileHeight

/** Sheet to read ahead once the thumbnail `index` is shown: the next one, `null` on the last. */
internal fun TrickplayInfo.sheetAfter(index: Int): Int? =
    (index / perSheet + 1).takeIf { it * perSheet < thumbnailCount }

class Trickplay(
    private val client: Client,
    private val itemId: String,
    private val sourceId: String,
    val info: TrickplayInfo,
) {
    private val sheets = SheetCache<BitmapRegionDecoder> { it.recycle() }
    private val thumbs = object : LinkedHashMap<Int, ImageBitmap>(64, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<Int, ImageBitmap>?) = size > 48
    }

    /** Held while `sheets` is used. */
    private val lock = Mutex()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    /** The sheet read ahead last, and its download (main thread). */
    private var ahead: Pair<Int, Job>? = null

    @Volatile
    private var closed = false

    /** Index of the thumbnail showing the time `secs`. */
    fun index(secs: Double): Int =
        (secs * 1000 / info.interval).toInt().coerceIn(0, (info.thumbnailCount - 1).coerceAtLeast(0))

    fun cached(index: Int): ImageBitmap? = synchronized(thumbs) { thumbs[index] }

    /** The thumbnail `index`, downloaded and decoded if needed; `null` if it cannot be. (main thread) */
    suspend fun thumb(index: Int): ImageBitmap? {
        cached(index)?.let { return it }
        val number = index / info.perSheet
        // (on its way: not asked for twice)
        ahead?.takeIf { it.first == number }?.second?.join()
        val thumb = withContext(Dispatchers.IO) {
            lock.withLock {
                cached(index)?.let { return@withLock it }
                if (closed) return@withLock null
                runCatching {
                    val decoder = sheets[number] ?: open(download(number)).also { sheets[number] = it }
                    val k = index % info.perSheet
                    val x = (k % info.tileWidth) * info.width
                    val y = (k / info.tileWidth) * info.height
                    val box = Rect(x, y, (x + info.width).coerceAtMost(decoder.width), (y + info.height).coerceAtMost(decoder.height))
                    decoder.decodeRegion(box, null).asImageBitmap().also { synchronized(thumbs) { thumbs[index] = it } }
                }.getOrNull()
            }
        }
        if (thumb != null) info.sheetAfter(index)?.let(::readAhead)
        return thumb
    }

    /** Downloads the sheet `number` meanwhile: seeking on into it does not wait. */
    private fun readAhead(number: Int) {
        if (closed || ahead?.first == number) return
        ahead?.second?.cancel()
        ahead = number to scope.launch {
            if (lock.withLock { number in sheets }) return@launch
            val bytes = runCatching { download(number) }.getOrNull() ?: return@launch
            lock.withLock { if (!closed && number !in sheets) runCatching { sheets[number] = open(bytes) } }
        }
    }

    private suspend fun download(number: Int): ByteArray = client.trickplaySheet(itemId, sourceId, info.width, number)

    @Suppress("DEPRECATION")
    private fun open(bytes: ByteArray): BitmapRegionDecoder = BitmapRegionDecoder.newInstance(bytes, 0, bytes.size, false)!!

    fun close() {
        closed = true
        scope.cancel()
        synchronized(thumbs) { thumbs.clear() }
        // (a thumbnail being decoded finishes first)
        Thread {
            kotlinx.coroutines.runBlocking { lock.withLock { sheets.clear() } }
        }.start()
    }
}
