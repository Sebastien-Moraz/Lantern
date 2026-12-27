// The stream stopped before its end (connection lost, server restarted): it is opened again a few
// times where it stopped before the user is bothered with it.
package app.lantern.tv.player

import kotlin.math.abs

/** Wait before each try, in ms: a server that restarts, or the Wi-Fi, needs a moment. */
private val WAITS = longArrayOf(1_000, 4_000, 8_000)

/** A stream that stops further than this from the last place (in seconds) had played again: a new cut. */
private const val PLAYED_AGAIN = 30.0

internal class CutRetry {
    /** Tries made for this cut. */
    var tries = 0
        private set
    private var at = 0.0

    /** A stream is being opened again after a cut, and has not opened yet: failing is part of the cut. */
    var pending = false
        private set

    val max: Int get() = WAITS.size

    /** The stream stopped at `pos`: ms to wait before opening it again, `null` to give up. */
    fun next(pos: Double): Long? {
        if (abs(pos - at) > PLAYED_AGAIN) tries = 0
        at = pos
        pending = tries < max
        return if (pending) WAITS[tries++] else null
    }

    /** The file is open (or another one was asked for): what fails from now on is a new matter. */
    fun opened() {
        pending = false
    }

    /** Another title, or the user tries again. */
    fun reset() {
        tries = 0
        pending = false
    }
}
