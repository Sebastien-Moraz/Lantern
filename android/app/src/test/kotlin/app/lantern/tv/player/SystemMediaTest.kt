package app.lantern.tv.player

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SystemMediaTest {
    private val last = MediaNow("Film", null, 7200.0, 100.0, 1.0, paused = false, waiting = false, hasNext = false)

    @Test
    fun `the system follows the position by itself`() {
        assertFalse(last.copy(pos = 160.0).differsFrom(last, 60.0))
        assertFalse(last.copy(pos = 190.0, speed = 1.5).differsFrom(last.copy(speed = 1.5), 60.0))
        // paused, or waiting for the network, it stays where it is
        assertFalse(last.copy(paused = true).differsFrom(last.copy(paused = true), 60.0))
        assertTrue(last.copy(waiting = true, pos = 160.0).differsFrom(last.copy(waiting = true), 60.0))
    }

    @Test
    fun `a seek and any other change are told`() {
        assertTrue(last.copy(pos = 400.0).differsFrom(last, 1.0))
        assertTrue(last.copy(pos = 101.0, paused = true).differsFrom(last, 1.0))
        assertTrue(last.copy(pos = 101.0, hasNext = true).differsFrom(last, 1.0))
    }
}
