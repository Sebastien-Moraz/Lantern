package app.lantern.tv.player

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CutRetryTest {
    @Test
    fun `a cut is retried a few times, further and further apart, then given up`() {
        val retry = CutRetry()
        val waits = generateSequence { retry.next(600.0) }.toList()
        assertEquals(3, waits.size)
        assertEquals(waits.sorted(), waits)
        assertEquals(retry.max, retry.tries)
        assertFalse(retry.pending)
        assertNull(retry.next(600.0))
    }

    @Test
    fun `failing to open is part of the cut until the file has opened`() {
        val retry = CutRetry()
        assertFalse(retry.pending)
        retry.next(600.0)
        assertTrue(retry.pending)
        retry.opened()
        assertFalse(retry.pending)
        // (cut again at once: the tries made still count)
        retry.next(605.0)
        assertEquals(2, retry.tries)
    }

    @Test
    fun `a stream that has played again may be cut again`() {
        val retry = CutRetry()
        repeat(retry.max) { retry.next(600.0) }
        retry.opened()
        assertNotNull(retry.next(640.0))
        assertEquals(1, retry.tries)
    }

    @Test
    fun `the retry button and another title start over`() {
        val retry = CutRetry()
        repeat(retry.max + 1) { retry.next(600.0) }
        retry.reset()
        assertNotNull(retry.next(600.0))
        assertEquals(1, retry.tries)
    }
}
