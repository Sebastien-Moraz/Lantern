// What keeps two files, and two players, apart: which file mpv's events are about, and when a
// player may start while the previous one is still closing.
package app.lantern.tv.player

import java.util.concurrent.TimeUnit
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock

/**
 * Follows which `load` the file mpv is on comes from: its events do not say. The end of a file
 * given up for the next one would otherwise pass for a failure of the next one.
 *
 * mpv is told to stop before it is given a file: past that point it can no longer start the
 * file before, so the next START_FILE is the one of the new file.
 */
internal class LoadTracker {
    /** Load whose file was given to mpv last. */
    @Volatile
    private var given = 0

    /** Load of the file mpv is on, or of the last one it was on. */
    @Volatile
    var current = 0
        private set
    private var opening = false

    /** The file of `load` is about to be given to mpv, which has been stopped. */
    fun give(load: Int) {
        given = load
    }

    // (the events of mpv, on its thread)

    fun started() {
        current = given
        opening = true
    }

    fun opened() {
        opening = false
    }

    /** The file is over; the load it comes from if it had not been opened, otherwise `null`. */
    fun ended(): Int? = current.takeIf { opening }.also { opening = false }
}

/**
 * One player at a time in the whole app: a new one waits until the previous one is closed. Two
 * decoders and two read-ahead caches do not fit in the memory of a 32-bit app on a TV box.
 */
internal class PlayerGate {
    private val lock = ReentrantLock()
    private val left = lock.newCondition()
    private var inside = 0

    /** Waits up to `timeout` ms; `false` if the previous player was still there (enters all the same). */
    fun enter(timeout: Long): Boolean = lock.withLock {
        var wait = TimeUnit.MILLISECONDS.toNanos(timeout)
        while (inside > 0 && wait > 0) wait = left.awaitNanos(wait)
        inside++
        inside == 1
    }

    fun leave() = lock.withLock {
        inside--
        left.signalAll()
    }
}
