package app.lantern.tv.jellyfin

import kotlinx.coroutines.runBlocking
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Test

/** The requests sent, and what is made of the answers, against a pretend server. */
class ClientTest {
    private val server = MockWebServer()
    private lateinit var client: Client

    @Before
    fun start() {
        server.start()
        val address = server.url("/").toString().trimEnd('/')
        client = Client(Session(address, "Test", "user1", "Seb", "secret", "device1"))
    }

    @After
    fun stop() = server.close()

    private fun answer(body: String, code: Int = 200) = server.enqueue(MockResponse(code = code, body = body))

    @Test
    fun `requests carry the device and the token`() = runBlocking {
        answer("""{"Items":[{"Id":"1","Name":"Films","CollectionType":"movies"}]}""")
        assertEquals("Films", client.views().single().name)
        val request = server.takeRequest()
        assertEquals("/UserViews?userId=user1", request.target)
        val header = request.headers["Authorization"]!!
        assertTrue(header, header.contains("DeviceId=\"device1\"") && header.contains("Token=\"secret\""))
    }

    @Test
    fun `a refused token is told apart from other errors`() = runBlocking {
        for ((code, unauthorized) in listOf(401 to true, 500 to false)) {
            answer("oops", code)
            try {
                client.views()
                fail("an error was expected")
            } catch (e: JellyfinException) {
                assertEquals(unauthorized, e.unauthorized)
            }
        }
    }

    @Test
    fun `an unreadable answer is an error, not a crash`() = runBlocking {
        answer("<html>proxy</html>")
        try {
            client.views()
            fail("an error was expected")
        } catch (e: JellyfinException) {
            assertFalse(e.unauthorized)
        }
    }

    @Test
    fun `similar titles come only once`() = runBlocking {
        answer("""{"Items":[{"Id":"a"},{"Id":"b"},{"Id":"a"}]}""")
        assertEquals(listOf("a", "b"), client.similar("x", 14).map { it.id })
        assertTrue(server.takeRequest().target.startsWith("/Items/x/Similar?userId=user1&limit=14"))
    }

    @Test
    fun `next episode, and none after the last one`() = runBlocking {
        val body = """{"Items":[{"Id":"e1"},{"Id":"e2"}]}"""
        answer(body)
        assertEquals("e2", client.nextEpisode(Item(id = "e1", seriesId = "s"))?.id)
        answer(body)
        assertNull(client.nextEpisode(Item(id = "e2", seriesId = "s")))
    }

    @Test
    fun `watched marks are set and removed`() = runBlocking {
        answer("{}")
        client.setPlayed("i", true)
        answer("{}")
        client.setPlayed("i", false)
        assertEquals(listOf("POST", "DELETE"), List(2) { server.takeRequest().method })
    }

    @Test
    fun `the token is added to a server path only once`() {
        assertTrue(client.absoluteUrl("/a?b=1").endsWith("/a?b=1&api_key=secret"))
        assertTrue(client.absoluteUrl("/a").endsWith("/a?api_key=secret"))
        assertTrue(client.absoluteUrl("/a?ApiKey=x").endsWith("/a?ApiKey=x"))
    }
}
