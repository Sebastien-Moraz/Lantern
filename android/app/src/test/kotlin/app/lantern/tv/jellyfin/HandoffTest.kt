package app.lantern.tv.jellyfin

import app.lantern.tv.AskedRate
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class HandoffTest {
    @Test
    fun `the other devices are listed with Lantern first`() {
        val sessions = JSON.decodeFromString<List<SessionInfo>>(
            """[
            {"Id":"web","UserId":"u1","DeviceId":"d1","DeviceName":"Firefox","Client":"Jellyfin Web","SupportsRemoteControl":true},
            {"Id":"me","UserId":"u1","DeviceId":"own","DeviceName":"TV","Client":"Lantern","SupportsRemoteControl":true},
            {"Id":"dlna","UserId":"u1","DeviceId":"d2","DeviceName":"Old","Client":"Lantern","SupportsRemoteControl":false},
            {"Id":"pc","UserId":"u1","DeviceId":"d3","DeviceName":"Bureau","Client":"Lantern","SupportsRemoteControl":true,"NowPlayingItem":{"Id":"x"}},
            {"Id":"phone","UserId":"u1","DeviceId":"d4","DeviceName":null,"Client":"Jellyfin Android","SupportsRemoteControl":true},
            {"Id":null,"UserId":"u1","DeviceId":"d5","Client":"Lantern","SupportsRemoteControl":true},
            {"Id":"other","UserId":"u2","DeviceId":"d6","DeviceName":"Chambre","Client":"Lantern","SupportsRemoteControl":true},
            {"Id":"nobody","DeviceId":"d7","Client":"Lantern","SupportsRemoteControl":true}]""",
        )
        assertEquals(
            listOf(
                RemoteSession("pc", "Bureau", "Lantern", true),
                RemoteSession("web", "Firefox", "Jellyfin Web", false),
                RemoteSession("phone", "Jellyfin Android", "Jellyfin Android", false),
            ),
            sessions.targets("own", "u1"),
        )
    }

    @Test
    fun `a speed is read within limits`() {
        for ((text, rate) in listOf("1.5" to 1.5, "0.25" to 0.25, "2" to 2.0, "0.1" to 0.25, "16" to 2.0)) {
            assertEquals(text, rate, parseRate("lantern:rate:$text")!!, 0.0)
        }
        for (text in listOf("", "fast", "NaN", "Infinity", "1e999", "0", "-1")) assertNull(text, parseRate("lantern:rate:$text"))
        assertNull(parseRate("1.5"))
    }

    @Test
    fun `the tracks asked for take the place of the default ones`() {
        val streams = listOf("Audio" to 1, "Audio" to 2, "Subtitle" to 3, "Subtitle" to 4).map { (kind, i) -> MediaStream(kind = kind, index = i) }
        val source = MediaSource(mediaStreams = streams)
        fun over(audio: Int?, subtitle: Int?) =
            AskedTracks(audio, subtitle).over(streams[0] to streams[2], source).let { (a, s) -> a?.index to s?.index }
        assertEquals(1 to 3, over(null, null))
        assertEquals(2 to 4, over(2, 4))
        assertEquals(2 to null, over(2, NO_SUBTITLE))
        // not in this file, or of another kind
        assertEquals(1 to 3, over(9, 9))
        assertEquals(1 to 3, over(3, 2))
    }

    @Test
    fun `a speed only goes with a title asked for right after`() {
        val rate = AskedRate(1.5, at = 0)
        assertTrue(rate.isRecent(now = 1_000_000_000))
        assertFalse(rate.isRecent(now = 6_000_000_000))
    }
}
