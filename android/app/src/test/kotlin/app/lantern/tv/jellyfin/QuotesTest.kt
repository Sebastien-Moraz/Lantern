package app.lantern.tv.jellyfin

import app.lantern.tv.App
import app.lantern.tv.Prefs
import app.lantern.tv.UiLang
import app.lantern.tv.quoted
import kotlinx.coroutines.runBlocking
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Test

/** The search of lines, as the Lantern plugin of the server answers it. */
class QuotesTest {
    private val server = MockWebServer()
    private lateinit var client: Client

    @Before
    fun start() {
        server.start()
        client = Client(Session(server.url("/").toString().trimEnd('/'), "Test", "user1", "User", "secret", "device1"))
    }

    @After
    fun stop() {
        server.close()
        App.prefs = Prefs()
    }

    private fun answer(body: String, code: Int = 200) = server.enqueue(MockResponse(code = code, body = body))

    @Test
    fun `capabilities of a server with the plugin`() = runBlocking {
        answer("""{"version":"1.0.0","quotes":true,"syncPlay":true,"indexedItems":1248,"indexedLines":1520000}""")
        assertEquals(LanternCapabilities("1.0.0", quotes = true, syncPlay = true, indexedItems = 1248, indexedLines = 1520000), client.lanternCapabilities())
        val request = server.takeRequest()
        assertEquals("GET /Lantern/Capabilities", "${request.method} ${request.target}")
        assertTrue(request.headers["Authorization"]!!.contains("Token=\"secret\""))
    }

    @Test
    fun `no capabilities without the plugin`() = runBlocking {
        answer("", 404)
        assertNull(client.lanternCapabilities())
        // (a proxy answering a page of its own)
        answer("<html></html>")
        assertNull(client.lanternCapabilities())
        answer("{}")
        assertEquals(false, client.lanternCapabilities()?.quotes)
    }

    @Test
    fun `a server that cannot say is asked again`() = runBlocking {
        answer("starting", 503)
        try {
            client.lanternCapabilities()
            fail("an error was expected")
        } catch (e: JellyfinException) {
            assertEquals(503, e.code)
        }
    }

    @Test
    fun `lines of films and episodes`() = runBlocking {
        answer(
            """{"items":[
            {"itemId":"abc123","name":"The Empire Strikes Back","type":"Movie","seriesName":null,"seriesId":null,
             "seasonNumber":null,"episodeNumber":null,"year":1980,"startTicks":68520000000,"endTicks":68550000000,
             "text":"Non.\nJe suis ton père.","language":"fre"},
            {"itemId":"e4","name":"Cat's in the Bag","type":"Episode","seriesName":"Breaking Bad","seriesId":"bb",
             "seasonNumber":1,"episodeNumber":4,"year":2008,"startTicks":10000000,"endTicks":30000000,"text":"Yo.","language":"eng"},
            {"itemId":"abc123","name":"The Empire Strikes Back","type":"Movie","startTicks":68520000000,"text":"No.","language":"eng"}
            ]}""",
        )
        val (film, episode) = client.searchQuotes("père", 16).also { assertEquals(2, it.size) }
        assertEquals("abc123", film.itemId)
        assertEquals("The Empire Strikes Back (1980)", film.title)
        assertEquals("Non. Je suis ton père.", film.line)
        assertEquals("01:54:12", film.timecode)
        assertEquals(6850.0, film.playFrom, 0.0)
        assertEquals("fre", film.language)
        assertNull(film.seriesName)
        assertEquals("S01E04 · Cat's in the Bag", episode.title)
        assertEquals("Breaking Bad", episode.seriesName)
        assertEquals("00:00:01", episode.timecode)
        // (never "resume where the user stopped", which is `null`)
        assertEquals(0.0, episode.playFrom, 0.0)
    }

    @Test
    fun `nothing found`() = runBlocking {
        answer("""{"items":[]}""")
        assertEquals(emptyList<Quote>(), client.searchQuotes("xyz", 16))
    }

    @Test
    fun `the text searched is encoded`() = runBlocking {
        answer("""{"items":[]}""")
        val text = "père & fils + 100% #1 ?"
        client.searchQuotes(text, 16)
        val request = server.takeRequest()
        assertEquals("/Lantern/Quotes", request.url.encodedPath)
        assertEquals(text, request.url.queryParameter("query"))
        assertEquals("16", request.url.queryParameter("limit"))
        assertEquals(setOf("query", "limit"), request.url.queryParameterNames)
        assertTrue(request.target, "p%C3%A8re%20%26%20fils%20%2B%20100%25%20%231" in request.target)
    }

    @Test
    fun `playback starts two seconds before the line`() {
        assertEquals(68_500_000_000L, quoteStartTicks(68_520_000_000L))
        assertEquals(0L, quoteStartTicks(20_000_000L))
        assertEquals(0L, quoteStartTicks(5_000_000L))
        assertEquals(0L, quoteStartTicks(0L))
    }

    @Test
    fun `quotation marks of each language`() {
        assertEquals("« Yo. »", quoted("Yo."))
        App.prefs = App.prefs.copy(uiLang = UiLang.English)
        assertEquals("“Yo.”", quoted("Yo."))
    }
}
