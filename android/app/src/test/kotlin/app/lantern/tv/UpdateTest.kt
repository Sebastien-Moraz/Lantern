package app.lantern.tv

import java.io.File
import java.security.MessageDigest
import kotlinx.coroutines.runBlocking
import mockwebserver3.MockResponse
import mockwebserver3.MockWebServer
import okhttp3.OkHttpClient
import okio.Buffer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class UpdateTest {
    @get:Rule
    val folder = TemporaryFolder()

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
        // (far larger than any description of a release)
        server.enqueue(MockResponse.Builder().body(release("v0.3.0") + " ".repeat(3 shl 20)).build())
        assertEquals(UpdateCheck.Failed, checkUpdate("0.2.0", address))
        server.close()
        assertEquals(UpdateCheck.Offline, checkUpdate("0.2.0", address))
    }

    private val page = "https://github.com/o/r/releases/tag/v0.3.0"
    private val files = "https://github.com/o/r/releases/download/v0.3.0"
    private val installable = UpdateCheck.Available("0.3.0", page, "$files/Lantern-tv.apk", "$files/SHA256SUMS.txt")

    private fun withAssets(vararg assets: Pair<String, String>) = release("v0.3.0").replace(
        "[]",
        assets.joinToString(",", "[", "]") { (name, url) -> """{"name":"$name","size":3,"browser_download_url":"$url"}""" },
    )

    @Test
    fun `finds the files of the release`() {
        val apk = "Lantern-tv.apk" to "$files/Lantern-tv.apk"
        val sums = "SHA256SUMS.txt" to "$files/SHA256SUMS.txt"
        val found = evaluateRelease("0.2.0", withAssets("lantern.rpm" to "$files/lantern.rpm", apk, sums))
        assertEquals(installable, found)
        assertTrue(installable.installable)
        // incomplete, or not HTTPS: only the page is left
        for (json in listOf(
            withAssets(apk),
            withAssets(sums),
            withAssets("Lantern-tv.apk" to "http://github.com/a.apk", sums),
            withAssets(apk, "SHA256SUMS.txt" to "http://github.com/s.txt"),
            release("v0.3.0").replace("[]", "null"),
            release("v0.3.0").replace("[]", """[1,{"name":null},{"name":"Lantern-tv.apk"}]"""),
        )) {
            val partial = evaluateRelease("0.2.0", json) as UpdateCheck.Available
            assertFalse(json, partial.installable)
            assertEquals(page, partial.url)
        }
    }

    @Test
    fun `reads the checksums`() {
        val a = "a".repeat(64)
        val b = "b".repeat(64)
        assertEquals(b, findChecksum("$a  lantern.rpm\n$b  Lantern-tv.apk\n"))
        assertEquals(b, findChecksum("$b *Lantern-tv.apk\r\n"))
        assertEquals(b, findChecksum("${b.uppercase()}  Lantern-tv.apk"))
        for (bad in listOf("", "$a  other.apk", "$a  old-Lantern-tv.apk", "abc  Lantern-tv.apk", "$a  Lantern-tv.apk\n$b  Lantern-tv.apk")) {
            assertNull(bad, findChecksum(bad))
        }
    }

    @Test
    fun `computes a SHA-256`() {
        val file = folder.newFile().apply { writeText("abc") }
        assertEquals("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad", sha256(file))
    }

    private val content = ByteArray(300_000) { (it * 31).toByte() }
    private val checksum = MessageDigest.getInstance("SHA-256").digest(content).joinToString("") { "%02x".format(it) }

    private fun text(body: String) = MockResponse.Builder().body(body).build()
    private fun apk(bytes: ByteArray = content) = MockResponse.Builder().body(Buffer().write(bytes)).build()

    /** Runs `block` with a client whose HTTPS requests reach a pretend GitHub. */
    private fun withGitHub(vararg answers: MockResponse, block: suspend (OkHttpClient, MockWebServer, File) -> Unit) = runBlocking {
        MockWebServer().use { server ->
            server.start()
            answers.forEach(server::enqueue)
            val client = OkHttpClient.Builder().addInterceptor { chain ->
                val url = chain.request().url.newBuilder().scheme("http").host(server.hostName).port(server.port).build()
                chain.proceed(chain.request().newBuilder().url(url).build())
            }.build()
            block(client, server, File(folder.root, "updates"))
        }
    }

    /** The download fails for `reason` and leaves no file. */
    private suspend fun refused(reason: UpdateFailure, dir: File, download: suspend () -> Unit) {
        try {
            download()
            fail("accepted, expected $reason")
        } catch (e: UpdateException) {
            assertEquals(reason, e.reason)
        }
        assertEquals(emptyList<String>(), dir.list().orEmpty().toList())
    }

    @Test
    fun `downloads and verifies`() = withGitHub(text("$checksum  Lantern-tv.apk\n"), apk(), text("$checksum  Lantern-tv.apk\n")) { client, server, dir ->
        dir.mkdirs()
        File(dir, "Lantern-tv.apk").writeText("an older version")
        val states = mutableListOf<InstallState>()
        val file = downloadUpdate(installable, dir, client) { states += it }

        assertEquals(File(dir, "Lantern-tv.apk"), file)
        assertTrue(content.contentEquals(file.readBytes()))
        assertEquals(listOf("Lantern-tv.apk"), dir.list()!!.toList())
        assertEquals("/o/r/releases/download/v0.3.0/SHA256SUMS.txt", server.takeRequest().url.encodedPath)
        assertEquals("/o/r/releases/download/v0.3.0/Lantern-tv.apk", server.takeRequest().url.encodedPath)
        val fractions = states.filterIsInstance<InstallState.Downloading>().map { it.fraction!! }
        assertEquals(fractions.sorted(), fractions)
        assertEquals(1f, fractions.last())
        assertEquals(InstallState.Verifying, states.last())

        // asked again (installer dismissed): only the checksums are read
        assertEquals(file, downloadUpdate(installable, dir, client))
        assertEquals(3, server.requestCount)
    }

    @Test
    fun `refuses another file than the one published`() =
        withGitHub(text("$checksum  Lantern-tv.apk"), apk(content.copyOf().also { it[1000]++ })) { client, _, dir ->
            refused(UpdateFailure.Mismatch, dir) { downloadUpdate(installable, dir, client) }
        }

    @Test
    fun `refuses an APK without a checksum`() = withGitHub(text("$checksum  lantern.rpm")) { client, server, dir ->
        refused(UpdateFailure.NoChecksum, dir) { downloadUpdate(installable, dir, client) }
        assertEquals(1, server.requestCount)
    }

    @Test
    fun `refuses addresses that are not HTTPS`() = withGitHub { client, server, dir ->
        val apk = installable.copy(apkUrl = "http://github.com/Lantern-tv.apk")
        val sums = installable.copy(checksumsUrl = "http://github.com/SHA256SUMS.txt")
        refused(UpdateFailure.Insecure, dir) { downloadUpdate(apk, dir, client) }
        refused(UpdateFailure.Insecure, dir) { downloadUpdate(sums, dir, client) }
        assertEquals(0, server.requestCount)
    }

    @Test
    fun `refuses a file too large, announced or not`() {
        val chunked = MockResponse.Builder().chunkedBody(Buffer().write(content), 10_000).build()
        for (answer in listOf(apk(), chunked)) {
            withGitHub(text("$checksum  Lantern-tv.apk"), answer) { client, _, dir ->
                refused(UpdateFailure.TooLarge, dir) { downloadUpdate(installable, dir, client, maxBytes = 200_000) }
            }
        }
    }

    @Test
    fun `reports a failed download`() {
        val missing = MockResponse.Builder().code(404).build()
        val cut = apk().newBuilder().setHeader("Content-Length", "400000").onResponseEnd(mockwebserver3.SocketEffect.ShutdownConnection).build()
        for (answer in listOf(missing, cut)) {
            withGitHub(text("$checksum  Lantern-tv.apk"), answer) { client, _, dir ->
                refused(UpdateFailure.Download, dir) { downloadUpdate(installable, dir, client) }
            }
        }
    }

    @Test
    fun `follows no redirect between HTTPS and HTTP`() {
        // (the pretend GitHub speaks HTTP: the change of scheme is the other way round here)
        val redirect = MockResponse.Builder().code(302).addHeader("Location", "https://example.com/SHA256SUMS.txt").build()
        withGitHub(redirect) { client, server, dir ->
            refused(UpdateFailure.Download, dir) { downloadUpdate(installable, dir, client) }
            assertEquals(1, server.requestCount)
        }
    }

    @Test
    fun `cleans the old downloads only`() {
        val old = folder.newFile("Lantern-tv.apk").apply { setLastModified(System.currentTimeMillis() - 2 * 60 * 60 * 1000) }
        val recent = folder.newFile("Lantern-tv.apk.tmp")
        cleanUpdates(folder.root)
        assertFalse(old.exists())
        assertTrue(recent.exists())
        cleanUpdates(folder.root, olderThan = 0)
        assertFalse(recent.exists())
        cleanUpdates(File(folder.root, "missing"))
    }
}
