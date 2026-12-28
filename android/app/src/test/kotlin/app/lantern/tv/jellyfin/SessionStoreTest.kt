package app.lantern.tv.jellyfin

import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SessionStoreTest {
    private fun newKey(): SecretKey = KeyGenerator.getInstance("AES").apply { init(256) }.generateKey()
    private val key = newKey()
    private val cipher = AesGcmTokenCipher { key }
    private val seb = Session("http://a", "A", "1", "Seb", "0123abcd", "d1")
    private val lea = Session("http://a", "A", "2", "Léa", "4567ef01", "d2")

    /** As stored by a version that did not encrypt. */
    private fun legacy(session: Session) = JSON.encodeToString(Session.serializer(), session)

    private fun stored(text: String) = JSON.decodeFromString<Session>(text).token

    /** A Keystore that does not answer. */
    private val broken = object : TokenCipher {
        override fun encrypt(plain: String): String = error("unavailable")
        override fun decrypt(sealed: String): String = error("unavailable")
    }

    @Test
    fun `a token is encrypted and read back`() {
        val text = SessionStore(cipher).encodeSession(seb)
        assertFalse(seb.token in text)
        assertTrue(stored(text).startsWith("enc1:"))
        assertEquals(seb, SessionStore(cipher).decodeSession(text))
        // (a fresh IV each time)
        assertNotEquals(cipher.encrypt("t"), cipher.encrypt("t"))
    }

    @Test
    fun `plaintext tokens are read, then encrypted at the next save`() {
        val store = SessionStore(cipher)
        assertEquals(seb, store.decodeSession(legacy(seb)))
        val accounts = store.decodeAccounts("[${legacy(seb)},${legacy(lea)}]")
        assertEquals(listOf(seb, lea), accounts)
        val migrated = store.encodeAccounts(accounts)
        assertFalse(seb.token in migrated || lea.token in migrated)
        assertEquals(listOf(seb, lea), SessionStore(cipher).decodeAccounts(migrated))
    }

    @Test
    fun `an invalid ciphertext reads as signed out, the rest is kept`() {
        val good = SessionStore(cipher).encodeSession(seb)
        val tampered = stored(good).let { it.dropLast(6) + (if (it[it.length - 6] == 'A') 'B' else 'A') + it.takeLast(5) }
        for (bad in listOf("enc1:", "enc1:not base64 !", "enc1:AAAA", tampered)) {
            val read = SessionStore(cipher).decodeSession(legacy(seb.copy(token = bad)))!!
            assertEquals(bad, seb.copy(token = ""), read)
            assertFalse(read.loggedIn)
        }
        assertNull(SessionStore(cipher).decodeSession("{"))
        assertNull(SessionStore(cipher).decodeSession(null))
        assertEquals(emptyList<Session>(), SessionStore(cipher).decodeAccounts("nonsense"))
    }

    @Test
    fun `a token that cannot be decrypted now is not lost`() {
        val text = SessionStore(cipher).encodeSession(seb)
        val failing = SessionStore(broken)
        val read = failing.decodeSession(text)!!
        assertEquals("", read.token)
        // saved as at launch, then read once the key answers again
        assertEquals(seb, SessionStore(cipher).decodeSession(failing.encodeSession(read)))
        assertEquals(listOf(seb), SessionStore(cipher).decodeAccounts(failing.encodeAccounts(listOf(read))))
        // signing out does not bring it back
        val out = read.copy(userId = "", userName = "")
        assertEquals("", stored(failing.encodeSession(out)))
    }

    @Test
    fun `a new sign in replaces a token that could not be read`() {
        val store = SessionStore(cipher)
        val read = store.decodeSession(legacy(seb.copy(token = "enc1:AAAA")))!!
        val text = store.encodeSession(read.copy(token = "fresh"))
        assertEquals("fresh", SessionStore(cipher).decodeSession(text)!!.token)
    }

    @Test
    fun `without a working cipher the token is kept as it is`() {
        val otherKey = newKey()
        // encrypts, but what it wrote cannot be read back
        val oneWay = AesGcmTokenCipher { create -> if (create) key else otherKey }
        for (unusable in listOf(broken, oneWay)) {
            val text = SessionStore(unusable).encodeSession(seb)
            assertEquals(seb.token, stored(text))
            assertEquals(seb, SessionStore(unusable).decodeSession(text))
        }
    }
}
