// Previews shown above the progress bar while seeking (Jellyfin's "trickplay"), as on
// the desktop (`src/player/trickplay.rs`).
//
// The server gives JPEG sheets of 10 × 10 thumbnails. A whole sheet, decoded, weighs
// 23 MB: only the JPEGs are kept (≈ 300 kB each), and each thumbnail is decoded alone
// from its sheet (`BitmapRegionDecoder`); the last ones decoded are kept.
package app.lantern.tv.player

import android.graphics.BitmapRegionDecoder
import android.graphics.Rect
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import app.lantern.tv.jellyfin.Client
import app.lantern.tv.jellyfin.TrickplayInfo
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

class Trickplay(
    private val client: Client,
    private val itemId: String,
    private val sourceId: String,
    val info: TrickplayInfo,
) {
    private val sheets = HashMap<Int, BitmapRegionDecoder>()
    private val thumbs = object : LinkedHashMap<Int, ImageBitmap>(64, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<Int, ImageBitmap>?) = size > 48
    }
    private val lock = Mutex()

    @Volatile
    private var closed = false

    /** Index of the thumbnail showing the time `secs`. */
    fun index(secs: Double): Int =
        (secs * 1000 / info.interval).toInt().coerceIn(0, (info.thumbnailCount - 1).coerceAtLeast(0))

    fun cached(index: Int): ImageBitmap? = synchronized(thumbs) { thumbs[index] }

    /** The thumbnail `index`, downloaded and decoded if needed; `null` if it cannot be. */
    suspend fun thumb(index: Int): ImageBitmap? {
        cached(index)?.let { return it }
        return withContext(Dispatchers.IO) {
            lock.withLock {
                cached(index)?.let { return@withLock it }
                if (closed) return@withLock null
                runCatching {
                    val perSheet = info.tileWidth * info.tileHeight
                    val sheet = index / perSheet
                    val k = index % perSheet
                    val decoder = sheets[sheet] ?: run {
                        val bytes = client.trickplaySheet(itemId, sourceId, info.width, sheet)
                        @Suppress("DEPRECATION")
                        BitmapRegionDecoder.newInstance(bytes, 0, bytes.size, false)!!.also { sheets[sheet] = it }
                    }
                    val x = (k % info.tileWidth) * info.width
                    val y = (k / info.tileWidth) * info.height
                    val box = Rect(x, y, (x + info.width).coerceAtMost(decoder.width), (y + info.height).coerceAtMost(decoder.height))
                    decoder.decodeRegion(box, null).asImageBitmap().also { synchronized(thumbs) { thumbs[index] = it } }
                }.getOrNull()
            }
        }
    }

    fun close() {
        closed = true
        synchronized(thumbs) { thumbs.clear() }
        // (a thumbnail being decoded finishes first)
        Thread {
            kotlinx.coroutines.runBlocking { lock.withLock { sheets.values.forEach { it.recycle() }; sheets.clear() } }
        }.start()
    }
}
