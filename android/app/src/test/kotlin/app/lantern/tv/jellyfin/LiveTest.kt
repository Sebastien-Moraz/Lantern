package app.lantern.tv.jellyfin

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** Commands of another Jellyfin client, as the WebSocket brings them. */
class LiveTest {
    private fun command(message: String) = remoteCommand(Json.parseToJsonElement(message).jsonObject)

    private fun playstate(data: String) = command("""{"MessageType":"Playstate","Data":{$data}}""")

    private fun play(data: String) = command("""{"MessageType":"Play","Data":{$data}}""")

    @Test
    fun `playstate commands`() {
        assertEquals(RemoteCommand.PlayPause, playstate(""""Command":"PlayPause""""))
        assertEquals(RemoteCommand.Pause, playstate(""""Command":"Pause""""))
        assertEquals(RemoteCommand.Unpause, playstate(""""Command":"Unpause""""))
        assertEquals(RemoteCommand.Stop, playstate(""""Command":"Stop""""))
        assertEquals(RemoteCommand.NextTrack, playstate(""""Command":"NextTrack""""))
        assertEquals(RemoteCommand.Seek(90.5), playstate(""""Command":"Seek","SeekPositionTicks":905000000"""))
    }

    @Test
    fun `play starts the item asked for`() {
        assertEquals(
            RemoteCommand.Play("a", 60.0),
            play(""""PlayCommand":"PlayNow","ItemIds":["a","b"],"StartPositionTicks":600000000"""),
        )
        // no position: from the beginning
        assertEquals(RemoteCommand.Play("b", 0.0), play(""""PlayCommand":"PlayNow","ItemIds":["a","b"],"StartIndex":1"""))
    }

    @Test
    fun `other messages give no command`() {
        assertNull(playstate(""""Command":"Seek","SeekPositionTicks":null"""))
        assertNull(playstate(""""Command":"Rewind""""))
        assertNull(play(""""PlayCommand":"PlayNow","ItemIds":[]"""))
        assertNull(play(""""PlayCommand":"PlayLast","ItemIds":["a"]"""))
        assertNull(command("""{"MessageType":"Playstate"}"""))
        assertNull(command("""{"MessageType":"ForceKeepAlive","Data":60}"""))
        assertNull(command("""{"MessageType":"UserDataChanged","Data":{}}"""))
    }
}
