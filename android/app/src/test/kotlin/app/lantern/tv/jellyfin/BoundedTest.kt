package app.lantern.tv.jellyfin

import okhttp3.ResponseBody.Companion.asResponseBody
import okhttp3.ResponseBody.Companion.toResponseBody
import okio.Buffer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

class BoundedTest {
    /** A body of `size` bytes, which announces its size or not. */
    private fun body(size: Int, announced: Boolean) =
        if (announced) ByteArray(size).toResponseBody() else Buffer().write(ByteArray(size)).asResponseBody()

    @Test
    fun `a body is read up to its largest size, and no further`() {
        for (announced in listOf(true, false)) {
            assertEquals(20_000, body(20_000, announced).bounded(20_000).readByteArray().size)
            assertThrows(BodyTooLargeException::class.java) { body(20_001, announced).bounded(20_000).readByteArray() }
            assertThrows(BodyTooLargeException::class.java) { body(20_001, announced).bounded(20_000).inputStream().readBytes() }
        }
    }
}
