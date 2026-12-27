package app.lantern.tv

import kotlinx.coroutines.runBlocking
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class UpdateTest {
    private fun release(tag: String, draft: Boolean = false, prerelease: Boolean = false) =
        """{"tag_name":"$tag","html_url":"https://github.com/o/r/releases/tag/$tag",""" +
            """"draft":$draft,"prerelease":$prerelease,"name":"ignored","assets":[]}"""

    private val newer = UpdateCheck.Available("0.3.0", "https://github.com/o/r/releases/tag/v0.3.0")

    @Test
    fun `compares versions`() {
        assertTrue(isNewer("0.2.0", "v0.2.1"))
        assertTrue(isNewer("0.2.0", "v1.0.0"))
        assertTrue(isNewer("v0.9.0", "0.10.0"))
        assertTrue(isNewer("0.2.0", "0.3.0+build.4"))
        assertFalse(isNewer("0.2.0", "v0.2.0"))
        assertFalse(isNewer("0.2.0", "0.1.9"))
    }

    @Test
    fun `unreadable versions are never newer`() {
        for (bad in listOf("", "v", "1", "1.0", "1.0.0.0", "1..0", "a.b.c", "+1.0.0", "1.0.0-rc1", "nightly")) {
            assertFalse(bad, isNewer("0.2.0", bad))
            assertFalse(bad, isNewer(bad, "1.0.0"))
        }
    }

    @Test
    fun `reads the latest release`() {
        assertEquals(newer, evaluateRelease("0.2.0", release("v0.3.0")))
        assertEquals(UpdateCheck.UpToDate, evaluateRelease("0.2.0", release("v0.2.0")))
        assertEquals(UpdateCheck.NoRelease, evaluateRelease("0.2.0", release("v0.3.0", draft = true)))
        assertEquals(UpdateCheck.NoRelease, evaluateRelease("0.2.0", release("v0.3.0", prerelease = true)))
    }

    @Test
    fun `rejects unreadable answers`() {
        for (json in listOf("", "[]", "{}", """{"tag_name":"v1.0.0"}""", release("latest"))) {
            assertEquals(json, UpdateCheck.Failed, evaluateRelease("0.2.0", json))
        }
    }

    @Test
    fun `asks GitHub`() = runBlocking {
        val server = MockWebServer()
        server.start()
        server.enqueue(MockResponse.Builder().body(release("v0.3.0")).build())
        server.enqueue(MockResponse.Builder().code(404).build())
        server.enqueue(MockResponse.Builder().code(403).build())
        val address = server.url("/latest").toString()

        assertEquals(newer, checkUpdate("0.2.0", address))
        val request = server.takeRequest()
        assertEquals("Lantern/0.2.0", request.headers["User-Agent"])
        assertEquals("application/vnd.github+json", request.headers["Accept"])
        assertEquals(UpdateCheck.NoRelease, checkUpdate("0.2.0", address))
        assertEquals(UpdateCheck.Failed, checkUpdate("0.2.0", address))
        server.close()
        assertEquals(UpdateCheck.Offline, checkUpdate("0.2.0", address))
    }
}
