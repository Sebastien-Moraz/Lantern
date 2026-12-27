package app.lantern.tv.player

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.concurrent.thread

/** Which file mpv's events are about, and one player at a time. */
class LoadsTest {
    private val loads = LoadTracker()

    @Test
    fun `a file that does not open is the one that failed`() {
        loads.give(1)
        loads.started()
        assertEquals(1, loads.ended())
        assertNull(loads.ended())
    }

    @Test
    fun `a file that opened ends without failing`() {
        loads.give(1)
        loads.started()
        loads.opened()
        assertNull(loads.ended())
    }

    @Test
    fun `the end of a file given up is not the failure of the next one`() {
        loads.give(1)
        loads.started()
        // the next episode is asked for while the first file is still opening
        loads.give(2)
        assertEquals(1, loads.ended())
        loads.started()
        assertEquals(2, loads.current)
        loads.opened()
        assertNull(loads.ended())
    }

    @Test
    fun `a new player waits for the previous one to close`() {
        val gate = PlayerGate()
        assertTrue(gate.enter(0))
        val closing = thread {
            Thread.sleep(100)
            gate.leave()
        }
        assertTrue(gate.enter(5_000))
        closing.join()
        gate.leave()
        assertTrue(gate.enter(0))
    }

    @Test
    fun `a player that does not close does not hold the next one forever`() {
        val gate = PlayerGate()
        gate.enter(0)
        val start = System.nanoTime()
        assertFalse(gate.enter(50))
        assertTrue(System.nanoTime() - start >= 45_000_000)
        gate.leave()
        gate.leave()
        assertTrue(gate.enter(0))
    }
}
