package app.lantern.tv.ui

import app.lantern.tv.HomeCache
import app.lantern.tv.HomeData
import app.lantern.tv.HomeRow
import app.lantern.tv.jellyfin.Client
import app.lantern.tv.jellyfin.Item
import app.lantern.tv.jellyfin.JellyfinException
import app.lantern.tv.jellyfin.Session
import app.lantern.tv.jellyfin.UserData
import kotlinx.coroutines.runBlocking
import mockwebserver3.Dispatcher
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import mockwebserver3.RecordedRequest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/** The rows of the home page: loaded from a pretend server, kept on disk. */
class HomeTest {
    @get:Rule
    val folder = TemporaryFolder()
    private val server = MockWebServer()
    private lateinit var client: Client

    /** Path → HTTP status of the requests that fail. */
    private val failing = HashMap<String, Int>()

    @Before
    fun start() {
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val path = request.url.encodedPath
                failing[path]?.let { return MockResponse(code = it) }
                return MockResponse(
                    body = when (path) {
                        "/UserViews" -> """{"Items":[{"Id":"films","CollectionType":"movies"},{"Id":"cds","CollectionType":"music"}]}"""
                        "/UserItems/Resume" -> """{"Items":[{"Id":"r"}]}"""
                        "/Items/Latest" -> """[{"Id":"new-${request.url.queryParameter("parentId")}"}]"""
                        else -> """{"Items":[]}"""
                    },
                )
            }
        }
        server.start()
        client = Client(Session(server.url("/").toString().trimEnd('/'), userId = "u", token = "t"))
    }

    @After
    fun stop() = server.close()

    private fun HomeData.ids() = rows.associate { r -> r.key to r.items.map { it.id } }

    @Test
    fun `the page has its rows and the libraries with videos`() = runBlocking {
        val load = loadHome(client, null)
        assertTrue(load.complete)
        assertEquals(listOf("films"), load.data.views.map { it.id })
        assertEquals(mapOf("resume" to listOf("r"), "latest-films" to listOf("new-films")), load.data.ids())
    }

    @Test
    fun `a row that fails leaves the others, and keeps what it showed`() = runBlocking {
        failing["/UserItems/Resume"] = 500
        assertEquals(setOf("latest-films"), loadHome(client, null).data.ids().keys)
        val before = HomeData(emptyList(), listOf(HomeRow("resume", listOf(Item("old")), true)))
        val load = loadHome(client, before)
        assertFalse(load.complete)
        assertEquals(listOf("old"), load.data.ids()["resume"])
    }

    @Test
    fun `libraries added and removed since the last time`() = runBlocking {
        val before = HomeData(listOf(Item("gone", collectionType = "tvshows")), listOf(HomeRow("latest-gone", listOf(Item("x")), false)))
        assertEquals(setOf("resume", "latest-films"), loadHome(client, before).data.ids().keys)
    }

    @Test
    fun `a revoked session or a server that is down is an error`() = runBlocking {
        val before = HomeData(listOf(Item("films", collectionType = "movies")), emptyList())
        suspend fun failure(): JellyfinException = try {
            loadHome(client, before)
            throw AssertionError("an error was expected")
        } catch (e: JellyfinException) {
            e
        }
        failing["/Shows/NextUp"] = 401
        assertTrue(failure().unauthorized)
        for (path in listOf("/UserViews", "/UserItems/Resume", "/Shows/NextUp", "/Items", "/Items/Latest")) failing[path] = 503
        assertFalse(failure().unauthorized)
    }

    @Test
    fun `the page is kept on disk for each account`() = runBlocking {
        val cache = HomeCache(folder.root)
        val data = HomeData(
            listOf(Item("films", "Films", collectionType = "movies")),
            listOf(HomeRow("latest-films", listOf(Item("a", userData = UserData(played = true))), false, "Films")),
        )
        assertNull(cache.read(client.session))
        cache.write(client.session, data)
        assertEquals(data, cache.read(client.session))
        assertNull(cache.read(client.session.copy(userId = "other")))
        assertEquals(1, folder.root.list()!!.size)
        // unreadable, or signed out
        folder.root.listFiles()!!.single().writeText("{")
        assertNull(cache.read(client.session))
        cache.forget(client.session)
        assertEquals(0, folder.root.list()!!.size)
    }
}
