// Answers read up to a given size: a server gone wrong must not fill the memory of a TV box.
package app.lantern.tv.jellyfin

import java.io.IOException
import okhttp3.ResponseBody
import okio.Buffer
import okio.BufferedSource
import okio.ForwardingSource
import okio.buffer

class BodyTooLargeException(max: Long) : IOException("answer larger than $max bytes")

/**
 * The body, whose reading throws `BodyTooLargeException` past `max` bytes. (counted once
 * decompressed: the size announced, if any, only allows refusing sooner)
 */
internal fun ResponseBody.bounded(max: Long): BufferedSource {
    if (contentLength() > max) throw BodyTooLargeException(max)
    return object : ForwardingSource(source()) {
        private var total = 0L

        override fun read(sink: Buffer, byteCount: Long): Long {
            val n = super.read(sink, byteCount)
            if (n > 0) total += n
            if (total > max) throw BodyTooLargeException(max)
            return n
        }
    }.buffer()
}
