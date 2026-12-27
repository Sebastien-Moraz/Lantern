// The SyncPlay group joined, for the whole app: its members, the requests sent about it (in
// their order), the server's clock, and the title it plays. The player on screen follows it
// with `GroupPlayer`.
package app.lantern.tv

import android.os.SystemClock
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.lantern.tv.jellyfin.Client
import app.lantern.tv.jellyfin.ClockSample
import app.lantern.tv.jellyfin.JSON
import app.lantern.tv.jellyfin.SyncPlayCommand
import app.lantern.tv.jellyfin.SyncPlayGroup
import app.lantern.tv.jellyfin.SyncPlayGroupUpdate
import app.lantern.tv.jellyfin.SyncPlayQueue
import app.lantern.tv.jellyfin.SyncPlayRequest
import app.lantern.tv.jellyfin.SyncPlayUpdateType
import app.lantern.tv.jellyfin.TICKS_PER_SEC
import app.lantern.tv.jellyfin.clockSample
import app.lantern.tv.jellyfin.sameId
import app.lantern.tv.jellyfin.toTicks
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull

/** What the group tells the player that follows it. */
sealed interface GroupEvent {
    class Command(val command: SyncPlayCommand) : GroupEvent

    /** The server waits for this player on the title it already plays. */
    data object Recheck : GroupEvent
}

/** Used on the main thread only. */
class SyncPlay(private val client: Client, group: SyncPlayGroup, private val scope: CoroutineScope) {
    var group by mutableStateOf(group)
        private set

    /** Entry of the group's queue this player plays; `null`: it does not follow the group. */
    var entry by mutableStateOf<String?>(null)
        private set

    /**
     * The title playing was launched from here: this player goes on with the next episode
     * and skips the intros, otherwise every player of the group would ask for it.
     */
    var leader = false
        private set

    val events = MutableSharedFlow<GroupEvent>(extraBufferCapacity = 32)

    private class Launch(val itemId: String, val sourceId: String?)

    /** Title asked for the group from here, not started yet. */
    private var launch: Launch? = null

    /** The server was told not to wait for this player. */
    private var ignored = false

    private val requests = Channel<SyncPlayRequest>(Channel.UNLIMITED)

    /**
     * From the time since the device started, which never jumps (the wall clock does, when the
     * TV gets the time from the network) to the server's clock. Until it is measured, the
     * device's own clock has to do.
     */
    private var clockOffset = System.currentTimeMillis() - SystemClock.elapsedRealtime()

    /** The server's clock, in ms since 1970. */
    val now: Long get() = SystemClock.elapsedRealtime() + clockOffset

    /** The title asked for from here is on its way to the group. */
    val launching: Boolean get() = launch != null

    init {
        scope.launch {
            for (request in requests) {
                runCatching { client.syncPlay(request) }.onFailure {
                    if (request is SyncPlayRequest.SetNewQueue) launch = null
                    // (left: whether the server heard of it no longer matters)
                    if (App.sync === this@SyncPlay) App.say(tr("SyncPlay : ${it.message}", "SyncPlay: ${it.message}"))
                }
            }
        }
    }

    private val clock = scope.launch {
        // several measures in a row at first, then now and then
        val samples = ArrayDeque<ClockSample>()
        while (true) {
            val sent = SystemClock.elapsedRealtime()
            val sample = runCatching { withTimeout(CLOCK_TIMEOUT) { client.utcTime() } }.getOrNull()
                ?.let { clockSample(sent, SystemClock.elapsedRealtime(), it) }
            if (sample == null) {
                delay(5_000)
                continue
            }
            if (samples.size == SAMPLES) samples.removeFirst()
            samples += sample
            val best = samples.minBy { it.delay }
            clockOffset = best.offset
            if (samples.size == SAMPLES) {
                // (how far ahead the server gives its commands depends on it)
                // Not in the queue of the commands: a slow answer would hold them back.
                runCatching { withTimeout(CLOCK_TIMEOUT) { client.syncPlay(SyncPlayRequest.Ping(best.delay / 2)) } }
                delay(60_000)
            } else {
                delay(50)
            }
        }
    }

    fun ask(request: SyncPlayRequest) {
        requests.trySend(request)
    }

    /** Leaves the group; `tell`: the server does not know yet. */
    fun close(tell: Boolean) {
        if (tell) ask(SyncPlayRequest.Leave)
        entry = null
        clock.cancel()
        // (what is waiting is still sent)
        requests.close()
    }

    /** Plays a title for the whole group; the server answers with the queue to play. */
    fun launch(itemId: String, start: Double?, sourceId: String?) {
        val asked = Launch(itemId, sourceId)
        launch = asked
        App.say(tr("Lancement pour le groupe…", "Starting for the group…"))
        scope.launch {
            val from = start ?: if (!App.prefs.resume) 0.0 else runCatching { client.playerItem(itemId).resumeSecs }.getOrDefault(0.0)
            if (launch !== asked || App.sync !== this@SyncPlay) return@launch
            ask(SyncPlayRequest.SetNewQueue(itemId, toTicks(from)))
            delay(10_000)
            if (launch === asked && App.sync === this@SyncPlay) {
                launch = null
                App.say(tr("Le groupe n'a pas pu lancer cette vidéo", "The group could not start this video"))
            }
        }
    }

    /** This player no longer plays the group's title. */
    fun unfollow() {
        entry = null
    }

    /** The title could not be played here: the others go on without this player. */
    fun lost() {
        if (entry == null) return
        entry = null
        ignored = true
        ask(SyncPlayRequest.SetIgnoreWait(true))
    }

    /** News of this group (joining and leaving it are handled by `App`). */
    fun update(u: SyncPlayGroupUpdate) {
        val user = (u.data as? JsonPrimitive)?.contentOrNull.orEmpty()
        when (u.type) {
            SyncPlayUpdateType.UserJoined -> {
                group = group.copy(participants = (group.participants + user).distinct())
                App.say(tr("$user a rejoint le groupe", "$user joined the group"))
            }
            SyncPlayUpdateType.UserLeft -> {
                group = group.copy(participants = group.participants - user)
                App.say(tr("$user a quitté le groupe", "$user left the group"))
            }
            SyncPlayUpdateType.StateUpdate ->
                ((u.data as? JsonObject)?.get("State") as? JsonPrimitive)?.contentOrNull?.let { group = group.copy(state = it) }
            SyncPlayUpdateType.PlayQueue -> u.data?.let { data ->
                runCatching { JSON.decodeFromJsonElement(SyncPlayQueue.serializer(), data) }.getOrNull()?.let { play(it) }
            }
            else -> {}
        }
    }

    /** The same group, joined again after a cut. */
    fun refresh(group: SyncPlayGroup) {
        this.group = group
    }

    private fun play(queue: SyncPlayQueue) {
        val current = queue.current ?: return
        if (!queue.restarts) return
        if (entry?.let { sameId(it, current.playlistItemId) } == true) {
            events.tryEmit(GroupEvent.Recheck)
            return
        }
        val mine = launch?.takeIf { sameId(it.itemId, current.itemId) }
        launch = null
        leader = mine != null
        entry = current.playlistItemId
        if (ignored) {
            ignored = false
            ask(SyncPlayRequest.SetIgnoreWait(false))
        }
        App.openForGroup(
            PlayerScreen(current.itemId, queue.startPositionTicks / TICKS_PER_SEC, mine?.sourceId, entry = current.playlistItemId),
        )
    }

    private companion object {
        const val SAMPLES = 4

        /** For the measures of the clock, in ms. */
        const val CLOCK_TIMEOUT = 5_000L
    }
}
