package app.lantern.tv.jellyfin

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import mockwebserver3.Dispatcher
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import mockwebserver3.RecordedRequest
import mockwebserver3.SocketEffect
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
    fun `capabilities offer remote control of videos`() = runBlocking {
        answer("", 204)
        client.reportCapabilities()
        val request = server.takeRequest()
        assertEquals("POST /Sessions/Capabilities/Full", "${request.method} ${request.target}")
        assertEquals(
            """{"PlayableMediaTypes":["Video"],"SupportedCommands":["PlayState","Play","PlayNext"],""" +
                """"SupportsMediaControl":true,"SupportsPersistentIdentifier":true}""",
            request.body!!.utf8(),
        )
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
    fun `favorites are set and removed`() = runBlocking {
        for ((favorite, method) in listOf(true to "POST", false to "DELETE")) {
            answer("{}")
            client.setFavorite("i", favorite)
            val request = server.takeRequest()
            assertEquals(method, request.method)
            assertEquals("/UserFavoriteItems/i?userId=user1", request.target)
        }
    }

    @Test
    fun `favorite films and series are listed`() = runBlocking {
        answer("""{"Items":[{"Id":"a","UserData":{"IsFavorite":true}}]}""")
        assertTrue(client.favorites(16).single().favorite)
        val url = server.takeRequest().url
        assertEquals("/Items", url.encodedPath)
        val expected = mapOf("isFavorite" to "true", "includeItemTypes" to "Movie,Series", "recursive" to "true", "limit" to "16")
        for ((name, value) in expected) assertEquals(value, url.queryParameter(name))
    }

    @Test
    fun `a library is filtered on favorites only when asked`() = runBlocking {
        for ((favorites, sent) in listOf(true to "true", false to null)) {
            answer("""{"Items":[]}""")
            client.library(Item(id = "lib"), 0, 10, LibraryQuery(favorites = favorites))
            val url = server.takeRequest().url
            assertEquals("lib", url.queryParameter("parentId"))
            assertEquals(sent, url.queryParameter("isFavorite"))
        }
    }

    @Test
    fun `search covers films, series and episodes`() = runBlocking {
        answer("""{"Items":[]}""")
        client.search("lost", 60)
        val url = server.takeRequest().url
        assertEquals("Movie,Series,Episode", url.queryParameter("includeItemTypes"))
        assertEquals("lost", url.queryParameter("searchTerm"))
    }

    @Test
    fun `a playlist keeps its order and lists a title once`() = runBlocking {
        answer("""{"Items":[{"Id":"c"},{"Id":"a"},{"Id":"c"},{"Id":"b"}]}""")
        val playlist = Item(id = "p", kind = "Playlist")
        val page = client.library(playlist, 1, 5)
        assertEquals(listOf("a", "b"), page.items.map { it.id })
        assertEquals(3, page.totalRecordCount)
        assertTrue(client.libraryFilters(playlist).genres.isEmpty())
        assertTrue(server.takeRequest().target.startsWith("/Playlists/p/Items?userId=user1&"))
        assertEquals(1, server.requestCount)
    }

    @Test
    fun `the playlists library lists playlists`() {
        assertEquals("Playlist", client.libraryTypes(Item(collectionType = "playlists")))
    }

    @Test
    fun `the collections of a film are those holding it`() = runBlocking {
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest) = MockResponse(
                body = when (request.url.queryParameter("parentId")) {
                    "yes" -> """{"Items":[{"Id":"other"},{"Id":"film"}]}"""
                    "no" -> """{"Items":[{"Id":"other"}]}"""
                    else -> """{"Items":[{"Id":"no","Type":"BoxSet"},{"Id":"yes","Type":"BoxSet"}]}"""
                },
            )
        }
        assertEquals(listOf("yes"), client.collectionsOf("film").map { it.id })
        assertEquals(3, server.requestCount)
    }

    @Test
    fun `people are searched by name`() = runBlocking {
        answer("""{"Items":[{"Id":"p","Name":"Tom Hanks","Type":"Person","ImageTags":{"Primary":"t"}}]}""")
        assertEquals(listOf(Person("p", "Tom Hanks", kind = "Person", primaryImageTag = "t")), client.searchPeople("tom hanks", 20))
        val url = server.takeRequest().url
        assertEquals("/Persons", url.encodedPath)
        assertEquals(listOf("tom hanks", "20", "user1"), listOf("searchTerm", "limit", "userId").map(url::queryParameter))
    }

    private fun library(type: String) = Item(id = "lib", collectionType = type)

    /** Address asked for by `query` in a library of films or series (`type`). */
    private suspend fun asked(type: String, query: LibraryQuery) = run {
        answer("""{"Items":[]}""")
        client.library(library(type), 0, 120, query)
        server.takeRequest().url
    }

    @Test
    fun `sorts have their natural direction`() = runBlocking {
        for ((query, by, order) in listOf(
            Triple(LibraryQuery(), "SortName", "Ascending"),
            Triple(LibraryQuery(Sort.Rating), "CommunityRating,SortName", "Descending"),
            Triple(LibraryQuery(Sort.Rating, reversed = true), "CommunityRating,SortName", "Ascending"),
            Triple(LibraryQuery(Sort.Runtime), "Runtime,SortName", "Descending"),
            Triple(LibraryQuery(Sort.Random), "Random", "Ascending"),
        )) {
            val url = asked("movies", query)
            assertEquals(by to order, url.queryParameter("sortBy") to url.queryParameter("sortOrder"))
        }
    }

    @Test
    fun `filters are only sent when chosen`() = runBlocking {
        val none = asked("movies", LibraryQuery())
        for (name in listOf("is4K", "genres", "tags", "isPlayed", "years", "minCommunityRating")) assertNull(none.queryParameter(name))
        assertEquals("PrimaryImageAspectRatio,ChildCount", none.queryParameter("fields"))
        // (Romance is rebuilt from tags for series only)
        val url = asked("movies", LibraryQuery(only4k = true, minRating = 7, decade = 2020, genres = setOf("Drame", "Romance")))
        assertEquals("true", url.queryParameter("is4K"))
        assertEquals("7", url.queryParameter("minCommunityRating"))
        assertEquals("2020,2021,2022,2023,2024,2025,2026,2027,2028,2029", url.queryParameter("years"))
        assertEquals("Drame|Romance", url.queryParameter("genres"))
        assertNull(url.queryParameter("tags"))
    }

    @Test
    fun `HDR titles are sorted out of the whole library`() = runBlocking {
        fun film(id: String, range: String) =
            """{"Id":"$id","MediaSources":[{"MediaStreams":[{"Type":"Video","VideoRangeType":"$range"}]}]}"""
        fun batches() {
            answer("""{"TotalRecordCount":4,"Items":[${film("a", "HDR10")},${film("b", "SDR")},{"Id":"c"}]}""")
            answer("""{"TotalRecordCount":4,"Items":[${film("d", "DOVI")}]}""")
        }
        batches()
        val page = client.library(library("movies"), 0, 120, LibraryQuery(onlyHdr = true))
        assertEquals(listOf(Item("a"), Item("d")), page.items)
        assertEquals(2, page.totalRecordCount)
        val urls = List(2) { server.takeRequest().url }
        assertEquals(listOf("0", "3"), urls.map { it.queryParameter("startIndex") })
        assertTrue(urls.all { "MediaSources" in it.queryParameter("fields")!! })
        // random order: never shuffled by the server between two batches
        batches()
        val shuffled = client.library(library("movies"), 0, 120, LibraryQuery(Sort.Random, onlyHdr = true))
        assertEquals(setOf("a", "d"), shuffled.items.map { it.id }.toSet())
        repeat(2) { assertEquals("SortName", server.takeRequest().url.queryParameter("sortBy")) }
    }

    @Test
    fun `the years of a library are read`() = runBlocking {
        answer("""{"Genres":["Drame"],"Years":[1999,2010]}""")
        assertEquals(QueryFilters(listOf("Drame"), years = listOf(1999, 2010)), client.libraryFilters(library("movies")))
        assertEquals("/Items/Filters", server.takeRequest().url.encodedPath)
    }

    @Test
    fun `genres rebuilt from tags are sent as tags`() = runBlocking {
        val url = asked("tvshows", LibraryQuery(genres = setOf("Drame", "Isekai", "Musique")))
        assertEquals("Drame", url.queryParameter("genres"))
        assertEquals("isekai|parallel world|another world|reincarnation|music", url.queryParameter("tags"))
    }

    @Test
    fun `resolution filter only for films`() {
        assertTrue(client.hasResolutionFilter(library("movies")))
        for (type in listOf("tvshows", "boxsets")) assertFalse(client.hasResolutionFilter(library(type)))
    }

    private val mib = 1L shl 20

    @Test
    fun `warm-up reads the header, the end and around the resume point`() {
        // 7200 MiB over 7200 s: 1 MiB a second, 40 s of margin
        val size = 7200 * mib
        assertEquals(
            listOf(0L..4 * mib, size - 16 * mib..size - 1, 3560 * mib..3640 * mib),
            warmUpRanges(size, 7200.0, 3600.0),
        )
    }

    @Test
    fun `warm-up ranges stay in the file, with a bounded margin`() {
        assertEquals(listOf(0L..999L, 0L..999L, 0L..999L), warmUpRanges(1000, 100.0, 50.0))
        val size = 1000 * mib
        // low and high bitrate: margin of 8 to 48 MiB; unknown duration: from the start
        assertEquals(0L..8 * mib, warmUpRanges(size, 100_000.0, 0.0)[2])
        assertEquals(size - 48 * mib..size - 1, warmUpRanges(size, 100.0, 500.0)[2])
        assertEquals(0L..40 * mib, warmUpRanges(size, 0.0, 50.0)[2])
    }

    private fun film(size: Long?) = Item(id = "f", runTimeTicks = 1_000_000_000, mediaSources = listOf(MediaSource(id = "s", size = size)))

    @Test
    fun `warm-up asks for the three ranges and ignores errors`() = runBlocking {
        repeat(3) { answer("gone", 404) }
        client.warmUp(film(1000), 0.0)
        val requests = List(3) { server.takeRequest() }
        for (request in requests) {
            assertEquals("/Videos/f/stream?static=true&mediaSourceId=s", request.target)
            assertEquals("bytes=0-999", request.headers["Range"])
            assertTrue(request.headers["Authorization"]!!.contains("Token=\"secret\""))
        }
        // nothing to read without a size
        client.warmUp(film(null), 0.0)
        assertEquals(3, server.requestCount)
    }

    @Test
    fun `warm-up reads the version picked`() = runBlocking {
        repeat(3) { answer("gone", 404) }
        val item = Item(id = "f", mediaSources = listOf(MediaSource(id = "a", size = 1000), MediaSource(id = "b", size = 500)))
        client.warmUp(item, 0.0, "b")
        repeat(3) {
            val request = server.takeRequest()
            assertEquals("/Videos/f/stream?static=true&mediaSourceId=b", request.target)
            assertEquals("bytes=0-499", request.headers["Range"])
        }
    }

    @Test
    fun `cancelling the warm-up stops the reads at once`() = runBlocking {
        // answers that never come
        repeat(3) { server.enqueue(MockResponse.Builder().onResponseStart(SocketEffect.Stall).build()) }
        val job = launch(Dispatchers.Default) { client.warmUp(film(1000), 0.0) }
        repeat(3) { server.takeRequest() }
        withTimeout(2_000) { job.cancelAndJoin() }
        // the connections are closed, not left to time out
        withTimeout(2_000) { while (http.dispatcher.runningCallsCount() > 0) delay(10) }
    }

    @Test
    fun `the token is added to a server path only once`() {
        assertTrue(client.absoluteUrl("/a?b=1").endsWith("/a?b=1&api_key=secret"))
        assertTrue(client.absoluteUrl("/a").endsWith("/a?api_key=secret"))
        assertTrue(client.absoluteUrl("/a?ApiKey=x").endsWith("/a?ApiKey=x"))
    }

    @Test
    fun `the avatar is on the account's server, with its tag`() {
        val session = Session(server = "http://host/jf", userId = "u1")
        val plain = "http://host/jf/Users/u1/Images/Primary?maxWidth=200&quality=90&format=Jpg"
        assertEquals(plain, userAvatarUrl(session))
        assertEquals("$plain&tag=abc", userAvatarUrl(session.copy(primaryImageTag = "abc")))
        assertNull(userAvatarUrl(session.copy(userId = "")))
    }

    @Test
    fun `the avatar tag is kept from the sign-in`() {
        val auth = JSON.decodeFromString<AuthResult>(
            """{"User":{"Id":"u1","Name":"Seb","PrimaryImageTag":"abc"},"AccessToken":"t"}""",
        )
        assertEquals("abc", auth.user.primaryImageTag)
        assertEquals("abc", client.withAuth(auth, "Test").session.primaryImageTag)
        // a session saved before avatars
        assertNull(JSON.decodeFromString<Session>("""{"Server":"s","UserId":"u"}""").primaryImageTag)
    }

    @Test
    fun `SyncPlay groups are listed`() = runBlocking {
        answer("""[{"GroupId":"g","GroupName":"Salon","State":"Playing","Participants":["Ann","Bob"],"LastUpdatedAt":"x"}]""")
        assertEquals(listOf(SyncPlayGroup("g", "Salon", listOf("Ann", "Bob"), "Playing")), client.syncPlayGroups())
        assertEquals("/SyncPlay/List", server.takeRequest().target)
        answer("""{"RequestReceptionTime":"2026-01-02T03:04:05Z","ResponseTransmissionTime":"2026-01-02T03:04:06Z"}""")
        assertEquals(UtcTime("2026-01-02T03:04:05Z", "2026-01-02T03:04:06Z"), client.utcTime())
        assertEquals("/GetUtcTime", server.takeRequest().target)
    }

    @Test
    fun `SyncPlay requests have their path and body`() = runBlocking {
        val report = SyncPlayReport("2026-01-02T03:04:05.678Z", 42, true, "p")
        val reported = """{"When":"2026-01-02T03:04:05.678Z","PositionTicks":42,"IsPlaying":true,"PlaylistItemId":"p"}"""
        for ((request, path, body) in listOf(
            Triple(SyncPlayRequest.New("Soirée"), "New", """{"GroupName":"Soirée"}"""),
            Triple(SyncPlayRequest.Join("g"), "Join", """{"GroupId":"g"}"""),
            Triple(SyncPlayRequest.Leave, "Leave", ""),
            Triple(
                SyncPlayRequest.SetNewQueue("i", 600_000_000),
                "SetNewQueue",
                """{"PlayingQueue":["i"],"PlayingItemPosition":0,"StartPositionTicks":600000000}""",
            ),
            Triple(SyncPlayRequest.Pause, "Pause", ""),
            Triple(SyncPlayRequest.Unpause, "Unpause", ""),
            Triple(SyncPlayRequest.Seek(7), "Seek", """{"PositionTicks":7}"""),
            Triple(SyncPlayRequest.Stop, "Stop", ""),
            Triple(SyncPlayRequest.Ready(report), "Ready", reported),
            Triple(SyncPlayRequest.Buffering(report), "Buffering", reported),
            Triple(SyncPlayRequest.SetIgnoreWait(true), "SetIgnoreWait", """{"IgnoreWait":true}"""),
            Triple(SyncPlayRequest.Ping(12), "Ping", """{"Ping":12}"""),
        )) {
            answer("", 204)
            client.syncPlay(request)
            val sent = server.takeRequest()
            assertEquals("POST /SyncPlay/$path", "${sent.method} ${sent.target}")
            assertEquals(body, sent.body?.utf8().orEmpty())
        }
    }
}
