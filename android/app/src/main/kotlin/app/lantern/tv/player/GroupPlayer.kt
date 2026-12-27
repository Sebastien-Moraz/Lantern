// Keeps the player with its SyncPlay group: does the commands of the group at the moment they
// name, tells the server when this player is ready (file opened, seek finished) or has to
// wait for the network, and makes up for the drift. As src/player/syncplay.rs.
package app.lantern.tv.player

import android.os.SystemClock
import app.lantern.tv.App
import app.lantern.tv.GroupEvent
import app.lantern.tv.SyncPlay
import app.lantern.tv.jellyfin.Correction
import app.lantern.tv.jellyfin.EchoGuard
import app.lantern.tv.jellyfin.SocialKind
import app.lantern.tv.jellyfin.SyncPlayAction
import app.lantern.tv.jellyfin.SyncPlayCommand
import app.lantern.tv.jellyfin.SyncPlayReport
import app.lantern.tv.jellyfin.SyncPlayRequest
import app.lantern.tv.jellyfin.Timeline
import app.lantern.tv.jellyfin.correction
import app.lantern.tv.jellyfin.formatUtc
import app.lantern.tv.jellyfin.sameId
import app.lantern.tv.jellyfin.syncPlan
import app.lantern.tv.jellyfin.toTicks
import app.lantern.tv.tr
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlin.math.abs

/** A network wait shorter than this does not stop the group: the player catches up. */
private const val STALL = 1_000L

/** Seeks made to catch up with the group are at least this far apart. */
private const val SEEK_EVERY = 8_000L

/** A seek not seen to finish (end of the file…) no longer holds the group. */
private const val SEEK_TIMEOUT = 10_000L

/** The drift is looked at (and the speed changed) no more often than this. */
private const val CORRECT_EVERY = 500L

/** `entry`: the title of the group's queue this player was opened for. Main thread only. */
class GroupPlayer(private val sync: SyncPlay, private val entry: String, private val mpv: Mpv) {
    /**
     * The group waits for this player, until mpv has started again (`restarts`: its count
     * before). `opening`: a file is being opened, not only a seek.
     */
    private class Waiting(val restarts: Int, val opening: Boolean) {
        val since = SystemClock.elapsedRealtime()
    }

    // (from the start: the first file is on its way)
    private var waiting: Waiting? = Waiting(Int.MAX_VALUE, opening = true)
    private val guard = EchoGuard()

    /** Where the group is, while it plays. */
    private var timeline: Timeline? = null

    /** Waiting for the network since, and whether the group was told. */
    private var stalledAt: Long? = null
    private var stallTold = false
    private var caughtUpAt = 0L
    private var correctedAt = 0L

    /** Number of the last command: one that waits for its moment is dropped by the next. */
    private var command = 0

    /** Still in the group, on this title. */
    val following: Boolean get() = App.sync === sync && sync.entry == entry

    // ------------------------------------------------------------ asked by the user

    fun askPause(paused: Boolean) {
        sync.ask(if (paused) SyncPlayRequest.Pause else SyncPlayRequest.Unpause)
        sync.tell(if (paused) SocialKind.Pause else SocialKind.Unpause, toTicks(mpv.pos))
    }

    fun askSeek(secs: Double) {
        sync.ask(SyncPlayRequest.Seek(toTicks(secs)))
        sync.tell(SocialKind.Seek, toTicks(secs))
    }

    /** The user closes the video: it stops for the group. */
    fun stop() {
        sync.ask(SyncPlayRequest.Stop)
        sync.unfollow()
    }

    // ------------------------------------------------------------ files

    /** A file is about to be given to mpv; `again`: in place of the one playing (another quality). */
    fun opening(again: Boolean) {
        if (again && waiting == null) sync.ask(SyncPlayRequest.Buffering(report(mpv.pos, !mpv.paused)))
        timeline = null
        stalledAt = null
        guard.expect(true, SystemClock.elapsedRealtime())
        waiting = Waiting(mpv.restarts, opening = true)
    }

    // ------------------------------------------------------------ the group

    /** Follows the group as long as the player is there. `onStop`: the group stopped the video. */
    suspend fun run(onStop: () -> Unit) = coroutineScope {
        launch {
            sync.events.collect { event ->
                if (!following) return@collect
                when (event) {
                    is GroupEvent.Command -> receive(event.command, onStop)
                    // ready at once: the server corrects the position
                    GroupEvent.Recheck -> if (waiting == null) {
                        timeline = null
                        pause(true)
                        sync.ask(SyncPlayRequest.Ready(report(mpv.exactPos(), false)))
                    }
                }
            }
        }
        while (true) {
            if (following) tick() else if (timeline != null) {
                // (left the group: on its own again)
                timeline = null
                mpv.setSpeed(1.0)
            }
            delay(150)
        }
    }

    private fun CoroutineScope.receive(c: SyncPlayCommand, onStop: () -> Unit) {
        if (c.command == SyncPlayAction.Stop) {
            sync.unfollow()
            App.say(tr("Lecture arrêtée pour le groupe", "Playback stopped for the group"))
            onStop()
            return
        }
        // file not opened yet: the server gives the state of the group again after `Ready`
        if (waiting?.opening == true || !sameId(c.playlistItemId, entry)) return
        val number = ++command
        sync.announce(c, first = number == 1)
        val now = sync.now
        val plan = syncPlan(c, now)
        val position = plan.position ?: mpv.pos
        val moment = SystemClock.elapsedRealtime() + plan.delay
        timeline = if (c.command == SyncPlayAction.Unpause) Timeline(position, now + plan.delay) else null
        // (what does not have to wait is done before the next command is read)
        launch(start = CoroutineStart.UNDISPATCHED) {
            if (plan.delay > 0) {
                // the time left serves to get to the right place
                if (c.command == SyncPlayAction.Unpause && mpv.paused && abs(mpv.exactPos() - position) > 0.3 && number == command) {
                    seek(position)
                }
                delay(moment - SystemClock.elapsedRealtime())
                if (number != command || !following) return@launch
            }
            when (c.command) {
                SyncPlayAction.Seek -> {
                    pause(true)
                    stalledAt = null
                    waiting = Waiting(mpv.restarts, opening = false)
                    seek(position)
                }
                SyncPlayAction.Pause -> {
                    pause(true)
                    if (abs(mpv.exactPos() - position) > 0.3 && number == command) seek(position)
                }
                SyncPlayAction.Unpause -> {
                    pause(false)
                    // (smaller differences are made up for by the speed: see `tick`)
                    if (abs(mpv.exactPos() - position) > 0.5 && number == command) seek(position)
                }
                SyncPlayAction.Stop -> {}
            }
        }
    }

    private fun report(pos: Double, playing: Boolean) = SyncPlayReport(formatUtc(sync.now), toTicks(pos), playing, entry)

    private fun pause(value: Boolean) {
        guard.expect(value, SystemClock.elapsedRealtime())
        if (value) mpv.setSpeed(1.0)
        mpv.pause(value)
    }

    private fun seek(secs: Double) {
        caughtUpAt = SystemClock.elapsedRealtime()
        // (exact: the server sends back a player that is half a second away)
        mpv.seekTo(secs, exact = true)
    }

    private suspend fun tick() {
        val now = SystemClock.elapsedRealtime()
        val w = waiting
        if (w != null) {
            val there = mpv.restarts > w.restarts && !mpv.buffering
            if (!(if (w.opening) there && mpv.loaded else there || now - w.since > SEEK_TIMEOUT)) return
            val pos = mpv.exactPos()
            // (another seek or file came meanwhile)
            if (waiting !== w || !following) return
            waiting = null
            sync.ask(SyncPlayRequest.Ready(report(pos, !mpv.paused)))
            return
        }
        // (the end of the file pauses mpv: not a pause for the group)
        if (mpv.ended || (mpv.duration > 0 && mpv.pos >= mpv.duration - 2)) return
        guard.observe(mpv.paused, now)?.let { paused ->
            askPause(paused)
            // (the group resumes together, a moment later)
            if (!paused) pause(true)
            return
        }
        if (mpv.buffering && !mpv.paused) {
            val since = stalledAt ?: now.also { stalledAt = it }
            if (!stallTold && now - since >= STALL) {
                stallTold = true
                // (the group stops where it is: the server tells when it goes on)
                timeline = null
                sync.ask(SyncPlayRequest.Buffering(report(mpv.pos, true)))
            }
            return
        }
        stalledAt = null
        if (stallTold) {
            stallTold = false
            sync.ask(SyncPlayRequest.Ready(report(mpv.exactPos(), !mpv.paused)))
            return
        }

        // playing: stays with the group
        val t = timeline ?: return
        if (mpv.paused || sync.now < t.at + 500 || now - correctedAt < CORRECT_EVERY) return
        correctedAt = now
        val pos = mpv.exactPos()
        if (timeline !== t || waiting != null || mpv.paused || !following) return
        val target = t.positionAt(sync.now)
        when (val c = correction(target - pos, mpv.speed)) {
            // (a compressed track sent to the amplifier cannot be sped up)
            is Correction.Speed -> if (!mpv.sentAsIs) mpv.setSpeed(c.value)
            Correction.Seek -> if (now - caughtUpAt > SEEK_EVERY) seek(target)
        }
    }
}
