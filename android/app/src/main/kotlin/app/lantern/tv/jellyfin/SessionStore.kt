// The sessions as kept on the device: the JSON of `Session`, its token encrypted. Versions
// up to 0.5.0 kept the token as it is: it is still read, and encrypted at the next save.
package app.lantern.tv.jellyfin

import kotlinx.serialization.builtins.ListSerializer

/** Mark of an encrypted token. (A Jellyfin token is hexadecimal: it cannot begin so.) */
private const val SEALED = "enc1:"

/**
 * No failure of the cipher signs anyone out for good: a token that cannot be encrypted is
 * kept as it is, one that cannot be decrypted (the Keystore may only be unavailable for a
 * moment) reads as empty and stays stored as it was.
 */
class SessionStore(private val cipher: TokenCipher) {
    /** Token → what is stored for it, so that the cipher is asked once. */
    private val sealed = HashMap<String, String>()

    /** Account → the stored token that could not be decrypted. */
    private val unread = HashMap<Pair<String, String>, String>()

    private val list = ListSerializer(Session.serializer())

    /** `null`: nothing stored, or nothing readable. */
    fun decodeSession(text: String?): Session? =
        text?.let { runCatching { JSON.decodeFromString(Session.serializer(), it) }.getOrNull() }?.let(::open)

    fun decodeAccounts(text: String?): List<Session> =
        text?.let { runCatching { JSON.decodeFromString(list, it) }.getOrNull() }.orEmpty().map(::open)

    fun encodeSession(session: Session): String = JSON.encodeToString(Session.serializer(), seal(session))

    fun encodeAccounts(accounts: List<Session>): String = JSON.encodeToString(list, accounts.map(::seal))

    private fun open(session: Session): Session {
        val stored = session.token
        if (!stored.startsWith(SEALED)) return session
        val body = stored.removePrefix(SEALED)
        // (tried twice: the Keystore can fail once, just after the device has started)
        val token = runCatching { cipher.decrypt(body) }.recoverCatching { cipher.decrypt(body) }.getOrNull()
        if (token == null) {
            unread[session.server to session.userId] = stored
            return session.copy(token = "")
        }
        sealed[token] = stored
        return session.copy(token = token)
    }

    private fun seal(session: Session): Session {
        val token = session.token
        // (signing out empties the user id too: nothing is brought back then)
        if (token.isEmpty()) return session.copy(token = unread[session.server to session.userId].orEmpty())
        val stored = sealed[token] ?: runCatching {
            val body = cipher.encrypt(token)
            // (read back: some devices have a Keystore that encrypts but cannot decrypt)
            check(cipher.decrypt(body) == token)
            SEALED + body
        }.getOrNull()?.also { sealed[token] = it }
        return session.copy(token = stored ?: token)
    }
}
