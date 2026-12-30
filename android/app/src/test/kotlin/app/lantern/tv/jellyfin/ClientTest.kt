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
import java.util.concurrent.atomic.AtomicInteger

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
            """{"PlayableMediaTypes":["Video"],"SupportedCommands":["PlayState","Play","PlayNext","SendString"],""" +
                """"SupportsMediaControl":true,"SupportsPersistentIdentifier":true}""",
            request.body!!.utf8(),
        )
    }

    @Test
    fun `the devices this account can drive are asked for`() = runBlocking {
        answer("""[{"Id":"me","UserId":"user1","DeviceId":"device1","Client":"Lantern","SupportsRemoteControl":true},
            {"Id":"s2","UserId":"user2","DeviceId":"tv2","DeviceName":"Chambre","Client":"Lantern","SupportsRemoteControl":true},
            {"Id":"s1","UserId":"user1","DeviceId":"pc","DeviceName":"Bureau","Client":"Lantern","SupportsRemoteControl":true}]""")
        assertEquals(listOf(RemoteSession("s1", "Bureau", "Lantern", true)), client.listSessions())
        val request = server.takeRequest()
        assertEquals("GET /Sessions?controllableByUserId=user1", "${request.method} ${request.target}")
    }

    @Test
    fun `a playback is handed off with all it needs`() = runBlocking {
        answer("", 204)
        client.sendPlayCommand("s1", "film", 905_000_000, "v2", 2, NO_SUBTITLE)
        val full = server.takeRequest()
        assertEquals(
            "POST /Sessions/s1/Playing?PlayCommand=PlayNow&ItemIds=film&StartPositionTicks=905000000" +
                "&MediaSourceId=v2&AudioStreamIndex=2&SubtitleStreamIndex=-1",
            "${full.method} ${full.target}",
        )
        answer("", 204)
        client.sendPlayCommand("s1", "film", -5)
        assertEquals("/Sessions/s1/Playing?PlayCommand=PlayNow&ItemIds=film&StartPositionTicks=0", server.takeRequest().target)
        answer("", 204)
        client.sendPlaybackRate("s1", 1.5)
        val rate = server.takeRequest()
        assertEquals("POST /Sessions/s1/Command", "${rate.method} ${rate.target}")
        assertEquals("""{"Name":"SendString","Arguments":{"String":"lantern:rate:1.5"}}""", rate.body!!.utf8())
        // the normal speed is sent too
        answer("", 204)
        client.sendPlaybackRate("s1", 1.0)
        assertEquals("""{"Name":"SendString","Arguments":{"String":"lantern:rate:1.0"}}""", server.takeRequest().body!!.utf8())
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
    fun `only the beginning of a long error is read`() = runBlocking {
        answer("x".repeat(1_000_000), 500)
        try {
            client.views()
            fail("an error was expected")
        } catch (e: JellyfinException) {
            assertEquals(500, e.code)
            assertTrue(e.message!!.endsWith(" — " + "x".repeat(200)))
        }
    }

    @Test
    fun `an endless answer is given up`() = runBlocking {
        server.enqueue(MockResponse.Builder().chunkedBody(okio.Buffer().write(ByteArray(33 shl 20) { ' '.code.toByte() }), 1 shl 16).build())
        try {
            client.views()
            fail("an error was expected")
        } catch (e: JellyfinException) {
            assertTrue(e.message!!, e.message!!.contains("volumineuse") || e.message!!.contains("too large"))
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
    fun `the resume point is cleared without a watched mark`() = runBlocking {
        answer("", 204)
        client.clearResume("i")
        val request = server.takeRequest()
        assertEquals("POST /UserItems/i/UserData?userId=user1", "${request.method} ${request.target}")
        assertEquals("""{"PlaybackPositionTicks":0,"Played":false}""", request.body!!.utf8())
        assertTrue(client.memory.isEcho())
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
        // the other films are known from the same requests
        assertEquals(listOf("no", "yes"), client.collectionsOf("other").map { it.id })
        assertTrue(client.collectionsOf("none").isEmpty())
        assertEquals(3, server.requestCount)
        val contents = List(3) { server.takeRequest().url }.filter { it.queryParameter("parentId") != null }
        for (name in listOf("enableUserData", "enableImages", "enableTotalRecordCount")) {
            assertTrue(contents.all { it.queryParameter(name) == "false" })
        }
        // until the library changes
        client.memory.forgetCatalogue()
        client.collectionsOf("film")
        assertEquals(6, server.requestCount)
    }

    @Test
    fun `collections that could not all be read are looked up again`() = runBlocking {
        var broken = true
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest) = when (request.url.queryParameter("parentId")) {
                "a" -> MockResponse(body = """{"Items":[{"Id":"film"}]}""")
                "b" -> if (broken) MockResponse(code = 500) else MockResponse(body = """{"Items":[{"Id":"film"}]}""")
                else -> MockResponse(body = """{"Items":[{"Id":"a"},{"Id":"b"}]}""")
            }
        }
        assertEquals(listOf("a"), client.collectionsOf("film").map { it.id })
        broken = false
        assertEquals(listOf("a", "b"), client.collectionsOf("film").map { it.id })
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
        fun titles() = answer("""{"Items":[{"Id":"d"},{"Id":"c"},{"Id":"b"},{"Id":"a"}]}""")
        batches()
        titles()
        // in the order of the server, for the sort asked
        val page = client.library(library("movies"), 0, 120, LibraryQuery(Sort.Rating, unplayed = true, onlyHdr = true))
        assertEquals(listOf(Item("d"), Item("a")), page.items)
        assertEquals(2, page.totalRecordCount)
        val urls = List(2) { server.takeRequest().url }
        assertEquals(listOf("0", "3"), urls.map { it.queryParameter("startIndex") })
        assertTrue(urls.all { it.queryParameter("fields") == "MediaSources" && it.queryParameter("limit") == "100" })
        // (what is kept must not depend on the filters of the moment)
        assertTrue(urls.all { it.queryParameter("isPlayed") == null })
        val list = server.takeRequest().url
        assertEquals("CommunityRating,SortName" to "false", list.queryParameter("sortBy") to list.queryParameter("isPlayed"))
        assertFalse("MediaSources" in list.queryParameter("fields")!!)
        // random order: never shuffled by the server; the files are not looked at again
        titles()
        val shuffled = client.library(library("movies"), 0, 120, LibraryQuery(Sort.Random, onlyHdr = true))
        assertEquals(setOf("a", "d"), shuffled.items.map { it.id }.toSet())
        assertEquals("SortName", server.takeRequest().url.queryParameter("sortBy"))
        assertEquals(4, server.requestCount)
        // until the library changes
        client.memory.forgetCatalogue()
        answer("""{"Items":[]}""")
        assertTrue(client.library(library("movies"), 0, 120, LibraryQuery(onlyHdr = true)).items.isEmpty())
        assertEquals(5, server.requestCount)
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
        // 7200 MiB over 7200 s: 1 MiB a second, 5 s of margin
        val size = 7200 * mib
        assertEquals(
            listOf(0L..mib - 1, size - 4 * mib..size - 1, 3595 * mib..3605 * mib - 1),
            warmUpRanges(size, 7200.0, 3600.0),
        )
    }

    @Test
    fun `warm-up ranges stay in the file, never twice at the same place`() {
        assertEquals(listOf(0L..999L), warmUpRanges(1000, 100.0, 50.0))
        val size = 1000 * mib
        val tail = size - 2 * mib..size - 1
        // from the start: the header is part of it; low bitrate, then unknown duration
        assertEquals(listOf(0L..4 * mib - 1, tail), warmUpRanges(size, 100_000.0, 0.0))
        assertEquals(listOf(0L..5 * mib - 1, tail), warmUpRanges(size, 0.0, 50.0))
        // near the end, high bitrate
        assertEquals(listOf(0L..mib - 1, size - 8 * mib..size - 1), warmUpRanges(size, 100.0, 500.0))
    }

    @Test
    fun `warm-up stays small whatever the film`() {
        for (gib in listOf(1L, 8L, 30L, 90L)) for (at in listOf(0.0, 60.0, 3600.0, 7100.0)) {
            val read = warmUpRanges(gib * 1024 * mib, 7200.0, at).sumOf { it.last - it.first + 1 }
            assertTrue("$gib GiB at $at: $read", read <= 21 * mib)
        }
    }

    private fun film(size: Long?) = Item(id = "f", runTimeTicks = 1_000_000_000, mediaSources = listOf(MediaSource(id = "s", size = size)))

    @Test
    fun `warm-up asks for its ranges and ignores errors`() = runBlocking {
        val size = 1000 * mib
        repeat(3) { answer("gone", 404) }
        client.warmUp(film(size), 50.0)
        val ranges = warmUpRanges(size, 100.0, 50.0)
        assertEquals(3, ranges.size)
        for (range in ranges) {
            val request = server.takeRequest()
            assertEquals("/Videos/f/stream?static=true&mediaSourceId=s", request.target)
            assertEquals("bytes=${range.first}-${range.last}", request.headers["Range"])
            assertTrue(request.headers["Authorization"]!!.contains("Token=\"secret\""))
        }
        // nothing to read without a size
        client.warmUp(film(null), 0.0)
        assertEquals(3, server.requestCount)
    }

    @Test
    fun `warm-up reads one range at a time`() = runBlocking {
        val running = AtomicInteger()
        val most = AtomicInteger()
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                most.accumulateAndGet(running.incrementAndGet(), ::maxOf)
                Thread.sleep(30)
                running.decrementAndGet()
                return MockResponse(code = 206, body = "x")
            }
        }
        client.warmUp(film(1000 * mib), 50.0)
        assertEquals(3 to 1, server.requestCount to most.get())
    }

    @Test
    fun `warm-up is not done again at the same place`() = runBlocking {
        answer("x", 206)
        client.warmUp(film(1000), 10.0)
        client.warmUp(film(1000), 20.0)
        assertEquals(1, server.requestCount)
        // elsewhere in the file
        answer("x", 206)
        client.warmUp(film(1000), 80.0)
        assertEquals(2, server.requestCount)
        // where the player has just stopped
        client.played("s", 5.0)
        client.warmUp(film(1000), 5.0)
        assertEquals(2, server.requestCount)
        // failed: tried again
        answer("gone", 404)
        client.warmUp(film(1000), 50.0)
        answer("gone", 404)
        client.warmUp(film(1000), 50.0)
        assertEquals(4, server.requestCount)
    }

    @Test
    fun `a file does not stay warm, nor a change recent`() {
        val memory = ClientMemory()
        memory.setWarm("s", 100.0, now = 0)
        assertTrue(memory.isWarm("s", 130.0, now = 299_000))
        assertFalse(memory.isWarm("s", 131.0, now = 0))
        assertFalse(memory.isWarm("s", 100.0, now = 300_000))
        assertFalse(memory.isWarm("other", 100.0, now = 0))
        assertFalse(memory.isEcho(now = 0))
        memory.changedHere(now = 1_000)
        assertTrue(memory.isEcho(now = 3_999))
        assertFalse(memory.isEcho(now = 4_000))
    }

    @Test
    fun `changes made from here are told apart from the others`() = runBlocking {
        answer("""{"Items":[]}""")
        client.views()
        assertFalse(client.memory.isEcho())
        answer("{}")
        client.setPlayed("i", true)
        assertTrue(client.memory.isEcho())
    }

    @Test
    fun `cancelling a request drops it at once`() = runBlocking {
        server.enqueue(MockResponse.Builder().onResponseStart(SocketEffect.Stall).build())
        val job = launch(Dispatchers.Default) { client.views() }
        server.takeRequest()
        withTimeout(2_000) { job.cancelAndJoin() }
        withTimeout(2_000) { while (http.dispatcher.runningCallsCount() > 0) delay(10) }
    }

    @Test
    fun `the player asks for the files only`() = runBlocking {
        answer("""{"Items":[{"Id":"f","MediaSources":[{"Id":"s"}]}]}""")
        assertEquals("s", client.playerItem("f").mediaSources.single().id)
        val url = server.takeRequest().url
        assertEquals("/Items" to "f", url.encodedPath to url.queryParameter("ids"))
        assertEquals("MediaSources,Trickplay,Chapters", url.queryParameter("fields"))
        // not listed: its full record
        answer("""{"Items":[]}""")
        answer("""{"Id":"f"}""")
        assertEquals("f", client.playerItem("f").id)
        assertEquals("/Items", server.takeRequest().url.encodedPath)
        assertEquals("/Items/f", server.takeRequest().url.encodedPath)
    }

    @Test
    fun `warm-up reads the version picked`() = runBlocking {
        answer("gone", 404)
        val item = Item(id = "f", mediaSources = listOf(MediaSource(id = "a", size = 1000), MediaSource(id = "b", size = 500)))
        client.warmUp(item, 0.0, "b")
        val request = server.takeRequest()
        assertEquals("/Videos/f/stream?static=true&mediaSourceId=b", request.target)
        assertEquals("bytes=0-499", request.headers["Range"])
    }

    @Test
    fun `cancelling the warm-up stops the reads at once`() = runBlocking {
        // an answer that never comes
        server.enqueue(MockResponse.Builder().onResponseStart(SocketEffect.Stall).build())
        val job = launch(Dispatchers.Default) { client.warmUp(film(1000), 0.0) }
        server.takeRequest()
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
