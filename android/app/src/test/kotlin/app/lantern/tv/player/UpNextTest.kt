package app.lantern.tv.player

import app.lantern.tv.jellyfin.MediaSegment
import app.lantern.tv.jellyfin.TICKS_PER_SEC
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class UpNextTest {
    private fun segment(kind: String, start: Double, end: Double) =
        MediaSegment(kind = kind, startTicks = (start * TICKS_PER_SEC).toLong(), endTicks = (end * TICKS_PER_SEC).toLong())

    @Test
    fun showsAtTheFinalCreditsOtherwiseInTheLastSeconds() {
        assertEquals(1100.0, triggerStart(1200.0, listOf(segment("Outro", 1100.0, 1199.0)))!!, 0.001)
        assertEquals(1185.0, triggerStart(1200.0, emptyList())!!, 0.001)
        // a scene follows the credits: not cut off
        assertEquals(1185.0, triggerStart(1200.0, listOf(segment("Outro", 1100.0, 1150.0)))!!, 0.001)
        assertEquals(1185.0, triggerStart(1200.0, listOf(segment("Intro", 10.0, 1200.0)))!!, 0.001)
        assertEquals(0.0, triggerStart(8.0, emptyList())!!, 0.001)
        assertNull(triggerStart(0.0, emptyList()))
    }

    @Test
    fun countsDownWhilePlaying() {
        var u = UpNext().tick(100.0, 100.0, 0.0, true)
        assertTrue(u.visible)
        assertEquals(10, u.secondsLeft)
        u = u.tick(101.0, 100.0, 4.0, true).tick(101.0, 100.0, 60.0, false) // paused
        assertEquals(6, u.secondsLeft)
        assertFalse(u.due)
        u = u.tick(107.0, 100.0, 6.0, true)
        assertTrue(u.due)
        u = u.start()
        assertFalse(u.visible || u.followsEnd)
        assertFalse(u.tick(108.0, 100.0, 20.0, true).due)
    }

    @Test
    fun theCountdownStartsWhole() {
        // (the second before the card does not count)
        assertEquals(10, UpNext().tick(100.0, 100.0, 1.0, true).secondsLeft)
    }

    @Test
    fun theNextEpisodeIsMadeReadyInTheLastMinuteOrAtTheCredits() {
        assertEquals(1140.0, prepareStart(1200.0, emptyList())!!, 0.001)
        assertEquals(1100.0, prepareStart(1200.0, listOf(segment("Outro", 1100.0, 1199.0)))!!, 0.001)
        assertEquals(1140.0, prepareStart(1200.0, listOf(segment("Outro", 1170.0, 1199.0)))!!, 0.001)
        assertEquals(0.0, prepareStart(30.0, emptyList())!!, 0.001)
        assertNull(prepareStart(0.0, emptyList()))
    }

    @Test
    fun seekingBackHidesTheCardAndRestartsTheCountdown() {
        val u = UpNext().tick(105.0, 100.0, 7.0, true).tick(50.0, 100.0, 1.0, true)
        assertFalse(u.visible)
        assertEquals(10, u.tick(100.0, 100.0, 0.0, true).secondsLeft)
    }

    @Test
    fun cancellingLastsForTheWholeEpisode() {
        val u = UpNext().tick(105.0, 100.0, 1.0, true).cancel()
        assertFalse(u.visible || u.followsEnd)
        val later = u.tick(50.0, 100.0, 1.0, true).tick(105.0, 100.0, 30.0, true)
        assertFalse(later.visible || later.due)
    }

    @Test
    fun nothingWithoutATriggerAndTheEndStillFollows() {
        val u = UpNext().tick(105.0, null, 30.0, true)
        assertFalse(u.visible)
        assertTrue(u.followsEnd) // the preference is checked by the player
    }
}
