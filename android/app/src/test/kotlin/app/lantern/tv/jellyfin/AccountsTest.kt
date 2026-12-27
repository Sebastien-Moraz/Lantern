package app.lantern.tv.jellyfin

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AccountsTest {
    private val seb = Session("http://a", "A", "1", "Seb", "t1", "d1")
    private val lea = Session("http://a", "A", "2", "Léa", "t2", "d2")

    @Test
    fun `signing in again replaces the account in its place`() {
        val list = listOf(seb, lea).withAccount(seb.copy(token = "new"))
        assertEquals(listOf("new", "t2"), list.map { it.token })
    }

    @Test
    fun `same user id on another server is another account`() {
        assertEquals(2, listOf(seb).withAccount(seb.copy(server = "http://b")).size)
    }

    @Test
    fun `a signed out session is not an account`() {
        assertEquals(listOf(seb), listOf(seb).withAccount(lea.copy(token = "")))
    }

    @Test
    fun `leaving an account keeps the others`() {
        assertEquals(listOf(lea), listOf(seb, lea).withoutAccount(seb.copy(token = "expired")))
    }

    @Test
    fun `a new account has its own device and nothing of the current one`() {
        val new = seb.forNewAccount("http://b")
        assertNotEquals(seb.deviceId, new.deviceId)
        assertTrue(new.deviceId.isNotEmpty() && new.token.isEmpty() && new.userId.isEmpty())
    }

    private fun stop(item: String, ticks: Long = 0, user: String = "u", at: Long = 0) =
        PendingStop("http://s", user, PlaybackReport(item, "m", "p", ticks), at)

    @Test
    fun `ends of playback are kept by title and account`() {
        val kept = listOf(stop("a", 1), stop("b", 2)).withPending(stop("a", 3)).withPending(stop("a", 4, user = "v"))
        assertEquals(listOf(stop("b", 2), stop("a", 3), stop("a", 4, user = "v")), kept)
        assertEquals(30, (1..50).fold(emptyList<PendingStop>()) { list, i -> list.withPending(stop("$i")) }.size)
    }

    @Test
    fun `an end of playback is outdated once the title is watched again`() {
        val at = parseUtc("2026-01-02T03:00:00Z")!!
        assertTrue(stop("a", at = at).outdated("2026-01-02T04:00:00.1234567Z"))
        // before it, or the same playback (clocks that disagree a little)
        assertFalse(stop("a", at = at).outdated("2026-01-02T02:59:00Z"))
        assertFalse(stop("a", at = at).outdated("2026-01-02T03:00:30Z"))
        assertFalse(stop("a", at = at).outdated(null))
        // kept by a version that did not note the moment
        assertFalse(stop("a").outdated("2026-01-02T04:00:00Z"))
        assertEquals(0L, JSON.decodeFromString<PendingStop>("""{"Server":"s","UserId":"u","Report":{"ItemId":"a","MediaSourceId":"m","PlaySessionId":"p"}}""").at)
    }
}
