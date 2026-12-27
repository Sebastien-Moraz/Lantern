package app.lantern.tv

import app.lantern.tv.jellyfin.Client
import app.lantern.tv.jellyfin.JellyfinException
import app.lantern.tv.jellyfin.LiveEvent
import app.lantern.tv.jellyfin.REACTIONS
import app.lantern.tv.jellyfin.Session
import app.lantern.tv.jellyfin.SocialKind
import app.lantern.tv.jellyfin.SyncPlayAction
import app.lantern.tv.jellyfin.SyncPlayCommand
import app.lantern.tv.jellyfin.SyncPlaySocialEvent
import app.lantern.tv.jellyfin.liveEvent
import app.lantern.tv.jellyfin.remoteCommand
import app.lantern.tv.jellyfin.sendSyncPlayEvent
import app.lantern.tv.jellyfin.socialBody
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonObject
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** What the members of a SyncPlay group do, with and without the server's plugin. */
class SyncPlayEventsTest {
    private val social = GroupSocial()

    @After
    fun backToDefault() {
        App.prefs = Prefs()
    }

    // ------------------------------------------------------------ messages

    private fun sendString(text: String, name: String = "SendString"): JsonObject = buildJsonObject {
        put("MessageType", "GeneralCommand")
        putJsonObject("Data") {
            put("Name", name)
            putJsonObject("Arguments") { put("String", text) }
        }
    }

    private fun event(json: String) = (liveEvent(sendString("lantern:syncplay:$json")) as LiveEvent.SyncPlaySocial?)?.event

    @Test
    fun `an event of the plugin is read`() {
        assertEquals(
            SyncPlaySocialEvent("g", "u", "Alice", SocialKind.Reaction, "😂", 68_520_000_000),
            event("""{"groupId":"g","userId":"u","userName":"Alice","kind":"reaction","emoji":"😂","positionTicks":68520000000}"""),
        )
        assertEquals(
            SyncPlaySocialEvent("g", "u", "Alice", SocialKind.Pause),
            event("""{"groupId":"g","userId":"u","userName":"Alice","kind":"pause","emoji":null,"positionTicks":null,"later":1}"""),
        )
        assertEquals(SocialKind.Unpause, event("""{"groupId":"g","kind":"unpause"}""")?.kind)
        assertEquals(SocialKind.Seek, event("""{"groupId":"g","kind":"seek","positionTicks":5}""")?.kind)
        // the heart, without its variation selector
        assertEquals("❤️", event("""{"groupId":"g","kind":"reaction","emoji":"❤"}""")?.emoji)
        // never a command for the player
        assertNull(remoteCommand(sendString("""lantern:syncplay:{"groupId":"g","kind":"pause"}""")))
    }

    @Test
    fun `an event that makes no sense is dropped`() {
        for (bad in listOf("", "{", "[]", "{}", """{"groupId":"g","kind":"dance"}""", """{"groupId":"g","kind":"reaction"}""", """{"groupId":"g","kind":"reaction","emoji":"spam"}""")) {
            assertNull(bad, event(bad))
        }
    }

    @Test
    fun `other texts and messages are left alone`() {
        assertNull(liveEvent(sendString("hello")))
        assertNull(liveEvent(sendString("""{"groupId":"g","kind":"pause"}""")))
        assertNull(liveEvent(sendString("""lantern:syncplay:{"groupId":"g","kind":"pause"}""", name = "DisplayMessage")))
        for (other in listOf("""{"MessageType":"GeneralCommand"}""", """{"MessageType":"GeneralCommand","Data":{"Name":"SendString"}}""", """{"MessageType":"Playstate","Data":{"Command":"Pause"}}""")) {
            assertNull(other, liveEvent(Json.parseToJsonElement(other).jsonObject))
        }
    }

    @Test
    fun `events are written as the plugin reads them`() {
        assertEquals(
            """{"groupId":"g","kind":"reaction","emoji":"😂","positionTicks":68520000000}""",
            socialBody("g", SocialKind.Reaction, 68_520_000_000, "😂").toString(),
        )
        assertEquals("""{"groupId":"g","kind":"seek","positionTicks":5}""", socialBody("g", SocialKind.Seek, 5, null).toString())
        assertEquals("""{"groupId":"g","kind":"pause"}""", socialBody("g", SocialKind.Pause, null, null).toString())
        assertEquals("""{"groupId":"g","kind":"unpause"}""", socialBody("g", SocialKind.Unpause, null, null).toString())
    }

    @Test
    fun `events are posted to the plugin`() {
        MockWebServer().use { server ->
            server.start()
            server.enqueue(MockResponse(code = 204))
            server.enqueue(MockResponse(code = 404))
            val client = Client(Session(server.url("/").toString().trimEnd('/'), "Test", "u", "Seb", "secret", "d"))
            runBlocking {
                client.sendSyncPlayEvent("g", SocialKind.Pause, 5)
                // no plugin: an ordinary refusal, which `SyncPlay` ignores
                val refusal = runCatching { client.sendSyncPlayEvent("g", SocialKind.Pause, 5) }.exceptionOrNull()
                assertEquals(404, (refusal as JellyfinException).code)
            }
            val request = server.takeRequest()
            assertEquals("POST", request.method)
            assertEquals("/Lantern/SyncPlay/Event", request.url.encodedPath)
            assertEquals("""{"groupId":"g","kind":"pause","positionTicks":5}""", request.body?.utf8())
        }
    }

    // ------------------------------------------------------------ toasts

    private val place = (72 * 60 + 30) * 10_000_000L

    private fun command(action: SyncPlayAction, now: Long, ticks: Long? = place, at: String = "$now") =
        social.command(SyncPlayCommand("g", at, action, ticks, "p"), now)

    private val text get() = social.toast?.text

    @Test
    fun `without the plugin nobody is named`() {
        command(SyncPlayAction.Pause, 0)
        assertEquals("Pause du groupe", text)
        command(SyncPlayAction.Unpause, 100)
        assertEquals("Reprise", text)
        command(SyncPlayAction.Seek, 200)
        assertEquals("Saut → 01:12:30", text)
        App.prefs = Prefs(uiLang = UiLang.English)
        assertEquals("Jump → 01:12:30", text)
    }

    @Test
    fun `the author is named whichever comes first`() {
        // the event after the command
        command(SyncPlayAction.Pause, 0)
        social.acted(SocialKind.Pause, "Alice", null, 1_400)
        assertEquals("Alice a mis en pause", text)
        // the event before the command
        social.acted(SocialKind.Unpause, "Bob", null, 2_000)
        assertEquals("Alice a mis en pause", text)
        command(SyncPlayAction.Unpause, 2_300)
        assertEquals("Bob a repris", text)
        social.acted(SocialKind.Seek, "Alice", place, 5_000)
        command(SyncPlayAction.Seek, 5_100)
        assertEquals("Alice → 01:12:30", text)
    }

    @Test
    fun `an event too late or about something else names nobody`() {
        command(SyncPlayAction.Pause, 0)
        social.acted(SocialKind.Unpause, "Alice", null, 100)
        social.acted(SocialKind.Pause, "", null, 100)
        social.acted(SocialKind.Pause, "Alice", null, 1_600)
        assertEquals("Pause du groupe", text)
        // (nor is it kept for a later command)
        command(SyncPlayAction.Pause, 3_200)
        assertEquals("Pause du groupe", text)
        // a jump elsewhere
        social.acted(SocialKind.Seek, "Alice", 0, 5_000)
        command(SyncPlayAction.Seek, 5_100)
        assertEquals("Saut → 01:12:30", text)
    }

    @Test
    fun `one's own event coming back changes nothing`() {
        social.acted(SocialKind.Pause, "Seb", null, 0)
        command(SyncPlayAction.Pause, 100)
        val shown = social.toast
        social.acted(SocialKind.Pause, "Seb", null, 300)
        assertEquals(shown, social.toast)
    }

    @Test
    fun `a command given again is not news`() {
        command(SyncPlayAction.Pause, 0, at = "x")
        social.expire(3_000)
        command(SyncPlayAction.Pause, 4_000, at = "x")
        assertNull(social.toast)
        // the start of the video, then the same once more
        val start = SyncPlayCommand("g", "y", SyncPlayAction.Unpause, 0, "p")
        social.command(start, 5_000, starts = true)
        social.command(start, 5_500)
        assertNull(social.toast)
    }

    @Test
    fun `waiting does not hide what a member did`() {
        social.waiting(0)
        assertEquals("En attente du groupe…", text)
        social.joined("Alice", 100)
        social.waiting(200)
        assertEquals("Alice a rejoint le groupe", text)
        social.left("Alice", 300)
        assertEquals("Alice a quitté le groupe", text)
        // a jump makes everyone load, then go on: one piece of news
        command(SyncPlayAction.Seek, 400)
        social.waiting(500)
        command(SyncPlayAction.Unpause, 900)
        assertEquals("Saut → 01:12:30", text)
        // (unless somebody asked for it)
        social.acted(SocialKind.Unpause, "Bob", null, 1_000)
        assertEquals("Bob a repris", text)
        // a pause caused by a slow player is explained
        command(SyncPlayAction.Pause, 6_000)
        social.waiting(6_010)
        assertEquals("En attente du groupe…", text)
    }

    @Test
    fun `a toast goes away after three seconds, counted again once named`() {
        command(SyncPlayAction.Pause, 0)
        assertEquals(3_000L, social.nextEnd)
        social.acted(SocialKind.Pause, "Alice", null, 1_000)
        assertEquals(4_000L, social.nextEnd)
        social.expire(3_999)
        assertEquals("Alice a mis en pause", text)
        social.expire(4_000)
        assertNull(social.toast)
        assertNull(social.nextEnd)
    }

    // ------------------------------------------------------------ reactions

    @Test
    fun `reactions made here are one second apart`() {
        assertTrue(social.react("😂", "Seb", 0))
        assertFalse(social.react("🔥", "Seb", 999))
        assertTrue(social.react("🔥", "Seb", 1_000))
        assertFalse(social.react("spam", "Seb", 5_000))
        assertEquals(listOf("😂", "🔥"), social.reactions.map { it.emoji })
    }

    @Test
    fun `one's own reaction is shown once`() {
        social.react("😂", "Seb", 0)
        social.reaction("😂", "Seb", mine = true, now = 200)
        assertEquals(1, social.reactions.size)
        // the same account on another device, then somebody else
        social.reaction("😂", "Seb", mine = true, now = 300)
        social.reaction("😂", "Alice", mine = false, now = 400)
        assertEquals(listOf("Seb", "Seb", "Alice"), social.reactions.map { it.who })
    }

    @Test
    fun `five reactions at most, three seconds each`() {
        repeat(7) { social.reaction(REACTIONS[it % 4], "u$it", mine = false, now = it * 100L) }
        assertEquals(listOf("u2", "u3", "u4", "u5", "u6"), social.reactions.map { it.who })
        assertEquals(5, social.reactions.map { it.id }.distinct().size)
        social.expire(3_300)
        assertEquals(listOf("u4", "u5", "u6"), social.reactions.map { it.who })
        social.expire(3_600)
        assertTrue(social.reactions.isEmpty())
    }
}
