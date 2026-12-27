// The accounts signed in on this device: one can be left for another without signing in
// again. Each keeps its own token and device id.
package app.lantern.tv.jellyfin

/** The same user of the same server (whatever the token). */
fun Session.sameAccount(other: Session): Boolean = server == other.server && userId == other.userId

/** The list with `session` in it: in the place of the same account, otherwise at the end. */
fun List<Session>.withAccount(session: Session): List<Session> = when {
    !session.loggedIn -> this
    any { it.sameAccount(session) } -> map { if (it.sameAccount(session)) session else it }
    else -> this + session
}

fun List<Session>.withoutAccount(session: Session): List<Session> = filterNot { it.sameAccount(session) }

/**
 * Session to sign another account in with. Its own device id: Jellyfin follows the
 * sessions by device, two accounts sharing one would mix up their playbacks.
 */
fun Session.forNewAccount(server: String): Session = Session(server = server, deviceId = randomId())

/** End of a playback the server did not receive, with the account it belongs to. */
@kotlinx.serialization.Serializable
data class PendingStop(val server: String, val userId: String, val report: PlaybackReport)
