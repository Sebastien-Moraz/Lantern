package app.lantern.tv.jellyfin

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonPrimitive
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
    fun `play takes the version and the tracks asked for`() {
        fun handoff(subtitle: Int) = play(
            """"PlayCommand":"PlayNow","ItemIds":["a"],"StartPositionTicks":905000000,"MediaSourceId":"v2",""" +
                """"AudioStreamIndex":2,"SubtitleStreamIndex":$subtitle""",
        )
        for (subtitle in listOf(4, NO_SUBTITLE)) {
            assertEquals(RemoteCommand.Play("a", 90.5, "v2", AskedTracks(2, subtitle)), handoff(subtitle))
        }
        // what the server leaves out may also be null
        assertEquals(
            RemoteCommand.Play("a", 0.0),
            play(""""PlayCommand":"PlayNow","ItemIds":["a"],"MediaSourceId":null,"AudioStreamIndex":null,"SubtitleStreamIndex":null"""),
        )
    }

    @Test
    fun `another Lantern sets the speed`() {
        fun send(name: String, text: String) =
            command("""{"MessageType":"GeneralCommand","Data":{"Name":"$name","Arguments":{"String":"$text"}}}""")
        assertEquals(RemoteCommand.SetPlaybackRate(1.5), send("SendString", "lantern:rate:1.5"))
        assertEquals(RemoteCommand.SetPlaybackRate(2.0), send("SendString", "lantern:rate:50"))
        for (text in listOf("lantern:rate:NaN", "lantern:rate:", "hello", "lantern:syncplay:{}")) assertNull(send("SendString", text))
        assertNull(send("DisplayMessage", "lantern:rate:1.5"))
        assertNull(command("""{"MessageType":"GeneralCommand","Data":{"Name":"SendString"}}"""))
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

    @Test
    fun `commands of the SyncPlay group`() {
        assertEquals(
            RemoteCommand.SyncPlay(SyncPlayCommand("g", "2026-01-02T03:04:05.678Z", SyncPlayAction.Seek, 905_000_000, "p")),
            command(
                """{"MessageType":"SyncPlayCommand","MessageId":"m","Data":{"GroupId":"g","PlaylistItemId":"p",
                   "When":"2026-01-02T03:04:05.678Z","PositionTicks":905000000,"Command":"Seek",
                   "EmittedAt":"2026-01-02T03:04:05.1Z"}}""",
            ),
        )
        for (action in SyncPlayAction.entries) {
            val c = command("""{"MessageType":"SyncPlayCommand","Data":{"GroupId":"g","When":"w","PositionTicks":null,"Command":"$action"}}""")
            assertEquals(RemoteCommand.SyncPlay(SyncPlayCommand("g", "w", action)), c)
        }
        assertNull(command("""{"MessageType":"SyncPlayCommand","Data":{"GroupId":"g","When":"w","Command":"Dance"}}"""))
    }

    private fun update(type: String, data: String): SyncPlayGroupUpdate {
        val c = command("""{"MessageType":"SyncPlayGroupUpdate","Data":{"GroupId":"g","Type":"$type","Data":$data}}""")
        return (c as RemoteCommand.SyncPlayUpdate).update
    }

    @Test
    fun `news of the SyncPlay group`() {
        val joined = update("GroupJoined", """{"GroupId":"g","GroupName":"Salon","State":"Idle","Participants":["Ann","Bob"],"LastUpdatedAt":"x"}""")
        assertEquals(SyncPlayUpdateType.GroupJoined, joined.type)
        assertEquals(
            SyncPlayGroup("g", "Salon", listOf("Ann", "Bob"), "Idle"),
            JSON.decodeFromJsonElement(SyncPlayGroup.serializer(), joined.data!!),
        )
        val left = update("UserLeft", "\"Bob\"")
        assertEquals(SyncPlayUpdateType.UserLeft to JsonPrimitive("Bob"), left.type to left.data)
        for (type in SyncPlayUpdateType.entries) assertEquals(type, update("$type", "null").type)
        // from a newer server
        assertEquals(SyncPlayUpdateType.Unknown, update("Confetti", "{}").type)
    }
}
