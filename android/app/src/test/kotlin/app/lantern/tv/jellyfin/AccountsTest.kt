package app.lantern.tv.jellyfin

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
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
}
