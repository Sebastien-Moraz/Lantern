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

/**
 * End of a playback the server did not receive, with the account it belongs to. `at`: when it
 * ended, in ms since 1970 (0: kept by a version that did not note it).
 */
@kotlinx.serialization.Serializable
data class PendingStop(val server: String, val userId: String, val report: PlaybackReport, val at: Long = 0) {
    fun sameTitle(other: PendingStop) = server == other.server && userId == other.userId && report.itemId == other.report.itemId
}

/** Reports kept at most: the oldest ones go first. */
private const val MAX_PENDING = 30

/** The clocks of the device and of the server may disagree by this much, in ms. */
private const val CLOCK_MARGIN = 60_000L

/** The list with `stop` in it, in place of an earlier one about the same title. */
fun List<PendingStop>.withPending(stop: PendingStop): List<PendingStop> =
    (filterNot { it.sameTitle(stop) } + stop).takeLast(MAX_PENDING)

/**
 * The title was watched again since, here or on another device: sending this report would take
 * its position back. `lastPlayed`: `UserData.lastPlayedDate` on the server.
 */
fun PendingStop.outdated(lastPlayed: String?): Boolean {
    val last = lastPlayed?.let(::parseUtc) ?: return false
    return at > 0 && last > at + CLOCK_MARGIN
}
