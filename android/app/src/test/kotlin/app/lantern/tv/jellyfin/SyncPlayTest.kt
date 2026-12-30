package app.lantern.tv.jellyfin

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Clock, positions and echoes of a SyncPlay group. */
class SyncPlayTest {
    private val now = 1_709_208_000_000L

    private fun command(action: SyncPlayAction, at: Long, secs: Double) =
        SyncPlayCommand("g", formatUtc(at), action, toTicks(secs), "p")

    @Test
    fun `times are read and written`() {
        assertEquals(0L, parseUtc("1970-01-01T00:00:00Z"))
        assertEquals(1_709_208_000_123, parseUtc("2024-02-29T12:00:00.1234567Z"))
        assertEquals(1_709_208_000_123, parseUtc("2024-02-29T14:00:00.123+02:00"))
        assertEquals(1_709_208_000_123, parseUtc("2024-02-29T12:00:00.123"))
        for (bad in listOf("", "2024-02-29", "2024-13-01T00:00:00Z", "yesterday")) assertNull(bad, parseUtc(bad))
        assertEquals("2024-02-29T12:00:00.123Z", formatUtc(1_709_208_000_123))
        assertEquals(now, parseUtc(formatUtc(now)))
    }

    @Test
    fun `the clock of the server is measured`() {
        // the server is 5 s ahead, 20 ms away, and takes 10 ms to answer
        val server = UtcTime(formatUtc(1_000_000 + 5_000 + 20), formatUtc(1_000_000 + 5_000 + 30))
        assertEquals(ClockSample(offset = 5_000, delay = 40), clockSample(1_000_000, 1_000_050, server))
        assertNull(clockSample(0, 1, UtcTime()))
    }

    @Test
    fun `a command waits for its moment or is caught up with`() {
        // ahead: started on time, from the position given
        assertEquals(SyncPlan(500, 60.0), syncPlan(command(SyncPlayAction.Unpause, now + 500, 60.0), now))
        // late: the others have been playing for 1.5 s
        assertEquals(SyncPlan(0, 61.5), syncPlan(command(SyncPlayAction.Unpause, now - 1500, 60.0), now))
        // a pause or a seek stays where it was asked
        for (action in listOf(SyncPlayAction.Pause, SyncPlayAction.Seek)) {
            assertEquals(SyncPlan(0, 60.0), syncPlan(command(action, now - 1500, 60.0), now))
        }
        // a slow member: the server leaves everyone more time, within reason
        fun lead(ms: Long) = syncPlan(command(SyncPlayAction.Unpause, now + ms, 1.0), now).delay
        assertEquals(12_000L, lead(12_000))
        assertEquals(MAX_LEAD, lead(MAX_LEAD))
        assertEquals(0L, lead(MAX_LEAD + 1))
        // clocks that disagree, no position
        assertEquals(0L, syncPlan(command(SyncPlayAction.Pause, now + 3_600_000, 1.0), now).delay)
        assertNull(syncPlan(command(SyncPlayAction.Unpause, now - 10, 0.0).copy(positionTicks = null), now).position)
    }

    @Test
    fun `the group moves on from the start of its playback`() {
        val t = Timeline(position = 10.0, at = 1000)
        assertEquals(12.5, t.positionAt(3500), 0.0)
        assertEquals(10.0, t.positionAt(500), 0.0) // not started yet
    }

    @Test
    fun `a small drift changes the speed and a large one seeks`() {
        assertEquals(Correction.Speed(1.0), correction(0.1, 1.0))
        assertEquals(Correction.Speed(1.03), correction(0.1, 1.05)) // goes on once started
        assertEquals(Correction.Speed(1.0), correction(0.02, 1.05))
        assertEquals(Correction.Speed(1.05), correction(1.0, 1.0))
        assertEquals(Correction.Speed(0.95), correction(-1.0, 1.0))
        assertEquals(Correction.Seek, correction(3.0, 1.0))
        assertEquals(Correction.Seek, correction(-3.0, 1.0))
    }

    @Test
    fun `the speed changes by whole hundredths, and not for one of them`() {
        for (i in -200..200) {
            val c = correction(i / 100.0, 1.0) as Correction.Speed
            assertEquals(Math.round(c.value * 100) / 100.0, c.value, 0.0)
        }
        // under way: one hundredth more or less changes nothing
        assertEquals(Correction.Speed(1.03), correction(0.08, 1.03))
        assertEquals(Correction.Speed(1.03), correction(0.16, 1.03))
        assertEquals(Correction.Speed(1.01), correction(0.04, 1.03))
        // past the group: the other way
        assertEquals(Correction.Speed(0.99), correction(-0.04, 1.01))
    }

    @Test
    fun `the deadband follows the distance to the server`() {
        for ((rtt, expected) in listOf(-5L to 0.12, 0L to 0.12, 40L to 0.12, 80L to 0.14, 200L to 0.2, 300L to 0.25, 5000L to 0.35)) {
            assertEquals("$rtt", expected, deadband(rtt), 1e-9)
        }
        val far = deadband(300)
        assertEquals(Correction.Speed(1.0), correction(0.24, 1.0, far))
        assertEquals(Correction.Speed(1.03), correction(0.26, 1.0, far))
        // ends in proportion, still seeks from the same distance
        assertEquals(Correction.Speed(1.01), correction(0.07, 1.01, far))
        assertEquals(Correction.Speed(1.0), correction(0.06, 1.01, far))
        assertEquals(Correction.Seek, correction(2.1, 1.0, far))
    }

    @Test
    fun `the error of an asymmetric connection is not corrected`() {
        val sent = 1_000_000L
        // (there, back) in ms: the server's clock is the same as this one
        for ((there, back) in listOf(10L to 70L, 70L to 10L, 20L to 180L, 180L to 20L, 0L to 300L, 300L to 0L, 150L to 150L)) {
            val reception = formatUtc(sent + there)
            val sample = clockSample(sent, sent + there + back, UtcTime(reception, reception))!!
            assertEquals(ClockSample(offset = (there - back) / 2, delay = there + back), sample)
            // a player exactly with its group seems to be off by the error of the clock
            for (jitter in listOf(-0.02, 0.0, 0.02)) {
                assertEquals(Correction.Speed(1.0), correction(sample.offset / 1000.0 + jitter, 1.0, deadband(sample.delay)))
            }
        }
    }

    @Test
    fun `only a wait that lasts stops the group`() {
        val stall = Stall()
        // hiccups of a remote connection: they do not add up
        for (began in 0L..10_000L step 2_500) {
            assertNull(stall.observe(true, began))
            assertNull(stall.observe(true, began + 2_300))
            assertNull(stall.observe(false, began + 2_400))
        }
        // a real one: told once, then over once
        assertNull(stall.observe(true, 20_000))
        assertEquals(StallNews.Began, stall.observe(true, 20_000 + STALL))
        assertNull(stall.observe(true, 29_000))
        assertEquals(StallNews.Ended, stall.observe(false, 29_100))
        assertNull(stall.observe(false, 29_200))
        // forgotten with a seek or another file
        stall.observe(true, 30_000)
        stall.observe(true, 33_000)
        stall.reset()
        assertNull(stall.observe(false, 33_100))
    }

    @Test
    fun `a remote server is given time to launch, not to hold the requests`() {
        assertEquals(30_000L, app.lantern.tv.LAUNCH_TIMEOUT)
        assertTrue(SYNC_PLAY_TIMEOUT in 6..8)
    }

    @Test
    fun `a missing socket is explained`() {
        for (word in listOf("/socket", "WebSocket", "reverse proxy")) assertTrue(word, word in socketNeeded())
    }

    @Test
    fun `a command of the group is not sent back`() {
        val guard = EchoGuard()
        // the group pauses: mpv still plays for a moment, then pauses
        guard.expect(true, 0)
        assertNull(guard.observe(false, 100))
        assertNull(guard.observe(true, 200))
        assertNull(guard.observe(true, 300))
        // resumed out of the player's sight: sent, once
        assertEquals(false, guard.observe(false, 400))
        assertNull(guard.observe(false, 500))
        // the group's answer changes nothing
        guard.expect(false, 600)
        assertNull(guard.observe(false, 700))
        // mpv never followed: seen in the end
        guard.expect(true, 1000)
        assertEquals(false, guard.observe(false, 2600))
    }

    @Test
    fun `identifiers are compared without their dashes`() {
        assertTrue(sameId("0f8fad5b-d9cb-469f-a165-70867728950e", "0F8FAD5BD9CB469FA16570867728950E"))
        assertFalse(sameId("a", "b"))
    }

    @Test
    fun `the queue tells what to play`() {
        val queue = JSON.decodeFromString<SyncPlayQueue>(
            """{"Reason":"NewPlaylist","LastUpdate":"2026-01-02T03:04:05Z","Playlist":[{"ItemId":"a","PlaylistItemId":"p1"},
               {"ItemId":"b","PlaylistItemId":"p2"}],"PlayingItemIndex":1,"StartPositionTicks":600000000,"IsPlaying":false,
               "ShuffleMode":"Sorted","RepeatMode":"RepeatNone"}""",
        )
        assertEquals(SyncPlayQueueItem("b", "p2"), queue.current)
        assertEquals(600_000_000L, queue.startPositionTicks)
        assertTrue(queue.restarts)
        assertFalse(queue.copy(reason = "Queue").restarts)
        assertNull(queue.copy(playingItemIndex = -1).current)
    }
}
